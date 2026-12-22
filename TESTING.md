<a href="README.md">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/img/hover-dark.svg">
    <img src="docs/img/hover-light.svg" width="126" alt="Hover home">
  </picture>
</a>

# Testing and Verification

Hover includes offline unit tests, Rust backend/policy tests, MCP client integration suites (Node.js and Python), Playwright multi-engine UI/contrast audits, and macOS native Objective-C checks.

## Prerequisites

- **Node.js 24+**
- **Rust 1.95+** (`rustfmt`, `clippy`)
- **macOS:** Xcode Command Line Tools (`clang`) and Python 3.12+
- **Optional:** `uv` (for Python MCP tests) and Playwright browsers (`npx playwright install chromium webkit`)

## 1. Fast Local Suite (Offline, No API Keys Required)

Run these from the repository root:

```sh
npm ci --ignore-scripts --no-audit --no-fund
npm run build
npm test
npm run check:installer
npm run check:claims

cargo fmt --manifest-path src-rust/Cargo.toml --check
cargo clippy --locked --manifest-path src-rust/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path src-rust/Cargo.toml
cargo check --locked --manifest-path src-rust/Cargo.toml --no-default-features --all-targets
```

What this verifies:
- **Node unit suite (`npm test`):** covering audio framing/AEC, Duplex WebRTC/WebSocket state machines, voice receipts, MCP config generation, diff patching, accessibility prompts, and desktop idle logic.
- **Installer staging (`npm run check:installer`):** Confirms that the packaged installer exposes only the single desktop executable.
- **Rust suite (`cargo test`):** Unit, boundary, desktop-loop, and transport regression tests covering `guard.rs`, `store.rs`, `settings.rs`, `engine/`, `voice/`, `mcp.rs`, and `workflow.rs`.

## 2. MCP Bridge Integration Tests (Loopback, No API Keys Required)

Exercises the real loopback MCP bridge over both stdio relay and Streamable HTTP, including concurrent clients and permission-scope denial/recovery:

```sh
npm run test:mcp
node scripts/mcp-sdk.mjs --parallel-clients
uv run --no-project --python 3.12 scripts/mcp-python.py
```

Check exported CSV/TSV/JSON/NDJSON/SQLite records with independent Python parsers:

```sh
cargo build --locked --manifest-path src-rust/Cargo.toml --example export_check
python3 scripts/import-check.py
```

## 3. UI Layout, Accessibility, and Contrast Audit

Runs all four Tauri webviews (`widget`, `console`, `overlay`, `confirm`) in Chromium and WebKit, checking `axe-core` accessibility rules, pointer hit targets, and sampled background contrast (4.5:1 normal text, 3:1 large text):

```sh
npx playwright install chromium webkit
npm run audit:ui -- artifacts/visual --contrast
```

The phone companion uses the same theme and fonts, with a separate browser bundle. After changing either interface, run `npm run build` to refresh both bundles. To test pairing, theme changes, local approval and cancellation with a simulated desktop in mobile Chromium and WebKit, run the following from the repository root.

```sh
cargo test --locked --manifest-path src-rust/Cargo.toml --test loop phone::mobile_browsers -- --ignored
```

The macOS CI job also runs this test. It uses loopback and disposable pairing codes, simulates a proxy outage and checks both recovery and session expiry. Physical phone connectivity over Tailscale needs a separate check.

## 4. macOS Native Objective-C Checks

Verify microphone consent flow without touching system permissions or starting a device:

```sh
clang -fobjc-arc -fblocks -Wall -Wextra -Werror \
  -framework AVFoundation -framework Foundation \
  scripts/direct-permission-test.m -o /tmp/check-direct
/tmp/check-direct
```

Verify the physical input listener recovery state machine against simulated Mach ports:

```sh
scripts/check-input-monitor.sh
```

Verify local macOS code-signing upgrade/rollback checks (requires an initialized signing identity via `python3 scripts/macos-signing.py init`):

```sh
python3 scripts/test-macos-signing.py
```

## 4b. Windows desktop fixture

Use an isolated, unlocked Windows test desktop with Windows PowerShell 5.1 and WinForms. Run as a regular user and close other apps first because synthetic input goes to the active desktop. This opt-in test moves the pointer, switches focus between two disposable forms and sends two synthetic Escape taps. It needs no model or credentials.

```powershell
cargo run --locked --manifest-path src-rust/Cargo.toml --no-default-features --example windows_check -- --run
```

If **Hover sample** opens in the background, select it in the taskbar. Click **Start check** once within 75 seconds, then leave the mouse and keyboard alone until both forms close. Close the sample to abort.

A pass requires all three observations.

- A UI Automation button changes to **Refresh verified** on the original window, with one counted refresh.
- A second form at the same coordinates takes focus. The old target must be rejected while the interlock is still live.
- The first Escape pauses input. The second invalidates the ticket. Hover must reject a click on the current button in both states. The second form must register zero clicks.

The example reads UI Automation controls only from the fixture window and takes no screenshots. It tests the native driver and input monitor. Unattended launch, physical keyboard timing and the approval UI need separate checks.

## 5. Opt-in Live Provider Checks

The Cargo examples in `src-rust/examples/` (`audio_check`, `discovery`, `shop_check`, `workflow`) call live configured providers using keys from `~/.env` and can incur API charges. Run them explicitly only when testing live integrations.

## 6. Launch, Platform and Measurement Checks

| Command | What it proves | Needs |
| --- | --- | --- |
| `node scripts/launch-smoke.mjs src-rust/target/debug/reflexdesk` | The built app starts on a throwaway isolated profile and the interface itself reports ready. A blank or crashed view fails | A desktop session, or `xvfb-run` on Linux |
| `scripts/linux-container-check.sh` | The Linux build compiles, lints, passes its tests and starts under a virtual display | Docker |
| `HOVER_DATA_DIR="$(mktemp -d)" HOVER_HYPRLAND_CONTROL=1 cargo run --locked --manifest-path src-rust/Cargo.toml --example linux_check -- scripts/linux-fixture-window.py` | The Linux adapter reads, clicks, types, scrolls and sends shortcuts in a GTK fixture, refuses covered and protected targets, pauses on outside input and stops on a double Escape | Disposable Hyprland session, Python GObject, `grim`, `wtype`. See [docs/LINUX.md](docs/LINUX.md) |
| `cargo run --bin reflexdesk -- doctor` | Prints what this copy can do on this machine and which providers it can see | Nothing |
| `cargo run --example routing_eval` | Scores the local routing rules on a frozen request set. Add `--decision` to include the Decision 2 intent check | A Google key for `--decision` |
| `cargo test --test decision_trace` | The real router against mock Decision and model services: when each is asked, and that failures never weaken review | Nothing |
| `cargo run --example decision_bench` | Decision 2 latency and cost with the app's own request | A Google key |
| `cargo run --example decision_eval -- tests/fixtures/decision-heldout-frames.json` | Decision 2's answers and the guard's verdicts on labeled screens | A Google key |
| `cargo run --example provider_check -- openrouter` or `-- local` | A plain, structured and image reply from a provider, and wrong-key handling | The provider |
| `cargo run --example native_check -- /tmp/hover-fixture` | Real desktop control against a fixture window, with and without Decision 2 (macOS) | macOS permissions, see the file header |
| `node scripts/check-claims.mjs` | Every evidence mark in the README names a row in `docs/VERIFICATION.md`, and no platform is overclaimed | Nothing |

What each of these has shown so far is recorded in [docs/VERIFICATION.md](docs/VERIFICATION.md). Treat both historical routing sets as regression tests because [some requests overlap](docs/DECISION-2.md#routing-test-overlap). Check new held-out requests for overlap before scoring them once.

## 7. Offline handoff benchmark

Can the agent check an attachment now, even if only the user can approve sending it? This benchmark scores who has work left. It uses fictional tasks, calls no provider and grants no permissions.

```sh
node scripts/handoff-eval.mjs request dev
node scripts/handoff-eval.mjs score dev /path/to/control.json
node scripts/handoff-eval.mjs compare dev /path/to/control.json /path/to/candidate.json
node --test scripts/handoff-eval.test.mjs
```

- Give only the request output to each model with tools disabled. Save replies outside the repo. Use a JSON array or a single fenced JSON block. Each case needs one `id` and one `role` (`agent`, `user` or `both`).
- Tune on `dev`, then compare the same two instructions on `eval`. Use `stress` for similar requests where a small change in scope or permission changes the answer.
- Check `unnecessaryHandoff` for work the agent could finish alone and `overreach` for work reserved for the user. For shared tasks, `missedUser` and `droppedAgent` show which side was left out.

The comparison exits 0 for more correct answers with no new mistakes or missed obligations, 1 for a tie or regression, and 2 for invalid input. It never applies a change. These public cases measure responsibility labels. Check live task completion separately.
