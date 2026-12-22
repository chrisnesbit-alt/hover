use super::*;
use reflexdesk::phone;
use serde_json::{json, Value};

fn origin(server: &phone::Server) -> String {
    format!("http://127.0.0.1:{}", server.status(false)["port"])
}
fn send(base: &str, token: &str, body: Value) -> reqwest::RequestBuilder {
    reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .post(format!("{base}/api"))
        .header("origin", base)
        .bearer_auth(token)
        .json(&body)
}
async fn request(base: &str, token: &str, body: Value) -> Value {
    send(base, token, body)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}
async fn wait_phase(base: &str, token: &str, phase: &str) {
    for _ in 0..100 {
        if request(base, token, json!({"action":"status"})).await["phase"] == phase {
            return;
        }
        sleep(Duration::from_millis(10)).await;
    }
    panic!("Missing phase {phase}");
}
#[tokio::test]
async fn phone_only_requests_one_reviewed_button_and_can_cancel_its_own_card() {
    let lab = Lab::new(Default::default(), 0, false);
    *lab.rt.mode.lock().unwrap() = Mode::Yolo;
    assert!(phone::start(lab.rt.clone()).await.is_err());
    *lab.rt.mode.lock().unwrap() = Mode::Drive;
    let server = phone::start(lab.rt.clone()).await.unwrap();
    let base = origin(&server);
    assert!(server.status(false)["code"].is_null());
    let pair = json!({"action":"pair","code":server.status(true)["code"]});
    assert_eq!(
        send(&base, "", pair.clone())
            .header("origin", "https://untrusted.example")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let token = request(&base, "", pair.clone()).await["token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(server.status(true)["code"].is_null());
    assert_eq!(send(&base, "", pair).send().await.unwrap().status(), 409);
    assert_eq!(
        send(&base, "bad", json!({"action":"status"}))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let click = |sequence| json!({"action":"click","label":"Refresh Metrics","sequence":sequence});
    let stop = |sequence| json!({"action":"stop","sequence":sequence});
    assert_eq!(
        request(&base, &token, click(0)).await,
        json!({"phase":"running","sequence":1})
    );
    let card = lab.pending().await;
    assert!(card.reason.contains("Paired phone"));
    assert_eq!(
        request(&base, &token, json!({"action":"status"})).await,
        json!({"phase":"review","sequence":1})
    );
    for invalid in [
        click(0),
        click(1),
        stop(0),
        json!({"action":"approve","nonce":card.nonce}),
        json!({"action":"status","allow":true}),
    ] {
        assert!(send(&base, &token, invalid)
            .send()
            .await
            .unwrap()
            .status()
            .is_client_error());
    }
    request(&base, &token, stop(1)).await;
    wait_phase(&base, &token, "stopped").await;
    assert!(lab.rt.respond(&card.nonce, true).is_err());
    assert_eq!(lab.count(), 0);
    assert_eq!(
        send(&base, &token, click(0)).send().await.unwrap().status(),
        409
    );
    request(&base, &token, click(1)).await;
    let card = lab.pending().await;
    assert_eq!(lab.count(), 0);
    lab.rt.respond(&card.nonce, true).unwrap();
    wait_phase(&base, &token, "finished").await;
    assert_eq!(lab.count(), 1);
    assert_eq!(lab.b.calls.load(SeqCst), 0);
    // Restore the fixture button for an independent client request.
    lab.d.writes.store(0, SeqCst);
    let local = lab.start(Origin::Mcp);
    let other = lab.pending().await;
    request(&base, &token, stop(2)).await;
    drop(server);
    assert_eq!(lab.rt.card().unwrap().nonce, other.nonce);
    lab.rt.respond(&other.nonce, false).unwrap();
    assert!(local.await.unwrap().is_err());
}
#[tokio::test]
async fn phone_fails_closed_on_ambiguous_targets_or_revoke() {
    for duplicate in [true, false] {
        let lab = Lab::new(
            TestWindow {
                duplicate,
                ..Default::default()
            },
            0,
            false,
        );
        let server = phone::start(lab.rt.clone()).await.unwrap();
        let base = origin(&server);
        let token = request(
            &base,
            "",
            json!({"action":"pair","code":server.status(true)["code"]}),
        )
        .await["token"]
            .as_str()
            .unwrap()
            .to_owned();
        request(
            &base,
            &token,
            json!({"action":"click","sequence":0,"label":"Refresh Metrics"}),
        )
        .await;
        if duplicate {
            wait_phase(&base, &token, "check").await;
        } else {
            lab.pending().await;
        }
        drop(server);
        for _ in 0..100 {
            if lab.rt.card().is_none() {
                break;
            }
            sleep(Duration::from_millis(10)).await;
        }
        assert!(lab.rt.card().is_none());
        assert_eq!(lab.count(), 0);
    }
}
#[tokio::test]
async fn double_escape_revokes_an_unused_code_and_an_active_phone() {
    let lab = Lab::new(Default::default(), 0, false);
    for paired in [false, true] {
        let server = phone::start(lab.rt.clone()).await.unwrap();
        let base = origin(&server);
        if paired {
            request(
                &base,
                "",
                json!({"action":"pair","code":server.status(true)["code"]}),
            )
            .await;
        }
        lab.rt.lock.input(true, 2000);
        lab.rt.lock.input(true, 2100);
        assert_eq!(server.status(true), json!({"active":false}));
        assert!(!server.active());
        assert_eq!(lab.count(), 0);
    }
}

#[tokio::test]
async fn a_paired_phone_cannot_request_a_click_in_yolo() {
    let lab = Lab::new(Default::default(), 0, false);
    let server = phone::start(lab.rt.clone()).await.unwrap();
    let base = origin(&server);
    let paired = request(
        &base,
        "",
        json!({"action":"pair","code":server.status(true)["code"]}),
    )
    .await;
    lab.rt.select_mode(Mode::Yolo, false).unwrap();
    let result = send(
        &base,
        paired["token"].as_str().unwrap(),
        json!({"action":"click","sequence":0,"label":"Refresh Metrics"}),
    )
    .send()
    .await;
    if let Ok(response) = result {
        assert_eq!(response.status(), 410);
    }
    assert!(!server.active());
    assert!(lab.rt.card().is_none());
    assert_eq!(lab.count(), 0);
}

#[tokio::test]
async fn wrong_codes_lock_pairing() {
    let lab = Lab::new(Default::default(), 0, false);
    let server = phone::start(lab.rt.clone()).await.unwrap();
    let base = origin(&server);
    for _ in 0..5 {
        assert_eq!(
            send(&base, "", json!({"action":"pair","code":"wrong"}))
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
    }
    assert!(!server.active());
}

// Opt-in because the desktop browser engines are not part of cargo test.
// cargo test --test loop phone::mobile_browsers -- --ignored
#[tokio::test]
#[ignore = "uses local Playwright Chromium and WebKit installations"]
async fn mobile_browsers() {
    for browser in ["chromium", "webkit"] {
        let lab = Lab::new(Default::default(), 0, false);
        let server = phone::start(lab.rt.clone()).await.unwrap();
        let mut child = tokio::process::Command::new("node")
            .arg("../scripts/phone-smoke.mjs")
            .arg(browser)
            .env("HOVER_TEST_URL", origin(&server))
            .env(
                "HOVER_TEST_CODE",
                server.status(true)["code"].as_str().unwrap(),
            )
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let status = tokio::time::timeout(Duration::from_secs(45), child.wait())
            .await
            .unwrap()
            .unwrap();
        assert!(status.success());
        assert_eq!(lab.count(), 0);
        assert!(!server.active());
        assert!(lab.rt.card().is_none());
    }
}

#[tokio::test]
async fn serve_session_binds_to_origin_and_private_login() {
    let lab = Lab::new(Default::default(), 0, false);
    let server = phone::start(lab.rt.clone()).await.unwrap();
    let base = origin(&server);
    let public = "https://desktop.example.ts.net:8743";
    let post = |site: &str, user: &str, token: &str, body: Value| {
        reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .post(format!("{base}/api"))
            .header("origin", site)
            .header("tailscale-user-login", user)
            .bearer_auth(token)
            .json(&body)
    };
    let owner = "owner@example.org";
    let pair = json!({"action":"pair","code":server.status(true)["code"]});
    let paired: Value = post(public, owner, "", pair)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = paired["token"].as_str().unwrap();
    let status = json!({"action":"status"});
    assert_eq!(
        post(public, owner, token, status.clone())
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    for (site, user) in [
        (public, "other@example.org"),
        ("https://other.example.ts.net:8743", owner),
    ] {
        assert_eq!(
            post(site, user, token, status.clone())
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
    }
    assert_eq!(
        send(&base, token, status).send().await.unwrap().status(),
        401
    );
}
