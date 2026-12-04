# Multi Account Claude

An **unofficial** desktop app for quickly switching **Claude Desktop** accounts (and Claude Code CLI accounts) on Windows and macOS, built with **Rust + GPUI** (via `gpui-kit`).

> This project is not affiliated with Anthropic. The app only manages local files belonging to the user's own account, does not decrypt tokens, never performs a *Sign out*, and makes no network calls.

## Status

**Implemented; not yet tested end-to-end with real accounts.** Diagnostics and the guard have been run against Claude Desktop MSIX 18.35363.0 and macOS 18.19841.1 (Apple Silicon) on developer machines (reading key names only). Spikes S1–S7 (see [08 — Roadmap](docs/08-roadmap-and-spikes.md)) still need to be run with test accounts before the app is used for important accounts.

**Default mode: Launcher** ([ADR-0005](docs/adr/0005-launcher-as-default-mode.md)). Each account has its own Claude data folder, and this app opens Claude Desktop with `--user-data-dir`. Login files are never copied or swapped, so Claude updates do not break account switching. The main account stays in Claude's default folder. Swap mode (login swap in the main folder) remains available in "Pengaturan" (Settings).

| Part | Contents | Verification |
|---|---|---|
| `mca-core` | Login artifact manifest, version guard, effective config (`config.json` + `config.json.journal`), vault, snapshot/backup, Launcher mode (open a profile, close other Claude instances, add an account to a new folder, identity sync), Swap switch engine with write-ahead journal + recovery, update watchdog, per-profile MCP, per-profile Claude Code (`CLAUDE_CONFIG_DIR` / encrypted global swap), `.mcaprofile` export/import (age), doctor, drift detector, IPC protocol | 34 unit tests + 20 engine tests + 7 Launcher tests with a fake host (including a crash-injection matrix at every write point) + invariant property tests |
| `mca-platform` | Windows: MSIX (`PackageManager`) & Squirrel detection, quit via Restart Manager, launch via AUMID / `--user-data-dir`, `HKCU\Environment` env, junction/symlink, keyring. macOS: `NSRunningApplication`, `open -a`, Keychain. Process matching by exe path (not by name; on macOS only `Contents/MacOS/Claude`, not its helpers or `chrome_crashpad_handler`). Single instance + IPC (`interprocess`) | Process-matching unit tests (Windows + macOS process trees); run on Windows; on macOS, detection and process matching checked against a running Claude 18 |
| `mca` (CLI) | `list`, `status`, `save`, `switch`, `add`, `rename`, `set`, `delete`, `exec`, `env`, `code`, `mcp`, `parallel`, `export`, `import`, `doctor`, `recover`, `backups`, `paths` | Smoke tested on Windows; on macOS `paths`, `list`, `status`, `doctor` |
| `mca-app` (GUI) | Single-column main window (account list with colored monograms, editor below the row: name, email, color, MCP + JSON editor, Claude Code, data folder, export, delete), first-account screen, add-account flow, progress in the account row + the "Claude belum tertutup" (Claude has not closed yet) decision, recovery notice, settings (including import), diagnostics, quick switcher, tray colored by the active profile, global hotkeys, autostart, single instance | Run on Windows: rendering, quick switcher, single instance, `Reload` via IPC from the CLI. Debug build RAM: ±67 MB (tray only) / ±105 MB working set with the window open; idle CPU ±0.07%. macOS 27 (Apple Silicon, release build from the DMG): starts as a menu bar app (no Dock icon), main window, quick switcher, single instance, IPC from the CLI, quits cleanly on a Quit Apple Event; RAM ±90–115 MB. Tray icon and hotkey not yet checked by eye on macOS |

A Windows installer (NSIS, per-user) and a macOS DMG (universal, Apple Silicon + Intel) are available: see [09 — Release](docs/09-release.md). Not done yet: Windows code signing, a Developer ID signature + notarization for macOS (the scripts support it once a certificate exists), routing `claude://` deep links to profile folders (Google/SSO login), EN i18n, self-update.

## Installation (Windows)

Download `MultiAccountClaude_<version>_x64-setup.exe` from the **Releases** page and run it. No admin rights are needed; the app installs to `%LOCALAPPDATA%\Multi Account Claude` and appears in the Start menu. The installer is not signed yet, so Windows SmartScreen will show a warning: click **More info → Run anyway**. Checksums are in `SHA256SUMS.txt`.

## Installation (macOS)

Requires macOS 13 or later (Apple Silicon or Intel). Download `MultiAccountClaude_<version>_universal.dmg` from the **Releases** page, open it, and drag **Multi Account Claude** to **Applications**. The app runs in the menu bar (no Dock icon unless enabled in "Pengaturan" (Settings)).

Until the app has a Developer ID signature, macOS blocks the first launch ("Apple could not verify…"): click **Done**, then open **System Settings → Privacy & Security**, scroll down, and click **Open Anyway** next to Multi Account Claude. This is needed once per installed version. Checksums are in `SHA256SUMS.txt`.

The `mca` CLI is inside the app bundle. To use it from a terminal:

```sh
sudo mkdir -p /usr/local/bin
sudo ln -sf "/Applications/Multi Account Claude.app/Contents/MacOS/mca" /usr/local/bin/mca
```

## Build

The toolchain is pinned in [`rust-toolchain.toml`](rust-toolchain.toml) to **Rust 1.100.0** (`gpui-pre-macros 0.3.15` does not compile on 1.99). Rustup installs it automatically.

```sh
# Windows: requires MSVC + Windows SDK.
# macOS: requires full Xcode with the Metal Toolchain (see below), not just the command line tools.
cargo build --release              # mca-core, mca-platform, mca (CLI)
cargo build --release -p mca-app   # GUI (GPUI; the first compile takes a long time)
cargo test --workspace             # all tests
```

**macOS:** GPUI compiles its Metal shaders at build time, and the Command Line Tools have no `metal` compiler. Install Xcode, then:

```sh
sudo xcode-select -s /Applications/Xcode.app   # or: export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
xcodebuild -downloadComponent MetalToolchain   # only if `xcrun -f metal` fails
```

Output: `target/release/mca(.exe)` and `target/release/mca-app(.exe)`. Windows installer: `./scripts/package-windows.ps1`; macOS DMG: `./scripts/package-macos.sh` (see [09 — Release](docs/09-release.md)).

## Usage

**GUI.** Run `mca-app`.

1. First run: save the account currently logged in to Claude as the **main account**. This account stays in Claude's default folder (the one opened from the Start menu / Dock), and its files are not modified.
2. **"Tambah akun"** (Add account): the app creates a new Claude folder and opens it. Log in in that window with **email + code**; Google/SSO login comes back through `claude://` and may land in the main Claude. The login is detected automatically; then give the account a name.
3. Switch accounts: click **"Buka"** (Open) in the list, or pick an account in the tray / quick switcher. By default, the Claude of other accounts is closed first; turn off "Tutup Claude akun lain saat membuka akun" (Close other accounts' Claude when opening an account) in "Pengaturan" (Settings) to run several accounts at the same time.
4. **"Ubah"** (Edit) in an account row opens name, email, and color; **"Lanjutan"** (Advanced) contains MCP, Claude Code, data folder, and export.

- Closing the window does not quit the app. The app stays in the tray: click the icon to open it, right-click to choose an account.
- **Ctrl+Alt+C** (macOS: **⌘⌥C**) opens the quick switcher. Optional: **Ctrl+Alt+1..9** opens the n-th account directly.
- `mca-app --hidden` starts in the tray (used by autostart). `mca-app --quick` opens the quick switcher. If the app is already running, a second instance forwards the command and exits.

**CLI.**

```sh
mca save "Kerja"                 # save the currently logged-in account (main account)
mca add --name "Pribadi"         # new Claude folder + log in in that window (--mode swap for login swap)
mca list
mca switch Pribadi               # open / switch; through the GUI if it is running (one engine), otherwise directly
mca exec Kerja -- claude         # Claude Code with the profile's account (after `mca code setup Kerja`)
mca doctor                       # diagnostics, safe to share
mca recover                      # recover an interrupted switch
```

App data (profiles, login vault, backups, logs) lives in `%LOCALAPPDATA%\MultiAccountClaude` (Windows) or `~/Library/Application Support/MultiAccountClaude` (macOS). Per-profile Claude data folders live in `%USERPROFILE%\.multi-account-claude\instances` (Windows; deliberately outside AppData because MSIX Claude virtualizes writes to AppData) or `…/MultiAccountClaude/instances` (macOS). Each folder may download its own `claude-code/` (±800 MB). The location can be changed with the `MCA_HOME` env variable (useful for testing). `mca paths` shows the locations.

**Before using it for important accounts:** back up the Claude Desktop data folder, test with two test accounts, and run `mca doctor` if anything looks wrong. Login swap (Swap mode) is refused automatically when the Claude version is outside the range recorded in [`assets/auth_manifest.toml`](assets/auth_manifest.toml); Launcher mode is not subject to this guard.

## Structure

```
crates/
  mca-core      domain, vault, switch engine, journal (no UI / OS APIs; tested with a fake host)
  mca-platform  per-OS trait implementations (windows.rs / macos.rs), processes, IPC, keyring
  mca-cli       `mca` binary
  mca-app       GUI binary: GPUI + tray-icon + global-hotkey
assets/auth_manifest.toml   login artifacts per install layout + tested version ranges
docs/                       design docs (PRD, research, architecture, security, testing, roadmap, ADRs)
```

## Document map

| Document | Contents |
|---|---|
| [01 — PRD](docs/01-prd.md) | Goals, non-goals, personas, user stories, functional & non-functional requirements |
| [02 — Claude Desktop research](docs/02-claude-desktop-research.md) | Where and how Claude Desktop stores login, per platform & install type; verification status of each claim |
| [03 — Architecture](docs/03-architecture.md) | Workspace, traits, data model, storage, switch engine, parallel mode, MCP, Claude Code CLI, GPUI integration |
| [04 — Tech stack](docs/04-tech-stack.md) | Crate list, pinned versions, rationale, alternatives, toolchain, packaging |
| [05 — UI/UX](docs/05-ui-ux.md) | Wireframes of each screen, tray menu, hotkeys, onboarding, message text |
| [06 — Security](docs/06-security.md) | Threat model, controls, vault & export cryptography, logging, legal notes |
| [07 — Testing](docs/07-testing.md) | Test strategy, fixtures, crash-injection, manual E2E, CI |
| [08 — Roadmap & spikes](docs/08-roadmap-and-spikes.md) | Risk-based spikes, phases, definition of done, risk list |
| [09 — Release](docs/09-release.md) | Windows installer, macOS DMG, GitHub release steps, code signing & notarization |
| [ADR-0001](docs/adr/0001-gpui-kit-as-ui.md) | Using `gpui-kit` as the GPUI distribution |
| [ADR-0002](docs/adr/0002-hybrid-swap-and-parallel-modes.md) | Hybrid Swap + Parallel modes |
| [ADR-0003](docs/adr/0003-tray-and-hotkeys-outside-gpui.md) | Tray & hotkeys using tauri-apps crates outside GPUI |
| [ADR-0004](docs/adr/0004-claude-code-cli-via-per-profile-config-dir.md) | Claude Code CLI accounts via per-profile `CLAUDE_CONFIG_DIR` |
| [ADR-0005](docs/adr/0005-launcher-as-default-mode.md) | Launcher (own folder per account) as the default mode; profile folders outside AppData |

## Next steps

1. Test Launcher mode end-to-end on Claude 18 (spike S7): login via email + code in a new folder, a second launch bringing the window to the front, MSIX update + watchdog, Cowork in a folder outside AppData.
2. Run spikes S1–S6 for Swap mode with test accounts (starting with S1 `config.json.journal` and S2 how to close Claude), then update `auth_manifest.toml` and [02 — Research](docs/02-claude-desktop-research.md).
3. Run the manual E2E checklist in [07 — Testing](docs/07-testing.md) on Windows and macOS.
4. Phase 4: code signing (Windows) and a Developer ID certificate + notarization for the macOS DMG (scripts and the release workflow are ready; see [09 — Release](docs/09-release.md) §8).

## License

MIT or Apache-2.0, at your option ([LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE)).
