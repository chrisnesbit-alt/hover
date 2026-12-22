use super::*;
use crate::{navigation, platform::Display};
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TargetDisplay {
    Widget,
    Main,
    Secondary,
    Other,
    Exact(u32),
}

fn qualifier(input: &str) -> Option<(TargetDisplay, std::ops::Range<usize>)> {
    static WORDS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:(?:on|to|onto|from) )?(?<which>your|hover'?s|(?:the )?(?:main|primary|other|secondary|side|second)) (?:screen|display|monitor)\b").unwrap()
    });
    let captures = WORDS.captures(input)?;
    let target = match captures
        .name("which")?
        .as_str()
        .to_ascii_lowercase()
        .as_str()
    {
        "your" | "hovers" | "hover's" => TargetDisplay::Widget,
        "main" | "the main" | "primary" | "the primary" => TargetDisplay::Main,
        "secondary" | "the secondary" | "second" | "the second" => TargetDisplay::Secondary,
        _ => TargetDisplay::Other,
    };
    Some((target, captures.get(0)?.range()))
}

fn starts_question(input: &str) -> bool {
    let q = navigation::without_prefix(input).to_ascii_lowercase();
    [
        "what",
        "where",
        "which",
        "how many",
        "read",
        "describe",
        "summarize",
        "summarise",
        "tell me",
    ]
    .into_iter()
    .any(|prefix| q.starts_with(prefix))
        && ![" and click ", " and open ", " then ", " and type "]
            .into_iter()
            .any(|s| q.contains(s))
}

pub(super) fn inventory_question(input: &str) -> bool {
    let q = input.to_ascii_lowercase();
    starts_question(&q)
        && [
            "each screen",
            "each display",
            "each monitor",
            "both screens",
            "both displays",
            "which screen are you on",
            "which display are you on",
            "which monitor are you on",
            "how many screens",
            "how many displays",
        ]
        .into_iter()
        .any(|s| q.contains(s))
}

pub(super) fn screen_question(input: &str) -> bool {
    inventory_question(input) || starts_question(input) && qualifier(input).is_some()
}

pub(super) fn read_target(input: &str) -> Option<TargetDisplay> {
    qualifier(input).map(|(target, _)| target)
}

pub(super) fn extract_source(input: &str) -> (String, Option<TargetDisplay>) {
    if let Some((target, range)) = qualifier(input) {
        let suffix = input[range.end..].trim_start();
        // Transcripts sometimes repeat the noun as in "the other screen display".
        let suffix = suffix
            .strip_prefix("display")
            .filter(|rest| rest.is_empty() || rest.starts_with(|c: char| !c.is_alphanumeric()))
            .unwrap_or(suffix);
        return (
            format!("{} {suffix}", input[..range.start].trim_end()),
            Some(target),
        );
    }
    (input.to_owned(), None)
}

pub(super) fn source_correction(input: &str) -> Option<TargetDisplay> {
    let input = input.trim();
    let last = input
        .rsplit_once(',')
        .filter(|(fillers, _)| {
            fillers.split(',').all(|f| {
                matches!(
                    f.trim().to_ascii_lowercase().as_str(),
                    "no" | "dude"
                        | "like"
                        | "please"
                        | "it's"
                        | "it's on the"
                        | "it’s"
                        | "it’s on the"
                )
            })
        })
        .map_or(input, |(_, last)| last.trim());
    // A bare "the other one" answers "which display?" when one was asked.
    if matches!(
        last.trim_end_matches(['.', '!', '?'])
            .to_ascii_lowercase()
            .as_str(),
        "the other one" | "other one" | "the other" | "not this one" | "not that one"
    ) {
        return Some(TargetDisplay::Other);
    }
    let (remaining, target) = extract_source(last);
    let remaining = remaining
        .trim()
        .trim_end_matches(['.', '!', '?'])
        .trim()
        .to_ascii_lowercase();
    matches!(
        remaining.as_str(),
        "" | "it's" | "it’s" | "it is" | "look" | "use" | "check" | "try" | "i meant" | "no,"
    )
    .then_some(target)
    .flatten()
}

pub(super) fn open_target(input: &str) -> Result<Option<(TargetDisplay, navigation::Navigation)>> {
    let Some((target, range)) = qualifier(input) else {
        return Ok(None);
    };
    let before = input[..range.start].trim_matches(|c: char| c.is_whitespace() || c == ',');
    let after = input[range.end..].trim_matches(|c: char| c.is_whitespace() || c == ',');
    let words = format!("{before} {after}");
    let words = navigation::without_prefix(words.trim());
    let lower = words.to_ascii_lowercase();
    let open = if lower.starts_with("pull up ") {
        format!("Open {}", &words[8..])
    } else if lower.starts_with("pull ") && lower.trim_end_matches(['.', '!']).ends_with(" up") {
        format!(
            "Open {}",
            words.trim_end_matches(['.', '!'])[5..].trim_end_matches(" up")
        )
    } else {
        words.into_owned()
    };
    // Only an open request is placed on a display here. "Click Save on the
    // other screen" names a display but is ordinary work for the planner.
    let wants_open = [
        "open ", "launch ", "show ", "start ", "go to ", "visit ", "put ", "move ",
    ]
    .iter()
    .any(|verb| open.to_ascii_lowercase().starts_with(verb));
    let destination =
        navigation::parse(&open).filter(|nav| nav.compare.is_none() && nav.video.is_none());
    match destination {
        Some(destination) => Ok(Some((target, destination))),
        None if wants_open => {
            anyhow::bail!("Name the app or page you want opened on that display")
        }
        None => Ok(None),
    }
}

pub(super) fn select(displays: &[Display], target: TargetDisplay) -> Result<&Display> {
    select_relative(displays, target, None)
}

pub(super) fn select_relative(
    displays: &[Display],
    target: TargetDisplay,
    reference: Option<u32>,
) -> Result<&Display> {
    match target {
        TargetDisplay::Exact(id) => displays
            .iter()
            .find(|d| d.id == id)
            .context("The selected display is no longer available"),
        TargetDisplay::Main => displays
            .iter()
            .find(|d| d.primary)
            .context("The main display is unavailable"),
        TargetDisplay::Widget => displays
            .iter()
            .find(|d| d.widget)
            .context("Show Hover’s widget to choose its display"),
        TargetDisplay::Secondary => {
            let mut secondary = displays.iter().filter(|d| !d.primary);
            let display = secondary
                .next()
                .context("The secondary display is unavailable")?;
            ensure!(
                secondary.next().is_none(),
                "Choose which secondary display to use"
            );
            Ok(display)
        }
        TargetDisplay::Other => {
            ensure!(
                displays.len() == 2,
                "The other screen requires exactly two active displays"
            );
            let reference = match reference {
                Some(id) if displays.iter().any(|d| d.id == id) => id,
                Some(_) => bail!("The display Hover was using has disconnected"),
                None => select(displays, TargetDisplay::Widget)?.id,
            };
            displays
                .iter()
                .find(|d| d.id != reference)
                .context("The other display is unavailable")
        }
    }
}

pub(super) fn describe(displays: &[Display], redactor: &guard::Redactor) -> String {
    let mut lines = Vec::new();
    for display in displays {
        let role = match (display.primary, display.widget) {
            (true, true) => "main display and Hover’s screen",
            (true, false) => "main display",
            (false, true) => "Hover’s screen",
            (false, false) => "secondary display",
        };
        let mut apps = Vec::new();
        for win in display.windows.iter().filter(|w| !guard::private_window(w)) {
            let app = redactor.display(&short(&win.app, 48));
            if !app.is_empty() && !apps.contains(&app) {
                apps.push(app);
            }
            if apps.len() == 3 {
                break;
            }
        }
        let visible = if apps.is_empty() {
            "no readable app window".into()
        } else {
            apps.join(", ")
        };
        lines.push(format!(
            "{} ({role}): {visible}.",
            redactor.display(&short(&display.name, 60))
        ));
    }
    lines.join("\n")
}

#[derive(Debug, PartialEq, Eq)]
enum WindowProcedure {
    Tile(&'static str, Option<TargetDisplay>),
    Hide(String),
    Close(String),
}

fn resolve_close_app(raw: &str) -> Option<String> {
    let mut target = raw.trim();
    for prefix in ["the ", "my "] {
        if let Some(stripped) = target.strip_prefix(prefix) {
            target = stripped.trim();
            break;
        }
    }
    for suffix in [" application", " app", " window"] {
        if let Some(stripped) = target.strip_suffix(suffix) {
            target = stripped.trim();
            break;
        }
    }
    if target.is_empty()
        || matches!(
            target,
            "this" | "that" | "it" | "window" | "windows" | "tab" | "tabs" | "app" | "application"
        )
    {
        return None;
    }
    if matches!(target, "system settings" | "system preferences") {
        return Some("System Settings".into());
    }
    navigation::installed_application(target)
}

fn is_contextual_close_target(raw: &str) -> bool {
    let cleaned = raw
        .trim()
        .trim_end_matches(['.', '!', '?'])
        .trim()
        .to_ascii_lowercase();
    matches!(
        cleaned.as_str(),
        "it" | "that"
            | "this"
            | "window"
            | "the window"
            | "this window"
            | "that window"
            | "app"
            | "the app"
            | "this app"
            | "that app"
            | "application"
            | "the application"
            | "last"
            | "the last app"
            | "the last window"
    )
}

fn infer_opened_app_from_turn(turn: &Value) -> Option<String> {
    if turn["closed_app"] == true {
        return None;
    }
    if let Some(app) = turn["app"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(app.to_owned());
    }
    let kind = turn["kind"].as_str().unwrap_or("");
    if !matches!(kind, "verified_action" | "opened_app") {
        return None;
    }
    let reply = turn["reply"].as_str().unwrap_or("").trim();
    if reply.starts_with("Closed ") || reply.ends_with(" is not open.") {
        return None;
    }
    if let Some(app) = reply.strip_suffix(" is in front.") {
        let app = app.trim();
        if !app.is_empty() && !app.contains("://") && !app.contains('\n') {
            return Some(app.to_owned());
        }
    }
    if let Some(rest) = reply
        .strip_prefix("Opened ")
        .and_then(|s| s.strip_suffix('.'))
    {
        if !rest.contains(" in ") && !rest.starts_with(|c: char| c.is_ascii_digit()) {
            let candidate = rest.split(" on ").next().unwrap_or(rest).trim();
            if !candidate.is_empty() && !candidate.contains("://") {
                return Some(candidate.to_owned());
            }
        }
    }
    if let Some(req) = turn["request"].as_str() {
        if let Some(nav) = navigation::parse(req) {
            if let navigation::Destination::App(app) = nav.destination {
                return Some(app);
            }
        }
    }
    None
}

impl Chat {
    pub(crate) fn remember_opened_app(&mut self, app: &str) {
        let app = app.trim();
        if app.is_empty() {
            return;
        }
        if self.turns.len() == 4 {
            self.turns.pop_front();
        }
        self.turns.push_back(json!({
            "request": format!("open {app}"),
            "reply": format!("{app} is in front."),
            "kind": "opened_app",
            "app": app,
        }));
    }

    pub(crate) fn tag_latest_opened_app(&mut self, app: &str) {
        let app = app.trim();
        if app.is_empty() {
            return;
        }
        if let Some(last) = self.turns.back_mut().and_then(Value::as_object_mut) {
            if last.get("closed_app").and_then(Value::as_bool) != Some(true) {
                last.insert("app".into(), json!(app));
                return;
            }
        }
        self.remember_opened_app(app);
    }

    pub(crate) fn clear_opened_app(&mut self, app: &str) {
        let app = app.trim();
        if app.is_empty() {
            return;
        }
        for turn in self.turns.iter_mut() {
            let matches_app = turn["app"]
                .as_str()
                .is_some_and(|a| a.eq_ignore_ascii_case(app))
                || infer_opened_app_from_turn(turn).is_some_and(|a| a.eq_ignore_ascii_case(app));
            if matches_app {
                if let Some(obj) = turn.as_object_mut() {
                    obj.insert("closed_app".into(), json!(true));
                }
            }
        }
    }

    pub(crate) fn last_opened_app(&self) -> Option<String> {
        for turn in self.turns.iter().rev() {
            if let Some(app) = infer_opened_app_from_turn(turn) {
                return Some(app);
            }
        }
        None
    }
}

impl Runtime {
    pub(crate) fn remember_opened_app(&self, app: &str) {
        self.chat.lock().unwrap().remember_opened_app(app);
    }

    pub(crate) fn clear_opened_app(&self, app: &str) {
        self.chat.lock().unwrap().clear_opened_app(app);
    }

    pub(crate) fn last_opened_app(&self) -> Option<String> {
        self.chat.lock().unwrap().last_opened_app()
    }
}

pub(super) fn is_window_procedure(input: &str) -> bool {
    parse_window_procedure(input).is_some()
}
fn parse_window_procedure(input: &str) -> Option<WindowProcedure> {
    parse_window_procedure_with_hint(input, None)
}
fn parse_window_procedure_with_hint(
    input: &str,
    last_opened_app: Option<&str>,
) -> Option<WindowProcedure> {
    let q = crate::controls::command(input).to_ascii_lowercase();
    let core = crate::utterance::tail(&q);
    if let Some(rest) = core.strip_prefix("hide ") {
        let app = navigation::installed_application(rest.trim())?;
        return Some(WindowProcedure::Hide(app));
    }
    for verb in [
        "close out of ",
        "close out ",
        "close down ",
        "close ",
        "quit ",
    ] {
        if let Some(rest) = core.strip_prefix(verb) {
            if let Some(app) = resolve_close_app(rest) {
                return Some(WindowProcedure::Close(app));
            }
            if is_contextual_close_target(rest) {
                if let Some(hint) = last_opened_app.map(str::trim).filter(|s| !s.is_empty()) {
                    return Some(WindowProcedure::Close(hint.to_owned()));
                }
            }
            return None;
        }
    }
    static MAXIMIZE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:(?:maximize|expand) (?:this |the |my )?window|(?:make|get) (?:this |the |my )?window (?:as big as (?:it (?:goes|gets|can get)|possible)(?:,? like fill the whole screen)?|fill (?:the )?(?:whole |entire )?(?:screen|display)))$").unwrap()
    });
    if MAXIMIZE.is_match(crate::utterance::tail(&q)) {
        return Some(WindowProcedure::Tile("maximize", None));
    }
    // "Snap this window to the left", "put the window on the right side".
    static SIDE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:tile|snap|dock|put|move) (?:this |the |my )?(?:window )?(?:to |on |onto )?(?:the )?(left|right)(?: (?:half|side))?(?: of (?:the |my )?(?:screen|display))?$").unwrap()
    });
    if let Some(side) = SIDE.captures(crate::utterance::tail(&q)) {
        return Some(WindowProcedure::Tile(
            if &side[1] == "left" { "left" } else { "right" },
            None,
        ));
    }
    if matches!(
        q.as_str(),
        "tile left"
            | "snap left"
            | "tile window left"
            | "snap window left"
            | "snap this window left"
            | "tile this window left"
            | "move window to the left half"
            | "move window left"
            | "left half"
    ) {
        return Some(WindowProcedure::Tile("left", None));
    }
    if matches!(
        q.as_str(),
        "tile right"
            | "snap right"
            | "tile window right"
            | "snap window right"
            | "snap this window right"
            | "tile this window right"
            | "move window to the right half"
            | "move window right"
            | "right half"
    ) {
        return Some(WindowProcedure::Tile("right", None));
    }
    if matches!(
        q.as_str(),
        "maximize"
            | "maximize window"
            | "maximize this window"
            | "fill screen"
            | "fill the screen"
            | "expand window"
    ) {
        return Some(WindowProcedure::Tile("maximize", None));
    }
    if matches!(
        q.as_str(),
        "center window" | "center this window" | "center the window"
    ) {
        return Some(WindowProcedure::Tile("center", None));
    }
    if matches!(
        q.as_str(),
        "minimize" | "minimize window" | "minimize this window" | "minimize the window"
    ) {
        return Some(WindowProcedure::Tile("minimize", None));
    }
    if let Some((target, range)) = qualifier(&q) {
        let before = q[..range.start].trim();
        let after = q[range.end..].trim();
        if after.is_empty()
            && matches!(
                before,
                "move window"
                    | "move this window"
                    | "move the window"
                    | "send window"
                    | "send this window"
                    | "put this window"
            )
        {
            return Some(WindowProcedure::Tile("move_display", Some(target)));
        }
    }
    None
}

impl Run<'_> {
    pub(super) async fn window_procedure(
        &mut self,
        c: &Session<'_>,
        goal: &str,
    ) -> Result<Option<Value>> {
        let last_opened = self
            .chat
            .and_then(|chat| chat.lock().unwrap().last_opened_app());
        let Some(proc) = parse_window_procedure_with_hint(goal, last_opened.as_deref()) else {
            return Ok(None);
        };
        ensure!(
            self.mode != Mode::Background,
            "Window controls are unavailable in Background mode"
        );
        if !self.mode.drives_desktop() {
            let label = c.k.redactor.display(goal);
            self.log("preview", &label, "Window unchanged", None, None, None)?;
            return Ok(Some(
                json!({"message":format!("Preview · {label}. Window unchanged."),"proposed":label,"needs_drive":self.mode==Mode::DryRun}),
            ));
        }
        self.ready().await?;
        self.via = "Direct · Window".into();
        self.step = 1;
        let activity = match &proc {
            WindowProcedure::Close(app) => format!("Closing {app}"),
            WindowProcedure::Hide(app) => format!("Hiding {app}"),
            WindowProcedure::Tile(_, _) => "Arranging window".into(),
        };
        self.engine.event(
            "desktop",
            json!({"req_id":self.id,"mode":self.mode,"activity":activity}),
        );
        let done = match proc {
            WindowProcedure::Close(app) => {
                let proposal = format!("Close {app}");
                if !self.mode.bypasses_review(self.origin) {
                    let reason = "Confirm before closing an application";
                    let card = Review {
                        nonce: Uuid::new_v4().to_string(),
                        req_id: self.id.clone(),
                        label: proposal.clone(),
                        context: app.clone(),
                        reason: reason.into(),
                        details: format!("Quit {app}. Unsaved work may prompt to save."),
                        probability: 0.,
                        rect: Rect::default(),
                        expires: review_expiry(),
                    };
                    self.log("review", &proposal, reason, None, None, None)?;
                    self.review(card).await?;
                    self.check_drive_mode()?;
                }
                let dev = self.engine.device.clone();
                let lock = self.engine.lock.clone();
                let t = self.ticket;
                let name = app.clone();
                let closed = tokio::task::spawn_blocking(move || {
                    ensure!(lock.live(t), "Window action stopped");
                    dev.close_app(&name)
                })
                .await??;
                let done = if closed {
                    format!("Closed {app}.")
                } else {
                    format!("{app} is not open.")
                };
                if let Some(chat) = self.chat {
                    chat.lock().unwrap().clear_opened_app(&app);
                }
                self.log(
                    "complete",
                    &done,
                    "Direct window procedure",
                    None,
                    None,
                    None,
                )?;
                return Ok(Some(json!({
                    "answer": done,
                    "message": done,
                    "closed": closed,
                    "verified": true,
                })));
            }
            WindowProcedure::Hide(app) => {
                let dev = self.engine.device.clone();
                let lock = self.engine.lock.clone();
                let t = self.ticket;
                let name = app.clone();
                let ok = tokio::task::spawn_blocking(move || {
                    ensure!(lock.live(t), "Window action stopped");
                    dev.hide_app(&name)
                })
                .await??;
                ensure!(ok, "{app} is not currently running.");
                format!("Hid {app}.")
            }
            WindowProcedure::Tile(action, target_disp) => {
                let display_id = if let Some(target) = target_disp {
                    Some(self.engine.display(target).await?.id)
                } else {
                    None
                };
                let dev = self.engine.device.clone();
                let lock = self.engine.lock.clone();
                let t = self.ticket;
                tokio::task::spawn_blocking(move || {
                    ensure!(lock.live(t), "Window action stopped");
                    dev.window_action(action, display_id)
                })
                .await??
            }
        };
        self.log(
            "complete",
            &done,
            "Direct window procedure",
            None,
            None,
            None,
        )?;
        Ok(Some(json!({"answer":done,"message":done})))
    }
    pub(super) async fn open_on_display(
        &mut self,
        c: &Session<'_>,
        goal: &str,
    ) -> Result<Option<Value>> {
        let Some((target, mut destination)) = open_target(goal)? else {
            return Ok(None);
        };
        let display = self.engine.display(target).await?;
        if matches!(destination.destination, navigation::Destination::Url(_)) {
            destination.browser.get_or_insert("Google Chrome");
        }
        self.log(
            "routing",
            &c.k.redactor.display(goal),
            "Requested display",
            None,
            None,
            None,
        )?;
        self.via = "Direct · Display".into();
        self.step = 1;
        self.display = Some(display);
        self.engine.event(
            "desktop",
            json!({"req_id":self.id,"mode":self.mode,"activity":destination.activity()}),
        );
        Ok(Some(
            self.launch(c, destination, None, 0., true).await?.value,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn screen_names_refer_to_hover_and_the_system_primary_independently() {
        let screens = [
            Display {
                id: 9,
                name: "External".into(),
                primary: true,
                widget: false,
                windows: vec![],
            },
            Display {
                id: 5,
                name: "Built-in".into(),
                primary: false,
                widget: true,
                windows: vec![],
            },
        ];
        assert_eq!(select(&screens, TargetDisplay::Widget).unwrap().id, 5);
        assert_eq!(select(&screens, TargetDisplay::Main).unwrap().id, 9);
        assert_eq!(select(&screens, TargetDisplay::Other).unwrap().id, 9);
        assert_eq!(
            select_relative(&screens, TargetDisplay::Other, Some(9))
                .unwrap()
                .id,
            5
        );
        assert_eq!(
            source_correction("It's on the, it's on the other screen display."),
            Some(TargetDisplay::Other)
        );
        assert_eq!(
            source_correction("No, use the side screen"),
            Some(TargetDisplay::Other)
        );
        assert!(source_correction("Delete the notes, use the other screen").is_none());
        assert!(select(&screens[..1], TargetDisplay::Other).is_err());
        assert!(screen_question("What's on your screen?"));
        assert!(inventory_question("What apps are on each display?"));
        for goal in [
            "On your screen, pull up Calculator",
            "Pull Calculator up on your display",
        ] {
            let (display, nav) = open_target(goal).unwrap().unwrap();
            assert_eq!(display, TargetDisplay::Widget);
            assert_eq!(nav.target(), "Calculator");
        }
        assert!(open_target("On your screen, open Calculator and click History").is_err());
    }

    #[test]
    fn parse_window_procedure_handles_close_and_quit_without_hijacking_tabs() {
        for (input, expected) in [
            ("close System Settings", "System Settings"),
            ("Close System Settings window", "System Settings"),
            ("close System Settings for me please", "System Settings"),
            (
                "Can you close the System Settings window for me please?",
                "System Settings",
            ),
            ("close System Preferences", "System Settings"),
            ("quit Safari", "Safari"),
            ("quit Notes", "Notes"),
            ("close the Notes app", "Notes"),
            ("please close the Notes application right now", "Notes"),
            ("close out of Safari", "Safari"),
        ] {
            assert_eq!(
                parse_window_procedure(input),
                Some(WindowProcedure::Close(expected.into())),
                "expected Close({expected}) for: {input}"
            );
        }
        for rejected in [
            "close this tab",
            "close those tabs",
            "close the tabs you just opened",
            "close the window",
            "close this window",
            "close window",
            "close Safari tab",
            "close Safari tabs",
            "close Safari and open Notes",
            "Don't close System Settings",
            "How do I close System Settings?",
            "close it",
        ] {
            assert_eq!(
                parse_window_procedure(rejected),
                None,
                "should not parse as window procedure: {rejected}"
            );
        }
    }

    #[tokio::test]
    async fn close_app_respects_safety_modes_and_returns_verified_receipts() {
        use crate::{
            guard::Interlock,
            model::{Action, Frame, Mode, Origin, Permissions, WindowInfo},
            platform::DesktopDriver,
        };
        use std::sync::{Arc, Mutex};

        struct MockCloseDriver {
            running: Mutex<Vec<String>>,
            calls: Mutex<Vec<String>>,
            fail_with: Mutex<Option<String>>,
        }
        impl DesktopDriver for MockCloseDriver {
            fn supports(&self) -> crate::platform::Capabilities {
                crate::platform::Capabilities::everything()
            }
            fn permissions(&self) -> Permissions {
                Permissions::default()
            }
            fn permissions_page(&self, _: &str) -> Result<()> {
                unreachable!()
            }
            fn observe(&self, _: bool) -> Result<Frame> {
                bail!("Hover Console is frontmost; close_app must not require observe()")
            }
            fn monitor(&self, _: Arc<Interlock>) -> Result<()> {
                Ok(())
            }
            fn dispatch(&self, _: &WindowInfo, _: &Action, _: &Interlock, _: u64) -> Result<()> {
                bail!("close_app must not dispatch synthetic input")
            }
            fn close_app(&self, app: &str) -> Result<bool> {
                self.calls.lock().unwrap().push(app.to_owned());
                if let Some(err) = self.fail_with.lock().unwrap().clone() {
                    bail!("{err}");
                }
                let mut running = self.running.lock().unwrap();
                if let Some(pos) = running.iter().position(|a| a.eq_ignore_ascii_case(app)) {
                    running.remove(pos);
                    Ok(true)
                } else {
                    Ok(false)
                }
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let driver = Arc::new(MockCloseDriver {
            running: Mutex::new(vec!["System Settings".into(), "Notes".into()]),
            calls: Mutex::new(vec![]),
            fail_with: Mutex::new(None),
        });
        let review_nonce = Arc::new(Mutex::new(None::<String>));
        let review_notify = Arc::new(tokio::sync::Notify::new());
        let seen_nonce = review_nonce.clone();
        let notify_sink = review_notify.clone();
        let engine = Arc::new(
            Runtime::new(
                dir.path().into(),
                driver.clone(),
                Keys::default(),
                Prefs::default(),
                Arc::new(Network),
                Arc::new(move |event, data| {
                    if event == "review" {
                        if let Some(nonce) = data["nonce"].as_str() {
                            *seen_nonce.lock().unwrap() = Some(nonce.to_owned());
                            notify_sink.notify_one();
                        }
                    }
                }),
            )
            .unwrap(),
        );

        // Background mode blocks safely without calling close_app.
        *engine.mode.lock().unwrap() = Mode::Background;
        let bg = engine
            .run(
                "bg-close".into(),
                "close System Settings".into(),
                Origin::Voice,
            )
            .await;
        assert!(bg.is_err());
        assert!(driver.calls.lock().unwrap().is_empty());

        // DryRun mode previews only without calling close_app.
        *engine.mode.lock().unwrap() = Mode::DryRun;
        let dry = engine
            .run(
                "dry-close".into(),
                "close System Settings".into(),
                Origin::Local,
            )
            .await
            .unwrap();
        assert_eq!(dry["needs_drive"], true);
        assert!(dry["message"].as_str().unwrap().starts_with("Preview"));
        assert!(driver.calls.lock().unwrap().is_empty());

        // Guide mode previews only (needs_drive = false) without calling close_app.
        *engine.mode.lock().unwrap() = Mode::Guide;
        let guide = engine
            .run(
                "guide-close".into(),
                "close System Settings".into(),
                Origin::Local,
            )
            .await
            .unwrap();
        assert_eq!(guide["needs_drive"], false);
        assert!(guide["message"].as_str().unwrap().starts_with("Preview"));
        assert!(driver.calls.lock().unwrap().is_empty());

        // Drive (Safety) mode requires an approval card before quitting.
        *engine.mode.lock().unwrap() = Mode::Drive;
        *review_nonce.lock().unwrap() = None;
        let engine_decline = engine.clone();
        let task_decline = tokio::spawn(async move {
            engine_decline
                .run("drive-decline".into(), "quit Notes".into(), Origin::Local)
                .await
        });
        loop {
            if let Some(nonce) = review_nonce.lock().unwrap().take() {
                engine.respond(&nonce, false).unwrap();
                break;
            }
            review_notify.notified().await;
        }
        let declined = task_decline.await.unwrap();
        assert!(declined.is_err());
        assert!(driver.calls.lock().unwrap().is_empty());

        // Drive mode approved executes close_app and returns verified receipt.
        *review_nonce.lock().unwrap() = None;
        let engine_approve = engine.clone();
        let task_approve = tokio::spawn(async move {
            engine_approve
                .run("drive-approve".into(), "quit Notes".into(), Origin::Local)
                .await
        });
        loop {
            if let Some(nonce) = review_nonce.lock().unwrap().take() {
                engine.respond(&nonce, true).unwrap();
                break;
            }
            review_notify.notified().await;
        }
        let approved = task_approve.await.unwrap().unwrap();
        assert_eq!(approved["message"], "Closed Notes.");
        assert_eq!(approved["closed"], true);
        assert_eq!(approved["verified"], true);
        assert_eq!(*driver.calls.lock().unwrap(), vec!["Notes".to_string()]);

        // Yolo mode quits immediately with no review card, even when observe() fails.
        *engine.mode.lock().unwrap() = Mode::Yolo;
        *review_nonce.lock().unwrap() = None;
        let yolo = engine
            .run(
                "yolo-close".into(),
                "close System Settings for me please".into(),
                Origin::Voice,
            )
            .await
            .unwrap();
        assert!(review_nonce.lock().unwrap().is_none());
        assert_eq!(yolo["message"], "Closed System Settings.");
        assert_eq!(yolo["answer"], "Closed System Settings.");
        assert_eq!(yolo["closed"], true);
        assert_eq!(yolo["verified"], true);

        // Second Yolo close when app is no longer running returns clean not-open receipt.
        let not_open = engine
            .run(
                "yolo-not-open".into(),
                "close System Settings".into(),
                Origin::Voice,
            )
            .await
            .unwrap();
        assert_eq!(not_open["message"], "System Settings is not open.");
        assert_eq!(not_open["closed"], false);
        assert_eq!(not_open["verified"], true);

        // Protected / refused error from driver surfaces cleanly.
        *driver.fail_with.lock().unwrap() =
            Some("Hover will not quit Finder because it is a protected app.".into());
        let refused = engine
            .run("yolo-refused".into(), "close Finder".into(), Origin::Voice)
            .await;
        assert!(refused.unwrap_err().to_string().contains("protected app"));
    }

    #[test]
    fn contextual_close_uses_last_opened_app_without_hijacking_tabs_or_negations() {
        for input in [
            "close the window",
            "close this window",
            "close that window",
            "close it",
            "close it please",
            "Can you close the window for me please?",
            "quit it",
            "close the app",
            "close out of it",
        ] {
            assert_eq!(
                parse_window_procedure(input),
                None,
                "without hint, should not parse: {input}"
            );
            assert_eq!(
                parse_window_procedure_with_hint(input, Some("System Settings")),
                Some(WindowProcedure::Close("System Settings".into())),
                "with hint, expected Close(System Settings) for: {input}"
            );
        }

        // Explicit app names still win over the last_opened_app hint.
        assert_eq!(
            parse_window_procedure_with_hint("close Notes", Some("System Settings")),
            Some(WindowProcedure::Close("Notes".into()))
        );

        // Tabs, plural pronouns, negations, and questions are never hijacked even with a hint.
        for rejected in [
            "close this tab",
            "close those tabs",
            "close them",
            "close the tabs you just opened",
            "Don't close the window",
            "Don't close it",
            "How do I close it?",
        ] {
            assert_eq!(
                parse_window_procedure_with_hint(rejected, Some("System Settings")),
                None,
                "should never match even with hint: {rejected}"
            );
        }

        // Chat session tracking remembers and clears opened apps cleanly.
        let mut chat = Chat::default();
        assert_eq!(chat.last_opened_app(), None);
        chat.remember_opened_app("System Settings");
        assert_eq!(chat.last_opened_app().as_deref(), Some("System Settings"));
        chat.clear_opened_app("System Settings");
        assert_eq!(chat.last_opened_app(), None);
    }
}
