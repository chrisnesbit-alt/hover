use anyhow::Result;
use reflexdesk::{
    engine::{Network, Runtime},
    guard::{Interlock, Redactor},
    model::{Action, Frame, Permissions, WindowInfo},
    platform::DesktopDriver,
    settings::{Keys, Prefs, Speech},
    tools::{argument, client_tool, OVERLAY_ANNOTATE_TTL_MS, TOOLS},
};
use serde_json::{json, Value};
use std::sync::Arc;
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
    assert_eq!(TOOLS.len(), 7);
    assert!(TOOLS.iter().any(|(name, _, _)| *name == "point_on_screen"));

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
        json!({"x": 1.01, "y": 0.5}),
        json!({"x": 0.5, "y": -0.1}),
        json!({"x": 0.5, "y": 1.5}),
        json!({"x": 0.5, "y": 0.5, "style": "triangle"}),
        json!({"x": 0.5, "y": 0.5, "label": "x".repeat(121)}),
        json!({"x": 0.5, "y": 0.5, "label": "hi\nthere"}),
        json!({"x": 0.5, "y": 0.5, "unexpected": 1}),
    ] {
        assert!(argument("point_on_screen", &bad).is_err(), "{bad}");
    }
}
