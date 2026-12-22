//! Server-side signaling. An interaction is scoped to a single local voice
//! session. Neither transport shares credentials or the interaction id.
mod socket;
use super::{instructions, Voice};
use crate::{engine::Runtime, settings::request, tools};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};

const ENDPOINT: &str = "https://generativelanguage.googleapis.com/v1beta/interactions";
const LABEL: &str = "Gemini Live Duplex";
pub(super) struct Interaction {
    provider_id: String,
    exchange: tokio::sync::Mutex<()>,
    pipe: std::sync::OnceLock<socket::Pipe>,
}

fn configuration(voice: &str) -> Value {
    let functions: Vec<_> = (0..tools::TOOLS.len())
        .map(|index| {
            let mut tool = tools::gemini_function(index);
            tool["type"] = json!("function");
            tool["parameters"]["type"] = json!("object");
            for prop in tool["parameters"]["properties"]
                .as_object_mut()
                .unwrap()
                .values_mut()
            {
                let kind = prop["type"]
                    .as_str()
                    .unwrap_or("STRING")
                    .to_ascii_lowercase();
                prop["type"] = json!(kind);
            }
            tool
        })
        .collect();
    json!({
        "model": "gemini-live-duplex-1",
        "store": false,
        "system_instruction": instructions(false),
        "generation_config": {"thinking_level":"medium","speech_config":[{"voice":voice}]},
        "tools":functions
    })
}
fn id_allowed(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 512
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}
fn audio_only(sdp: &str) -> bool {
    if sdp.len() > 65536
        || !sdp.is_ascii()
        || sdp.contains('\0')
        || sdp.lines().next() != Some("v=0")
    {
        return false;
    }
    let mut audio = 0;
    let mut data = 0;
    for line in sdp.lines() {
        if line.contains('\r') {
            return false;
        }
        if let Some(media) = line.strip_prefix("m=") {
            match media.split_ascii_whitespace().next() {
                Some("audio") => audio += 1,
                Some("application") if media.contains("webrtc-datachannel") => data += 1,
                _ => return false,
            }
        }
    }
    audio == 1 && data == 1
}
async fn post(rt: &Runtime, url: &str, body: Value) -> Result<Value> {
    let keys = rt.secrets();
    request(
        rt.http
            .post(url)
            .header("x-goog-api-key", keys.need("google")?)
            .timeout(Duration::from_secs(14))
            .json(&body),
        LABEL,
    )
    .await
}
impl Interaction {
    pub(super) async fn create(rt: &Runtime, voice: &str) -> Result<Self> {
        let info = post(rt, ENDPOINT, configuration(voice)).await?;
        let id = info["id"]
            .as_str()
            .filter(|s| id_allowed(s))
            .context("Invalid voice interaction")?;
        Ok(Self {
            provider_id: id.to_owned(),
            exchange: tokio::sync::Mutex::new(()),
            pipe: std::sync::OnceLock::new(),
        })
    }
}
impl Voice {
    pub async fn answer(&self, rt: &Runtime, id: &str, sdp: &str) -> Result<Value> {
        ensure!(audio_only(sdp), "Expected an audio-only voice offer");
        let (interaction, life) = {
            let state = self.call.lock().unwrap();
            let call = state
                .as_ref()
                .filter(|c| c.id == id)
                .context("Voice session ended")?;
            (
                call.rtc
                    .clone()
                    .context("This session does not use WebRTC")?,
                call.life.clone(),
            )
        };
        let _exchange = interaction
            .exchange
            .try_lock()
            .context("Voice is already connecting")?;
        ensure!(interaction.pipe.get().is_none(), "Audio already connected");
        let url = format!("{ENDPOINT}/{}:webrtc", interaction.provider_id);
        let reply = tokio::select! {biased;
            _=life.cancelled()=>bail!("Call was cancelled"),
            data=post(rt,&url,json!({"offer_sdp":sdp}))=>data?
        };
        let answer = reply["answer_sdp"]
            .as_str()
            .filter(|s| audio_only(s))
            .context("Invalid voice answer")?;
        let mut state = self.call.lock().unwrap();
        let call = state
            .as_mut()
            .filter(|c| c.id == id && c.rtc.as_ref().is_some_and(|r| Arc::ptr_eq(r, &interaction)))
            .context("Call was cancelled")?;
        call.ready = true;
        Ok(json!({"sdp":answer}))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_an_audio_track_and_event_channel_are_accepted() {
        let sdp="v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n";
        assert!(audio_only(sdp));
        for bad in [
            sdp.replace("audio", "video"),
            sdp.replace("webrtc-datachannel", "bogus"),
            format!("{sdp}m=video 9 UDP/TLS/RTP/SAVPF 96\r\n"),
            format!("{sdp}m=audio 9 UDP/TLS/RTP/SAVPF 111\r\n"),
            format!("{sdp}a=x\rm=video 9\n"),
            format!("{sdp}{}", "a".repeat(65536)),
        ] {
            assert!(!audio_only(&bad));
        }
        assert!(id_allowed("rqt-2x_G4"));
        for id in ["", "../models", "a?x", "data#", "//", "a:b", "a b"] {
            assert!(!id_allowed(id));
        }
    }
    #[test]
    fn live_tools_match_public_contract_and_never_include_ui_commands() {
        let config = configuration("Aoede");
        assert_eq!(config["store"], false);
        assert_eq!(config["model"], "gemini-live-duplex-1");
        assert_eq!(config["generation_config"]["thinking_level"], "medium");
        let sys = config["system_instruction"].as_str().unwrap();
        assert!(
            sys.len() <= 2600,
            "duplex system instruction should stay concise (got {} chars)",
            sys.len()
        );
        for phrase in [
            "skydive_act",
            "camera_on",
            "camera_off",
            "screen_on",
            "screen_off",
            "point_on_screen",
            "real Mac screen",
            "persist: true",
            "clear: true",
            "draw",
            "run_desktop_task",
            "function_result",
            "named website or browser service",
            "pass names exactly as heard, even if misspelled",
            "research_with_firecrawl for unqualified web research",
            "Opening several links, results, or headlines means the current page unless another site is named",
            "adjusting the current Studio image, not generating a new one",
            "Your screen means the display with the Hover widget",
            "relative dates as spoken unless asked to calculate a date",
            "verified desktop changes in-call",
            "Continue through short acknowledgements",
            "Hover handles explicit requests to change its speaking voice locally. Wait for it to reconnect without calling a tool.",
        ] {
            assert!(
                sys.contains(phrase),
                "duplex system instruction missing required phrase: {phrase}"
            );
        }
        let funcs = config["tools"].as_array().unwrap();
        assert_eq!(funcs.len(), tools::TOOLS.len());
        for (tool, (name, _, _)) in funcs.iter().zip(tools::TOOLS) {
            assert_eq!(tool["name"], name);
            assert_eq!(tool["type"], "function");
            assert!(tool.get("behavior").is_none());
            assert_eq!(tool["parameters"]["type"], "object");
            assert!(!name.starts_with("control_"));
            assert_ne!(name, "approve");
            for (key, prop) in tool["parameters"]["properties"].as_object().unwrap() {
                assert!(
                    prop["description"].as_str().is_some_and(|d| !d.is_empty()),
                    "missing duplex description for {name}.{key}"
                );
            }
            if name == "point_on_screen" {
                assert_eq!(tool["parameters"]["properties"]["x"]["type"], "number");
                assert_eq!(tool["parameters"]["properties"]["y"]["type"], "number");
                assert_eq!(tool["parameters"]["properties"]["style"]["type"], "string");
                assert_eq!(
                    tool["parameters"]["properties"]["persist"]["type"],
                    "boolean"
                );
                assert_eq!(tool["parameters"]["properties"]["clear"]["type"], "boolean");
            }
            if name == "skydive_act" {
                assert_eq!(tool["parameters"]["properties"]["action"]["type"], "string");
                assert_eq!(tool["parameters"]["properties"]["x"]["type"], "number");
                assert_eq!(tool["parameters"]["properties"]["y"]["type"], "number");
                assert_eq!(tool["parameters"]["properties"]["amount"]["type"], "number");
            }
        }
    }
}
