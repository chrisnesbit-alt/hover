<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/img/hover-dark.svg">
    <img src="docs/img/hover-light.svg" width="268" alt="Hover">
  </picture>
</p>

<p align="center"><strong>Control your desktop by voice or text.</strong><br>
Hover finds the button, checks the action and shows you what changed.</p>

<p align="center">
  <a href="#status-at-a-glance"><img alt="macOS 14 or later" src="https://img.shields.io/badge/macOS-14%2B-147966"></a>
  <a href="#status-at-a-glance"><img alt="Windows experimental" src="https://img.shields.io/badge/Windows-experimental-a56217"></a>
  <a href="docs/LINUX.md"><img alt="Linux preview" src="https://img.shields.io/badge/Linux-preview-596b85"></a>
</p>

<p align="center">
  <a href="https://github.com/promptadvisers/hover/releases/latest/download/Hover-macOS.dmg"><img src="docs/img/download-mac.svg" height="62" alt="Download Hover for Mac, Apple silicon and Intel"></a>
  <a href="https://github.com/promptadvisers/hover/releases/latest/download/Hover-Windows-x64-setup.exe"><img src="docs/img/download-windows.svg" height="62" alt="Download Hover for Windows x64, Intel and AMD"></a>
  <a href="https://github.com/promptadvisers/hover/releases/latest/download/Hover-Windows-arm64-setup.exe"><img src="docs/img/download-arm.svg" height="62" alt="Download Hover for Windows ARM64"></a>
  <br><sub><a href="https://github.com/promptadvisers/hover/releases/latest">Release notes and signing status</a> · <a href="docs/RELEASES.md#verify-a-download">Verify a download</a> · <a href="#build-from-source">Build from source</a></sub>
</p>

<p align="center">
  <picture>
    <source media="(prefers-reduced-motion: reduce)" srcset="docs/img/hover-still.png">
    <img src="docs/img/hover-hero.svg" width="100%" alt="Illustration of Hover selecting Unread in an inbox. Four messages become two.">
  </picture>
  <br><sub>Illustrated example · “Show only unread emails”</sub>
</p>

<p align="center">
  <a href="START-HERE.md"><strong>Start here</strong></a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#test-your-mic-and-hold-to-talk">Voice setup</a> ·
  <a href="#phone-companion-preview">Phone companion</a> ·
  <a href="#google-sign-in">Google sign-in</a> ·
  <a href="#how-a-click-is-decided">How it works</a> ·
  <a href="#safety">Safety</a> ·
  <a href="docs/REVERSE-ENGINEERING-GUIDE.md">Reverse-engineering guide</a>
</p>

Hover is an [open-source](LICENSE) assistant that floats above your apps. Use it to open tabs, click controls, type, research a topic or make an image. You can use an existing subscription, connect an API or run a model on your computer.

**New in [0.9.0](CHANGELOG.md#090---2026-12-21)** · Check your microphone before a call, hold to talk from the floating bar, or pair a phone to request a button click. Each phone request needs approval on your computer.

## Quick start

**Start on macOS 14 or later** for desktop control. Windows is experimental. On Linux, [opt into the Hyprland preview](docs/LINUX.md#setup-on-hyprland) with `HOVER_HYPRLAND_CONTROL=1 npm run dev`. [Compare platforms](#status-at-a-glance).

### 1. Install Hover

- **Mac** · [Download the universal disk image](https://github.com/promptadvisers/hover/releases/latest/download/Hover-macOS.dmg), open it and drag Hover to Applications. Launch Hover from Applications.
- **Windows 10 or 11** · Choose [x64](https://github.com/promptadvisers/hover/releases/latest/download/Hover-Windows-x64-setup.exe) for Intel or AMD, or [ARM64](https://github.com/promptadvisers/hover/releases/latest/download/Hover-Windows-arm64-setup.exe) for Snapdragon. Check **Settings > System > About > System type** if unsure. Run the installer and open Hover from Start.

**Mac** · From 0.8.12, the app and disk image are signed with Developer ID and notarized by Apple. If upgrading from 0.8.11, quit Hover and replace the copy in Applications. macOS may ask you to confirm permissions again.

**Windows** · The installers still lack a publisher signature. Check the [release notes](https://github.com/promptadvisers/hover/releases/latest) and [verify your download](docs/RELEASES.md#verify-a-download). If installation is blocked, keep security protections enabled and use the source instructions below.

Already installed? [Pick a connection](#2-pick-one-connection).

#### Build from source

Install **Node.js 24+** and **Rust 1.95+** with rustup. On macOS, install Xcode Command Line Tools with `xcode-select --install`. On Windows, install MSVC Build Tools, the Windows SDK and WebView2. Linux users should follow the [Linux guide](docs/LINUX.md).

Run this in Terminal or PowerShell. Allow 5 to 10 minutes and about 4 GB of disk space for the first build.

```sh
git clone https://github.com/promptadvisers/hover.git
cd hover
npm ci --ignore-scripts --no-audit --no-fund
npm run dev
```

### 2. Pick one connection

For Hover’s own model, open **Console > Connections > Execution**. Hover looks for a model when it starts. If the bar says **Set up a model**, choose one of these paths.

![Sign in through Codex or Claude Code, add an API key or run a local model with Ollama or LM Studio.](docs/img/connections-map.svg)

Use **Device only** to keep Hover’s model requests local. Check that your local server also runs offline. The [CLI proxy preset](INTEGRATIONS.md#connect-a-model-server) uses port 8317 and the proxy may forward requests off the device. If it requires a key, [test the saved loopback address](INTEGRATIONS.md#connect-a-model-server) in Connections each session. For hosted models, your provider’s rates and terms apply. [See the settings and supported providers](INTEGRATIONS.md#pick-a-configuration).

#### Google sign-in

**Google account → Antigravity CLI (`agy`) → Hover tools**

1. Run `agy login` in your terminal and sign in with Google.
2. In Hover, open **Console > Connections > Integrations > Local bridge**. For a first test, turn off **Desktop requests** and **Public web research**, then click **Start bridge**.
3. Choose **Connect an MCP client > Antigravity CLI command**. Copy the command, run it in your terminal and restart `agy`.

Ask Antigravity to **check Hover’s status**. This works without a Gemini API key. [Setup screenshot and test prompt](INTEGRATIONS.md#connect-the-antigravity-cli) · [Status check on AGY 1.6.1](docs/VERIFICATION.md#records) `V20`

| If you want to… | Use |
| --- | --- |
| Read Gmail or Calendar in Hover | [Enable Google Workspace](INTEGRATIONS.md#connect-gmail-and-calendar), save settings, then click **Sign in with Google**. |
| Use Gemini as Hover’s own model, for voice or for images | A Google AI Studio key (`GOOGLE_API_KEY`). Signing in to Antigravity only connects its agent to Hover’s tools. |

### 3. Open the command bar

On a Mac, press <kbd>Option</kbd> + <kbd>Space</kbd>, type **Open Notes** and press Return. On Windows and Linux with X11, use <kbd>Ctrl</kbd> + <kbd>Alt</kbd> + <kbd>Space</kbd> and try a text question. On Wayland, [bind a shortcut in your compositor](docs/LINUX.md#wayland-shortcuts). See the [keyboard menus and optional Omarchy theme](docs/LINUX.md#menus-and-appearance) in the Linux preview.

<p align="center">
  <img src="docs/img/command-bar.png" width="565" alt="The Hover command bar with Open Notes typed in, Codex CLI selected and Safety mode on.">
</p>

To click or type in other apps on macOS, open **Desktop setup** from the mode menu. Enable **Accessibility** and **Input Monitoring**. Enable Screen Recording for screenshots or Microphone for voice.

> **Running from source?** Grant the permissions to the terminal that launched Hover. A [bundled app](#build-and-package) gets its own permissions.

<details>
<summary>Check your setup or try an isolated profile</summary>

From the repository root, list available tools, keys and local servers without opening Hover.

```sh
cargo run --manifest-path src-rust/Cargo.toml --bin reflexdesk -- doctor
```

On macOS or Linux, start a separate profile with its own memory and settings.

```sh
HOVER_DATA_DIR=/tmp/hover-try npm run dev
```

This skips saved keys, the Keychain and `~/.env`. Environment variables still apply. Remove the temporary directory when you finish.

</details>

## How a click is decided

Take the inbox above. Hover can read the names of controls in the active window with screenshots off. It looks for **Unread**, checks whether it can act, then checks the result. If it cannot tell whether the click worked, it reports that uncertainty.

Try **Open a new tab** with your browser in front. Hover checks for exactly one new tab in that window and keeps track of the original tabs. If the browser doesn’t expose tab identities, check the tab bar yourself. Hover sends the shortcut once.

To try typing on Mac, bring an empty plain text document in TextEdit to the front. In Safety mode, enter **Type hello from Hover** in Hover. Check that the card says **Type in Text field** and shows **hello from Hover** before approving. Hover checks the text twice in the same window. If it cannot verify the result, it stops. Check the document before trying again.

[Hover 0.9.1](CHANGELOG.md#091---2026-12-22) fixes a false “A different app is covering this control” warning on macOS 27 when Notification Center is transparent. If a banner covers the field, wait for it to clear before trying again.

On Mac, bring a Chrome window with 2 to 256 tabs to the front. Try **Close the Example Domain tab in Chrome** with a disposable tab. Use its full title. Hover looks for one match with a visible **Close** button, asks for approval in Safety mode, then checks that every other tab is still there. This built-in command currently requires Chrome’s English **Close** label. It stops if two tabs share the title or if it cannot verify the button. Check for an unsaved-changes dialog before trying again.

For a named button, try **Can you select the Refresh button?** To start in another app, name the app first, as in **Switch to Notes then click New Note**. Hover checks the destination before acting. A question such as **How do I create a note?** asks for an explanation.

If two buttons have the same label, include the row in your request. For example, try **Click Open in the Budget row**. If another window takes focus, bring the intended window back to the front before continuing.

![Hover finds the Unread button. Local rules can allow, ask or block. After one click Hover checks whether the filter is on.](docs/img/how-a-click-is-decided.svg)

With a Google AI Studio key, you can turn on [Gemini Decision 2](docs/DECISION-2.md). It answers five questions in one call.

1. Which control matches your request?
2. Could the action spend money, send something or change access?
3. Is anything on the screen trying to give Hover instructions?
4. Did the previous step work?
5. Is there one clear target in the right window?

With Decision 2 off, your main model handles those checks. Local rules still apply. Built-in commands such as opening an app or changing the volume skip Decision 2.

<details>
<summary>See the measurements and an example model receipt</summary>

On one Mac, a development test with 40 controls took a median of 144 ms for the five checks and cost $0.00014 per call (`V9`). In a separate development test with five trials per mode, a click on a test window took a median of 0.39 seconds with Decision 2 and 4.7 seconds with the main model choosing the target (`V8`). These timings describe one fixture.

[See the routing tests and their limitations](docs/VERIFICATION.md) (`V12`). Six of the 60 requests repeated wording from earlier tests.

Example receipt after a click (`V11`)

```text
Decision 2 · Google API · Decision 2 asked once, 198 ms · main model not asked
```

</details>

## Safety

On macOS, you can interrupt Hover even in the middle of a voice call.

![Move your mouse or type to pause. Press Escape twice quickly to stop the task and end a call.](docs/img/take-control.svg)

**Before a sensitive action**, Safety mode gives you 45 seconds to approve or cancel. That includes sending, buying, deleting and changing access. YOLO mode skips the card for your own requests, except that a direct voice click or Return key still asks when the control looks like it sends, pays, deletes or confirms something. Desktop actions from MCP clients still require approval, unless you opt in to [skipping routine client approvals in YOLO](INTEGRATIONS.md#skip-routine-approvals-in-yolo).

If the pointer moves during the final check after **Approve once**, Hover pauses. Choose **Resume** within the original 45 seconds. Hover checks the window and target again before sending input. If they changed or approval expired, repeat the request. Press Escape twice quickly to stop.

To approve by keyboard, start with **Cancel** focused. Press Tab (Option+Tab on Mac if Tab skips buttons). Check that **Approve once** has focus before pressing Space.

<p align="center">
  <img src="docs/img/approval-card.png" width="420" alt="Sample transfer review showing the amount, reason, Cancel button and Approve once button.">
</p>

**Incognito shield is on by default.** Hover skips detected private browser windows before reading page content or taking a screenshot (`V19`). Find the switch under **Connections > Desktop access**. Password managers and password fields stay blocked even if you turn it off.

<details>
<summary>See Desktop access settings and what your model can receive</summary>

![Desktop access with Incognito shield enabled, window images disabled and local previews disabled.](docs/img/access.png)

Window titles, control labels and text read by OCR may go to the configured model even when screenshots are off. Check the active window before starting. Local rules check for prompt injection, with an additional check from Decision 2 when enabled (`V10`).

Hover requests capture protection for its own windows by default. Set `HOVER_ALLOW_CAPTURE=1` to include Hover in a recording. [Read the security policy](SECURITY.md).

</details>

## What it does

**Open the console** for longer tasks. Ask Hover to research a topic, export the results as a table or make an image in Studio. Research uses Firecrawl. Image generation uses a Google AI Studio key.

![Hover Session with a request field, Safety mode, recent activity and the Research, Studio, Code and Memory tools.](docs/img/console-session.png)

**Switch to voice** to use the same tools in a call. The two meters show when the microphone picks up sound and when Hover speaks. The panel on the right shows what Hover did while you talked.

![Voice session with separate microphone and reply meters, a transcript and a completed research tool call.](docs/img/voice-workspace.png)

*These screenshots show the app running with sample data.*

### Test your mic and hold to talk

In **Connections > Voice**, pick a voice service, choose a microphone and click **Test mic**. Speak for a few seconds and look for **Sound detected**. The test stops after eight seconds. It runs locally before Direct input processing, without recording or calling a provider.

![Connections showing the selected microphone, live input meter and Start calls muted switch.](docs/img/mic-check.png)

Turn on **Start calls muted** and save. During a call, press and hold the **Hold to talk** button in the floating bar, or focus it and hold Space or Enter. Release to mute. Losing focus or holding for 30 seconds also mutes the mic. Choose **Unmute** for continuous speech. If your saved microphone is missing, Hover starts muted on the default device. Muting keeps the call connected and may still incur charges. Half-duplex Gemini and Fish Realtime calls close after five minutes of inactivity or 30 minutes total.

With **Gemini Live Duplex**, keep holding until the action starts. Duplex blocks new actions once you release. In half-duplex Gemini calls, holding interrupts the current reply so Hover can hear you.

![Muted Hover bar with Hold to talk](docs/img/hold-to-talk.png)

If a window is covered, focus changes or an approval expires, Hover explains what to check before you retry. It leaves the retry to you.

### Phone companion (preview)

Request a click from a phone browser while you’re at your computer. Hover looks for one visible button with the exact name in the active window. You review the target on the computer before it clicks. The phone receives request status only. It cannot view the screen, approve clicks, type on the computer or stop unrelated tasks.

This optional preview uses a private Tailscale connection. The browser flow has been tested over loopback in mobile Chromium and WebKit with a simulated desktop. A physical phone over Tailscale remains unverified. [Test details](docs/VERIFICATION.md#records) `V24`

1. Connect your computer and phone to your private [Tailscale network](https://tailscale.com/docs/features/tailscale-serve). Use a signed-in phone and a computer with the Tailscale CLI. Leave HTTPS port 8743 free for this session.
2. In Hover, choose **Safety** mode, enable **Read the active window**, and turn off **Device only**. Open **Connections > Integrations > Phone companion > Pair phone**.
3. Run the Tailscale Serve command shown in your own Hover window. The port changes each session. Open the private HTTPS address it prints in your phone browser. Keep the terminal running. Never use Funnel or expose the port publicly.
4. Choose **Show code** on the computer and enter the code on the phone. It expires after five minutes or five failed attempts. Only one phone can pair.
5. Bring the target window forward on the computer. Type or dictate a button label on the phone, such as **Refresh**. Choose **Send request**, then review the target on the computer. Ambiguous labels stop the request. **Stop request** cannot undo a click already sent.
6. Choose **End session** on the computer or **Disconnect** on the phone, then press **Ctrl+C** in the terminal to stop Serve. Always stop Serve, including after a timeout.

![The phone companion panel in Hover with the pairing code hidden and a sample private connection command.](docs/img/phone-setup.png)

On a Mac with Input Monitoring enabled, **double Escape** also revokes the pairing. You still need to stop Serve in the terminal.

The page keeps its token in memory. Reloading requires pairing again. A session lasts up to 30 minutes, with a 60-request limit. Losing contact for 30 seconds ends it. The service binds only to a temporary loopback port. For a local test, open the displayed `http://127.0.0.1:<port>` on the same computer.

<p align="center"><img src="docs/img/phone-pair.png" width="245" alt="Pair a phone with a one-time Hover code"> <img src="docs/img/phone-review.png" width="245" alt="A sample button request awaiting approval on the computer"></p>

### Saved workflows

After a task succeeds twice, Hover offers to save it. For example, say **“Save this workflow as Morning news.”** The next time you ask, Hover can follow the same steps with fresh inputs.

![Morning news example. Reuse the steps for finding and checking stories. Get fresh headlines and links on each run.](docs/img/morning-news.svg)

A saved workflow guides the planner. It cannot approve actions or prove that a new run succeeded. It still uses model calls, and we haven’t measured a speedup.

## Models and voice

Click the model name in chat to pick a model for the current provider. You can choose a Claude alias, select a Codex preset or enter a model ID. Gemini uses fixed models. In **Device only**, the picker stays on your local server.

Hover follows your system appearance by default. To keep it light or dark, open **Console > Connections > Integrations > Appearance**, choose a theme and click **Save settings**.

<p align="center">
  <img src="docs/img/chat-model-dark.png" width="316" alt="Hover in dark mode with the Codex model picker open in chat.">
</p>

Connect your main model and voice service separately. You can type with voice turned off. A Google AI Studio key enables Decision 2, Gemini voice and Studio images. [Connection guide](INTEGRATIONS.md) · [Example environment file](.env.example)

<details>
<summary>Model providers, keys and subscription sign-ins</summary>

| Execution model | How | Notes |
| --- | --- | --- |
| Codex CLI | Your ChatGPT sign-in, through the official CLI | Tools and file access are switched off for every call |
| Claude Code | Your Claude sign-in, or `CLAUDE_CODE_OAUTH_TOKEN` | Tools are switched off for every call |
| OpenAI, Anthropic | `OPENAI_API_KEY`, `ANTHROPIC_API_KEY` | |
| Google Gemini | `GOOGLE_API_KEY` | Also enables Decision 2, Gemini voice, Studio images and embeddings |
| OpenRouter or any compatible endpoint | `OPENROUTER_API_KEY`, or `COMPATIBLE_BASE_URL` with `COMPATIBLE_API_KEY` | Checked against four OpenRouter models `V13` |
| Local (Ollama, LM Studio) | A loopback address such as `http://127.0.0.1:11434` | Checked with `qwen3:0.6b` `V14`. Small models plan poorly: expect to help them |

Subscription modes run each vendor's own command line tool on your machine under your own sign-in. Hover never reads those tools' credential files. Automated use is subject to each vendor's terms. If in doubt, use an API key or a local model.

</details>

<details>
<summary>Voice services and interruptions</summary>

| Voice service | Two-way? | Needs |
| --- | --- | --- |
| Fish Audio Live 3 | Full duplex: it listens while it speaks | `FISH_API_KEY` and a private Fish Agent, created from Connections |
| Gemini Live Duplex 1 | Full duplex | `GOOGLE_API_KEY` |
| Fish Audio Realtime | Streaming, the service handles interruptions | `FISH_API_KEY` only |
| Gemini Live 1, Gemini 4 Live | Half duplex in Hover: the microphone pauses while a reply plays. Press Space to interrupt | `GOOGLE_API_KEY` |
| Text only | No voice | Nothing |

How quickly a Fish Live 3 agent lets you interrupt depends on that agent's own settings in your Fish account (interruption sensitivity, backchannel, speaking speed). A new agent uses Fish's defaults. Use headphones for the best turn-taking: on speakers the service can hear itself.

</details>

## MCP bridge and Browser Guard

Connect Claude Code, Codex, VS Code or the Antigravity CLI to Hover’s [local MCP bridge](INTEGRATIONS.md#connect-an-mcp-client). Clients can check status, stop work and request desktop actions. By default, you approve each desktop action. In YOLO mode, you can [allow routine steps for all connected desktop clients](INTEGRATIONS.md#skip-routine-approvals-in-yolo). Web research for clients starts off.

The optional [Browser Guard](browser-guard/) extension checks hidden page text in Chromium for instructions aimed at an assistant. It verifies its pairing with Hover before watching a page and can tell Hover to stop. The current extension requires Hover 0.9.0 or later.

## Status at a glance

Hover was built and filmed on a Mac. The [verification log](docs/VERIFICATION.md) separates automated builds from hands-on tests.

| | macOS 14+ | Windows 10 and 11 | Linux |
| --- | --- | --- | --- |
| Builds, tests pass | Yes `V1` `V3` | Yes in CI `V4` | Yes `V6` `V21` |
| App starts, interface ready | Yes `V7` | Yes in CI `V5` | Yes under a virtual display `V6` |
| Chat, memory, research, Studio, MCP bridge | Yes | Expected, not exercised by a person | Expected, not exercised by a person |
| Read windows, click, type | Yes `V8` `V18` | [Contributor-reported fixture click](https://github.com/promptadvisers/hover/pull/7). Typing unverified | Opt-in Hyprland preview. Contributor fixture `V22` and component check `V23`. Full app unverified |
| Pause when you move the mouse, stop on double Escape | Yes | Synthetic Escape reported in the fixture. Physical takeover unverified | Contributor reported synthetic input on Hyprland `V22`. Physical takeover unverified |
| Tab batches, displays, window and system commands | Yes | Not available yet | Not available |
| Voice | Local mic check and hold to talk tested with simulated input `V25`. A live provider call remains unverified for this release | Not verified | Not verified |
| Saved keys | Keychain | Credential Manager | Environment or `~/.env` only |

On Windows, Hover can launch only recognized applications. If an app is unavailable, open it yourself before asking Hover to work in it.

If you are on Windows, expect rough edges and please [report what you find](https://github.com/promptadvisers/hover/issues). If you are on Linux, read [docs/LINUX.md](docs/LINUX.md) first.

## The video and this repo

If you came from Mark Kashef's video, start with [START-HERE.md](START-HERE.md), read [Mark's Reverse-Engineering Guide](docs/REVERSE-ENGINEERING-GUIDE.md) for the full 6-step rebuild workflow and copy-ready prompts, and see [the Autonomous Voice Testing Playbook](docs/VOICE-TESTING-PLAYBOOK.md) for the speaker-to-mic testing loop. Here is what to expect when you try the filmed demos:

- **The filmed demos ran on macOS.** Windows remains experimental and the Linux preview has only been checked with test windows. See [platform status](#status-at-a-glance).
- **The opening demos used a Mac, Chrome, Fish Audio, Firecrawl and a Google key**, all set up beforehand. Each of those is optional here, and each demo needs the service it used.
- **The research and infographic demos had help.** The filming build carried a short note about the product being discussed, because speech recognition and web search both confuse its name with the sport. That note is not in this repo. Ask the same question here and you get what a general search returns.
- **The live voice segment used a Fish agent tuned in the author's account** for faster interruption. A new account starts with Fish's defaults.
- **Decision 2 is not behind every action.** It checks each click and text entry, and reads what you meant when no built-in command matches. Opening tabs, launching apps and other built-in procedures run without it.
- **Saved workflows guide the planner.** We haven’t measured a speedup.

## Build and package

<details>
<summary>Run the developer checks and package the app</summary>

After installing dependencies, run these commands from the repository root.

```sh
npm run build && npm test
cargo clippy --manifest-path src-rust/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path src-rust/Cargo.toml --locked
```

**macOS app** with a stable local signature, so permissions survive rebuilds:

```sh
python3 scripts/macos-signing.py init
scripts/build-macos-app.sh --universal      # needs both Apple targets: rustup target add aarch64-apple-darwin x86_64-apple-darwin
scripts/build-dmg.sh
```

**Windows installers**, on Windows:

```powershell
npm run bundle -- --bundles nsis,msi --target x86_64-pc-windows-msvc --ci
```

Local builds use development settings. See [releases and signing](docs/RELEASES.md) for the distribution process.

The app identifier, binary name and data folder still carry the project's first name, `reflexdesk` and `ReflexDesk`. They are kept so existing installs keep their permissions, keys and memory.

More: [TESTING.md](TESTING.md), [docs/VERIFICATION.md](docs/VERIFICATION.md).

</details>

## Useful switches

| Variable | Effect |
| --- | --- |
| `HOVER_DATA_DIR=/absolute/path` | Run on an isolated profile. No Keychain, no `~/.env`, its own instance lock |
| `HOVER_ENV_FILE=/absolute/path` | The key file an isolated profile reads |
| `HOVER_SHORTCUT="Ctrl+Shift+H"` | Use a different global shortcut. Option+Space clashes with Raycast and Alfred defaults |
| `HOVER_ALLOW_CAPTURE=1` | Let screen recorders see Hover's own windows |

## Uninstall and reset

<details>
<summary>Remove the app, local data and stored credentials</summary>

Delete the app, then remove what it stored.

| | macOS | Windows |
| --- | --- | --- |
| Data, memory, workflows | `~/Library/Application Support/ReflexDesk` | `%LOCALAPPDATA%\ReflexDesk` |
| Saved keys | Keychain items for service `app.reflexdesk.desktop` | Credential Manager entries starting `app.reflexdesk.desktop/` |
| Permissions | `tccutil reset All app.reflexdesk.desktop` | none |
| Exports | `~/Downloads/Hover` | `Downloads\Hover` |

</details>

## Trouble?

- **"Set up a model" will not go away.** Run `cargo run --manifest-path src-rust/Cargo.toml --bin reflexdesk -- doctor` from the repository root. It lists the tools, keys and local servers Hover can see.
- **Hover will not click on macOS.** Check [macOS permissions](#3-open-the-command-bar), then Desktop setup. After a rebuild without a stable signature, remove the old entry in System Settings and add the new one.
- **A control appears covered.** Move floating windows off the control and bring the target window to the front. Hover checks whether the intended window can receive input. If the target changes, wait for it to settle.
- **The shortcut does nothing.** Another launcher owns it. Set `HOVER_SHORTCUT`, or click the menu bar or tray icon.
- **A local model fails with a screenshot.** Text-only models reject images. Hover retries without the picture. Turn off screenshot sharing in Connections to skip the retry.
- **Research says to connect Firecrawl.** Research needs `FIRECRAWL_API_KEY`. Everything else works without it.

## Contributing and license

[Skydive Mobile by kisara115522 and contributors](https://github.com/kisara115522/Skydive-Mobile/tree/2a81232616eda1e65331849b193200f13cd7a58d) inspired Hover’s hold-to-talk, setup guidance and paired phone controls. Hover implements these features in its own voice and desktop systems.

Issues and pull requests are welcome, especially first-hand reports from Windows and from Linux desktops other than Hyprland. Read [CONTRIBUTING.md](CONTRIBUTING.md) and the [Code of Conduct](CODE_OF_CONDUCT.md).

Hover is [MIT licensed](LICENSE). The original illustrations in [docs/img](docs/img) use the same license. Interface captures use the project’s UI test fixtures with sample data.
