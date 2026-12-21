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
    ("run_desktop_task","Carry out a desktop action or follow-up. Preserve the speaker's goal, constraints and references.","goal"),
    ("research_with_firecrawl","Search public web pages, scrape a URL, or build a dataset.","query_or_url"),
    ("inspect_screen","Answer a question about the active window or display layout without taking an action. Preserve the requested display.","question"),
    ("recall_memory","Find a fact the user explicitly asks to recall from local memory.","query"),
    ("save_memory","Save a short non-sensitive fact when explicitly asked.","fact"),
    ("pause_or_stop_agent","Immediately stop a desktop run. Use on any request to stop, pause or cancel.",""),
    ("point_on_screen","Visually highlight, circle, box, or point to an item on the user's screen using normalized 0.0 to 1.0 coordinates without moving the cursor.","")
];
pub const OVERLAY_ANNOTATE_TTL_MS: u64 = 5500;
pub fn fish_tool(index: usize) -> Value {
    let (name, description, arg) = TOOLS[index];
    let mut props = json!({});
    let mut required = Vec::new();
    if !arg.is_empty() {
        props[arg] = json!({"type":"string","minLength":1,"maxLength":1600});
        required.push(arg);
    }
    if name == "research_with_firecrawl" {
        props["mode"] = json!({"type":"string","enum":["search","scrape","dataset"]})
    }
    if name == "point_on_screen" {
        props["x"] = json!({"type":"number","minimum":0.0,"maximum":1.0});
        props["y"] = json!({"type":"number","minimum":0.0,"maximum":1.0});
        props["w"] = json!({"type":"number","minimum":0.0,"maximum":1.0});
        props["h"] = json!({"type":"number","minimum":0.0,"maximum":1.0});
        props["label"] = json!({"type":"string","minLength":1,"maxLength":120});
        props["style"] = json!({"type":"string","enum":["circle","arrow","box"]});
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
            .retain(|k, _| k == "type" || k == "enum");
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

fn normalized_coord(value: &Value) -> Result<f64> {
    let n = value.as_f64().context("Invalid tool input")?;
    ensure!(n.is_finite() && (0.0..=1.0).contains(&n), "Invalid tool input");
    Ok(n)
}

fn parse_point_on_screen<'a>(args: &'a Value) -> Result<PointAnnotation<'a>> {
    let obj = args.as_object().context("Expected an argument object")?;
    ensure!(
        obj.keys()
            .all(|k| matches!(k.as_str(), "x" | "y" | "w" | "h" | "label" | "style")),
        "Unexpected tool argument"
    );
    let x = normalized_coord(obj.get("x").context("Invalid tool input")?)?;
    let y = normalized_coord(obj.get("y").context("Invalid tool input")?)?;
    let w = match obj.get("w") {
        Some(v) if !v.is_null() => normalized_coord(v)?,
        _ => 0.0,
    };
    let h = match obj.get("h") {
        Some(v) if !v.is_null() => normalized_coord(v)?,
        _ => 0.0,
    };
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
    let style = match obj.get("style") {
        Some(v) if !v.is_null() => {
            let s = v.as_str().context("Invalid tool input")?;
            ensure!(matches!(s, "circle" | "arrow" | "box"), "Invalid tool input");
            s
        }
        _ => "circle",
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
        for bad in [
            json!({"x": -0.01, "y": 0.5}),
            json!({"x": 0.5, "y": 1.01}),
            json!({"x": 0.5}),
            json!({"x": "0.5", "y": 0.5}),
            json!({"x": 0.5, "y": 0.5, "w": 1.2}),
            json!({"x": 0.5, "y": 0.5, "style": "star"}),
            json!({"x": 0.5, "y": 0.5, "extra": true}),
            json!({"x": 0.5, "y": 0.5, "label": "bad\nline"}),
        ] {
            assert!(argument("point_on_screen", &bad).is_err(), "{bad}");
        }
    }
}
