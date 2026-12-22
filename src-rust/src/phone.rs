//! One opt-in, short-lived phone session. Only the desktop can reveal a code.
//! No MCP credential, desktop result, review nonce or screen data leaves here.
use crate::{engine::Runtime, model::Mode};
use anyhow::{ensure, Result};
use axum::{
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode as Code},
    middleware::{self, Next},
    response::Response,
    routing::post,
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::future::IntoFuture;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const PAIR: Duration = Duration::from_secs(300);
const SESSION: Duration = Duration::from_secs(1800);
const HEARTBEAT: Duration = Duration::from_secs(30);
type Audience = (String, String);

struct Session {
    deadline: Instant,
    last_seen: Instant,
    failures: u8,
    code: String,
    credentials: Option<(Audience, String)>,
    sequence: u32,
    phase: &'static str,
    running: Option<(String, CancellationToken)>,
}
impl Session {
    fn expired(&self, now: Instant) -> bool {
        now >= self.deadline
            || self.failures >= 5
            || (self.credentials.is_some() && now.duration_since(self.last_seen) >= HEARTBEAT)
    }
}
struct Host {
    rt: Arc<Runtime>,
    emergency_epoch: u64,
    port: u16,
    stop: CancellationToken,
    session: Mutex<Session>,
}
impl Host {
    fn active(&self, session: &Session, now: Instant) -> bool {
        // An emergency stop invalidates the pairing itself, including during
        // the interval before the listener's next timeout check.
        if self.stop.is_cancelled()
            || self.rt.lock.emergencies() != self.emergency_epoch
            || session.expired(now)
            || !allowed(&self.rt)
        {
            self.stop.cancel();
            return false;
        }
        true
    }
}
pub struct Server(Arc<Host>);
impl Drop for Server {
    fn drop(&mut self) {
        self.0.stop.cancel();
    }
}
impl Server {
    pub fn active(&self) -> bool {
        self.0
            .active(&self.0.session.lock().unwrap(), Instant::now())
    }
    pub fn status(&self, reveal: bool) -> Value {
        let s = self.0.session.lock().unwrap();
        if !self.0.active(&s, Instant::now()) {
            return json!({"active":false});
        }
        let paired = s.credentials.is_some();
        json!({"active":true,"port":self.0.port,"paired":paired,
               "code":(reveal && !paired).then_some(&s.code)})
    }
}
fn allowed(rt: &Runtime) -> bool {
    let p = rt.preferences();
    *rt.mode.lock().unwrap() == Mode::Drive && p.screen && !p.local_only
}

fn one<'a>(headers: &'a HeaderMap, key: &str) -> Option<&'a str> {
    let mut items = headers.get_all(key).iter();
    let value = items.next()?.to_str().ok()?;
    (items.next().is_none() && !value.is_empty()).then_some(value)
}
fn audience(h: &HeaderMap, port: u16) -> Option<Audience> {
    if one(h, "content-type")? != "application/json" {
        return None;
    }
    let host = one(h, "host")?;
    let origin = one(h, "origin")?;
    let local = format!("127.0.0.1:{port}");
    if host == local && origin == format!("http://{local}") {
        if h.keys().any(|k| {
            k == "forwarded"
                || k.as_str().starts_with("x-forwarded-")
                || k.as_str().starts_with("tailscale-")
        }) {
            return None;
        }
        return Some((origin.to_owned(), String::new()));
    }
    // Serve may preserve Host or replace it with the loopback upstream.
    // Require a signed-in Serve identity as well as the one-time code.
    let public = origin.strip_prefix("https://")?;
    let dns = public.strip_suffix(".ts.net:8743")?;
    if (host != local && host != public)
        || dns.split('.').count() != 2
        || !dns.split('.').all(|part| {
            (1..=63).contains(&part.len())
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
    {
        return None;
    }
    Some((
        origin.to_owned(),
        one(h, "tailscale-user-login")?.to_owned(),
    ))
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Command {
    Pair { code: String },
    Status {},
    Click { sequence: u32, label: String },
    Stop { sequence: u32 },
    Disconnect {},
}
async fn api(
    State(host): State<Arc<Host>>,
    headers: HeaderMap,
    Json(cmd): Json<Command>,
) -> Result<Json<Value>, Code> {
    let from = audience(&headers, host.port).ok_or(Code::FORBIDDEN)?;
    let mut s = host.session.lock().unwrap();
    let now = Instant::now();
    if !host.active(&s, now) {
        return Err(Code::GONE);
    }
    if let Command::Pair { code } = cmd {
        if s.credentials.is_some() {
            return Err(Code::CONFLICT);
        }
        if !bool::from(code.as_bytes().ct_eq(s.code.as_bytes())) {
            s.failures += 1;
            return Err(Code::UNAUTHORIZED);
        }
        s.code.clear();
        let token = Uuid::new_v4().simple().to_string();
        s.credentials = Some((from, token.clone()));
        s.last_seen = now;
        s.deadline = now + SESSION;
        return Ok(Json(json!({"token":token})));
    }
    let (bound, token) = s.credentials.as_ref().ok_or(Code::UNAUTHORIZED)?;
    let provided = one(&headers, "authorization")
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or(Code::UNAUTHORIZED)?;
    if bound != &from || !bool::from(provided.as_bytes().ct_eq(token.as_bytes())) {
        return Err(Code::UNAUTHORIZED);
    }
    s.last_seen = now;
    match cmd {
        Command::Click { sequence, label } => {
            if s.running.is_some() || sequence != s.sequence {
                return Err(Code::CONFLICT);
            }
            if s.sequence >= 60 {
                return Err(Code::TOO_MANY_REQUESTS);
            }
            if label.is_empty()
                || label.encode_utf16().count() > 80
                || label.trim() != label
                || !label
                    .chars()
                    .all(|c| c.is_alphanumeric() || " +_-.&'’()…".contains(c))
            {
                return Err(Code::BAD_REQUEST);
            }
            let id = Uuid::new_v4().to_string();
            let cancel = host.stop.child_token();
            s.sequence += 1;
            s.phase = "running";
            s.running = Some((id.clone(), cancel.clone()));
            let owner = host.clone();
            tokio::spawn(async move {
                // Dropping only this run releases its own ticket and review.
                // Never route a phone stop to Runtime::stop (global).
                let phase = tokio::select! { biased;
                    _ = cancel.cancelled() => "stopped",
                    result = Box::pin(owner.rt.phone_button(id, label)) => {
                        if result.is_ok() { "finished" } else { "check" }
                    }
                };
                let mut state = owner.session.lock().unwrap();
                state.running = None;
                state.phase = phase;
            });
        }
        Command::Stop { sequence } => {
            if sequence != s.sequence {
                return Err(Code::CONFLICT);
            }
            if let Some((_, cancel)) = &s.running {
                cancel.cancel();
            }
        }
        Command::Disconnect {} => {
            host.stop.cancel();
            return Ok(Json(json!({})));
        }
        Command::Status {} => (),
        Command::Pair { .. } => unreachable!(),
    }
    let reviewing = s
        .running
        .as_ref()
        .is_some_and(|(id, _)| host.rt.card().is_some_and(|c| c.req_id == *id));
    Ok(Json(
        json!({"sequence":s.sequence,"phase":if reviewing {"review"} else {s.phase}}),
    ))
}

async fn protect(req: axum::extract::Request, next: Next) -> Response {
    const POLICY: &str = concat!(
        "default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; ",
        "img-src 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'"
    );
    let mut res = next.run(req).await;
    for (key, value) in [
        ("content-security-policy", POLICY),
        (
            "permissions-policy",
            "microphone=(), camera=(), geolocation=()",
        ),
        ("referrer-policy", "no-referrer"),
        ("x-content-type-options", "nosniff"),
        ("cache-control", "no-store"),
    ] {
        res.headers_mut()
            .insert(key, axum::http::HeaderValue::from_static(value));
    }
    res
}

// Only the companion and these public assets are reachable from the phone.
// Never mount the desktop bundle or expose its IPC entry point.
#[cfg(feature = "desktop")]
fn browser() -> Router<Arc<Host>> {
    use axum::routing::get;
    let mut router = Router::new();
    for (path, mime, bytes) in [
        (
            "/",
            "text/html; charset=utf-8",
            include_bytes!("../../phone-dist/index.html").as_slice(),
        ),
        (
            "/app.js",
            "text/javascript; charset=utf-8",
            include_bytes!("../../phone-dist/app.js"),
        ),
        (
            "/style.css",
            "text/css; charset=utf-8",
            include_bytes!("../../phone-dist/style.css"),
        ),
        (
            "/fonts.txt",
            "text/plain; charset=utf-8",
            include_bytes!("../../phone-dist/fonts.txt"),
        ),
        (
            "/brand.svg",
            "image/svg+xml",
            include_bytes!("../../dist/brand.svg"),
        ),
        (
            "/geist.woff2",
            "font/woff2",
            include_bytes!("../../dist/geist.woff2"),
        ),
        (
            "/geist-mono.woff2",
            "font/woff2",
            include_bytes!("../../dist/geist-mono.woff2"),
        ),
        (
            "/display-normal.woff2",
            "font/woff2",
            include_bytes!("../../dist/display-normal.woff2"),
        ),
        (
            "/display-italic.woff2",
            "font/woff2",
            include_bytes!("../../dist/display-italic.woff2"),
        ),
    ] {
        router = router.route(
            path,
            get(move || async move { ([("content-type", mime)], bytes) }),
        );
    }
    router
}

pub async fn start(rt: Arc<Runtime>) -> Result<Server> {
    let emergency_epoch = rt.lock.emergencies();
    ensure!(
        allowed(&rt),
        "Choose Safety mode, enable desktop access and turn off Device only before pairing."
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let now = Instant::now();
    let host = Arc::new(Host {
        rt,
        emergency_epoch,
        port: listener.local_addr()?.port(),
        stop: CancellationToken::new(),
        session: Mutex::new(Session {
            deadline: now + PAIR,
            last_seen: now,
            failures: 0,
            code: Uuid::new_v4().simple().to_string()[..12].to_ascii_uppercase(),
            credentials: None,
            sequence: 0,
            phase: "ready",
            running: None,
        }),
    });
    #[cfg(feature = "desktop")]
    let router = browser();
    #[cfg(not(feature = "desktop"))]
    let router = Router::new();
    let router = router
        .route("/api", post(api))
        .layer(DefaultBodyLimit::max(2048))
        .layer(middleware::from_fn(protect))
        .with_state(host.clone());
    let watcher = host.clone();
    tokio::spawn(async move {
        let stop = watcher.stop.clone();
        let lifetime = async {
            loop {
                tokio::select! {
                    _ = stop.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_secs(1)) => (),
                }
                if !watcher.active(&watcher.session.lock().unwrap(), Instant::now()) {
                    break;
                }
            }
        };
        tokio::select! {
            _ = lifetime => (),
            _ = axum::serve(listener, router).into_future() => (),
        }
        stop.cancel();
    });
    Ok(Server(host))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trusted_browser_origin_and_identity() {
        let mut h = HeaderMap::new();
        h.insert("host", "127.0.0.1:4567".parse().unwrap());
        h.insert("origin", "http://127.0.0.1:4567".parse().unwrap());
        h.insert("content-type", "application/json".parse().unwrap());
        assert!(audience(&h, 4567).is_some());
        assert!(audience(&h, 4568).is_none());
        h.insert("x-forwarded-host", "example.org".parse().unwrap());
        assert!(audience(&h, 4567).is_none());
        h.insert(
            "origin",
            "https://computer.example.ts.net:8743".parse().unwrap(),
        );
        assert!(audience(&h, 4567).is_none());
        h.insert(
            "tailscale-user-login",
            "person@example.org".parse().unwrap(),
        );
        assert!(audience(&h, 4567).is_some());
        h.insert("host", "computer.example.ts.net:8743".parse().unwrap());
        assert!(audience(&h, 4567).is_some());
        for invalid in [
            "https://computer.example.ts.net:8743.example.org",
            "https://other.example.ts.net:8743",
            "null",
            "http://computer.example.ts.net:8743",
        ] {
            h.insert("origin", invalid.parse().unwrap());
            assert!(audience(&h, 4567).is_none());
        }
        h.insert(
            "origin",
            "https://computer.example.ts.net:8743".parse().unwrap(),
        );
        for key in ["origin", "host", "tailscale-user-login", "content-type"] {
            let mut dup = h.clone();
            dup.append(key, h[key].clone());
            assert!(audience(&dup, 4567).is_none());
        }
    }
    #[test]
    fn expiration_is_independent_of_polling_frequency() {
        let now = Instant::now();
        let mut s = Session {
            deadline: now + PAIR,
            last_seen: now,
            failures: 0,
            code: String::new(),
            credentials: None,
            sequence: 0,
            phase: "ready",
            running: None,
        };
        assert!(!s.expired(now + HEARTBEAT));
        assert!(s.expired(now + PAIR));
        s.credentials = Some(Default::default());
        s.deadline = now + SESSION;
        assert!(s.expired(now + HEARTBEAT));
        s.last_seen = now + SESSION;
        assert!(s.expired(now + SESSION));
    }
}
