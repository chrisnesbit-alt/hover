//! Shared tool names and schemas. Every caller is checked at invocation as well
//! as discovery. No transport can opt itself into another origin's permissions.
use crate::{
    engine::{Chat, Runtime},
    model::{short, Origin},
};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::sync::Mutex;
use uuid::Uuid;

pub const TOOLS:[(&str,&str,&str);7]=[
    ("run_desktop_task","Carry out a desktop action or follow-up, including opening, closing, or quitting apps and windows, browsing, clicking, typing, and workflows. Preserve the speaker's goal, constraints, and references.","goal"),
    ("research_with_firecrawl","Search public web pages, scrape a URL, or build a dataset.","query_or_url"),
    ("inspect_screen","Answer a question about the active window or display layout without taking an action. Preserve the requested display.","question"),
    ("recall_memory","Find a fact the user explicitly asks to recall from local memory.","query"),
    ("save_memory","Save a short non-sensitive fact when explicitly asked.","fact"),
    ("pause_or_stop_agent","Immediately stop a desktop run. Use on any request to stop, pause or cancel.",""),
    (
        "point_on_screen",
        "Draw a visible circle, box, highlight, or pointer arrow directly on the user's screen overlay without moving the cursor. Always call this tool whenever asked to draw around, circle, box, outline, highlight, show, or point to anything on screen.",
        "",
    )
];
pub const OVERLAY_ANNOTATE_TTL_MS: u64 = 5500;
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
            "description": "Horizontal center of the target on screen (0.0 left to 1.0 right, or 0 to 1000 normalized units)."
        });
        props["y"] = json!({
            "type": "number",
            "minimum": 0.0,
            "maximum": 1.0,
            "description": "Vertical center of the target on screen (0.0 top to 1.0 bottom, or 0 to 1000 normalized units)."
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
        required.push("x");
        required.push("y");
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
struct PointAnnotation<'a> {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    label: &'a str,
    style: &'a str,
    ttl_ms: u64,
}

const DEFAULT_POINT_WIDTH: f64 = 0.12;
const DEFAULT_POINT_HEIGHT: f64 = 0.10;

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

fn parse_point_on_screen<'a>(args: &'a Value) -> Result<PointAnnotation<'a>> {
    let obj = args.as_object().context("Expected an argument object")?;
    let raw_x = raw_coord(obj.get("x").context("Invalid tool input")?)?;
    let raw_y = raw_coord(obj.get("y").context("Invalid tool input")?)?;
    let thousand_scale = raw_x > 1.0 || raw_y > 1.0;
    let x = if thousand_scale { raw_x / 1000.0 } else { raw_x };
    let y = if thousand_scale { raw_y / 1000.0 } else { raw_y };
    let raw_w = match obj.get("w") {
        Some(v) if !v.is_null() => Some(raw_coord(v)?),
        _ => None,
    };
    let raw_h = match obj.get("h") {
        Some(v) if !v.is_null() => Some(raw_coord(v)?),
        _ => None,
    };
    let size_thousand_scale = thousand_scale
        || raw_w.is_some_and(|v| v > 1.0)
        || raw_h.is_some_and(|v| v > 1.0);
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
                s.chars().count() <= 120
                    && s.len() <= 480
                    && !s.chars().any(|c| c.is_control())
            })
            .context("Invalid tool input")?,
        _ => "",
    };
    Ok(PointAnnotation {
        x,
        y,
        w,
        h,
        label,
        style,
        ttl_ms: OVERLAY_ANNOTATE_TTL_MS,
    })
}

pub fn argument<'a>(name: &str, args: &'a Value) -> Result<&'a str> {
    if name == "point_on_screen" {
        return Ok(parse_point_on_screen(args)?.label);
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
        "run_desktop_task" => match chat {
            Some(chat) => rt.voice_desktop(input, chat).await?,
            None => {
                rt.run(Uuid::new_v4().to_string(), input.into(), Origin::Voice)
                    .await?
            }
        },
        "point_on_screen" => {
            let ann = parse_point_on_screen(&args)?;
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
                }),
            );
            json!({"shown": true, "label": label})
        }
        _ => bail!("Unsupported tool"),
    };
    // A speech model needs a short answer and the outcome. Keep the full
    // listing URLs, source markdown and data tables in the two local views.
    Ok(spoken_result(
        voice_evidence(input, result),
        &rt.secrets().redactor,
    ))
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
        assert_eq!(fish["parameters"]["required"], json!(["x", "y"]));
        assert_eq!(fish["parameters"]["properties"]["x"]["type"], "number");
        assert_eq!(fish["parameters"]["properties"]["style"]["enum"], json!(["circle", "arrow", "box"]));

        let gem = gemini_function(index);
        assert_eq!(gem["parameters"]["properties"]["x"]["type"], "NUMBER");
        assert_eq!(gem["parameters"]["properties"]["y"]["type"], "NUMBER");
        assert_eq!(gem["parameters"]["properties"]["w"]["type"], "NUMBER");
        assert_eq!(gem["parameters"]["properties"]["h"]["type"], "NUMBER");
        assert_eq!(gem["parameters"]["properties"]["label"]["type"], "STRING");
        assert_eq!(gem["parameters"]["properties"]["style"]["type"], "STRING");
        for key in ["x", "y", "w", "h", "label", "style"] {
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
        let ann = parse_point_on_screen(&thousand).unwrap();
        assert_eq!(ann.x, 0.5);
        assert_eq!(ann.y, 0.25);
        assert!((ann.w - 0.12).abs() < 1e-9);
        assert!((ann.h - 0.08).abs() < 1e-9);
        assert_eq!(ann.style, "box");
        assert_eq!(ann.label, "Header");

        let ring_args = json!({"x": "0.5", "y": "0.5", "style": "ring"});
        let defaulted = parse_point_on_screen(&ring_args).unwrap();
        assert_eq!(defaulted.style, "circle");
        assert_eq!(defaulted.w, DEFAULT_POINT_WIDTH);
        assert_eq!(defaulted.h, DEFAULT_POINT_HEIGHT);

        let fallback_args = json!({"x": 0.5, "y": 0.5, "style": "star"});
        let fallback_style = parse_point_on_screen(&fallback_args).unwrap();
        assert_eq!(fallback_style.style, "circle");

        for bad in [
            json!({"x": -0.01, "y": 0.5}),
            json!({"x": 0.5, "y": 1000.1}),
            json!({"x": 0.5}),
            json!({"x": "not-a-number", "y": 0.5}),
            json!({"x": 0.5, "y": 0.5, "w": 1001}),
            json!({"x": 0.5, "y": 0.5, "h": -1}),
            json!({"x": 0.5, "y": 0.5, "style": 42}),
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
}
