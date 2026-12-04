# 04 — Tech Stack

The versions below are the latest as of 2026-12-03 (from research). Crates marked "latest stable" have not had their versions checked specifically and will be pinned during scaffolding. All versions are locked in `[workspace.dependencies]` and `Cargo.lock` is committed.

## 1. Toolchain

| Item | Decision | Notes |
|---|---|---|
| Rust | `rust-toolchain.toml` pinned to **1.100.0** (decided during implementation, see S8) | `gpui-pre-macros 0.3.15` uses `str::trim_prefix`, which is not yet stable in 1.99.1 (error E0658), so 1.100.0 is the lower bound. Other lower bounds: `tray-icon` ≥ 1.92, `sysinfo` ≥ 1.95, `std::fs::File::lock` ≥ 1.89 |
| Edition | 2024 | |
| Target | `x86_64-pc-windows-msvc`, `aarch64-apple-darwin`, `x86_64-apple-darwin` | Windows ARM64 best-effort (GPUI is weak there) |
| Windows build | MSVC + Windows SDK (VS Build Tools 2026 already installed) | GPUI uses DirectX 11 + DirectWrite |
| macOS build | Xcode command line tools | GPUI uses Metal |

## 2. UI

| Crate | Version | Role | Rationale | Alternative |
|---|---|---|---|---|
| `gpui-kit` | **=0.12.0** | UI components (List, VirtualList, Input, Button, Dialog, Sheet, Notification, Tabs, Sidebar, Form, Select, Theme, TitleBar, Settings…) + GPUI re-export | About 80 ready-made components, cross-platform, Apache-2.0, weekly releases, used in a production app (Longbridge Pro) | Building our own components on plain GPUI |
| `gpui-pre` (via `gpui-kit`) | 0.3.15 | GPUI framework (weekly Zed snapshot) | `gpui` 0.2.2 on crates.io has not been updated for a year | Git dependency on `zed-industries/zed` (more fragile: trait conflict `E0277` when GPUI sources get mixed) |

Decision details are in [ADR-0001](adr/0001-gpui-kit-as-ui.md). Upgrade rule: pinned **exact** (`=`) and upgraded at most once a month via a checklist (build on both OSes, view tests, manual smoke test).

## 3. System integration

| Crate | Version | Role | Notes |
|---|---|---|---|
| `tray-icon` | 0.28.0 | Tray icon | Must be created on a thread that has a Win32 message loop (the GPUI main thread); the main thread on macOS |
| `muda` | 0.22.1 (via `tray_icon::menu`) | Tray menu (native) | Used through the `tray_icon::menu` re-export so its version always matches `tray-icon` (muda handlers only receive events from the same version). The tray menu has its own modal loop, so handlers only send events |
| `global-hotkey` | 0.11.0 | Global hotkey (`RegisterHotKey` / Carbon) | Registration failures must be shown to the user |
| `gpui-tray` | 0.3.0 | *Alternative* tray based on the GPUI event loop | Compatibility with `gpui-pre 0.3.15` not yet verified |
| `auto-launch` | 0.6.0 | Launch at login (Run registry key / SMAppService) | |
| `interprocess` | 2.4.11 | Single instance + IPC (named pipe / unix socket) | Replaces the unmaintained `single-instance` |
| `sysinfo` | 0.40.5 | Process list + exe path + cmdline | MSRV 1.95 |
| ~~`notify`~~ | — | Not used | Replaced by light polling every 2.5 seconds (see [03 §15](03-architecture.md#15-concurrency-locks-and-ipc)): the "active" status also depends on Claude processes, which produce no file events |
| `directories` | 6.0.0 | Per-OS app folder locations | |
| `raw-window-handle` | 0.6 | HWND for `SetForegroundWindow` | Verified on Windows (window is brought to the front on a second instance / hotkey / tray) |
| `windows` | 0.101.0 | Windows API | Features: `Win32_Foundation`, `Win32_System_RestartManager`, `Win32_System_Threading`, `Win32_System_Com`, `Win32_UI_Shell` (IApplicationActivationManager), `Win32_UI_WindowsAndMessaging`, `Win32_System_Registry`, `Win32_Security_Authorization`, `Management_Deployment` (PackageManager) |
| `objc2`, `objc2-foundation`, `objc2-app-kit` | latest stable | `NSRunningApplication`, `NSWorkspace`, activation policy | macOS only |
| `security-framework` | latest stable | Keychain item attributes (fingerprint), Claude Code Keychain (GlobalSwap) | macOS only |

## 4. Data, cryptography, and utilities

| Crate | Version | Role |
|---|---|---|
| `serde`, `serde_json` (`preserve_order` feature) | latest stable | Parse/write `config.json` without changing key order |
| `toml` | latest stable | `settings.toml`, `profile.toml`, `auth_manifest.toml` |
| `semver` | latest stable | Claude version ranges in the manifest |
| `uuid`, `chrono` | latest stable | Profile IDs, timestamps |
| `sha2` | latest stable | `config.json.journal` header validation, vault checksums, fingerprints |
| `tempfile` | latest stable | Atomic writes (temp in the same folder → persist) |
| `tar` | latest stable | Export archive |
| `age` | latest stable | Passphrase-based export encryption (scrypt) |
| `chacha20poly1305` | latest stable | Encryption of `cli-secret.bin` (GlobalSwap) |
| `keyring` | 4.2.0 | Vault key in Credential Manager / Keychain. Since v4 it is split into `keyring-core` + per-platform stores; features are chosen during scaffolding |
| `secrecy`, `zeroize` | latest stable | Wrapping sensitive values (`[redacted]`), wiping them from memory |
| `async-channel` | latest stable | Bridge for tray/hotkey/engine events → GPUI tasks |

## 5. CLI, error, logging, i18n

| Crate | Role |
|---|---|
| `clap` 4 (derive) | `mca` binary: `list`, `switch`, `add`, `status`, `exec`, `env`, `export`, `import`, `doctor` |
| `thiserror` | Typed errors in `mca-core` |
| `anyhow` | Errors with context in the binaries |
| `tracing`, `tracing-subscriber`, `tracing-appender` | Structured logs, daily rolling |
| `rust-i18n` (optional) | ID/EN text |

## 6. Testing & quality

| Tool | Role |
|---|---|
| `cargo-nextest` | Test runner |
| `insta` | Snapshots of merged `config.json`, `doctor` output |
| `assert_fs`, `tempfile` | Fake data dir fixtures |
| `proptest` | Invariant property tests (unique UUIDs, roundtrip) |
| GPUI test context (`#[gpui::test]`) | View state tests |
| `cargo-deny` | Advisories, licenses, crate sources |
| `clippy`, `rustfmt` | Lint & format (must pass in CI) |

## 7. Packaging & distribution

| Tool | Role | Notes |
|---|---|---|
| `cargo-packager` 0.11.8 | Windows: **per-user NSIS** installer (no admin); macOS: `.app` + DMG, notarization via `notarytool`, staple | Used for Windows: `scripts/package-windows.ps1`, configuration in `crates/mca-app/Cargo.toml` ([09 — Release](09-release.md)). Also has an updater module |
| `winresource` 0.1 | Embeds the icon and version info into `mca-app.exe` (`build.rs`) | Requires `rc.exe` from the Windows SDK |
| Authenticode | Windows code signing (reduces SmartScreen warnings) | OV certificate or a cloud signing service |
| Apple Developer ID | macOS code signing + notarization | Credentials via `APPLE_*` env vars in CI |
| GitHub Releases → winget, Homebrew cask | Distribution | Draft release created automatically from `v*` tags (`.github/workflows/release.yml`); winget/Homebrew not yet |

> **Do not package this app as MSIX.** MSIX file virtualization can redirect writes to AppData, while the app must write to Claude's data dir and `%APPDATA%\MultiAccountClaude\instances`. So use NSIS (no package).

## 8. Example workspace `Cargo.toml`

```toml
[workspace]
resolver = "3"
members = ["crates/mca-core", "crates/mca-platform", "crates/mca-cli", "crates/mca-app"]

[workspace.package]
edition = "2024"
rust-version = "1.100"          # gpui-pre-macros 0.3.15 needs 1.100
license = "MIT OR Apache-2.0"   # open decision, see 08 Roadmap

[workspace.dependencies]
# UI
gpui-kit = "=0.12.0"
# system
tray-icon = "0.28"
global-hotkey = "0.11"
auto-launch = "0.6"
interprocess = "2.4"
sysinfo = "0.40"
directories = "6"
keyring = "4.2"
windows = { version = "0.101", features = [
  "Win32_Foundation", "Win32_System_RestartManager", "Win32_System_Threading",
  "Win32_System_Com", "Win32_UI_Shell", "Win32_UI_WindowsAndMessaging",
  "Win32_System_Registry", "Win32_Security_Authorization", "Management_Deployment",
] }
# data
serde = { version = "1", features = ["derive"] }
serde_json = { version = "1", features = ["preserve_order"] }
# … the full list is in the root Cargo.toml
```

## 9. Deliberately not used

| Not used | Reason |
|---|---|
| Tokio / other async runtimes in the UI | GPUI has its own executor; the core engine is blocking and runs on a background thread |
| Electron / Tauri / egui / iced | The user chose GPUI. Only Tauri's small crates are used (`tray-icon`, `muda`, `global-hotkey`) |
| Cookies/DPAPI reader libraries (e.g. Chromium decryption) | Violates the "never decrypt tokens" principle |
| HTTP crates | The app makes no network calls |
