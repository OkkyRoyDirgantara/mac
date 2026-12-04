# 01 — Product Requirements (PRD)

| | |
|---|---|
| Product | Multi Account Claude (working name; binary `mca`) |
| Document version | 0.1 — 2026-12-03 |
| Status | Draft |
| Related documents | [02 Research](02-claude-desktop-research.md) · [03 Architecture](03-architecture.md) · [05 UI/UX](05-ui-ux.md) · [08 Roadmap](08-roadmap-and-spikes.md) |

## 1. Background

Claude Desktop supports only **one signed-in account** per OS user. People with more than one account (for example a personal Pro account and a work Team/Enterprise account) have to **Sign out → Sign in** every time they switch. That is slow and requires email/SSO verification again. There is also a hidden side effect: *Sign out* revokes the token on the server side.

Claude Desktop stores the login as local files in the app's data folder (details in [02 Research](02-claude-desktop-research.md)). So switching accounts can be done in two ways without logging out:

1. **Swap**: swap the login files while Claude is closed.
2. **Parallel**: run Claude with a separate data folder per account.

Several community tools have already proven both techniques. But no app yet is at once native, cross-platform, crash-safe, and aware of Claude internals such as `config.json.journal`, token rotation, and the process-name clash with Claude Code CLI.

## 2. Goals

| ID | Goal | Success metric |
|---|---|---|
| G1 | Switch Claude Desktop accounts in one action | ≤ 5 seconds excluding Claude startup time (p95) |
| G2 | Never corrupt or mix up logins | 0 cases of a profile holding the wrong account in 100 E2E test switches; every mutation has a snapshot |
| G3 | Resilient to Claude version changes | Unrecognized version → switch is refused with a clear message instead of corrupting data |
| G4 | Quick to reach at any time | Tray + global hotkey; idle app < 80 MB RAM, ~0% CPU |
| G5 | Claude Code CLI accounts are managed per profile too | New terminals automatically use the active profile's account; running CLI sessions are not disrupted |

## 3. Non-goals

- **Not** a tool for sharing accounts between people or between computers. Tokens are bound to the OS user (DPAPI/Keychain) and will not be moved.
- Does **not** decrypt, read, or send tokens anywhere. The app **makes no network calls**.
- Does **not** modify the Claude Desktop binary, inject code, or patch `app.asar`.
- Does **not** bypass usage limits, organization policies, or Anthropic's terms of service.
- Does **not** sync profiles to the cloud.
- Does **not** support Linux in the initial plan. Official Claude Desktop is not available for Linux, but the architecture does not rule it out.

## 4. Personas

| Persona | Main needs |
|---|---|
| **Hybrid dev**: has a personal account (Pro/Max) + a work account (Team/Enterprise) | Switches several times a day; different MCP servers (work has internal MCP); Claude Code CLI follows the work account during working hours |
| **Consultant**: one account per client/organization | Strict isolation between clients; wants to see two accounts side by side (Parallel mode) |
| **Power user**: main account + backup account for when the limit runs out | Switch as fast as possible via a hotkey without opening a window |

## 5. User stories

| ID | As a… | I want… | So that… | Phase |
|---|---|---|---|---|
| US-01 | new user | the app to detect Claude Desktop and save the currently signed-in account as the first profile | I don't have to log in again | 1 |
| US-02 | user | to add a second account without *Sign out* | the first account's token stays alive | 1 |
| US-03 | user | to click a profile and have Claude close and reopen with that account | I can switch accounts quickly | 1 |
| US-04 | user | to see the switch steps and be able to cancel before data is changed | I feel safe | 1 |
| US-05 | user | the app to recover automatically if it crashes in the middle of a switch | logins are not lost | 1 |
| US-06 | user | to be told when the account signed in to Claude does not match the active profile | I don't overwrite the wrong profile | 1 |
| US-07 | user | to use `mca switch kantor` from a terminal/script | I can automate | 1 |
| US-08 | user | to pick an account from the tray or the `Ctrl+Alt+C` hotkey | I don't have to open a window | 2 |
| US-09 | user | each profile to have its own list of MCP servers | work tools don't show up in the personal account | 2 |
| US-10 | developer | new terminals to use the active profile's Claude Code account, and `mca exec klien-a -- claude` for another account | CLI and Desktop stay consistent | 2 |
| US-11 | consultant | to open two Claude accounts side by side | I can compare/work in parallel | 3 |
| US-12 | consultant | parallel instances to reopen automatically after Claude updates | I don't lose my setup | 3 |
| US-13 | user | to export profiles to a password-encrypted file | I have a backup | 4 |

## 6. Functional requirements

| ID | Requirement | Phase |
|---|---|---|
| FR-01 | Detect the Claude Desktop installation: new MSIX (`Claude-Data`), old MSIX (`Packages\…\LocalCache`), Squirrel (`%APPDATA%\Claude`), macOS. The location can be overridden manually. Detection is repeated before every launch. | 1 |
| FR-02 | Onboarding: save the currently signed-in account as the first profile, plus an explanation of "don't Sign out". | 1 |
| FR-03 | Add account: capture the active account → clear the live login artifacts (not Sign out) → open Claude → detect the new account's UUID → save it as a profile. | 1 |
| FR-04 | Profile list: name, color, email hint (filled in manually), mode, status (`Ready`/`NeedsLogin`/`Unsaved`/`Broken`), last used. | 1 |
| FR-05 | Swap-mode switch following the state machine in [03 Architecture §8](03-architecture.md#8-switch-engine-swap-mode), with a per-step progress dialog. | 1 |
| FR-06 | Close Claude gracefully (Windows Restart Manager, macOS `terminate`). On timeout, ask the user: wait / force close / cancel. | 1 |
| FR-07 | Post-switch verification based on data written by Claude itself. | 1 |
| FR-08 | Automatic snapshot before every mutation (ring of 10, configurable) and a recovery screen. | 1 |
| FR-09 | Crash recovery via a write-ahead journal when the app is opened again. | 1 |
| FR-10 | Rename, change color, delete profiles (delete = delete the vault, with confirmation). | 1 |
| FR-11 | Compatibility guard: switching is refused when the layout/version is outside `auth_manifest.toml`. | 1 |
| FR-12 | `mca` CLI: `list`, `switch`, `add`, `status`, `doctor`. `doctor` diagnoses location, layout, UUID drift, and profile status. | 1 |
| FR-13 | Tray icon with a quick-switch menu and the active account's status. | 2 |
| FR-14 | Global hotkey for the quick switcher (default `Ctrl+Alt+C` / `Cmd+Opt+C`) and optional per-profile hotkeys. | 2 |
| FR-15 | Launch at login (optional). | 2 |
| FR-16 | Per-profile MCP: `Shared` or `PerProfile` policy (only the `mcpServers` key), editor with JSON validation. | 2 |
| FR-17 | Per-profile Claude Code CLI via `CLAUDE_CONFIG_DIR`: `mca exec <profile> -- <cmd>`, default env for new terminals, settings/skills shared via links. | 2 |
| FR-18 | Launcher mode (default, [ADR-0005](adr/0005-launcher-as-default-mode.md)): each account has its own Claude data folder and is opened by the app; option "one Claude at a time" (default) or running concurrently. | 1 |
| FR-19 | Update watchdog: relaunch parallel instances after Claude updates. | 3 |
| FR-20 | Convert profiles Swap ↔ Parallel (moves the login, does not copy it). | 3 |
| FR-21 | Encrypted profile export/import (`.mcaprofile`, `age` passphrase). | 4 |
| FR-22 | Route `claude://` deep links to the instance that is currently signing in (optional, if spike S7 succeeds). | 4 |
| FR-23 | Bilingual ID/EN interface. | 2 (optional) |

## 7. Non-functional requirements

| ID | Category | Requirement |
|---|---|---|
| NFR-01 | Performance | Switch ≤ 5 seconds excluding Claude startup time (p95). Default quit timeout 15 seconds. App ready < 1 second after opening. |
| NFR-02 | Resources | Idle < 80 MB RAM, ~0% CPU. No aggressive polling: status is monitored with light polling every 2.5 seconds (measured ~0.07% CPU). |
| NFR-03 | Integrity | No mutation of Claude files without a snapshot; atomic writes; a crash at any step can be recovered. |
| NFR-04 | Privacy | No network calls. Logs never contain token values, cookies, or credential contents. |
| NFR-05 | Compatibility | Windows 10 22H2+ / 11 (x64; ARM64 best-effort), macOS 13+ (Apple Silicon & Intel; lower bound confirmed in spike S8). |
| NFR-06 | Update resilience | Login artifact locations are defined in a data manifest (`auth_manifest.toml`), not hard-coded. Unknown layout → fail-safe. |
| NFR-07 | Accessibility | All actions can be performed with the keyboard; visible focus; sufficient contrast in light/dark themes. |
| NFR-08 | Distribution | Installer < 30 MB; Windows signed with Authenticode, macOS Developer ID + notarization (Phase 4). |
| NFR-09 | Observability | Daily rotating logs (kept for 7 days) in the app folder, plus `mca doctor` for a diagnostic report that is safe to share. |

## 8. Assumptions & constraints

- The user owns all managed accounts and uses them in accordance with Anthropic's terms.
- One OS user = one set of profiles. Tokens cannot be used across OS users or across machines.
- Claude Desktop's data structure can change without notice. The app must detect changes and stop safely.
- **Never click *Sign out* in Claude** for an account that is already saved, because the server-side token is revoked as well. The app explains this during onboarding.
- Parallel mode depends on `--user-data-dir` support (MSIX ≥ 3.1623.0) and has inherent limitations: only 1 Cowork, updates close all instances, deep links can go astray.

## 9. Glossary

| Term | Meaning |
|---|---|
| **Profile** | One Claude account managed by the app, together with its settings (name, color, mode, MCP, CLI) |
| **Data dir** | Claude Desktop's data folder (Electron `userData`), for example `%LOCALAPPDATA%\Claude-Data\claude_pzs8sxrjxfjjc` |
| **Default instance** | Claude Desktop running with the default data dir (without `--user-data-dir`) |
| **Login artifact** | A file/key that represents a login session: `oauth:*` keys + `lastKnownAccountUuid` in `config.json`, `Cookies`, etc. |
| **Capture** | Copying login artifacts from the live data dir into the profile vault |
| **Restore** | Installing login artifacts from the profile vault into the live data dir |
| **Vault** | This app's per-profile storage folder for login artifacts |
| **Snapshot** | A full copy of the live login artifacts, made before every switch, for recovery |
| **Swap** | Mode with one active account: the login is swapped while Claude is closed |
| **Parallel** | Mode with several accounts running concurrently, each with its own data dir |
