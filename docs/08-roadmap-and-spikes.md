# 08 — Roadmap & Spikes

Work is ordered by risk. The hardest part of this project is Claude Desktop's undocumented internal behavior, not the UI or Rust. That is why Phase 0 proves the most important assumptions before production code is written.

The estimates below are rough, for a single developer.

## 1. Phase 0 — Spikes

Spikes are done with test accounts, preferably in a VM or a separate OS user, with a backup of the data dir before every attempt. The result of each spike is recorded in `docs/spike/Sx-*.md` and updates [02 Research](02-claude-desktop-research.md) and `auth_manifest.toml`.

| ID | Question | Method | Passes if | If it fails | Timebox |
|---|---|---|---|---|---|
| **S1** | How does Claude treat `config.json.journal`? | With Claude closed: (a) change a non-auth key only in `config.json`; (b) delete the journal; (c) corrupt the hash; (d) compare the third header value across writes. Open Claude, observe which values it uses and `main.log` | There is a write procedure Claude always honors (guess: write `config.json` + delete the journal) | Regenerate the journal with the correct header (requires understanding the third value), or write both | 1 day |
| **S2** | What is the cleanest way to close Claude? | Compare tray Quit (manual), Restart Manager `RmShutdown`, `WM_CLOSE`, `taskkill /F`; on macOS `terminate()`. Observe `lastQuitCleanup`, `interruptedByQuitAt`, child processes, `Cookies-journal`, exit time | RM (Win) / `terminate` (mac) produce a clean quit in ≤ 10 seconds in 20/20 attempts | Guide the user to close it from the tray, or force kill + require an empty `Cookies-journal` | 1 day |
| **S3** | Does a capture stay valid over time, and what happens when a stale capture is restored? | Two test accounts: A→B, wait ≥ 48 hours (ideally 7 days), B→A. A separate test account: deliberately restore an old capture after the token has been rotated | The latest capture stays logged in after ≥ 48 hours; stale-capture behavior is known | Show an estimated validity period + a re-login flow; suggest Parallel mode for rarely used accounts | 3 calendar days (little effort) |
| **S4** | What does Claude do when the account changes? | After restoring B: inspect `IndexedDB`, `Local Storage`, `local-agent-mode-sessions`, `plan-usage-history.json`, `cowork-enabled-cli-ops.json`, org settings in `claude_desktop_config.json`; check whether A's data is visible in B | Decision on the `minimal` vs `full` tier and the final manifest contents | Add extra files to the manifest or clear specific caches on restore | 1 day |
| **S5** | What happens when an update occurs in the middle of a switch? | Install an old version and let it update; test update-on-quit (`for_update`), an MSIX update while closed, migration from the old MSIX folder → `Claude-Data` | The guard and `ConfirmClean` detect every case; detection picks the new folder after migration | Add conditions to the guard; ask the user to open Claude once after an update | 1 day |
| **S6** | Does `CLAUDE_CONFIG_DIR` fully isolate the CLI login? | Two config folders, log in with two accounts, run them at the same time. Check the location of `.claude.json`, `.credentials.json`, the Keychain item names on macOS, org files (`policy-limits.json`). Test sharing `settings.json`/`skills` via junction/hard link/symlink. Find where Desktop's built-in Claude Code gets its login | Two CLI accounts run at the same time without overwriting each other; sharing links hold up | Use GlobalSwap mode only, under strict conditions; or copy (not link) the shared items | 1 day |
| **S7** | Is Parallel mode viable? | Seed `Local State` into a new data dir → log in → move the login between data dirs (conversion). Test overriding the `claude://` handler in `HKCU\Software\Classes` vs the MSIX registration. Test Cowork & MCP in a non-default instance | Conversion without re-login; Cowork/MCP limitations documented; deep link routing works or is declared not viable | Conversion = re-login; deep links dropped from scope | 1.5 days |
| **S8** | Is the GPUI stack ready? | Hello world with `gpui-kit 0.12` on Win + mac with rustc 1.99.1 and 1.100.0; `tray-icon` + `muda` + `global-hotkey` on the main thread with a channel bridge; close/recreate windows; `SetForegroundWindow` via `raw-window-handle`; macOS Accessory; measure idle RAM; verify Claude's bundle id on macOS | Everything works; idle RAM < 80 MB; toolchain version decided | Use `gpui-tray`; or a small helper process for the tray | 1.5 days |

**Phase 0 total: ±2 weeks** (S3 runs in parallel because it is only waiting for time to pass).

### S8 results (Windows, 2026-12-03)

- `gpui-kit 0.12.0` compiles and runs with **Rust 1.100.0**. Rust 1.99.1 fails (`gpui-pre-macros` uses `str::trim_prefix`, E0658), so the toolchain is pinned to 1.100.0.
- `tray-icon` + `global-hotkey` are created on the GPUI main thread inside the `run` callback; events are forwarded via `async-channel` to `cx.spawn`. The menu uses `tray_icon::menu` (the same muda version).
- Main window closed → the app stays alive (`QuitMode::Explicit`); it is recreated from the tray/hotkey/a second instance and brought to the front with `SetForegroundWindow` (HWND via `raw-window-handle`) after the second instance calls `AllowSetForegroundWindow`.
- Quick switcher = a `WindowKind::PopUp` window (on Windows: `WS_EX_TOOLWINDOW | WS_EX_TOPMOST`, no taskbar button) that closes when it loses focus.
- RAM (debug build): ±67 MB working set in the tray, ±105 MB (64 MB private) with the window open; idle CPU ±0.07% with a 2.5-second polling watcher. Release build not measured yet.
- macOS: `gpui-pre-apple` compiles Metal shaders in its build script, so the GUI cannot be cross-checked from Windows. See the macOS results below.

### S8 results (macOS 27, Apple Silicon, 2026-12-04)

- Builds with Rust 1.100.0 and **full Xcode + Metal Toolchain** (Xcode 26.4); the Command Line Tools alone have no `metal`. fmt, clippy `-D warnings`, and all tests pass.
- Release build from the DMG: starts as an *Accessory* app (no Dock icon), main window, quick switcher (`--quick` from a second instance), single instance + IPC from the CLI, quits cleanly on a Quit Apple Event. RAM ±90–115 MB, idle CPU ±0.3–1.2% with the window open (one process snapshot costs ±4–6 ms; the watcher polls every 2.5 s). Tray icon and the ⌘⌥C hotkey still need a visual check.
- Claude Desktop 18.19841.1: bundle id `com.anthropic.claudefordesktop` confirmed. Its `chrome_crashpad_handler` runs without `--type=` with launchd as parent; process matching on macOS therefore only accepts `Contents/MacOS/Claude` (before, it was counted as a second main instance, and since it is not an app that can be asked to quit, opening a profile while the main Claude ran would have failed).
- `NSRunningApplication.terminate()` works from a binary signed with the hardened runtime and no entitlements, so notarization needs no Apple Events entitlement.
- The version guard (macOS layout tested `<7.0.0`) blocked onboarding (saving the main account) and opening the already-active main account on Claude 18, although neither writes login files. Now only a real login swap needs a tested version; on an untested version the main login is simply not captured into the vault.

### Implementation status

The code for Phases 1–3 and part of Phase 4 (export/import) is written and passes the automated tests with a fake host (see README). Not done yet: spikes S1–S7 with the real Claude Desktop, manual E2E, macOS testing, installer + signing, deep link routing, EN i18n.

## 2. Next phases

| Phase | Contents | Requirements | Estimate |
|---|---|---|---|
| **1 — MVP** | `mca-core` (manifest, guard, effective config, vault, Swap engine, journal, recovery, identification), `mca-platform` (Win + mac), `mca` CLI (`list`, `switch`, `add`, `status`, `doctor`), GUI: onboarding, main window, add account, progress dialog, recovery, basic settings. Unsigned dev builds | FR-01 – FR-12 | 4–6 weeks |
| **2 — Quick access & integration** | Tray, global hotkeys, quick switcher, autostart, per-profile MCP + editor, per-profile Claude Code (`mca exec`, `mca env`, default env, sharing links), ID/EN i18n (optional) | FR-13 – FR-17, FR-23 | 2–3 weeks |
| **3 — Parallel** | Per-profile data dir, `Local State` seeding, parallel launch, instance identification, update watchdog, mode conversion, Cowork/MCP warnings | FR-18 – FR-20 | 2–3 weeks |
| **4 — Public release** | `.mcaprofile` export/import, deep link routing (if S7 is viable), signing + notarization, installer, winget/Homebrew cask, opt-in self-update | FR-21, FR-22, NFR-08 | 2 weeks |

## 3. Definition of done

**All phases**
- CI green on Windows and macOS (fmt, clippy `-D warnings`, nextest, `cargo deny`).
- Documents in `docs/` updated (including the manifest and the research when there are new findings).
- No `TODO` without an issue number in merged code.

**Phase 1 (additional)**
- All test cases in [07 Testing §3](07-testing.md#3-core-test-cases) and the crash-injection matrix pass for all layouts.
- The E2E checklist items for onboarding, add account, switch 10×, kill in the middle of a switch, and update on quit pass on Windows 11 MSIX and macOS.
- `mca doctor` produces a report without secrets (scanner passes).

**Phase 2**
- Tray and hotkeys work on both OSes, including while another app has focus and when a hotkey conflicts.
- Two Claude Code CLI accounts run at the same time without overwriting each other.

**Phase 3**
- Swap ↔ Parallel conversion without re-login (Windows and macOS).
- Watchdog tested with a real Claude update.

**Phase 4**
- Signed, notarized installer, checksums published, security checklist [06 §8](06-security.md#8-security-checklist-per-release) passes.

## 4. Risk register

| ID | Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|---|
| R1 | Claude changes the login storage format/location | High | High | Data-driven manifest, version guard, drift detector, `doctor`; update the manifest without a code release |
| R2 | The GPUI / `gpui-kit` API changes drastically | High | Medium | Exact pin, GPUI only in `mca-app`, scheduled upgrades with a checklist |
| R3 | Claude cannot be closed cleanly by a program | Medium | High | Spike S2; fallback to manual guidance + force kill with a `Cookies-journal` check |
| R4 | Token rotation makes captures expire quickly | Medium | High | Capture-before-restore, only the latest capture, spike S3, a clear `NeedsLogin` status |
| R5 | MSIX updates break Parallel mode | High | Medium | Watchdog, version gate, Parallel is optional |
| R6 | `tray-icon`/`global-hotkey` do not get along with the GPUI loop | Low | Medium | Spike S8; alternative `gpui-tray` or a helper process |
| R7 | A process name clash causes the wrong process to be closed | Medium | High | Path + argument matching, dedicated tests, force kill confirmation |
| R8 | Anthropic's policies/terms change regarding multiple accounts | Low | High | No network/token access; a clear "unofficial" position; monitor the terms |
| R9 | Cost & complexity of signing/notarization | Medium | Low | Deferred to Phase 4; unsigned dev builds for personal use |
| R10 | Default hotkey conflicts with other apps | Medium | Low | Configurable, message when registration fails |

## 5. Open decisions

| Topic | Options | When to decide |
|---|---|---|
| Final name & icon | "Multi Account Claude" (working name) or another neutral name without trademarks | Before Phase 4 |
| License | MIT OR Apache-2.0 (common in the Rust ecosystem) / proprietary | Before the repo goes public |
| Distribution channels | GitHub Releases only / + winget + Homebrew cask | Phase 4 |
| ~~Minimum macOS version~~ | **Decided: 13.0** (`LSMinimumSystemVersion`, `MACOSX_DEPLOYMENT_TARGET`); GPUI's shaders need 12.0+. Only tested on macOS 27 so far | Done |
| Squirrel support | Keep supporting it or MSIX only | After S5 (if Anthropic stops distributing Squirrel) |
| Default artifact tier | `minimal` or `full` | After S4 |
| ~~Toolchain~~ | **Decided: 1.100.0** (gpui-pre-macros 0.3.15 does not compile on 1.99.1) | Done |
