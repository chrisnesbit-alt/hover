//! Guarded 1 FPS live vision capture and frame validation for Gemini Live
//! (Bidi WebSocket and Live Interactions Duplex WebSocket / WebRTC).
use super::Voice;
use crate::engine::Runtime;
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::json;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::time::{interval, MissedTickBehavior};
use tokio_util::sync::CancellationToken;

/// Maximum accepted base64 JPEG payload (64 KiB, safely within WebRTC SCTP
/// DataChannel message limits and Gemini Live 1 FPS video sizing).
pub(crate) const MAX_VIDEO_B64_BYTES: usize = 65_536;
pub(crate) const MAX_LIVE_SCREEN_EDGE: u32 = 1280;
pub(crate) const MAX_LIVE_SCREEN_BYTES: usize = 44_000;
/// Allow minor timer jitter around 1 FPS while rejecting burst frames.
pub(crate) const MIN_VIDEO_INTERVAL: Duration = Duration::from_millis(900);
/// Minimum safe spacing for an immediate post-action screen refresh frame so
/// Gemini Live / WebRTC DataChannel is never flooded.
pub(crate) const MIN_SCREEN_REFRESH_GAP: Duration = Duration::from_millis(350);
/// Brief settle delay after a mutating desktop action before capturing the
/// refreshed screen frame.
pub(crate) const POST_ACTION_SETTLE_DELAY: Duration = Duration::from_millis(150);
const MAX_CONSECUTIVE_CAPTURE_ERRORS: usize = 5;

/// Validate a non-empty base64-encoded JPEG frame within the 64 KiB cap.
pub(crate) fn validate_jpeg_b64(payload: &str) -> Result<()> {
    ensure!(!payload.is_empty(), "Empty video frame");
    ensure!(
        payload.len() <= MAX_VIDEO_B64_BYTES,
        "Video frame too large"
    );
    let raw = payload.as_bytes();
    ensure!(
        raw.len().is_multiple_of(4)
            && raw
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=')),
        "Invalid video frame"
    );
    let bytes = STANDARD.decode(raw).context("Invalid video frame")?;
    ensure!(
        bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF,
        "Expected JPEG video frame"
    );
    Ok(())
}

/// Per-stream 1 FPS rate guard. Over-rate frames are dropped quietly so normal
/// dual-source or UI jitter never tears down a live call.
#[derive(Default)]
pub(crate) struct VideoGate {
    last: Option<Instant>,
    refresh_armed: bool,
}

impl VideoGate {
    pub(crate) fn arm_refresh(&mut self) {
        self.refresh_armed = true;
    }

    pub(crate) fn allow(&mut self, now: Instant) -> bool {
        let min_gap = if self.refresh_armed {
            MIN_SCREEN_REFRESH_GAP
        } else {
            MIN_VIDEO_INTERVAL
        };
        if self
            .last
            .is_some_and(|prev| now.saturating_duration_since(prev) < min_gap)
        {
            return false;
        }
        self.last = Some(now);
        self.refresh_armed = false;
        true
    }
}

impl Voice {
    /// Request an immediate guarded screen capture on the active voice session
    /// (if live screen vision is running). Debounced to `MIN_SCREEN_REFRESH_GAP`
    /// inside the vision loop so frames never flood the transport.
    pub fn trigger_screen_refresh(&self) -> bool {
        let notify = {
            let state = self.call.lock().unwrap();
            state
                .as_ref()
                .and_then(|call| call.screen_vision.as_ref())
                .filter(|(_, tok, _)| !tok.is_cancelled())
                .map(|(_, _, notify)| notify.clone())
        };
        if let Some(notify) = notify {
            notify.notify_one();
            true
        } else {
            false
        }
    }

    /// Wait briefly (`POST_ACTION_SETTLE_DELAY`) for the UI to settle after a
    /// mutating desktop action, then trigger an immediate guarded screen frame.
    pub(crate) fn schedule_post_action_refresh(&self, id: &str) {
        let handle = {
            let state = self.call.lock().unwrap();
            state
                .as_ref()
                .filter(|call| call.id == id)
                .and_then(|call| call.screen_vision.as_ref())
                .filter(|(_, tok, _)| !tok.is_cancelled())
                .map(|(_, tok, notify)| (tok.clone(), notify.clone()))
        };
        if let Some((token, notify)) = handle {
            tokio::spawn(async move {
                tokio::select! {
                    biased;
                    _ = token.cancelled() => {}
                    _ = tokio::time::sleep(POST_ACTION_SETTLE_DELAY) => {
                        notify.notify_one();
                    }
                }
            });
        }
    }

    /// Start or stop the native guarded 1 FPS screen-vision capture loop for an
    /// active voice session. Automatically cancels when the call ends.
    pub fn set_screen_vision(
        &self,
        rt: Arc<Runtime>,
        id: impl Into<String>,
        enabled: bool,
    ) -> Result<()> {
        let id = id.into();
        if !enabled {
            let stopped = {
                let mut state = self.call.lock().unwrap();
                state
                    .as_mut()
                    .filter(|c| c.id == id)
                    .and_then(|call| {
                        let prev = call.screen_vision.take();
                        if let Some((_, tok, _)) = &prev {
                            tok.cancel();
                        }
                        prev
                    })
                    .is_some()
            };
            if stopped {
                rt.event(
                    "vision_state",
                    json!({
                        "id": id,
                        "screen": false,
                        "shielded": false,
                        "reason": "",
                    }),
                );
            }
            return Ok(());
        }

        rt.preferences().require_network()?;
        let (seq, token, refresh) = {
            let mut state = self.call.lock().unwrap();
            let call = state
                .as_mut()
                .filter(|c| c.id == id)
                .context("Voice session closed")?;
            ensure!(
                call.realtime_voice.is_none() && (call.send.is_some() || call.rtc.is_some()),
                "Live screen vision is not available on this voice transport"
            );
            if call
                .screen_vision
                .as_ref()
                .is_some_and(|(_, tok, _)| !tok.is_cancelled())
            {
                return Ok(());
            }
            call.screen_vision_seq = call.screen_vision_seq.wrapping_add(1);
            let seq = call.screen_vision_seq;
            let token = call.life.child_token();
            let refresh = Arc::new(tokio::sync::Notify::new());
            call.screen_vision = Some((seq, token.clone(), refresh.clone()));
            (seq, token, refresh)
        };

        rt.event(
            "vision_state",
            json!({
                "id": id,
                "screen": true,
                "shielded": false,
                "reason": "",
            }),
        );

        let owner = self.clone();
        tokio::spawn(async move {
            run_screen_vision(owner, rt, id, seq, token, refresh).await;
        });
        Ok(())
    }
}

async fn run_screen_vision(
    owner: Voice,
    rt: Arc<Runtime>,
    id: String,
    seq: u64,
    token: CancellationToken,
    refresh: Arc<tokio::sync::Notify>,
) {
    let mut tick = interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut last_shield: Option<(bool, String)> = Some((false, String::new()));
    let mut last_sent: Option<Instant> = None;
    let mut consecutive_errors: usize = 0;

    loop {
        let mut triggered = false;
        tokio::select! {
            biased;
            _ = token.cancelled() => break,
            _ = refresh.notified() => {
                triggered = true;
            }
            _ = tick.tick() => {}
        }
        if triggered {
            if let Some(prev) = last_sent {
                let elapsed = prev.elapsed();
                if elapsed < MIN_SCREEN_REFRESH_GAP {
                    let wait = MIN_SCREEN_REFRESH_GAP - elapsed;
                    tokio::select! {
                        biased;
                        _ = token.cancelled() => break,
                        _ = tokio::time::sleep(wait) => {}
                    }
                }
            }
            tick.reset();
        }
        if !owner.current(&id) {
            break;
        }
        let device = rt.device.clone();
        let capture = tokio::task::spawn_blocking(move || {
            device.capture_live_screen(MAX_LIVE_SCREEN_EDGE, MAX_LIVE_SCREEN_BYTES)
        });
        let result = tokio::select! {
            biased;
            _ = token.cancelled() => break,
            res = capture => res,
        };
        if token.is_cancelled() || !owner.current(&id) {
            break;
        }

        match result {
            Ok(Ok(frame)) => {
                consecutive_errors = 0;
                let shielded = frame.shielded;
                let reason = if shielded {
                    rt.secrets().redactor.display(&frame.reason)
                } else {
                    String::new()
                };
                // Privacy invariant: shielded frames MUST emit zero pixel bytes.
                let jpeg = if shielded {
                    String::new()
                } else if frame.jpeg.len() <= MAX_VIDEO_B64_BYTES {
                    frame.jpeg
                } else {
                    continue;
                };
                if triggered && !shielded {
                    let mut state = owner.call.lock().unwrap();
                    if let Some(call) = state.as_mut().filter(|c| c.id == id) {
                        call.video_gate.arm_refresh();
                    }
                }
                last_sent = Some(Instant::now());
                rt.event(
                    "vision_frame",
                    json!({
                        "id": id,
                        "jpeg": jpeg,
                        "shielded": shielded,
                        "reason": reason,
                        "bounds": frame.display_bounds,
                        "refresh": triggered && !shielded,
                    }),
                );
                let next_shield = (shielded, reason.clone());
                if last_shield.as_ref() != Some(&next_shield) {
                    last_shield = Some(next_shield);
                    rt.event(
                        "vision_state",
                        json!({
                            "id": id,
                            "screen": true,
                            "shielded": shielded,
                            "reason": reason,
                        }),
                    );
                }
            }
            Ok(Err(err)) => {
                consecutive_errors += 1;
                let msg = err.to_string();
                let fatal = msg.contains("Unsupported")
                    || msg.contains("Screen Recording")
                    || msg.contains("permission")
                    || consecutive_errors >= MAX_CONSECUTIVE_CAPTURE_ERRORS;
                if fatal {
                    break;
                }
            }
            Err(_) => break,
        }
    }

    let should_emit = {
        let mut state = owner.call.lock().unwrap();
        match state.as_mut().filter(|c| c.id == id) {
            Some(call) => {
                if call
                    .screen_vision
                    .as_ref()
                    .is_some_and(|(active_seq, _, _)| *active_seq == seq)
                {
                    call.screen_vision = None;
                    true
                } else {
                    false
                }
            }
            // Call ended while screen vision was active.
            None => true,
        }
    };
    if should_emit {
        rt.event(
            "vision_state",
            json!({
                "id": id,
                "screen": false,
                "shielded": false,
                "reason": "",
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        engine::Network,
        guard::Interlock,
        model::{Action, Frame, Permissions, Rect, WindowInfo},
        platform::{DesktopDriver, LiveScreenFrame},
        settings::{Keys, Prefs, Speech},
    };
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::sync::mpsc;
    use uuid::Uuid;

    fn sample_jpeg_b64() -> String {
        STANDARD.encode([
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0xFF, 0xD9,
        ])
    }

    #[test]
    fn jpeg_validation_enforces_header_base64_and_size_cap() {
        let valid = sample_jpeg_b64();
        validate_jpeg_b64(&valid).unwrap();

        assert!(validate_jpeg_b64("").is_err());
        assert!(validate_jpeg_b64("not base64!").is_err());
        // Valid base64 ("test"), not JPEG magic bytes.
        assert!(validate_jpeg_b64("dGVzdA==").is_err());
        // Oversized (> 64 KiB base64).
        let mut huge = vec![0xFF, 0xD8, 0xFF, 0xE0];
        huge.resize(50_000, 0xAA);
        let huge_b64 = STANDARD.encode(&huge);
        assert!(huge_b64.len() > MAX_VIDEO_B64_BYTES);
        assert!(validate_jpeg_b64(&huge_b64).is_err());
    }

    #[test]
    fn video_gate_throttles_bursts_and_allows_1fps() {
        let mut gate = VideoGate::default();
        let t0 = Instant::now();
        assert!(gate.allow(t0));
        assert!(!gate.allow(t0 + Duration::from_millis(100)));
        assert!(!gate.allow(t0 + Duration::from_millis(850)));
        assert!(gate.allow(t0 + Duration::from_secs(1)));
        assert!(!gate.allow(t0 + Duration::from_millis(1200)));

        // Armed post-action refresh permits one early frame at >= 350 ms, then restores 900 ms guard.
        gate.arm_refresh();
        assert!(!gate.allow(t0 + Duration::from_millis(1250)));
        assert!(gate.allow(t0 + Duration::from_millis(1360)));
        assert!(!gate.allow(t0 + Duration::from_millis(1800)));
        assert!(gate.allow(t0 + Duration::from_millis(2300)));
    }

    struct MockVisionDriver {
        shielded: AtomicBool,
    }
    impl DesktopDriver for MockVisionDriver {
        fn permissions(&self) -> Permissions {
            Permissions::default()
        }
        fn permissions_page(&self, _: &str) -> Result<()> {
            Ok(())
        }
        fn observe(&self, _: bool) -> Result<Frame> {
            anyhow::bail!("unused")
        }
        fn monitor(&self, _: Arc<Interlock>) -> Result<()> {
            Ok(())
        }
        fn dispatch(&self, _: &WindowInfo, _: &Action, _: &Interlock, _: u64) -> Result<()> {
            Ok(())
        }
        fn capture_live_screen(&self, max_edge: u32, max_bytes: usize) -> Result<LiveScreenFrame> {
            assert_eq!(max_edge, MAX_LIVE_SCREEN_EDGE);
            assert_eq!(max_bytes, MAX_LIVE_SCREEN_BYTES);
            if self.shielded.load(Ordering::Relaxed) {
                Ok(LiveScreenFrame {
                    jpeg: "LEAK_MUST_BE_CLEARED".into(),
                    shielded: true,
                    reason: "Password field focused".into(),
                    display_bounds: Rect {
                        x: 0.0,
                        y: 0.0,
                        w: 1440.0,
                        h: 900.0,
                    },
                })
            } else {
                Ok(LiveScreenFrame {
                    jpeg: sample_jpeg_b64(),
                    shielded: false,
                    reason: String::new(),
                    display_bounds: Rect {
                        x: 0.0,
                        y: 0.0,
                        w: 1440.0,
                        h: 900.0,
                    },
                })
            }
        }
    }

    #[tokio::test]
    async fn screen_vision_emits_frames_enforces_shielding_and_stops_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let driver = Arc::new(MockVisionDriver {
            shielded: AtomicBool::new(true),
        });
        let (tx, mut rx) = mpsc::unbounded_channel();
        let rt = Arc::new(
            Runtime::new(
                dir.path().into(),
                driver.clone(),
                Keys::default(),
                Prefs {
                    voice: Speech::Gemini4,
                    embedding: false,
                    ..Prefs::default()
                },
                Arc::new(Network),
                Arc::new(move |kind, payload| {
                    if matches!(kind, "vision_frame" | "vision_state") {
                        let _ = tx.send((kind.to_owned(), payload));
                    }
                }),
            )
            .unwrap(),
        );

        let voice = Voice::default();
        let mut opening = voice.reserve(&rt, Speech::Gemini4, Uuid::new_v4()).unwrap();
        let (send, _out) = mpsc::channel(4);
        {
            let mut lock = voice.call.lock().unwrap();
            let call = lock.as_mut().unwrap();
            call.send = Some(send);
            call.ready = true;
        }
        opening.connected = true;
        let id = opening.id.clone();

        voice
            .set_screen_vision(rt.clone(), id.clone(), true)
            .unwrap();

        let (kind1, state1) = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(kind1, "vision_state");
        assert_eq!(state1["screen"], true);

        let (kind2, frame1) = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(kind2, "vision_frame");
        assert_eq!(frame1["shielded"], true);
        assert_eq!(frame1["jpeg"], "");
        assert_eq!(frame1["reason"], "Password field focused");

        let (kind3, state2) = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(kind3, "vision_state");
        assert_eq!(state2["shielded"], true);

        voice.set_screen_vision(rt.clone(), &id, false).unwrap();
        let (kind4, state3) = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(kind4, "vision_state");
        assert_eq!(state3["screen"], false);
        assert_eq!(state3["shielded"], false);
    }

    #[tokio::test]
    async fn trigger_screen_refresh_fires_early_and_debounces_to_minimum_gap() {
        let dir = tempfile::tempdir().unwrap();
        let driver = Arc::new(MockVisionDriver {
            shielded: AtomicBool::new(false),
        });
        let (tx, mut rx) = mpsc::unbounded_channel();
        let rt = Arc::new(
            Runtime::new(
                dir.path().into(),
                driver,
                Keys::default(),
                Prefs {
                    voice: Speech::Gemini4,
                    embedding: false,
                    ..Prefs::default()
                },
                Arc::new(Network),
                Arc::new(move |kind, payload| {
                    if kind == "vision_frame" {
                        let _ = tx.send((Instant::now(), payload));
                    }
                }),
            )
            .unwrap(),
        );

        let voice = Voice::default();
        assert!(!voice.trigger_screen_refresh());

        let mut opening = voice.reserve(&rt, Speech::Gemini4, Uuid::new_v4()).unwrap();
        let (send, _out) = mpsc::channel(4);
        {
            let mut lock = voice.call.lock().unwrap();
            let call = lock.as_mut().unwrap();
            call.send = Some(send);
            call.ready = true;
        }
        opening.connected = true;
        let id = opening.id.clone();

        voice
            .set_screen_vision(rt.clone(), id.clone(), true)
            .unwrap();

        // First frame arrives immediately on tick 0.
        let (t1, f1) = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(f1["shielded"], false);
        assert!(!f1["jpeg"].as_str().unwrap().is_empty());

        // Trigger multiple rapid refreshes right after frame 1; should coalesce and
        // enforce at least MIN_SCREEN_REFRESH_GAP (350 ms), while still firing well
        // before the normal 1000 ms periodic tick.
        assert!(voice.trigger_screen_refresh());
        assert!(voice.trigger_screen_refresh());
        let (t2, f2) = tokio::time::timeout(Duration::from_millis(800), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(f2["shielded"], false);
        let gap = t2.saturating_duration_since(t1);
        assert!(
            gap >= Duration::from_millis(320),
            "refresh fired too quickly ({gap:?}), must enforce >= 350 ms gap"
        );
        assert!(
            gap < Duration::from_millis(850),
            "refresh did not fire earlier than 1 FPS tick ({gap:?})"
        );

        voice.set_screen_vision(rt.clone(), &id, false).unwrap();
    }
}
