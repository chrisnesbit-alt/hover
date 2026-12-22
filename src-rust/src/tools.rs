//! Shared tool names and schemas. Every caller is checked at invocation as well
//! as discovery. No transport can opt itself into another origin's permissions.
use crate::{
    engine::{Chat, Runtime},
    model::{short, Mode, Origin, Rect, Review, WindowInfo},
    platform::DirectTarget,
};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

pub const TOOLS:[(&str,&str,&str);8]=[
    ("run_desktop_task","Carry out a desktop action or follow-up, including opening, closing, or quitting apps and windows, browsing, clicking, typing, and workflows. Preserve the speaker's goal, constraints, and references.","goal"),
    ("research_with_firecrawl","Search public web pages, scrape a URL, or build a dataset.","query_or_url"),
    ("inspect_screen","Answer a question about the active window or display layout without taking an action. Preserve the requested display.","question"),
    ("recall_memory","Find a fact the user explicitly asks to recall from local memory.","query"),
    ("save_memory","Save a short non-sensitive fact when explicitly asked.","fact"),
    ("pause_or_stop_agent","Immediately stop a desktop run. Use on any request to stop, pause or cancel.",""),
    (
        "point_on_screen",
        "Draw a visible circle, box, highlight, or pointer arrow directly on the user's real Mac screen overlay without moving the cursor, or clear existing screen drawings (clear: true). Pass persist: true to leave or pin the shape on screen until cleared. Always call this tool whenever asked to draw around, circle, box, outline, highlight, show, pin, point, or clear a screen drawing.",
        "",
    ),
    (
        "skydive_act",
        "Execute a fast direct Mac action when Live Screen is on (click, double_click, right_click, type, key, scroll, open_app, close_app) or toggle Hover's webcam or live screen share (camera_on, camera_off, screen_on, screen_off). The result names the control that was hit and lists visible controls with x,y: use those to check the hit and aim the next click. Hover may ask the user to approve on screen, so wait for the result.",
        "",
    )
];
pub const OVERLAY_ANNOTATE_TTL_MS: u64 = 5500;
pub const SKYDIVE_CLICK_FLASH_TTL_MS: u64 = 900;
pub const SKYDIVE_PREVIEW_TTL_MS: u64 = 2500;
pub fn fish_tool(index: usize) -> Value {
    let (name, description, arg) = TOOLS[index];
    let mut props = json!({});
    let mut required = Vec::new();
    if !arg.is_empty() {
        let arg_description = match arg {
            "goal" => "Full user request to execute on the Mac, including app or window names to open, close, or quit, constraints, and display references.",
            "query_or_url" => "Search query, public URL to scrape, or dataset topic to research.",
            "question" => "Question about visible text, controls, windows, or display layout.",
            "query" => "Keywords or topic to search in saved local memory.",
            "fact" => "Short non-sensitive fact to save to local memory.",
            _ => "Tool input.",
        };
        props[arg] = json!({
            "type": "string",
            "minLength": 1,
            "maxLength": 1600,
            "description": arg_description
        });
        required.push(arg);
    }
    if name == "research_with_firecrawl" {
        props["mode"] = json!({
            "type": "string",
            "enum": ["search", "scrape", "dataset"],
            "description": "Optional Firecrawl mode: 'search' for web search, 'scrape' for one URL, or 'dataset' for structured extraction."
        })
    }
    if name == "point_on_screen" {
        props["x"] = json!({
            "type": "number",
            "minimum": 0.0,
            "maximum": 1.0,
            "description": "Horizontal center of the target on screen (0.0 left to 1.0 right, or 0 to 1000 normalized units). Required unless clear is true."
        });
        props["y"] = json!({
            "type": "number",
            "minimum": 0.0,
            "maximum": 1.0,
            "description": "Vertical center of the target on screen (0.0 top to 1.0 bottom, or 0 to 1000 normalized units). Required unless clear is true."
        });
        props["w"] = json!({
            "type": "number",
            "minimum": 0.0,
            "maximum": 1.0,
            "description": "Optional width of the circle or box (0.0 to 1.0 of screen width, or 0 to 1000). Defaults to a visible size if omitted."
        });
        props["h"] = json!({
            "type": "number",
            "minimum": 0.0,
            "maximum": 1.0,
            "description": "Optional height of the circle or box (0.0 to 1.0 of screen height, or 0 to 1000). Defaults to a visible size if omitted."
        });
        props["label"] = json!({
            "type": "string",
            "minLength": 1,
            "maxLength": 120,
            "description": "Optional short label shown next to the drawn shape on the screen overlay."
        });
        props["style"] = json!({
            "type": "string",
            "enum": ["circle", "arrow", "box"],
            "description": "Shape to draw on the screen overlay: 'circle', 'box', or 'arrow'."
        });
        props["persist"] = json!({
            "type": "boolean",
            "description": "Optional boolean (default false). When true, keep or pin the drawn shape visible on screen until cleared."
        });
        props["clear"] = json!({
            "type": "boolean",
            "description": "Optional boolean (default false). When true, clear/remove any drawn shapes from the screen overlay (x and y are not required)."
        });
    }
    if name == "skydive_act" {
        props["action"] = json!({
            "type": "string",
            "enum": ["click", "double_click", "right_click", "type", "key", "scroll", "open_app", "close_app", "camera_on", "camera_off", "screen_on", "screen_off"],
            "description": "Direct desktop action or Hover vision feed toggle: click, double_click, right_click, type, key, scroll, open_app, close_app, camera_on, camera_off, screen_on, or screen_off."
        });
        props["x"] = json!({
            "type": "number",
            "minimum": 0.0,
            "maximum": 1.0,
            "description": "Horizontal coordinate on the active display (0.0 left to 1.0 right, or 0 to 1000 normalized units). Required for click, double_click, right_click; optional for scroll."
        });
        props["y"] = json!({
            "type": "number",
            "minimum": 0.0,
            "maximum": 1.0,
            "description": "Vertical coordinate on the active display (0.0 top to 1.0 bottom, or 0 to 1000 normalized units). Required for click, double_click, right_click; optional for scroll."
        });
        props["text"] = json!({
            "type": "string",
            "minLength": 1,
            "maxLength": 400,
            "description": "Plain non-sensitive text to type into the focused field (for action='type', max 400 chars)."
        });
        props["key"] = json!({
            "type": "string",
            "minLength": 1,
            "maxLength": 40,
            "description": "Key or safe shortcut chord to press (for action='key', e.g. 'enter', 'escape', 'tab', 'space', 'backspace', 'cmd+c', 'cmd+v', 'cmd+w', 'cmd+t', 'cmd+l', 'cmd+a', 'cmd+z', 'up', 'down', 'left', 'right')."
        });
        props["direction"] = json!({
            "type": "string",
            "enum": ["up", "down", "left", "right"],
            "description": "Scroll direction for action='scroll': 'up', 'down', 'left', or 'right'."
        });
        props["amount"] = json!({
            "type": "number",
            "minimum": 1,
            "maximum": 10,
            "description": "Scroll magnitude from 1 to 10 (default 4) for action='scroll'."
        });
        props["app"] = json!({
            "type": "string",
            "minLength": 1,
            "maxLength": 80,
            "description": "Application name for open_app or close_app (e.g. 'System Settings', 'Safari', or 'last'/'' for close_app to close the last opened app in this call)."
        });
        props["label"] = json!({
            "type": "string",
            "minLength": 1,
            "maxLength": 120,
            "description": "The visible name of the control, copied exactly as written on screen (for example 'Send'). Always give it for a click. Hover compares it with the real control."
        });
        required.push("action");
    }
    json!({"tool_type":"client","name":name,"description":description,"parameter_mode":"strict","expects_response":true,
        "parameters":{"type":"object","properties":props,"required":required,"additionalProperties":false}})
}
pub fn gemini_function(index: usize) -> Value {
    let tool = fish_tool(index);
    let mut properties = tool["parameters"]["properties"].clone();
    for value in properties.as_object_mut().unwrap().values_mut() {
        let kind = match value["type"].as_str() {
            Some("number") => "NUMBER",
            Some("integer") => "INTEGER",
            Some("boolean") => "BOOLEAN",
            _ => "STRING",
        };
        value["type"] = json!(kind);
        value
            .as_object_mut()
            .unwrap()
            .retain(|k, _| matches!(k.as_str(), "type" | "enum" | "description"));
    }
    json!({"name":tool["name"],"description":tool["description"],"parameters":{
        "type":"OBJECT","properties":properties,"required":tool["parameters"]["required"]
    }})
}
pub fn schema_for(name: &str) -> Value {
    let i = TOOLS
        .iter()
        .position(|t| t.0 == name)
        .expect("Registered tool");
    fish_tool(i)["parameters"].clone()
}
#[derive(Debug, PartialEq)]
struct PointAnnotation<'a> {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    label: &'a str,
    style: &'a str,
    ttl_ms: u64,
    persist: bool,
}

#[derive(Debug, PartialEq)]
enum PointCommand<'a> {
    Clear,
    Annotate(PointAnnotation<'a>),
}

const DEFAULT_POINT_WIDTH: f64 = 0.12;
const DEFAULT_POINT_HEIGHT: f64 = 0.10;

fn parse_optional_bool(obj: &serde_json::Map<String, Value>, key: &str) -> Result<bool> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Ok(true),
            "false" | "0" | "no" | "" => Ok(false),
            _ => bail!("Invalid tool input"),
        },
        _ => bail!("Invalid tool input"),
    }
}

fn raw_coord(value: &Value) -> Result<f64> {
    let n = match value {
        Value::Number(num) => num.as_f64().context("Invalid tool input")?,
        Value::String(text) => text
            .trim()
            .parse::<f64>()
            .ok()
            .context("Invalid tool input")?,
        _ => bail!("Invalid tool input"),
    };
    ensure!(
        n.is_finite() && (0.0..=1000.0).contains(&n),
        "Invalid tool input"
    );
    Ok(n)
}

fn normalize_style(value: Option<&Value>) -> Result<&'static str> {
    let Some(v) = value.filter(|v| !v.is_null()) else {
        return Ok("circle");
    };
    let s = v.as_str().context("Invalid tool input")?.trim();
    ensure!(
        s.chars().count() <= 64 && !s.chars().any(|c| c.is_control()),
        "Invalid tool input"
    );
    Ok(match s.to_ascii_lowercase().as_str() {
        "circle" | "ring" | "oval" | "ellipse" | "round" => "circle",
        "box" | "rect" | "rectangle" | "square" | "outline" | "highlight" | "frame" => "box",
        "arrow" | "pointer" | "point" | "line" => "arrow",
        _ => "circle",
    })
}

fn parse_point_on_screen<'a>(args: &'a Value) -> Result<PointCommand<'a>> {
    let obj = args.as_object().context("Expected an argument object")?;
    if parse_optional_bool(obj, "clear")? {
        return Ok(PointCommand::Clear);
    }
    let persist = parse_optional_bool(obj, "persist")?;
    let raw_x = raw_coord(obj.get("x").context("Invalid tool input")?)?;
    let raw_y = raw_coord(obj.get("y").context("Invalid tool input")?)?;
    let thousand_scale = raw_x > 1.0 || raw_y > 1.0;
    let x = if thousand_scale {
        raw_x / 1000.0
    } else {
        raw_x
    };
    let y = if thousand_scale {
        raw_y / 1000.0
    } else {
        raw_y
    };
    let raw_w = match obj.get("w") {
        Some(v) if !v.is_null() => Some(raw_coord(v)?),
        _ => None,
    };
    let raw_h = match obj.get("h") {
        Some(v) if !v.is_null() => Some(raw_coord(v)?),
        _ => None,
    };
    let size_thousand_scale =
        thousand_scale || raw_w.is_some_and(|v| v > 1.0) || raw_h.is_some_and(|v| v > 1.0);
    let style_value = obj
        .get("style")
        .filter(|v| !v.is_null())
        .or_else(|| obj.get("shape").filter(|v| v.is_string()));
    let style = normalize_style(style_value)?;
    let mut w = raw_w.map_or(0.0, |v| if size_thousand_scale { v / 1000.0 } else { v });
    let mut h = raw_h.map_or(0.0, |v| if size_thousand_scale { v / 1000.0 } else { v });
    if matches!(style, "circle" | "box") {
        if w <= 0.0 {
            w = DEFAULT_POINT_WIDTH;
        }
        if h <= 0.0 {
            h = DEFAULT_POINT_HEIGHT;
        }
    }
    let label = match obj.get("label") {
        Some(v) if !v.is_null() => v
            .as_str()
            .map(str::trim)
            .filter(|s| {
                s.chars().count() <= 120 && s.len() <= 480 && !s.chars().any(|c| c.is_control())
            })
            .context("Invalid tool input")?,
        _ => "",
    };
    Ok(PointCommand::Annotate(PointAnnotation {
        x,
        y,
        w,
        h,
        label,
        style,
        ttl_ms: if persist { 0 } else { OVERLAY_ANNOTATE_TTL_MS },
        persist,
    }))
}

const DEFAULT_SCROLL_AMOUNT: i32 = 4;

#[derive(Debug, PartialEq)]
enum SkydiveAction<'a> {
    Pointer {
        kind: &'static str,
        x: f64,
        y: f64,
    },
    Type {
        text: &'a str,
    },
    Key {
        chord: String,
    },
    Scroll {
        x: Option<f64>,
        y: Option<f64>,
        direction: &'static str,
        amount: i32,
    },
    OpenApp {
        app: String,
    },
    CloseApp {
        app: Option<String>,
    },
    VisionToggle {
        source: &'static str,
        enabled: bool,
    },
}

#[derive(Debug, PartialEq)]
struct SkydiveAct<'a> {
    action: SkydiveAction<'a>,
    label: &'a str,
}

impl<'a> SkydiveAct<'a> {
    fn action_name(&self) -> &'static str {
        match &self.action {
            SkydiveAction::Pointer { kind, .. } => kind,
            SkydiveAction::Type { .. } => "type",
            SkydiveAction::Key { .. } => "key",
            SkydiveAction::Scroll { .. } => "scroll",
            SkydiveAction::OpenApp { .. } => "open_app",
            SkydiveAction::CloseApp { .. } => "close_app",
            SkydiveAction::VisionToggle {
                source: "camera",
                enabled: true,
            } => "camera_on",
            SkydiveAction::VisionToggle {
                source: "camera",
                enabled: false,
            } => "camera_off",
            SkydiveAction::VisionToggle {
                source: "screen",
                enabled: true,
            } => "screen_on",
            SkydiveAction::VisionToggle {
                source: "screen",
                enabled: false,
            } => "screen_off",
            SkydiveAction::VisionToggle { .. } => "vision_toggle",
        }
    }

    fn coords(&self) -> Option<(f64, f64)> {
        match &self.action {
            SkydiveAction::Pointer { x, y, .. } => Some((*x, *y)),
            SkydiveAction::Scroll {
                x: Some(x),
                y: Some(y),
                ..
            } => Some((*x, *y)),
            _ => None,
        }
    }

    fn primary_text(&self) -> &'a str {
        match &self.action {
            SkydiveAction::Type { text } => text,
            _ => self.label,
        }
    }
}

fn parse_optional_xy(
    obj: &serde_json::Map<String, Value>,
    required: bool,
) -> Result<Option<(f64, f64)>> {
    let raw_x = obj.get("x").filter(|v| !v.is_null());
    let raw_y = obj.get("y").filter(|v| !v.is_null());
    match (raw_x, raw_y) {
        (None, None) => {
            ensure!(!required, "Invalid tool input");
            Ok(None)
        }
        (Some(vx), Some(vy)) => {
            let rx = raw_coord(vx)?;
            let ry = raw_coord(vy)?;
            let thousand_scale = rx > 1.0 || ry > 1.0;
            let x = if thousand_scale { rx / 1000.0 } else { rx };
            let y = if thousand_scale { ry / 1000.0 } else { ry };
            Ok(Some((x, y)))
        }
        _ => bail!("Invalid tool input"),
    }
}

fn normalize_skydive_key(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    ensure!(
        !trimmed.is_empty()
            && trimmed.chars().count() <= 40
            && !trimmed.chars().any(|c| c.is_control()),
        "Invalid tool input"
    );
    let compact: String = trimmed
        .to_ascii_lowercase()
        .split('+')
        .map(|part| match part.trim() {
            "command" | "meta" | "super" => "cmd",
            "control" => "ctrl",
            "option" => "opt",
            "return" => "enter",
            "esc" => "escape",
            "del" => "delete",
            "arrowup" | "up_arrow" => "up",
            "arrowdown" | "down_arrow" => "down",
            "arrowleft" | "left_arrow" => "left",
            "arrowright" | "right_arrow" => "right",
            other => other,
        })
        .collect::<Vec<_>>()
        .join("+");
    ensure!(
        matches!(
            compact.as_str(),
            "enter"
                | "escape"
                | "tab"
                | "space"
                | "backspace"
                | "delete"
                | "up"
                | "down"
                | "left"
                | "right"
                | "home"
                | "end"
                | "pageup"
                | "pagedown"
                | "cmd+c"
                | "cmd+v"
                | "cmd+x"
                | "cmd+w"
                | "cmd+t"
                | "cmd+l"
                | "cmd+a"
                | "cmd+z"
                | "cmd+shift+z"
                | "cmd+f"
                | "cmd+r"
                | "cmd+s"
                | "cmd+n"
                | "cmd+["
                | "cmd+]"
        ),
        "Unsupported or restricted key shortcut"
    );
    Ok(compact)
}

fn validate_safe_app_name(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    ensure!(
        !trimmed.is_empty()
            && trimmed.len() <= 80
            && !trimmed.contains("..")
            && !trimmed.starts_with(['-', '.', '/'])
            && trimmed
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '+')),
        "Invalid tool input"
    );
    let lower = trimmed.to_ascii_lowercase();
    if matches!(lower.as_str(), "system settings" | "system preferences") {
        return Ok("System Settings".into());
    }
    Ok(crate::navigation::installed_application(trimmed).unwrap_or_else(|| trimmed.to_owned()))
}

fn parse_skydive_act<'a>(args: &'a Value) -> Result<SkydiveAct<'a>> {
    let obj = args.as_object().context("Expected an argument object")?;
    let raw_action = obj
        .get("action")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 32 && !s.chars().any(|c| c.is_control()))
        .context("Invalid tool input")?;
    let label = match obj.get("label") {
        Some(v) if !v.is_null() => v
            .as_str()
            .map(str::trim)
            .filter(|s| {
                s.chars().count() <= 120 && s.len() <= 480 && !s.chars().any(|c| c.is_control())
            })
            .context("Invalid tool input")?,
        _ => "",
    };
    let action = match raw_action.to_ascii_lowercase().as_str() {
        "click" | "left_click" => {
            let (x, y) = parse_optional_xy(obj, true)?.context("Invalid tool input")?;
            SkydiveAction::Pointer {
                kind: "click",
                x,
                y,
            }
        }
        "double_click" | "double-click" | "doubleclick" => {
            let (x, y) = parse_optional_xy(obj, true)?.context("Invalid tool input")?;
            SkydiveAction::Pointer {
                kind: "double_click",
                x,
                y,
            }
        }
        "right_click" | "right-click" | "rightclick" => {
            let (x, y) = parse_optional_xy(obj, true)?.context("Invalid tool input")?;
            SkydiveAction::Pointer {
                kind: "right_click",
                x,
                y,
            }
        }
        "type" => {
            let text = obj
                .get("text")
                .and_then(Value::as_str)
                .filter(|s| {
                    !s.is_empty()
                        && s.chars().count() <= 400
                        && s.len() <= 1600
                        && !s.chars().any(|c| {
                            c.is_control()
                                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                        })
                })
                .context("Invalid tool input")?;
            SkydiveAction::Type { text }
        }
        "key" => {
            let raw_key = obj
                .get("key")
                .and_then(Value::as_str)
                .context("Invalid tool input")?;
            SkydiveAction::Key {
                chord: normalize_skydive_key(raw_key)?,
            }
        }
        "scroll" => {
            let xy = parse_optional_xy(obj, false)?;
            let dir = obj
                .get("direction")
                .and_then(Value::as_str)
                .map(str::trim)
                .context("Invalid tool input")?;
            let direction = match dir.to_ascii_lowercase().as_str() {
                "up" => "up",
                "down" => "down",
                "left" => "left",
                "right" => "right",
                _ => bail!("Invalid tool input"),
            };
            let amount = match obj.get("amount") {
                Some(v) if !v.is_null() => {
                    let n = match v {
                        Value::Number(num) => num.as_f64().context("Invalid tool input")?,
                        Value::String(s) => {
                            s.trim().parse::<f64>().ok().context("Invalid tool input")?
                        }
                        _ => bail!("Invalid tool input"),
                    };
                    ensure!(
                        n.is_finite() && (1.0..=10.0).contains(&n),
                        "Invalid tool input"
                    );
                    n.round() as i32
                }
                _ => DEFAULT_SCROLL_AMOUNT,
            };
            SkydiveAction::Scroll {
                x: xy.map(|(x, _)| x),
                y: xy.map(|(_, y)| y),
                direction,
                amount,
            }
        }
        "open_app" => {
            let raw_app = obj
                .get("app")
                .and_then(Value::as_str)
                .context("Invalid tool input")?;
            SkydiveAction::OpenApp {
                app: validate_safe_app_name(raw_app)?,
            }
        }
        "close_app" => {
            let app = match obj.get("app") {
                None | Some(Value::Null) => None,
                Some(Value::String(raw)) => {
                    let trimmed = raw.trim();
                    let lower = trimmed.to_ascii_lowercase();
                    if trimmed.is_empty()
                        || matches!(
                            lower.as_str(),
                            "last"
                                | "it"
                                | "this"
                                | "that"
                                | "window"
                                | "the window"
                                | "this window"
                                | "that window"
                                | "last opened"
                        )
                    {
                        None
                    } else {
                        Some(validate_safe_app_name(trimmed)?)
                    }
                }
                _ => bail!("Invalid tool input"),
            };
            SkydiveAction::CloseApp { app }
        }
        "camera_on" | "camera-on" | "enable_camera" | "start_camera" => {
            SkydiveAction::VisionToggle {
                source: "camera",
                enabled: true,
            }
        }
        "camera_off" | "camera-off" | "disable_camera" | "stop_camera" => {
            SkydiveAction::VisionToggle {
                source: "camera",
                enabled: false,
            }
        }
        "screen_on" | "screen-on" | "enable_screen" | "start_screen" | "live_screen_on" => {
            SkydiveAction::VisionToggle {
                source: "screen",
                enabled: true,
            }
        }
        "screen_off" | "screen-off" | "disable_screen" | "stop_screen" | "live_screen_off" => {
            SkydiveAction::VisionToggle {
                source: "screen",
                enabled: false,
            }
        }
        _ => bail!("Invalid tool input"),
    };
    Ok(SkydiveAct { action, label })
}

struct InterlockGuard<'a> {
    rt: &'a Runtime,
    ticket: u64,
}
impl Drop for InterlockGuard<'_> {
    fn drop(&mut self) {
        // Also takes down an approval card that nobody answered.
        self.rt.dismiss(self.ticket);
        self.rt.lock.finish(self.ticket);
    }
}

fn describe_skydive_act(act: &SkydiveAct<'_>, resolved_app: Option<&str>) -> String {
    if !act.label.is_empty() {
        return act.label.to_owned();
    }
    match &act.action {
        SkydiveAction::Pointer { kind, .. } => match *kind {
            "double_click" => "Double-click target".into(),
            "right_click" => "Right-click target".into(),
            _ => "Click target".into(),
        },
        SkydiveAction::Type { .. } => "Type text".into(),
        SkydiveAction::Key { chord } => format!("Press {chord}"),
        SkydiveAction::Scroll {
            direction, amount, ..
        } => format!("Scroll {direction} ({amount})"),
        SkydiveAction::OpenApp { app } => format!("Open {app}"),
        SkydiveAction::CloseApp { app } => {
            let name = resolved_app.or(app.as_deref()).unwrap_or("last opened app");
            format!("Close {name}")
        }
        SkydiveAction::VisionToggle { source, enabled } => match (*source, *enabled) {
            ("camera", true) => "Turn camera on".into(),
            ("camera", false) => "Turn camera off".into(),
            ("screen", true) => "Turn live screen on".into(),
            ("screen", false) => "Turn live screen off".into(),
            _ => "Update vision feed".into(),
        },
    }
}

pub fn argument<'a>(name: &str, args: &'a Value) -> Result<&'a str> {
    if name == "point_on_screen" {
        return Ok(match parse_point_on_screen(args)? {
            PointCommand::Clear => "",
            PointCommand::Annotate(ann) => ann.label,
        });
    }
    if name == "skydive_act" {
        return Ok(parse_skydive_act(args)?.primary_text());
    }
    let (_, _, key) = TOOLS
        .iter()
        .find(|t| t.0 == name)
        .context("Unknown local tool")?;
    let obj = args.as_object().context("Expected an argument object")?;
    ensure!(
        obj.keys()
            .all(|k| (!key.is_empty() && k == key)
                || (name == "research_with_firecrawl" && k == "mode")),
        "Unexpected tool argument"
    );
    if let Some(mode) = obj.get("mode") {
        ensure!(
            matches!(mode.as_str(), Some("search" | "scrape" | "dataset")),
            "Unsupported research mode"
        );
    }
    if key.is_empty() {
        return Ok("");
    }
    args[key]
        .as_str()
        .filter(|s| {
            !s.trim().is_empty()
                && s.chars().count() <= 1600
                && s.len() <= 4096
                && !s.contains(char::from(0))
        })
        .context("Invalid tool input")
}
pub async fn client_tool(rt: &Runtime, name: &str, args: Value) -> Result<Value> {
    client_tool_in_call(rt, name, args, None).await
}

pub(crate) async fn client_tool_in_call(
    rt: &Runtime,
    name: &str,
    args: Value,
    chat: Option<&Mutex<Chat>>,
) -> Result<Value> {
    let input = argument(name, &args)?;
    ensure!(
        !rt.secrets().redactor.secret(input),
        "Private input blocked"
    );
    let result = match name {
        "pause_or_stop_agent" => {
            rt.stop_task();
            if let Some(chat) = chat {
                rt.cancel_pending_browser(chat);
            }
            json!({"stopped":true})
        }
        "save_memory" => rt.memory(true, input).await?,
        "recall_memory" => rt.memory(false, input).await?,
        "inspect_screen" => rt.inspect_in_chat(input, chat).await?,
        "research_with_firecrawl" => {
            rt.voice_research(input, args["mode"].as_str().unwrap_or("auto"), chat)
                .await?
        }
        "run_desktop_task" => {
            let out = match chat {
                Some(chat) => rt.voice_desktop(input, chat).await?,
                None => {
                    rt.run(Uuid::new_v4().to_string(), input.into(), Origin::Voice)
                        .await?
                }
            };
            if out.get("proposed").is_none() && out["closed"].is_null() {
                if let Some(dest) = out["destination"]
                    .as_str()
                    .map(str::trim)
                    .filter(|d| !d.is_empty() && !d.contains("://"))
                {
                    if let Some(chat) = chat {
                        chat.lock().unwrap().tag_latest_opened_app(dest);
                    } else {
                        rt.remember_opened_app(dest);
                    }
                }
            }
            out
        }
        "point_on_screen" => match parse_point_on_screen(&args)? {
            PointCommand::Clear => {
                rt.event("overlay_clear", json!({}));
                json!({"cleared": true})
            }
            PointCommand::Annotate(ann) => {
                let label = rt.secrets().redactor.display(ann.label);
                rt.event(
                    "overlay_annotate",
                    json!({
                        "x": ann.x,
                        "y": ann.y,
                        "w": ann.w,
                        "h": ann.h,
                        "label": label,
                        "style": ann.style,
                        "ttl_ms": ann.ttl_ms,
                        "persist": ann.persist,
                    }),
                );
                if ann.persist {
                    json!({"shown": true, "label": label, "persist": true})
                } else {
                    json!({"shown": true, "label": label})
                }
            }
        },
        "skydive_act" => execute_skydive_act(rt, &args, chat).await?,
        _ => bail!("Unsupported tool"),
    };
    // A speech model needs a short answer and the outcome. Keep the full
    // listing URLs, source markdown and data tables in the two local views.
    Ok(spoken_result(
        voice_evidence(input, result),
        &rt.secrets().redactor,
    ))
}

const APPROVAL_SETTLE: Duration = Duration::from_millis(1500);
const CONTROLS_SETTLE: Duration = Duration::from_millis(120);
const CONTROLS_WAIT: Duration = Duration::from_millis(400);
const MAX_CONTROLS: usize = 18;

/// Why this direct action needs the person's approval, or `None` when it can
/// go ahead. Safety mode reviews anything that changes something. YOLO skips
/// routine clicks, and still asks before steps that usually cannot be undone.
/// Both the name the voice model gave and the control really there are read.
fn direct_review(
    mode: Mode,
    act: &SkydiveAct<'_>,
    target: Option<&DirectTarget>,
) -> Option<&'static str> {
    const EFFECT: &str = "This may send, pay for, delete or change something";
    let seen = target.map_or("", |t| t.label.as_str());
    let named = crate::guard::irreversible(act.label) || crate::guard::irreversible(seen);
    let safety = mode != Mode::Yolo;
    match &act.action {
        SkydiveAction::Pointer { kind, .. } => {
            // A right click opens a menu. Its items are checked when clicked.
            if named && *kind != "right_click" {
                Some(EFFECT)
            } else {
                safety.then_some("Safety mode asks before a direct click")
            }
        }
        SkydiveAction::Key { chord } if matches!(chord.as_str(), "enter" | "space") => {
            let submits = match target {
                Some(t) if !t.role.is_empty() => {
                    if chord == "space" {
                        !t.editable && named
                    } else {
                        named
                            || crate::guard::irreversible(&t.default_button)
                            || (t.editable
                                && !t.role.eq_ignore_ascii_case("AXSearchField")
                                && crate::guard::return_sends(&t.app, &t.title, &t.label))
                    }
                }
                _ => chord == "enter",
            };
            if submits {
                Some("Return may send a message, run a command or confirm a change")
            } else {
                safety.then_some("Safety mode asks before pressing this key")
            }
        }
        SkydiveAction::Key { chord } => (safety
            && !matches!(
                chord.as_str(),
                "escape"
                    | "tab"
                    | "up"
                    | "down"
                    | "left"
                    | "right"
                    | "home"
                    | "end"
                    | "pageup"
                    | "pagedown"
                    | "cmd+c"
                    | "cmd+f"
            ))
        .then_some("Safety mode asks before pressing this key"),
        SkydiveAction::Type { .. } => {
            safety.then_some("Safety mode asks before typing in another app")
        }
        SkydiveAction::OpenApp { app } => {
            (safety && crate::guard::sensitive_app(app)).then_some("Sensitive application")
        }
        SkydiveAction::CloseApp { .. } => {
            safety.then_some("Safety mode asks before closing an app")
        }
        SkydiveAction::Scroll { .. } | SkydiveAction::VisionToggle { .. } => None,
    }
}

async fn read_direct_target(
    rt: &Runtime,
    point: Option<(f64, f64)>,
) -> Result<Option<DirectTarget>> {
    let dev = rt.device.clone();
    tokio::task::spawn_blocking(move || dev.skydive_target(point)).await?
}

/// Ask on the local card, then make sure the same control is still there.
async fn approve_direct(
    rt: &Runtime,
    ticket: u64,
    mode: Mode,
    act: &SkydiveAct<'_>,
    summary: &str,
    reason: &str,
    before: Option<&DirectTarget>,
) -> Result<()> {
    let redactor = rt.secrets().redactor;
    let point = act.coords();
    let window = before.map(|t| t.window.clone()).unwrap_or_default();
    let rect = match point {
        Some((x, y)) => rt
            .device
            .active_display_bounds()
            .map(|b| Rect {
                x: b.x + x * b.w - 12.,
                y: b.y + y * b.h - 12.,
                w: 24.,
                h: 24.,
            })
            .unwrap_or(window.bounds),
        None => window.bounds,
    };
    let (app, seen) = before.map_or(("", ""), |t| (t.app.as_str(), t.label.as_str()));
    let mut details = vec![describe_kind(&act.action)];
    if !seen.is_empty() {
        details.push(format!("Control on screen: {}", short(seen, 160)));
    }
    if let Some(button) = before
        .map(|t| t.default_button.as_str())
        .filter(|b| !b.is_empty())
    {
        details.push(format!("Return presses: {}", short(button, 80)));
    }
    if !app.is_empty() {
        details.push(app.to_owned());
    }
    let card = Review {
        nonce: Uuid::new_v4().to_string(),
        req_id: Uuid::new_v4().to_string(),
        label: redactor.display(summary),
        context: redactor.display(&short(app, 360)),
        reason: reason.into(),
        details: redactor.display(&details.join("\n")),
        probability: 0.,
        rect,
        expires: crate::engine::review_expiry(),
    };
    let deadline = rt.ask_review(ticket, card).await?;

    // The card had the focus and may have covered the target. Moving away
    // from it counts as physical input, so allow that here. Escape does not.
    let escape = rt.lock.last_escape();
    let until = (Instant::now() + APPROVAL_SETTLE).min(deadline);
    let mut focused = false;
    loop {
        tokio::time::sleep(Duration::from_millis(100)).await;
        ensure!(rt.lock.belongs(ticket), "Stopped or paused");
        ensure!(rt.lock.last_escape() == escape, "Stopped or paused");
        if rt.lock.state() == "paused" {
            rt.lock.resume(ticket);
        }
        if !focused && window.id != 0 {
            let (dev, win) = (rt.device.clone(), window.clone());
            focused = tokio::task::spawn_blocking(move || dev.focus(&win))
                .await?
                .is_ok();
        }
        if focused || window.id == 0 {
            let now = read_direct_target(rt, point).await?;
            let same = match (before, now.as_ref()) {
                (Some(a), Some(b)) => a.same(b),
                (None, None) => true,
                _ => false,
            };
            if same && rt.lock.live(ticket) {
                break;
            }
        }
        ensure!(
            Instant::now() < until,
            "The target moved or the screen changed. I discarded the action."
        );
    }
    ensure!(
        *rt.mode.lock().unwrap() == mode,
        "The mode changed. Repeat the task."
    );
    Ok(())
}

fn describe_kind(action: &SkydiveAction<'_>) -> String {
    match action {
        SkydiveAction::Pointer { kind, .. } => match *kind {
            "double_click" => "Double-click".into(),
            "right_click" => "Right-click".into(),
            _ => "Click".into(),
        },
        SkydiveAction::Type { text } => format!("Type: {text}"),
        SkydiveAction::Key { chord } => format!("Press {chord}"),
        SkydiveAction::OpenApp { app } => format!("Open {app}"),
        SkydiveAction::CloseApp { app } => {
            format!("Close {}", app.as_deref().unwrap_or("the last opened app"))
        }
        _ => "Direct action".into(),
    }
}

/// Names and positions of controls in the front window after an action, so
/// the voice model can aim its next click without waiting for another picture.
/// Best effort: a slow, private or suspicious window returns nothing.
async fn visible_controls(rt: &Runtime) -> Option<Value> {
    if !rt.preferences().screen {
        return None;
    }
    tokio::time::sleep(CONTROLS_SETTLE).await;
    let frame = tokio::time::timeout(CONTROLS_WAIT, rt.observe(false))
        .await
        .ok()?
        .ok()?;
    if frame.restricted
        || crate::guard::private_frame(&frame)
        || crate::guard::injection_region(&frame).is_some()
    {
        return None;
    }
    let screen = rt.device.active_display_bounds().ok()?;
    let redactor = rt.secrets().redactor;
    let mut targets: Vec<_> = frame
        .targets
        .iter()
        .filter(|t| !t.protected && !t.label.trim().is_empty())
        .filter_map(|t| {
            let x = (t.rect.x + t.rect.w / 2. - screen.x) / screen.w;
            let y = (t.rect.y + t.rect.h / 2. - screen.y) / screen.h;
            ((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)).then_some((t, x, y))
        })
        .collect();
    // Page content first, then toolbars and tabs.
    if let Some(page) = frame.document {
        targets.sort_by_key(|(t, _, _)| !(t.rect.y >= page.y && t.rect.x >= page.x));
    }
    let mut seen = std::collections::HashSet::new();
    let controls: Vec<Value> = targets
        .into_iter()
        .filter(|(t, _, _)| seen.insert(t.label.trim().to_lowercase()))
        .take(MAX_CONTROLS)
        .map(|(t, x, y)| {
            json!({
                "name": redactor.display(&short(t.label.trim(), 48)),
                "x": (x * 1000.).round() / 1000.,
                "y": (y * 1000.).round() / 1000.,
            })
        })
        .collect();
    Some(json!({
        "app": redactor.display(&short(&frame.window.app, 60)),
        "window": redactor.display(&short(&frame.window.title, 80)),
        "controls": controls,
    }))
}

fn ms(since: Instant) -> u64 {
    since.elapsed().as_millis() as u64
}

async fn execute_skydive_act(
    rt: &Runtime,
    args: &Value,
    chat: Option<&Mutex<Chat>>,
) -> Result<Value> {
    let act = parse_skydive_act(args)?;
    let redactor = rt.secrets().redactor;
    ensure!(!redactor.secret(act.label), "Private input blocked");
    match &act.action {
        SkydiveAction::Type { text } => ensure!(!redactor.secret(text), "Private input blocked"),
        SkydiveAction::Key { chord } => ensure!(!redactor.secret(chord), "Private input blocked"),
        SkydiveAction::OpenApp { app } => {
            ensure!(!redactor.secret(app), "Private input blocked");
        }
        SkydiveAction::CloseApp { app: Some(app) } => {
            ensure!(!redactor.secret(app), "Private input blocked");
        }
        _ => {}
    }

    let action_name = act.action_name();
    if let SkydiveAction::VisionToggle { source, enabled } = act.action {
        rt.event(
            "vision_command",
            json!({
                "source": source,
                "enabled": enabled,
            }),
        );
        let detail = match (source, enabled) {
            ("camera", true) => "Turned camera on.",
            ("camera", false) => "Turned camera off.",
            ("screen", true) => "Turned live screen on.",
            ("screen", false) => "Turned live screen off.",
            _ => "Updated vision feed.",
        };
        return Ok(json!({
            "ok": true,
            "action": action_name,
            "source": source,
            "enabled": enabled,
            "detail": detail,
            "message": detail,
        }));
    }

    let mode = *rt.mode.lock().unwrap();
    match mode {
        Mode::Background => bail!("Desktop control is paused in Background mode"),
        Mode::DryRun | Mode::Guide => {
            let resolved_app = match &act.action {
                SkydiveAction::CloseApp { app: None } => chat
                    .and_then(|c| c.lock().unwrap().last_opened_app())
                    .or_else(|| rt.last_opened_app()),
                _ => None,
            };
            let summary = redactor.display(&describe_skydive_act(&act, resolved_app.as_deref()));
            if let Some((x, y)) = act.coords() {
                rt.event(
                    "overlay_annotate",
                    json!({
                        "x": x,
                        "y": y,
                        "w": 0.06,
                        "h": 0.06,
                        "label": summary,
                        "style": "circle",
                        "ttl_ms": SKYDIVE_PREVIEW_TTL_MS,
                        "persist": false,
                    }),
                );
            }
            return Ok(json!({
                "ok": true,
                "preview": true,
                "action": action_name,
                "needs_drive": mode == Mode::DryRun,
                "message": format!("Preview · {summary}. No input sent."),
            }));
        }
        Mode::Drive | Mode::Yolo => {}
    }

    // Validate open_app / close_app targets before claiming the interlock.
    let resolved_target_app = match &act.action {
        SkydiveAction::OpenApp { app } => {
            ensure!(
                !crate::guard::private_window(&WindowInfo {
                    app: app.clone(),
                    ..Default::default()
                }),
                "Protected application blocked"
            );
            Some(app.clone())
        }
        SkydiveAction::CloseApp { app } => {
            let target = match app {
                Some(name) => name.clone(),
                None => chat
                    .and_then(|c| c.lock().unwrap().last_opened_app())
                    .or_else(|| rt.last_opened_app())
                    .context("No recently opened app to close. Specify the app name.")?,
            };
            Some(target)
        }
        _ => None,
    };

    let ticket = rt
        .lock
        .begin()
        .context("Finish or stop your current task first")?;
    let _guard = InterlockGuard { rt, ticket };

    // Read what is really there, not only what the voice model says is there.
    let started = Instant::now();
    let target = if matches!(
        act.action,
        SkydiveAction::Pointer { .. } | SkydiveAction::Key { .. } | SkydiveAction::Type { .. }
    ) {
        read_direct_target(rt, act.coords()).await?
    } else {
        None
    };
    let seen = target.as_ref().map_or("", |t| t.label.as_str()).to_owned();
    ensure!(
        !crate::guard::injected(&seen) && !crate::guard::injected(act.label),
        "Untrusted instructions detected"
    );
    if matches!(act.action, SkydiveAction::Pointer { .. }) {
        ensure!(
            !(act.label.is_empty() && seen.is_empty()),
            "Name the control in label, then try again"
        );
    }
    let check_ms = ms(started);
    let asked = Instant::now();
    let mut approved = false;
    if let Some(reason) = direct_review(mode, &act, target.as_ref()) {
        let summary = if act.label.is_empty() && !seen.is_empty() {
            short(&seen, 120)
        } else {
            describe_skydive_act(&act, resolved_target_app.as_deref())
        };
        approve_direct(rt, ticket, mode, &act, &summary, reason, target.as_ref()).await?;
        approved = true;
    }
    let approval_ms = if approved { ms(asked) } else { 0 };
    let input = Instant::now();
    let look = matches!(
        act.action,
        SkydiveAction::Pointer { .. } | SkydiveAction::Key { .. } | SkydiveAction::OpenApp { .. }
    );

    let dev = rt.device.clone();
    let lock = rt.lock.clone();
    let label_clean = redactor.display(act.label);
    let mut outcome: Value = match act.action {
        SkydiveAction::Pointer { kind, x, y } => {
            tokio::task::spawn_blocking(move || {
                ensure!(lock.live(ticket), "Stopped or paused");
                dev.skydive_pointer(x, y, kind)
            })
            .await??;
            rt.event(
                "overlay_annotate",
                json!({
                    "x": x,
                    "y": y,
                    "w": 0.04,
                    "h": 0.04,
                    "label": label_clean,
                    "style": "circle",
                    "ttl_ms": SKYDIVE_CLICK_FLASH_TTL_MS,
                    "persist": false,
                }),
            );
            let msg = if label_clean.is_empty() {
                format!("Sent {kind} at ({x:.2}, {y:.2}).")
            } else {
                format!("Sent {kind} on {label_clean}.")
            };
            json!({
                "ok": true,
                "action": kind,
                "x": x,
                "y": y,
                "label": label_clean,
                "message": msg,
            })
        }
        SkydiveAction::Type { text } => {
            let owned = text.to_owned();
            let count = owned.chars().count();
            tokio::task::spawn_blocking(move || {
                ensure!(lock.live(ticket), "Stopped or paused");
                dev.skydive_type(&owned)
            })
            .await??;
            json!({
                "ok": true,
                "action": "type",
                "chars": count,
                "message": format!("Typed {count} characters."),
            })
        }
        SkydiveAction::Key { chord } => {
            let owned = chord.clone();
            tokio::task::spawn_blocking(move || {
                ensure!(lock.live(ticket), "Stopped or paused");
                dev.skydive_key(&owned)
            })
            .await??;
            json!({
                "ok": true,
                "action": "key",
                "key": chord,
                "message": format!("Pressed {chord}."),
            })
        }
        SkydiveAction::Scroll {
            x,
            y,
            direction,
            amount,
        } => {
            tokio::task::spawn_blocking(move || {
                ensure!(lock.live(ticket), "Stopped or paused");
                dev.skydive_scroll(x, y, direction, amount)
            })
            .await??;
            json!({
                "ok": true,
                "action": "scroll",
                "direction": direction,
                "amount": amount,
                "message": format!("Scrolled {direction}."),
            })
        }
        SkydiveAction::OpenApp { .. } => {
            let app = resolved_target_app.unwrap();
            let owned = app.clone();
            tokio::task::spawn_blocking(move || {
                ensure!(lock.live(ticket), "Stopped or paused");
                dev.open_app(&owned)
            })
            .await??;
            if let Some(chat) = chat {
                chat.lock().unwrap().remember_opened_app(&app);
            } else {
                rt.remember_opened_app(&app);
            }
            json!({
                "ok": true,
                "action": "open_app",
                "app": app,
                "message": format!("Opened {app}."),
            })
        }
        SkydiveAction::CloseApp { .. } => {
            let app = resolved_target_app.unwrap();
            let owned = app.clone();
            let closed = tokio::task::spawn_blocking(move || {
                ensure!(lock.live(ticket), "Stopped or paused");
                dev.close_app(&owned)
            })
            .await??;
            if let Some(chat) = chat {
                chat.lock().unwrap().clear_opened_app(&app);
            } else {
                rt.clear_opened_app(&app);
            }
            let message = if closed {
                format!("Closed {app}.")
            } else {
                format!("{app} is not open.")
            };
            json!({
                "ok": true,
                "action": "close_app",
                "app": app,
                "closed": closed,
                "verified": true,
                "message": message,
            })
        }
        SkydiveAction::VisionToggle { .. } => unreachable!("handled before mode checks"),
    };
    let input_ms = ms(input);
    if approved {
        outcome["approved"] = json!(true);
    }
    if !seen.is_empty()
        && matches!(
            outcome["action"].as_str(),
            Some("click" | "double_click" | "right_click")
        )
    {
        // Lets the voice model notice when it hit a different control.
        outcome["control"] = json!(redactor.display(&short(&seen, 120)));
    }
    let looked = Instant::now();
    if look {
        if let Some(screen) = visible_controls(rt).await {
            outcome["screen"] = screen;
        }
    }
    outcome["timing_ms"] = json!({
        "check": check_ms,
        "approval": approval_ms,
        "input": input_ms,
        "look": ms(looked),
        "total": ms(started),
    });
    Ok(outcome)
}

fn voice_evidence(input: &str, result: Value) -> Value {
    if let Some(summary) = result["speech_summary"].as_str() {
        return json!({"answer":summary,"speech_summary":summary,"source_count":result["rows"].as_array().map(Vec::len),"full_pages_read":result["pages_read"]});
    }
    if result["listing"].is_string() || result["rows"].is_array() {
        let count = result["rows"].as_array().map(Vec::len);
        let full = result["answer"]
            .as_str()
            .unwrap_or_default()
            .split("\n\n[1]")
            .next()
            .unwrap_or_default();
        if result["search_only"] == true {
            return json!({"answer":short(full,700),"source_count":count,"search_only":true,"store_unavailable":true,"verified":false,"reviews_read":0,"full_pages_read":0,"retry":false});
        }
        // The on-screen receipt already contains prices, review totals,
        // comparisons and a quotation. A spoken answer needs just the
        // recommendation. Keep the real buyer excerpt for a follow-up.
        let lower = input.to_lowercase();
        let brief = if result["customer_review"].is_object()
            && result["verified"] == true
            && ![
                "ratings", "stars", "how many", "compare", "details", "rated",
            ]
            .iter()
            .any(|s| lower.contains(s))
        {
            result["summary"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(full)
        } else {
            full
        };
        json!({"answer":short(brief,1500),"source_count":count,"full_pages_read":result["pages_read"],"verified":result["verified"],"compared":result["compared"],"reviews_read":result["review_count"],"customer_review":result["customer_review"],"steps":result["steps"]})
    } else {
        result
    }
}

// Redacting the serialized JSON used to turn long decimal similarity scores
// into invalid numbers. Keep the shape of a successful tool result intact.
fn spoken_result(mut value: Value, redactor: &crate::guard::Redactor) -> Value {
    fn clean(value: &mut Value, r: &crate::guard::Redactor) {
        match value {
            Value::String(s) => *s = r.display(s),
            Value::Object(map) => {
                map.retain(|key, _| r.display(key) == *key);
                for v in map.values_mut() {
                    clean(v, r)
                }
            }
            Value::Array(items) => {
                for v in items {
                    clean(v, r)
                }
            }
            Value::Number(n) if r.secret(&n.to_string()) => *value = Value::Null,
            _ => {}
        }
    }
    if let Some(hits) = value.get_mut("matches").and_then(Value::as_array_mut) {
        hits.truncate(6);
        for hit in hits {
            if let Some(fields) = hit.as_object_mut() {
                fields.retain(|key, _| key == "body");
            }
        }
    }
    clean(&mut value, redactor);
    let data = value.to_string();
    if data.len() > 9000 {
        return json!({"message":"Result available in the console","excerpt":short(&data,2400)});
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spoken_choice_keeps_the_checked_tradeoff_and_followup_without_adding_claims() {
        let short =
            "Maple hotspot · $149 CAD. It costs $25 less than the Elm listing. Check your plan.";
        let full = "Maple hotspot · $149 CAD. 4.6/5 from 30 ratings. It costs $25 less than the Elm listing.";
        let review = json!({"excerpt":"Useful while camping, but heavy.", "incentivized":true});
        let mut hit = json!({"listing":"https://example.org/shop","verified":true,
            "summary":short,"answer":full,"customer_review":review,"review_count":5});
        let brief = voice_evidence("Find a mobile hotspot and check the reviews", hit.clone());
        assert_eq!(brief["answer"], short);
        assert_eq!(brief["customer_review"], review);
        assert_eq!(brief["reviews_read"], 5);
        assert!(brief.get("listing").is_none());
        assert_eq!(
            voice_evidence("How many stars?", hit.clone())["answer"],
            full
        );
        hit["verified"] = json!(false);
        assert_eq!(voice_evidence("Pick one", hit.clone())["answer"], full);
        hit["verified"] = json!(true);
        hit["customer_review"] = Value::Null;
        assert_eq!(voice_evidence("Pick one", hit)["answer"], full);
    }

    #[test]
    fn spoken_results_keep_verified_facts_and_mask_private_data() {
        let mask = crate::guard::Redactor::new(vec!["local-test-secret".into()]);
        let data = json!({"matches":[{"score":0.6723941854918723,"body":"Blue lanterns. local-test-secret","at":"now","id":1}],"verified":true,"sample":"test@example.org","number":5555555555555555_i64});
        let result = spoken_result(data, &mask);
        assert_eq!(
            result["matches"],
            json!([{"body":"Blue lanterns. [private]"}])
        );
        assert_eq!(result["verified"], true);
        assert_eq!(result["sample"], "[address]");
        assert!(result["number"].is_null());
    }

    #[test]
    fn point_on_screen_schema_and_argument_bounds_are_strict() {
        let index = TOOLS
            .iter()
            .position(|(name, _, _)| *name == "point_on_screen")
            .unwrap();
        let fish = fish_tool(index);
        assert_eq!(fish["parameters"]["additionalProperties"], false);
        assert_eq!(fish["parameters"]["required"], json!([]));
        assert_eq!(fish["parameters"]["properties"]["x"]["type"], "number");
        assert_eq!(
            fish["parameters"]["properties"]["style"]["enum"],
            json!(["circle", "arrow", "box"])
        );
        assert_eq!(
            fish["parameters"]["properties"]["persist"]["type"],
            "boolean"
        );
        assert_eq!(fish["parameters"]["properties"]["clear"]["type"], "boolean");

        let gem = gemini_function(index);
        assert_eq!(gem["parameters"]["properties"]["x"]["type"], "NUMBER");
        assert_eq!(gem["parameters"]["properties"]["y"]["type"], "NUMBER");
        assert_eq!(gem["parameters"]["properties"]["w"]["type"], "NUMBER");
        assert_eq!(gem["parameters"]["properties"]["h"]["type"], "NUMBER");
        assert_eq!(gem["parameters"]["properties"]["label"]["type"], "STRING");
        assert_eq!(gem["parameters"]["properties"]["style"]["type"], "STRING");
        assert_eq!(
            gem["parameters"]["properties"]["persist"]["type"],
            "BOOLEAN"
        );
        assert_eq!(gem["parameters"]["properties"]["clear"]["type"], "BOOLEAN");
        for key in ["x", "y", "w", "h", "label", "style", "persist", "clear"] {
            assert!(
                gem["parameters"]["properties"][key]["description"]
                    .as_str()
                    .is_some_and(|d| !d.is_empty()),
                "missing description for {key}"
            );
        }

        assert_eq!(
            argument(
                "point_on_screen",
                &json!({"x": 0.5, "y": 0.25, "w": 0.1, "h": 0.08, "label": "Save button", "style": "arrow"})
            )
            .unwrap(),
            "Save button"
        );
        assert_eq!(
            argument("point_on_screen", &json!({"x": 0.0, "y": 1.0})).unwrap(),
            ""
        );
        assert_eq!(
            argument("point_on_screen", &json!({"clear": true})).unwrap(),
            ""
        );
        assert_eq!(
            parse_point_on_screen(&json!({"clear": true})).unwrap(),
            PointCommand::Clear
        );
        // Tolerant 0..=1000 normalization, numeric strings, style synonyms, defaults, and extra keys.
        let thousand = json!({
            "x": "500",
            "y": 250,
            "w": "120",
            "h": 80,
            "style": "rectangle",
            "color": "red",
            "duration": 3000,
            "label": "Header"
        });
        let PointCommand::Annotate(ann) = parse_point_on_screen(&thousand).unwrap() else {
            panic!("expected annotation");
        };
        assert_eq!(ann.x, 0.5);
        assert_eq!(ann.y, 0.25);
        assert!((ann.w - 0.12).abs() < 1e-9);
        assert!((ann.h - 0.08).abs() < 1e-9);
        assert_eq!(ann.style, "box");
        assert_eq!(ann.label, "Header");
        assert!(!ann.persist);
        assert_eq!(ann.ttl_ms, OVERLAY_ANNOTATE_TTL_MS);

        let pinned_args =
            json!({"x": 0.5, "y": 0.5, "style": "circle", "persist": true, "label": "Keep"});
        let PointCommand::Annotate(pinned) = parse_point_on_screen(&pinned_args).unwrap() else {
            panic!("expected pinned annotation");
        };
        assert!(pinned.persist);
        assert_eq!(pinned.ttl_ms, 0);

        let ring_args = json!({"x": "0.5", "y": "0.5", "style": "ring"});
        let PointCommand::Annotate(defaulted) = parse_point_on_screen(&ring_args).unwrap() else {
            panic!("expected annotation");
        };
        assert_eq!(defaulted.style, "circle");
        assert_eq!(defaulted.w, DEFAULT_POINT_WIDTH);
        assert_eq!(defaulted.h, DEFAULT_POINT_HEIGHT);

        let fallback_args = json!({"x": 0.5, "y": 0.5, "style": "star"});
        let PointCommand::Annotate(fallback_style) = parse_point_on_screen(&fallback_args).unwrap()
        else {
            panic!("expected annotation");
        };
        assert_eq!(fallback_style.style, "circle");

        for bad in [
            json!({"x": -0.01, "y": 0.5}),
            json!({"x": 0.5, "y": 1000.1}),
            json!({"x": 0.5}),
            json!({"clear": false}),
            json!({"x": "not-a-number", "y": 0.5}),
            json!({"x": 0.5, "y": 0.5, "w": 1001}),
            json!({"x": 0.5, "y": 0.5, "h": -1}),
            json!({"x": 0.5, "y": 0.5, "style": 42}),
            json!({"x": 0.5, "y": 0.5, "persist": 42}),
            json!({"clear": 123}),
            json!({"x": 0.5, "y": 0.5, "label": "bad\nline"}),
        ] {
            assert!(argument("point_on_screen", &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn every_tool_parameter_has_a_description_and_desktop_task_covers_closing_apps() {
        for (index, (name, desc, _)) in TOOLS.iter().enumerate() {
            if *name == "run_desktop_task" {
                assert!(desc.contains("closing") && desc.contains("quitting"));
            }
            for schema in [fish_tool(index), gemini_function(index)] {
                let props = schema["parameters"]["properties"].as_object().unwrap();
                for (key, prop) in props {
                    assert!(
                        prop["description"].as_str().is_some_and(|d| !d.is_empty()),
                        "missing description for {name}.{key}"
                    );
                }
            }
        }
    }

    #[test]
    fn skydive_act_schema_and_argument_parsing_normalize_and_guard_inputs() {
        let index = TOOLS
            .iter()
            .position(|(name, _, _)| *name == "skydive_act")
            .expect("skydive_act registered");
        let fish = fish_tool(index);
        assert_eq!(fish["parameters"]["additionalProperties"], false);
        assert_eq!(fish["parameters"]["required"], json!(["action"]));
        let gem = gemini_function(index);
        assert_eq!(gem["parameters"]["properties"]["action"]["type"], "STRING");
        assert_eq!(gem["parameters"]["properties"]["x"]["type"], "NUMBER");
        assert_eq!(gem["parameters"]["properties"]["y"]["type"], "NUMBER");
        assert_eq!(gem["parameters"]["properties"]["amount"]["type"], "NUMBER");

        // 0..1 and 0..1000 normalization plus aliases.
        let click_val = json!({
            "action": "click",
            "x": 500,
            "y": "250",
            "label": "Save button",
            "extra": true
        });
        let click = parse_skydive_act(&click_val).unwrap();
        assert_eq!(
            click.action,
            SkydiveAction::Pointer {
                kind: "click",
                x: 0.5,
                y: 0.25
            }
        );
        assert_eq!(click.label, "Save button");

        let dbl_val = json!({
            "action": "double-click",
            "x": 0.2,
            "y": 0.8
        });
        let dbl = parse_skydive_act(&dbl_val).unwrap();
        assert_eq!(
            dbl.action,
            SkydiveAction::Pointer {
                kind: "double_click",
                x: 0.2,
                y: 0.8
            }
        );

        let key_val = json!({"action": "key", "key": "Command+C"});
        let key = parse_skydive_act(&key_val).unwrap();
        assert_eq!(
            key.action,
            SkydiveAction::Key {
                chord: "cmd+c".into()
            }
        );

        let scroll_val = json!({"action": "scroll", "direction": "down"});
        let scroll = parse_skydive_act(&scroll_val).unwrap();
        assert_eq!(
            scroll.action,
            SkydiveAction::Scroll {
                x: None,
                y: None,
                direction: "down",
                amount: 4
            }
        );

        let close_last_val = json!({"action": "close_app", "app": "last"});
        let close_last = parse_skydive_act(&close_last_val).unwrap();
        assert_eq!(close_last.action, SkydiveAction::CloseApp { app: None });

        for (raw, expected_source, expected_enabled, expected_name) in [
            ("camera_on", "camera", true, "camera_on"),
            ("camera_off", "camera", false, "camera_off"),
            ("screen_on", "screen", true, "screen_on"),
            ("screen_off", "screen", false, "screen_off"),
        ] {
            let val = json!({"action": raw});
            let parsed = parse_skydive_act(&val).unwrap();
            assert_eq!(
                parsed.action,
                SkydiveAction::VisionToggle {
                    source: expected_source,
                    enabled: expected_enabled
                }
            );
            assert_eq!(parsed.action_name(), expected_name);
        }
        let action_enum = fish["parameters"]["properties"]["action"]["enum"]
            .as_array()
            .unwrap();
        for name in ["camera_on", "camera_off", "screen_on", "screen_off"] {
            assert!(
                action_enum.iter().any(|v| v == name),
                "missing {name} in skydive_act enum"
            );
        }

        for bad in [
            json!({}),
            json!({"action": "click", "x": 0.5}),
            json!({"action": "click", "x": -0.1, "y": 0.5}),
            json!({"action": "click", "x": 1001, "y": 0.5}),
            json!({"action": "type", "text": ""}),
            json!({"action": "type", "text": "a".repeat(401)}),
            json!({"action": "type", "text": "bad\nline"}),
            json!({"action": "type", "text": "bidi\u{202e}spoof"}),
            json!({"action": "key", "key": "cmd+opt+esc"}),
            json!({"action": "key", "key": "cmd+q"}),
            json!({"action": "scroll", "direction": "diagonal"}),
            json!({"action": "scroll", "direction": "up", "amount": 11}),
            json!({"action": "scroll", "direction": "up", "x": 0.5}),
            json!({"action": "open_app", "app": "../bad"}),
            json!({"action": "open_app", "app": "App;rm -rf /"}),
        ] {
            assert!(parse_skydive_act(&bad).is_err(), "expected err for {bad}");
        }
    }
}
