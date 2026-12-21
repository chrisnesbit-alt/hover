use anyhow::Result;
use reflexdesk::{
    engine::{Network, Runtime},
    guard::{Interlock, Redactor},
    model::{Action, Frame, Permissions, WindowInfo},
    platform::DesktopDriver,
    settings::{Keys, Prefs, Speech},
    tools::{argument, client_tool, gemini_function, OVERLAY_ANNOTATE_TTL_MS, TOOLS},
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
}

#[test]
fn gemini_function_preserves_point_on_screen_parameter_descriptions() {
    let idx = TOOLS
        .iter()
        .position(|(name, _, _)| *name == "point_on_screen")
        .expect("point_on_screen registered");
    let func = gemini_function(idx);
    let desc = func["description"].as_str().unwrap().to_ascii_lowercase();
    assert!(desc.contains("draw"), "tool description should mention draw: {desc}");
    assert!(desc.contains("circle"));
    assert!(desc.contains("box"));
    assert!(desc.contains("arrow"));

    let props = func["parameters"]["properties"].as_object().unwrap();
    for key in ["x", "y", "w", "h", "label", "style"] {
        let param_desc = props[key]["description"]
            .as_str()
            .unwrap_or_default();
        assert!(
            !param_desc.is_empty(),
            "gemini_function stripped description for parameter {key}"
        );
    }
}
