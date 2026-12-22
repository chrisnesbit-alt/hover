use super::*;
use std::{collections::BTreeSet, sync::LazyLock};

// Accept only a literal title and an explicit browser. Never derive a close
// target from page text, a planner rewrite, or a saved workflow.
pub(super) fn named_tab(said: &str) -> Option<&str> {
    if !cfg!(target_os = "macos") || said.chars().any(char::is_control) {
        return None;
    }
    static REQUEST: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"(?i)^(?:please |can you |could you |would you )?(?:please )?",
            r"(?:close (?:the )?(.{1,160}) tab (?:in|on) (?:google )?chrome|",
            r"in (?:google )?chrome,? close (?:the )?(.{1,160}) tab)(?: please)?[.!?]?$"
        ))
        .unwrap()
    });
    let caps = REQUEST.captures(said.trim())?;
    let title = caps.get(1).or_else(|| caps.get(2))?.as_str().trim();
    if title.is_empty()
        || matches!(
            title.to_ascii_lowercase().as_str(),
            "active"
                | "current"
                | "this"
                | "that"
                | "last"
                | "first"
                | "next"
                | "other"
                | "selected"
                | "pinned"
        )
    {
        return None;
    }
    Some(title)
}

impl Run<'_> {
    pub(super) async fn close_chrome_tab(&mut self, c: &Session<'_>, title: &str) -> Result<Value> {
        ensure!(
            self.origin != Origin::Mcp,
            "Use Hover directly to close a named Chrome tab."
        );
        ensure!(
            c.p.screen,
            "Turn on Read the active window to identify the tab"
        );
        ensure!(
            self.mode != Mode::Background,
            "Choose a desktop mode to close tabs"
        );
        ensure!(
            std::env::var_os("REFLEXDESK_TARGET_PID").is_none(),
            "This session is limited to the selected application"
        );
        ensure!(
            !guard::injected(title)
                && !guard::private_window(&WindowInfo {
                    title: title.into(),
                    ..Default::default()
                }),
            "Protected tab title"
        );
        self.via = "Direct · Chrome tab".into();
        self.step = 1;
        let proposal = c.k.redactor.display(&format!("Close Chrome tab “{title}”"));
        if !self.mode.drives_desktop() {
            return Ok(
                json!({"message":format!("Preview · {proposal}"),"proposed":proposal,"needs_drive":self.mode==Mode::DryRun}),
            );
        }
        let engine = self.engine;
        engine.device.require_control()?;
        engine.event(
            "desktop",
            json!({"req_id":self.id,"mode":self.mode,"activity":"Checking Chrome tabs"}),
        );
        self.log("routing", &proposal, "", None, None, None)?;
        let mut frame = self.agent_observation(false, None).await?;
        let window = frame.window.clone();
        ensure!(
            window.app == "Google Chrome",
            "Bring the Chrome window with the named tab to the front."
        );
        let dev = engine.device.clone();
        let pinned = window.clone();
        let name = title.to_owned();
        let target =
            tokio::task::spawn_blocking(move || dev.chrome_close_target(&pinned, &name)).await??;
        let original: BTreeSet<_> = target.ids.iter().copied().collect();
        let mut remaining = original.clone();
        ensure!(
            original.len() > 1
                && original.len() == target.ids.len()
                && !original.contains(&0)
                && remaining.remove(&target.tab)
                && target.rect.valid()
                && window.bounds.contains(target.rect.center()),
            "Could not verify the Chrome tab and its Close button."
        );
        let step = Step::new(format!("Close the {title} tab in Chrome"));
        let pick = agent::window_pick("chrome_close");
        frame.targets.push(Target {
            id: pick.choice.clone(),
            label: "Close".into(),
            context: title.into(),
            role: "AXButton".into(),
            rect: target.rect,
            ..Default::default()
        });
        let deadline = match guard::judge(&frame, &step, &pick, self.mode, self.origin, false) {
            Verdict::Allow => None,
            Verdict::Confirm(reason) => {
                self.log("review", &proposal, &reason, None, None, Some(target.rect))?;
                Some(
                    self.review(Review {
                        nonce: Uuid::new_v4().to_string(),
                        req_id: self.id.clone(),
                        label: proposal,
                        context: "Google Chrome".into(),
                        reason,
                        details: "Close one tab. Unsaved work may be lost.".into(),
                        probability: 0.,
                        rect: target.rect,
                        expires: review_expiry(),
                    })
                    .await?,
                )
            }
            Verdict::Block(reason) => bail!("{reason}"),
            _ => bail!("Could not validate the Chrome tab."),
        };
        let action = Action::resolve(&frame, &step, &pick)?;
        self.before_input(&window, &action, deadline, |latest| {
            ensure!(
                latest.window == window,
                "Chrome window changed before closing. No input sent."
            );
            Ok(())
        })
        .await?;
        let (dev, lock, ticket) = (engine.device.clone(), engine.lock.clone(), self.ticket);
        let pinned = window.clone();
        let name = title.to_owned();
        tokio::task::spawn_blocking(move || {
            dev.press_chrome_close(&pinned, &name, &target, &lock, ticket)
        })
        .await??;

        // Only observe after the single press. A dialog or delayed result must
        // never turn into another press, even for a second tab with this title.
        let start = Instant::now();
        for at in [0, 30, 90, 200, 400, 700, 1100] {
            tokio::time::sleep(Duration::from_millis(at).saturating_sub(start.elapsed())).await;
            self.ready().await?;
            let dev = engine.device.clone();
            let pinned = window.clone();
            let now =
                tokio::task::spawn_blocking(move || post_tabs::tab_snapshot(dev.as_ref(), &pinned))
                    .await??;
            if now == remaining {
                let answer = "Closed the named Chrome tab.";
                self.log(
                    "verified",
                    answer,
                    "Verified all other tab identities",
                    None,
                    None,
                    None,
                )?;
                return Ok(json!({"answer":answer,"closed":1,"verified":true}));
            }
            ensure!(
                now == original,
                "Chrome tabs changed unexpectedly. Check the tab strip."
            );
        }
        bail!("Chrome did not verify the tab closure. Check for an unsaved-changes dialog.")
    }
}
