use anyhow::Result;
use reflexdesk::{
    engine::{Network, Runtime},
    guard::{Interlock, Redactor},
    model::{Action, Frame, Mode, Permissions, Rect, WindowInfo},
    platform::{DesktopDriver, DirectTarget, LiveScreenFrame},
    settings::{Keys, Prefs, Speech},
    tools::{
        argument, client_tool, gemini_function, OVERLAY_ANNOTATE_TTL_MS,
        SKYDIVE_CLICK_FLASH_TTL_MS, SKYDIVE_PREVIEW_TTL_MS, TOOLS,
    },
    voice::Voice,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

struct DummyDriver;
impl DesktopDriver for DummyDriver {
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
}

#[test]
fn permissions_camera_defaults_false_for_legacy_payloads_and_roundtrips() {
    let legacy: Permissions = serde_json::from_value(json!({
        "capture": true,
        "accessibility": true,
        "monitor": false,
        "monitor_allowed": false,
        "microphone": true
    }))
    .unwrap();
    assert!(!legacy.camera);

    let full: Permissions = serde_json::from_value(json!({
        "capture": true,
        "accessibility": true,
        "monitor": true,
        "monitor_allowed": true,
        "microphone": true,
        "camera": true
    }))
    .unwrap();
    assert!(full.camera);
    assert_eq!(serde_json::to_value(full).unwrap()["camera"], true);
}

#[test]
fn proactive_video_defaults_false_and_fails_closed_under_local_only() {
    let legacy: Prefs = serde_json::from_value(json!({})).unwrap();
    assert!(!legacy.proactive_video);
    legacy.validate().unwrap();

    let mut remote = Prefs {
        voice: Speech::Gemini4,
        proactive_video: true,
        local_only: false,
        ..Prefs::default()
    };
    remote.validate().unwrap();

    remote.local_only = true;
    remote.voice = Speech::Text;
    assert!(
        remote.validate().is_err(),
        "proactive_video must be rejected when local_only is enabled"
    );
}

#[test]
fn default_desktop_driver_capture_live_screen_is_unsupported() {
    let driver = DummyDriver;
    let err = driver.capture_live_screen(1280, 44_000).unwrap_err();
    assert!(
        err.to_string().to_ascii_lowercase().contains("unavailable"),
        "unexpected error: {err}"
    );
}

#[tokio::test]
async fn point_on_screen_validates_redacts_and_emits_overlay_annotation() {
    assert_eq!(TOOLS.len(), 8);
    assert!(TOOLS.iter().any(|(name, _, _)| *name == "point_on_screen"));
    assert!(TOOLS.iter().any(|(name, _, _)| *name == "skydive_act"));

    let dir = tempfile::tempdir().unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel::<(String, Value)>();
    let mut keys = Keys::default();
    keys.redactor = Redactor::new(vec!["local-vision-test-secret-999".into()]);
    let rt = Arc::new(
        Runtime::new(
            dir.path().into(),
            Arc::new(DummyDriver),
            keys,
            Prefs {
                voice: Speech::Gemini4,
                embedding: false,
                ..Prefs::default()
            },
            Arc::new(Network),
            Arc::new(move |kind, payload| {
                let _ = tx.send((kind.to_owned(), payload));
            }),
        )
        .unwrap(),
    );

    // Valid call emits overlay_annotate and returns shown receipt.
    let res = client_tool(
        &rt,
        "point_on_screen",
        json!({"x": 0.25, "y": 0.75, "w": 0.1, "h": 0.05, "label": "Click Deploy", "style": "arrow"}),
    )
    .await
    .unwrap();
    assert_eq!(res, json!({"shown": true, "label": "Click Deploy"}));
    let (kind, ev) = rx.try_recv().unwrap();
    assert_eq!(kind, "overlay_annotate");
    assert_eq!(ev["x"], 0.25);
    assert_eq!(ev["y"], 0.75);
    assert_eq!(ev["w"], 0.1);
    assert_eq!(ev["h"], 0.05);
    assert_eq!(ev["label"], "Click Deploy");
    assert_eq!(ev["style"], "arrow");
    assert_eq!(ev["ttl_ms"], OVERLAY_ANNOTATE_TTL_MS);

    // Email address in label is redacted before emitting overlay_annotate.
    let redacted = client_tool(
        &rt,
        "point_on_screen",
        json!({"x": 0.5, "y": 0.5, "label": "Send to alice@example.com"}),
    )
    .await
    .unwrap();
    assert_eq!(redacted["label"], "Send to [address]");
    let (kind2, ev2) = rx.try_recv().unwrap();
    assert_eq!(kind2, "overlay_annotate");
    assert_eq!(ev2["label"], "Send to [address]");
    assert_eq!(ev2["style"], "circle");

    // Secret-bearing label is blocked outright and never emitted.
    let blocked = client_tool(
        &rt,
        "point_on_screen",
        json!({"x": 0.5, "y": 0.5, "label": "Key local-vision-test-secret-999"}),
    )
    .await;
    assert!(blocked.is_err());
    assert!(rx.try_recv().is_err());

    // Strict bounds & schema validation.
    for bad in [
        json!({"x": -0.01, "y": 0.5}),
        json!({"x": 1000.1, "y": 0.5}),
        json!({"x": 0.5, "y": -0.1}),
        json!({"x": 0.5, "y": 1500}),
        json!({"x": "abc", "y": 0.5}),
        json!({"x": 0.5, "y": 0.5, "w": -0.1}),
        json!({"x": 0.5, "y": 0.5, "h": 1200}),
        json!({"x": 0.5, "y": 0.5, "style": 99}),
        json!({"x": 0.5, "y": 0.5, "label": "x".repeat(121)}),
        json!({"x": 0.5, "y": 0.5, "label": "hi\nthere"}),
    ] {
        assert!(argument("point_on_screen", &bad).is_err(), "{bad}");
    }
}

#[tokio::test]
async fn point_on_screen_normalizes_thousand_scale_strings_synonyms_defaults_and_extra_keys() {
    let dir = tempfile::tempdir().unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel::<(String, Value)>();
    let rt = Arc::new(
        Runtime::new(
            dir.path().into(),
            Arc::new(DummyDriver),
            Keys::default(),
            Prefs {
                voice: Speech::Duplex,
                embedding: false,
                ..Prefs::default()
            },
            Arc::new(Network),
            Arc::new(move |kind, payload| {
                let _ = tx.send((kind.to_owned(), payload));
            }),
        )
        .unwrap(),
    );

    // 0..=1000 coordinates, rectangle synonym, harmless extra keys (color, radius, duration).
    let res = client_tool(
        &rt,
        "point_on_screen",
        json!({
            "x": 500,
            "y": 250,
            "w": 200,
            "h": 100,
            "style": "rectangle",
            "color": "#ff3b30",
            "radius": 24,
            "duration": 5000,
            "label": "Search bar"
        }),
    )
    .await
    .unwrap();
    assert_eq!(res, json!({"shown": true, "label": "Search bar"}));
    let (kind, ev) = rx.try_recv().unwrap();
    assert_eq!(kind, "overlay_annotate");
    assert_eq!(ev["x"], 0.5);
    assert_eq!(ev["y"], 0.25);
    assert_eq!(ev["w"], 0.2);
    assert_eq!(ev["h"], 0.1);
    assert_eq!(ev["style"], "box");
    assert_eq!(ev["label"], "Search bar");

    // Numeric strings + ring synonym + omitted w/h get visible default dimensions.
    client_tool(
        &rt,
        "point_on_screen",
        json!({
            "x": "750",
            "y": "500",
            "style": "ring",
            "text": "ignored extra key"
        }),
    )
    .await
    .unwrap();
    let (_, ev_ring) = rx.try_recv().unwrap();
    assert_eq!(ev_ring["x"], 0.75);
    assert_eq!(ev_ring["y"], 0.5);
    assert_eq!(ev_ring["style"], "circle");
    assert_eq!(ev_ring["w"], 0.12);
    assert_eq!(ev_ring["h"], 0.1);

    // Highlight synonym maps to box, numeric string 0..1 stays normalized.
    client_tool(
        &rt,
        "point_on_screen",
        json!({
            "x": "0.25",
            "y": "0.5",
            "style": "highlight"
        }),
    )
    .await
    .unwrap();
    let (_, ev_hl) = rx.try_recv().unwrap();
    assert_eq!(ev_hl["x"], 0.25);
    assert_eq!(ev_hl["y"], 0.5);
    assert_eq!(ev_hl["style"], "box");
    assert_eq!(ev_hl["w"], 0.12);
    assert_eq!(ev_hl["h"], 0.1);

    // Pointer synonym maps to arrow and keeps 0.0 w/h when omitted.
    client_tool(
        &rt,
        "point_on_screen",
        json!({"x": 0.4, "y": 0.6, "style": "pointer"}),
    )
    .await
    .unwrap();
    let (_, ev_arrow) = rx.try_recv().unwrap();
    assert_eq!(ev_arrow["style"], "arrow");
    assert_eq!(ev_arrow["w"], 0.0);
    assert_eq!(ev_arrow["h"], 0.0);

    // Unrecognized harmless style falls back to circle.
    client_tool(
        &rt,
        "point_on_screen",
        json!({"x": 0.5, "y": 0.5, "style": "spotlight"}),
    )
    .await
    .unwrap();
    let (_, ev_fallback) = rx.try_recv().unwrap();
    assert_eq!(ev_fallback["style"], "circle");
    assert_eq!(ev_fallback["persist"], false);
}

#[tokio::test]
async fn point_on_screen_supports_persist_pinning_and_clear_without_coordinates() {
    let dir = tempfile::tempdir().unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel::<(String, Value)>();
    let rt = Arc::new(
        Runtime::new(
            dir.path().into(),
            Arc::new(DummyDriver),
            Keys::default(),
            Prefs {
                voice: Speech::Gemini4,
                embedding: false,
                ..Prefs::default()
            },
            Arc::new(Network),
            Arc::new(move |kind, payload| {
                let _ = tx.send((kind.to_owned(), payload));
            }),
        )
        .unwrap(),
    );

    let pinned = client_tool(
        &rt,
        "point_on_screen",
        json!({"x": 500, "y": 500, "style": "circle", "label": "Keep me", "persist": true}),
    )
    .await
    .unwrap();
    assert_eq!(
        pinned,
        json!({"shown": true, "label": "Keep me", "persist": true})
    );
    let (kind, ev) = rx.try_recv().unwrap();
    assert_eq!(kind, "overlay_annotate");
    assert_eq!(ev["ttl_ms"], 0);
    assert_eq!(ev["persist"], true);
    assert_eq!(ev["x"], 0.5);
    assert_eq!(ev["y"], 0.5);
    assert_eq!(ev["label"], "Keep me");

    let cleared = client_tool(&rt, "point_on_screen", json!({"clear": true}))
        .await
        .unwrap();
    assert_eq!(cleared, json!({"cleared": true}));
    let (clear_kind, clear_ev) = rx.try_recv().unwrap();
    assert_eq!(clear_kind, "overlay_clear");
    assert_eq!(clear_ev, json!({}));
}

#[test]
fn gemini_function_preserves_point_on_screen_parameter_descriptions() {
    let idx = TOOLS
        .iter()
        .position(|(name, _, _)| *name == "point_on_screen")
        .expect("point_on_screen registered");
    let func = gemini_function(idx);
    let desc = func["description"].as_str().unwrap().to_ascii_lowercase();
    assert!(
        desc.contains("draw"),
        "tool description should mention draw: {desc}"
    );
    assert!(desc.contains("circle"));
    assert!(desc.contains("box"));
    assert!(desc.contains("arrow"));

    let props = func["parameters"]["properties"].as_object().unwrap();
    for key in ["x", "y", "w", "h", "label", "style"] {
        let param_desc = props[key]["description"].as_str().unwrap_or_default();
        assert!(
            !param_desc.is_empty(),
            "gemini_function stripped description for parameter {key}"
        );
    }
}

#[derive(Default)]
struct RecordingSkydiveDriver {
    log: Mutex<Vec<Value>>,
    open_apps: Mutex<Vec<String>>,
    target: Mutex<Option<DirectTarget>>,
}

impl DesktopDriver for RecordingSkydiveDriver {
    fn permissions(&self) -> Permissions {
        Permissions {
            capture: true,
            accessibility: true,
            monitor: true,
            monitor_allowed: true,
            microphone: true,
            camera: true,
        }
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
        anyhow::bail!("skydive_act must use atomic skydive_* helpers")
    }
    fn active_display_bounds(&self) -> Result<Rect> {
        Ok(Rect {
            x: 0.0,
            y: 0.0,
            w: 1440.0,
            h: 900.0,
        })
    }
    fn capture_live_screen(&self, _: u32, _: usize) -> Result<LiveScreenFrame> {
        use base64::{engine::general_purpose::STANDARD, Engine};
        Ok(LiveScreenFrame {
            jpeg: STANDARD.encode([0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0xFF, 0xD9]),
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
    fn skydive_target(&self, _: Option<(f64, f64)>) -> Result<Option<DirectTarget>> {
        Ok(self.target.lock().unwrap().clone())
    }
    fn skydive_pointer(&self, x: f64, y: f64, kind: &str) -> Result<()> {
        self.log
            .lock()
            .unwrap()
            .push(json!({"op": "pointer", "kind": kind, "x": x, "y": y}));
        Ok(())
    }
    fn skydive_type(&self, text: &str) -> Result<()> {
        self.log
            .lock()
            .unwrap()
            .push(json!({"op": "type", "text": text}));
        Ok(())
    }
    fn skydive_key(&self, chord: &str) -> Result<()> {
        self.log
            .lock()
            .unwrap()
            .push(json!({"op": "key", "chord": chord}));
        Ok(())
    }
    fn skydive_scroll(
        &self,
        x: Option<f64>,
        y: Option<f64>,
        direction: &str,
        amount: i32,
    ) -> Result<()> {
        self.log.lock().unwrap().push(json!({
            "op": "scroll",
            "x": x,
            "y": y,
            "direction": direction,
            "amount": amount
        }));
        Ok(())
    }
    fn open_app(&self, app: &str) -> Result<()> {
        self.log
            .lock()
            .unwrap()
            .push(json!({"op": "open_app", "app": app}));
        self.open_apps.lock().unwrap().push(app.to_owned());
        Ok(())
    }
    fn close_app(&self, app: &str) -> Result<bool> {
        self.log
            .lock()
            .unwrap()
            .push(json!({"op": "close_app", "app": app}));
        let mut open = self.open_apps.lock().unwrap();
        if let Some(pos) = open.iter().position(|a| a.eq_ignore_ascii_case(app)) {
            open.remove(pos);
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

#[tokio::test]
async fn skydive_act_enforces_safety_modes_secrets_click_flash_and_last_opened_app() {
    let dir = tempfile::tempdir().unwrap();
    let driver = Arc::new(RecordingSkydiveDriver::default());
    let (tx, mut rx) = mpsc::unbounded_channel::<(String, Value)>();
    let mut keys = Keys::default();
    keys.redactor = Redactor::new(vec!["super-secret-token-999".into()]);
    let rt = Arc::new(
        Runtime::new(
            dir.path().into(),
            driver.clone(),
            keys,
            Prefs {
                voice: Speech::Gemini4,
                embedding: false,
                ..Prefs::default()
            },
            Arc::new(Network),
            Arc::new(move |kind, payload| {
                let _ = tx.send((kind.to_owned(), payload));
            }),
        )
        .unwrap(),
    );

    // 1. Background mode refuses safely with zero driver calls and zero overlay events.
    *rt.mode.lock().unwrap() = Mode::Background;
    let bg = client_tool(
        &rt,
        "skydive_act",
        json!({"action": "click", "x": 500, "y": 500, "label": "Confirm"}),
    )
    .await
    .unwrap_err();
    assert!(bg.to_string().contains("Background mode"));
    assert!(driver.log.lock().unwrap().is_empty());
    assert!(rx.try_recv().is_err());

    // 2. DryRun & Guide modes emit preview overlay_annotate and send ZERO driver input.
    for (mode, expected_needs_drive) in [(Mode::DryRun, true), (Mode::Guide, false)] {
        *rt.mode.lock().unwrap() = mode;
        let preview = client_tool(
            &rt,
            "skydive_act",
            json!({"action": "click", "x": 500, "y": 250, "label": "Next"}),
        )
        .await
        .unwrap();
        assert_eq!(preview["ok"], true);
        assert_eq!(preview["preview"], true);
        assert_eq!(preview["needs_drive"], expected_needs_drive);
        assert!(driver.log.lock().unwrap().is_empty());
        let (kind, ev) = rx.try_recv().unwrap();
        assert_eq!(kind, "overlay_annotate");
        assert_eq!(ev["x"], 0.5);
        assert_eq!(ev["y"], 0.25);
        assert_eq!(ev["ttl_ms"], SKYDIVE_PREVIEW_TTL_MS);
        assert_eq!(ev["label"], "Next");
    }

    // 3. Drive (Safety) mode asks first, and a refusal sends nothing.
    *rt.mode.lock().unwrap() = Mode::Drive;
    let drive_err = act_and_answer(
        &rt,
        json!({"action": "click", "x": 0.4, "y": 0.6, "label": "Play"}),
        false,
    )
    .await
    .1
    .unwrap_err();
    assert_eq!(drive_err.to_string(), "Action cancelled");
    assert!(driver.log.lock().unwrap().is_empty());
    assert_eq!(rt.lock.state(), "idle");
    while rx.try_recv().is_ok() {}

    // 4. Yolo mode executes atomic gestures, normalizes 0..1000, and flashes overlay_annotate.
    *rt.mode.lock().unwrap() = Mode::Yolo;
    let clicked = client_tool(
        &rt,
        "skydive_act",
        json!({"action": "click", "x": 750, "y": 250, "label": "Play button"}),
    )
    .await
    .unwrap();
    assert_eq!(clicked["ok"], true);
    assert_eq!(clicked["action"], "click");
    assert_eq!(clicked["x"], 0.75);
    assert_eq!(clicked["y"], 0.25);
    let (kind, flash) = rx.try_recv().unwrap();
    assert_eq!(kind, "overlay_annotate");
    assert_eq!(flash["x"], 0.75);
    assert_eq!(flash["y"], 0.25);
    assert_eq!(flash["w"], 0.04);
    assert_eq!(flash["h"], 0.04);
    assert_eq!(flash["style"], "circle");
    assert_eq!(flash["ttl_ms"], SKYDIVE_CLICK_FLASH_TTL_MS);
    assert_eq!(flash["label"], "Play button");

    let dbl = client_tool(
        &rt,
        "skydive_act",
        json!({"action": "double_click", "x": 0.3, "y": 0.4, "label": "Notes"}),
    )
    .await
    .unwrap();
    assert_eq!(dbl["ok"], true);
    let (_, dbl_flash) = rx.try_recv().unwrap();
    assert_eq!(dbl_flash["ttl_ms"], SKYDIVE_CLICK_FLASH_TTL_MS);

    let rclick = client_tool(
        &rt,
        "skydive_act",
        json!({"action": "right_click", "x": "200", "y": "800", "label": "File"}),
    )
    .await
    .unwrap();
    assert_eq!(rclick["ok"], true);
    let (_, rclick_flash) = rx.try_recv().unwrap();
    assert_eq!(rclick_flash["x"], 0.2);
    assert_eq!(rclick_flash["y"], 0.8);

    // 5. Type, key, scroll in Yolo mode + secret rejection on type/label + vault app rejection.
    let typed = client_tool(
        &rt,
        "skydive_act",
        json!({"action": "type", "text": "hello world"}),
    )
    .await
    .unwrap();
    assert_eq!(typed["ok"], true);
    assert_eq!(typed["chars"], 11);

    let secret_type = client_tool(
        &rt,
        "skydive_act",
        json!({"action": "type", "text": "use super-secret-token-999 now"}),
    )
    .await;
    assert!(secret_type.is_err());

    let secret_label = client_tool(
        &rt,
        "skydive_act",
        json!({"action": "click", "x": 0.5, "y": 0.5, "label": "super-secret-token-999"}),
    )
    .await;
    assert!(secret_label.is_err());

    let keyed = client_tool(
        &rt,
        "skydive_act",
        json!({"action": "key", "key": "Command+L"}),
    )
    .await
    .unwrap();
    assert_eq!(keyed["key"], "cmd+l");

    let scrolled = client_tool(
        &rt,
        "skydive_act",
        json!({"action": "scroll", "x": 500, "y": 500, "direction": "down", "amount": 6}),
    )
    .await
    .unwrap();
    assert_eq!(scrolled["ok"], true);

    let vault_open = client_tool(
        &rt,
        "skydive_act",
        json!({"action": "open_app", "app": "1Password"}),
    )
    .await;
    assert!(vault_open.is_err());

    // 6. open_app tracks last_opened_app so close_app("") and close_app("last") work immediately.
    let opened = client_tool(
        &rt,
        "skydive_act",
        json!({"action": "open_app", "app": "System Settings"}),
    )
    .await
    .unwrap();
    assert_eq!(opened["app"], "System Settings");

    let closed = client_tool(
        &rt,
        "skydive_act",
        json!({"action": "close_app", "app": "last"}),
    )
    .await
    .unwrap();
    assert_eq!(closed["app"], "System Settings");
    assert_eq!(closed["closed"], true);

    // After closing, a second close_app("last") has no stale target.
    let no_more = client_tool(
        &rt,
        "skydive_act",
        json!({"action": "close_app", "app": ""}),
    )
    .await;
    assert!(no_more.is_err());

    // Verify exact driver dispatch sequence (no leaked secret or blocked calls).
    let ops = driver.log.lock().unwrap().clone();
    assert_eq!(ops.len(), 8);
    assert_eq!(
        ops[0],
        json!({"op": "pointer", "kind": "click", "x": 0.75, "y": 0.25})
    );
    assert_eq!(
        ops[1],
        json!({"op": "pointer", "kind": "double_click", "x": 0.3, "y": 0.4})
    );
    assert_eq!(
        ops[2],
        json!({"op": "pointer", "kind": "right_click", "x": 0.2, "y": 0.8})
    );
    assert_eq!(ops[3], json!({"op": "type", "text": "hello world"}));
    assert_eq!(ops[4], json!({"op": "key", "chord": "cmd+l"}));
    assert_eq!(
        ops[5],
        json!({"op": "scroll", "x": 0.5, "y": 0.5, "direction": "down", "amount": 6})
    );
    assert_eq!(ops[6], json!({"op": "open_app", "app": "System Settings"}));
    assert_eq!(ops[7], json!({"op": "close_app", "app": "System Settings"}));

    // 7. Voice::trigger_screen_refresh returns false when no screen vision loop is running.
    let voice = Voice::default();
    assert!(!voice.trigger_screen_refresh());
}

#[tokio::test]
async fn skydive_act_camera_and_screen_toggles_emit_vision_command_across_modes() {
    let dir = tempfile::tempdir().unwrap();
    let driver = Arc::new(RecordingSkydiveDriver::default());
    let (tx, mut rx) = mpsc::unbounded_channel::<(String, Value)>();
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
                let _ = tx.send((kind.to_owned(), payload));
            }),
        )
        .unwrap(),
    );

    let cases = [
        (
            Mode::Drive,
            "camera_on",
            "camera",
            true,
            "Turned camera on.",
        ),
        (
            Mode::DryRun,
            "camera_off",
            "camera",
            false,
            "Turned camera off.",
        ),
        (
            Mode::Guide,
            "screen_on",
            "screen",
            true,
            "Turned live screen on.",
        ),
        (
            Mode::Background,
            "screen_off",
            "screen",
            false,
            "Turned live screen off.",
        ),
        (
            Mode::Yolo,
            "screen_on",
            "screen",
            true,
            "Turned live screen on.",
        ),
    ];
    for (mode, action, source, enabled, detail) in cases {
        *rt.mode.lock().unwrap() = mode;
        let res = client_tool(&rt, "skydive_act", json!({"action": action}))
            .await
            .unwrap();
        assert_eq!(res["ok"], true);
        assert_eq!(res["action"], action);
        assert_eq!(res["detail"], detail);
        let (kind, ev) = rx.try_recv().unwrap();
        assert_eq!(kind, "vision_command");
        assert_eq!(ev, json!({"source": source, "enabled": enabled}));
    }
    assert!(
        driver.log.lock().unwrap().is_empty(),
        "vision toggles must never dispatch OS input"
    );
}

#[test]
fn runtime_export_transcript_to_dir_creates_redacted_txt_file() {
    let dir = tempfile::tempdir().unwrap();
    let downloads = tempfile::tempdir().unwrap();
    let mut keys = Keys::default();
    keys.redactor = Redactor::new(vec!["vision-secret-token-42".into()]);
    let rt = Arc::new(
        Runtime::new(
            dir.path().into(),
            Arc::new(DummyDriver),
            keys,
            Prefs {
                voice: Speech::Gemini4,
                embedding: false,
                ..Prefs::default()
            },
            Arc::new(Network),
            Arc::new(|_, _| {}),
        )
        .unwrap(),
    );
    rt.store.log_voice(
        &rt.secrets().redactor,
        "call-1",
        "user",
        "transcript",
        "Save this chat for chris@example.com with vision-secret-token-42",
        json!({}),
    );
    rt.store.log_voice(
        &rt.secrets().redactor,
        "call-1",
        "assistant",
        "transcript",
        "Saving your transcript now.",
        json!({}),
    );

    let out = rt.export_transcript_to_dir(downloads.path()).unwrap();
    assert_eq!(out["saved"], true);
    assert_eq!(out["verified"], true);
    assert_eq!(out["entries"], 2);
    let written = std::fs::read_to_string(out["path"].as_str().unwrap()).unwrap();
    assert!(written.contains("User: Save this chat for [address] with [private]"));
    assert!(written.contains("Hover: Saving your transcript now."));
    assert!(!written.contains("chris@example.com"));
    assert!(!written.contains("vision-secret-token-42"));
}

/// Run one direct action and answer its approval card. Returns the card.
async fn act_and_answer(
    rt: &Arc<Runtime>,
    args: Value,
    allow: bool,
) -> (Option<reflexdesk::model::Review>, Result<Value>) {
    let task = {
        let rt = rt.clone();
        tokio::spawn(async move { client_tool(&rt, "skydive_act", args).await })
    };
    let mut card = None;
    for _ in 0..200 {
        if let Some(found) = rt.card() {
            rt.respond(&found.nonce, allow).unwrap();
            card = Some(found);
            break;
        }
        if task.is_finished() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    (card, task.await.unwrap())
}

fn direct_runtime(mode: Mode) -> (tempfile::TempDir, Arc<RecordingSkydiveDriver>, Arc<Runtime>) {
    let dir = tempfile::tempdir().unwrap();
    let driver = Arc::new(RecordingSkydiveDriver::default());
    let rt = Arc::new(
        Runtime::new(
            dir.path().into(),
            driver.clone(),
            Keys::default(),
            Prefs {
                embedding: false,
                ..Prefs::default()
            },
            Arc::new(Network),
            Arc::new(|_, _| {}),
        )
        .unwrap(),
    );
    *rt.mode.lock().unwrap() = mode;
    (dir, driver, rt)
}

fn control(role: &str, label: &str) -> DirectTarget {
    DirectTarget {
        app: "Mail".into(),
        role: role.into(),
        label: label.into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn yolo_direct_click_asks_when_the_real_control_is_irreversible() {
    let (_dir, driver, rt) = direct_runtime(Mode::Yolo);
    let click = json!({"action": "click", "x": 0.5, "y": 0.5, "label": "Archive tab"});

    // The model's name sounds harmless. The control under the pointer is not.
    *driver.target.lock().unwrap() = Some(control("AXButton", "Delete forever"));
    let (card, out) = act_and_answer(&rt, click.clone(), false).await;
    assert!(card.unwrap().details.contains("Delete forever"));
    assert!(out.is_err());
    assert!(driver.log.lock().unwrap().is_empty());

    let (card, out) = act_and_answer(&rt, click.clone(), true).await;
    assert!(card.is_some());
    let out = out.unwrap();
    assert_eq!(out["approved"], true);
    assert_eq!(out["control"], "Delete forever");
    assert_eq!(driver.log.lock().unwrap().len(), 1);

    // A routine control goes straight through and names what was clicked.
    *driver.target.lock().unwrap() = Some(control("AXButton", "Inbox"));
    let (card, out) = act_and_answer(&rt, click, true).await;
    assert!(card.is_none());
    let out = out.unwrap();
    assert_eq!(out["control"], "Inbox");
    assert!(out["timing_ms"]["total"].is_u64());
    assert_eq!(rt.lock.state(), "idle");
}

#[tokio::test]
async fn approval_does_not_carry_over_to_a_control_that_moved() {
    let (_dir, driver, rt) = direct_runtime(Mode::Drive);
    *driver.target.lock().unwrap() = Some(control("AXButton", "Reply"));
    let task = {
        let rt = rt.clone();
        tokio::spawn(async move {
            let args = json!({"action": "click", "x": 0.5, "y": 0.5, "label": "Reply"});
            client_tool(&rt, "skydive_act", args).await
        })
    };
    while rt.card().is_none() {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    *driver.target.lock().unwrap() = Some(control("AXButton", "Delete"));
    rt.respond(&rt.card().unwrap().nonce, true).unwrap();
    let error = task.await.unwrap().unwrap_err().to_string();
    assert!(error.starts_with("The target moved"), "{error}");
    assert!(driver.log.lock().unwrap().is_empty());
    assert_eq!(rt.lock.state(), "idle");
}

#[tokio::test]
async fn return_asks_in_chats_and_dialogs_but_not_in_search() {
    let (_dir, driver, rt) = direct_runtime(Mode::Yolo);
    let enter = json!({"action": "key", "key": "enter"});
    let field = |role: &str, label: &str| DirectTarget {
        editable: true,
        ..control(role, label)
    };
    let cases = [
        (Some(field("AXTextArea", "Type a message")), true),
        (Some(field("AXSearchField", "Search messages")), false),
        (Some(field("AXTextField", "Address and search bar")), false),
        (
            Some(DirectTarget {
                default_button: "Delete".into(),
                ..field("AXTextField", "Name")
            }),
            true,
        ),
        (Some(control("AXButton", "Buy now")), true),
        // Hover could not tell what has the focus.
        (None, true),
    ];
    for (target, asks) in cases {
        *driver.target.lock().unwrap() = target.clone();
        let (card, _) = act_and_answer(&rt, enter.clone(), false).await;
        assert_eq!(card.is_some(), asks, "{target:?}");
    }
}

#[tokio::test]
async fn a_stop_while_the_card_is_open_removes_it_and_sends_nothing() {
    let (_dir, driver, rt) = direct_runtime(Mode::Drive);
    let task = {
        let rt = rt.clone();
        tokio::spawn(async move {
            client_tool(
                &rt,
                "skydive_act",
                json!({"action": "type", "text": "hello"}),
            )
            .await
        })
    };
    while rt.card().is_none() {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    rt.stop();
    assert!(task.await.unwrap().is_err());
    assert!(rt.card().is_none());
    assert!(driver.log.lock().unwrap().is_empty());
    assert_eq!(rt.lock.state(), "idle");
}
