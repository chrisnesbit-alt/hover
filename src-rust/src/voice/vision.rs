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
}

impl VideoGate {
    pub(crate) fn allow(&mut self, now: Instant) -> bool {
        if self
            .last
            .is_some_and(|prev| now.saturating_duration_since(prev) < MIN_VIDEO_INTERVAL)
        {
            return false;
        }
        self.last = Some(now);
        true
    }
}

impl Voice {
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
                        if let Some((_, tok)) = &prev {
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
        let (seq, token) = {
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
                .is_some_and(|(_, tok)| !tok.is_cancelled())
            {
                return Ok(());
            }
            call.screen_vision_seq = call.screen_vision_seq.wrapping_add(1);
            let seq = call.screen_vision_seq;
            let token = call.life.child_token();
            call.screen_vision = Some((seq, token.clone()));
            (seq, token)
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
            run_screen_vision(owner, rt, id, seq, token).await;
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
) {
    let mut tick = interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut last_shield: Option<(bool, String)> = Some((false, String::new()));
    let mut consecutive_errors: usize = 0;

    loop {
        tokio::select! {
            biased;
            _ = token.cancelled() => break,
            _ = tick.tick() => {}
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
                rt.event(
                    "vision_frame",
                    json!({
                        "id": id,
                        "jpeg": jpeg,
                        "shielded": shielded,
                        "reason": reason,
                        "bounds": frame.display_bounds,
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
                    .is_some_and(|(active_seq, _)| *active_seq == seq)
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
        STANDARD.encode([0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0xFF, 0xD9])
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

        voice.set_screen_vision(rt.clone(), id.clone(), true).unwrap();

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
}
