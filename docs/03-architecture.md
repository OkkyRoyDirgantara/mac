# 03 — Architecture

This document describes the technical shape of the application: crate layout, traits, data model, storage, and the main flows. Facts about Claude Desktop that the design builds on are in [02 Research](02-claude-desktop-research.md), and crate choices are in [04 Tech stack](04-tech-stack.md).

> The Rust code snippets in this document are **illustrative**. Type names and signatures will be adjusted during implementation, especially for the fast-changing GPUI API.

## 1. System overview

```mermaid
flowchart LR
    U[User] -->|click / tray / hotkey| APP[mca-app GUI]
    U -->|terminal| CLI[mca CLI]
    CLI <-->|IPC local socket| APP
    APP --> CORE[mca-core]
    CLI --> CORE
    CORE --> PLAT[mca-platform]
    PLAT -->|detect / quit / launch| CD[Claude Desktop]
    CORE -->|capture / restore| DD[(Claude data dir)]
    CORE -->|read / write| VAULT[(Profile vault)]
    CORE -->|config dir / env| CC[Claude Code CLI]
```

Principles:
1. **Core without UI and without OS APIs.** All switch logic lives in `mca-core` and can be tested with fakes + temporary folders.
2. **Live data is the source of truth.** The active account's identity is always read from Claude's data dir, not from the app's database.
3. **Fail-safe.** When in doubt → stop before changing Claude's files.
4. **Opaque blob.** Tokens and cookies are moved as is and never decrypted.

## 2. Workspace structure

```
multi-account-claude/
├─ Cargo.toml                 [workspace] + [workspace.dependencies] (versions pinned in one place)
├─ Cargo.lock                 committed
├─ rust-toolchain.toml        pinned (see 04 Tech stack)
├─ deny.toml                  cargo-deny: advisories, licenses, sources
├─ assets/
│  ├─ auth_manifest.toml      login artifact layout per platform/version (embedded + overridable)
│  └─ icons/                  app & tray icons (light/dark)
├─ crates/
│  ├─ mca-core/               domain, vault, switch engine, journal, manifest, MCP merge, export
│  ├─ mca-platform/           per-OS trait impls: src/windows/*.rs, src/macos/*.rs
│  ├─ mca-cli/                `mca` binary
│  └─ mca-app/                GUI binary (GPUI + gpui-kit + tray + hotkey)
├─ tests/fixtures/            fake data dir generator (see 07 Testing)
└─ docs/
```

## 3. Dependency rules

```mermaid
flowchart TD
    app[mca-app] --> core[mca-core]
    app --> platform[mca-platform]
    cli[mca-cli] --> core
    cli --> platform
    platform --> core
```

- `mca-core` defines the traits. `mca-platform` implements them (dependency inversion). The binaries (`mca-app`, `mca-cli`) wire the two together.
- Only `mca-app` depends on GPUI, so GPUI API changes do not touch the core logic.
- `mca-core` does not use an async runtime. Engine functions are blocking and are run on a background thread by the caller.

## 4. Traits and module boundaries

```rust
// mca-core::host
pub enum InstallKind { MsixClaudeData, MsixLegacy, Squirrel, MacApp }

pub struct ClaudeInstall {
    pub kind: InstallKind,
    pub version: semver::Version,       // e.g. 3.1623.0
    pub exe: PathBuf,                   // always re-resolved before launch
    pub default_data_dir: PathBuf,
    pub aumid: Option<String>,          // MSIX: "Claude_pzs8sxrjxfjjc!Claude"
    pub bundle_id: Option<String>,      // macOS (verified in spike S8)
}

pub struct ClaudeInstance {
    pub pid: u32,
    pub started_at: u64,                // for Restart Manager (RM_UNIQUE_PROCESS)
    pub data_dir: Option<PathBuf>,      // None = default instance
}

pub enum QuitOutcome { Exited, TimedOut }

pub trait ClaudeHost: Send + Sync {
    fn detect(&self) -> Result<Vec<ClaudeInstall>, HostError>;
    /// Main process only (no `--type=`), matched by exe path + `--user-data-dir`.
    fn instances(&self, install: &ClaudeInstall) -> Result<Vec<ClaudeInstance>, HostError>;
    fn quit_gracefully(&self, inst: &ClaudeInstance, timeout: Duration) -> Result<QuitOutcome, HostError>;
    fn force_kill(&self, inst: &ClaudeInstance) -> Result<(), HostError>;
    fn launch(&self, install: &ClaudeInstall, data_dir: Option<&Path>) -> Result<u32, HostError>;
}

pub trait KeyFingerprint: Send + Sync {
    /// Windows: truncated SHA-256 of `os_crypt.encrypted_key` (still encrypted).
    /// macOS: hash of the "Claude Safe Storage" Keychain item's attributes (without reading the secret).
    fn fingerprint(&self, data_dir: &Path) -> Result<Fingerprint, HostError>;
}

pub trait CliEnv: Send + Sync {
    fn set_default_config_dir(&self, dir: Option<&Path>) -> Result<(), HostError>;
    fn running_claude_code(&self) -> Result<Vec<ProcInfo>, HostError>;
}

pub trait SecretStore: Send + Sync {
    fn vault_key(&self) -> Result<zeroize::Zeroizing<[u8; 32]>, HostError>; // created once, stored in the keyring
}
```

### Per-OS implementation (`mca-platform`)

| Function | Windows | macOS |
|---|---|---|
| `detect` | `PackageManager::FindPackagesByPackageFamilyName("Claude_pzs8sxrjxfjjc")` for the current user → `InstalledLocation` + version. Squirrel: the highest-version `%LOCALAPPDATA%\AnthropicClaude\app-*`. | `NSWorkspace` URL for the bundle id, version from `Info.plist` |
| Data dir selection | Candidate order: `Claude-Data\claude_pzs8sxrjxfjjc` → `Packages\…\LocalCache\Roaming\Claude` → `%APPDATA%\Claude`. Candidates with a `.user-data-left.*` marker or without `config.json` are ignored. If more than one remains, take the one with the newest `config.json`/journal, then ask the user to confirm. Can be overridden in settings. | `~/Library/Application Support/Claude` |
| `instances` | `sysinfo` (exe + cmdline). The exe must be in `InstalledLocation` / `AnthropicClaude\app-*`. **Never** matches by the name `claude.exe`, because that collides with the Claude Code CLI. | `NSRunningApplication.runningApplicationsWithBundleIdentifier` + cmdline from `sysinfo` |
| `quit_gracefully` | **Restart Manager**: `RmStartSession` → `RmRegisterResources` (RM_UNIQUE_PROCESS = pid + start time) → `RmShutdown(0)` → `RmEndSession`. Then wait for the whole process tree to exit. | `NSRunningApplication.terminate()` (Apple Event quit), wait until `isTerminated` |
| `force_kill` | `TerminateProcess` on the process tree (only after user consent) | `forceTerminate()` |
| default `launch` | `IApplicationActivationManager::ActivateApplication(aumid)` (MSIX); exe (Squirrel) | `open -a Claude` |
| parallel `launch` | `<InstalledLocation>\app\Claude.exe --user-data-dir=<dir>` (MSIX ≥ 3.1623.0) | `open -n -a Claude --args --user-data-dir=<dir>` |
| `fingerprint` | Read the `Local State` JSON → `os_crypt.encrypted_key` → SHA-256 → first 16 hex | `security-framework`: item attributes (service, account, creation date) → hash |
| `set_default_config_dir` | `HKCU\Environment\CLAUDE_CONFIG_DIR` + broadcast `WM_SETTINGCHANGE("Environment")` | Write `~/.config/mca/env`, read by `eval "$(mca env)"` in the shell rc |
| `vault_key` | `keyring` (Windows Credential Manager) | `keyring` (Keychain) |

All COM/WinRT calls run on a background thread that calls `CoInitializeEx` itself, not on the UI thread.

## 5. Data model

```rust
pub struct Profile {
    pub id: ProfileId,                       // app-owned UUID v4
    pub name: String,
    pub color: ProfileColor,
    pub email_hint: Option<String>,          // filled in by the user; not read from the token
    pub account_uuid: Option<AccountUuid>,   // from lastKnownAccountUuid; UNIQUE across profiles
    pub mode: ProfileMode,
    pub mcp: McpPolicy,
    pub cli: CliLink,
    pub status: ProfileStatus,
    pub key_fingerprint: Option<Fingerprint>,
    pub captured_at: Option<DateTime<Utc>>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub hotkey: Option<String>,              // e.g. "ctrl-alt-2"
}

pub enum ProfileMode   { Swap, Parallel { data_dir: PathBuf } }
pub enum McpPolicy     { Shared, PerProfile }
pub enum CliLink       { None, ConfigDir { dir: PathBuf }, GlobalSwap }
pub enum ProfileStatus { Ready, NeedsLogin, Unsaved, Broken(String) }
// "Active" is not stored: it is computed from live UUID == account_uuid.
```

`settings.toml`:

```toml
schema = 1
data_dir_override = ""            # empty = auto-detect
auth_tier = "minimal"             # minimal | full
backup_keep = 10
quit_timeout_secs = 15
verify_timeout_secs = 60
launch_after_switch = true
cli_follows_active_profile = true # default env for new terminals follows the active profile
autostart = false
language = "id"                   # id | en
[hotkeys]
quick_switcher = "ctrl-alt-c"     # macOS: "cmd-alt-c"
[parallel]
relaunch_after_update = "ask"     # ask | auto | never
```

`profiles/<id>/profile.toml` contains the serialized `Profile` (no secrets).

## 6. Storage layout

```
%LOCALAPPDATA%\MultiAccountClaude\                (macOS: ~/Library/Application Support/MultiAccountClaude/)
├─ settings.toml
├─ mcp-shared.json                 mcpServers for profiles with the Shared policy
├─ profiles\
│  └─ <profile-id>\
│     ├─ profile.toml
│     ├─ vault\                    LATEST capture only (replaced atomically: vault.tmp → vault)
│     │  ├─ auth.json              { "<key>": <encrypted value as is> } from the effective config
│     │  ├─ Cookies                byte-identical copy
│     │  └─ capture.json           Claude version, layout id, tier, sha256 of each file, fingerprint, time
│     ├─ mcp.json                  mcpServers (PerProfile policy)
│     └─ cli-secret.bin            only for CliLink::GlobalSwap (chacha20poly1305, key in the keyring)
├─ backups\<UTC-timestamp>-<switch-id>\   pre-switch snapshots, ring of N (default 10)
├─ state\
│  ├─ switch-journal.jsonl         write-ahead journal of the switch in progress
│  └─ switch.lock                  exclusive lock (shared by the app & CLI)
└─ logs\mca.YYYY-MM-DD.log         daily rolling, keep 7

%USERPROFILE%\.multi-account-claude\instances\<profile-id>\   Claude data folder of a Launcher profile (Windows; outside AppData, see §10)
~/Library/Application Support/MultiAccountClaude/instances/<profile-id>/   (macOS)
~/.claude-profiles/<slug>/                            per-profile CLAUDE_CONFIG_DIR (Claude Code CLI)
```

The app folder is created with an ACL for the current user only (Windows: an explicit DACL for the user's SID; macOS: `0700`).

## 7. Auth manifest

Login artifact locations are defined as **data**, not code. The default version is embedded in the binary, and a file in the app folder can override it, so adjustments for a new Claude version do not need a new release.

```toml
schema = 1

[[layout]]
id = "windows-msix-claude-data"
platform = "windows"
installs = ["MsixClaudeData"]
claude_version = ">=3.1623.0, <4.0.0"        # tested range; outside it → the guard refuses

[layout.minimal]
config_file = "config.json"
config_journal = "config.json.journal"         # read during capture if the hash is valid, deleted during restore
config_keys = ["oauth:tokenCacheV2", "oauth:tokenCache", "lastKnownAccountUuid"]
identity_key = "lastKnownAccountUuid"
files = ["Network/Cookies"]
delete_on_restore = ["config.json.journal", "Network/Cookies-journal"]
must_be_empty_on_capture = ["Network/Cookies-journal"]

[layout.full]                                   # optional, pending the results of spike S4
dirs = ["Local Storage", "IndexedDB", "Session Storage", "WebStorage"]

[layout.verify]
fields = ["bootSideSessions.accountUuid"]       # evidence Claude writes after launch
clean_quit_field = "lastQuitCleanup"

[layout.never_copy]
paths = ["ant-did", "ant-device-registry.json", "cowork-*", "claude-code", "*Cache*", "Crashpad"]

[layout.drift_scan]
globs = ["*.json"]                              # root files < 1 MB, searched for the account UUID
```

Other layouts (`windows-msix-legacy`, `windows-squirrel`, `macos`) use the same structure. On macOS, cookies are in `Cookies`, not `Network/Cookies`.

## 8. Switch engine (Swap mode)

### 8.1 Steps

| # | Step | Action | Changes Claude files? | On failure |
|---|---|---|---|---|
| 0 | **Preflight** | Take `switch.lock`; re-run `detect()`; manifest guard (version + required keys present); target is `Ready` and the key fingerprint matches; no pending switch journal | No | Abort |
| 1 | **Quit** | If the default instance is running: `quit_gracefully` → wait for all processes to exit. Timeout → ask the user (wait / force / cancel) | No | Abort |
| 2 | **ConfirmClean** | Read `lastQuitCleanup`: `for_update=true` → abort ("Claude sedang update" (Claude is updating)). `Cookies-journal` not empty → abort ("buka dan tutup Claude sekali lagi" (open and close Claude once more)). Make sure no processes remain | No | Abort (+ reopen Claude) |
| 3 | **Snapshot** | Copy the full live login artifacts to `backups/…` + fsync | No | Abort |
| 4 | **Identify** | Read the effective config → live UUID → determine the owner (§8.4) | No | Abort |
| 5 | **Capture** | Write the owner profile's `vault.tmp` → fsync → rename to `vault` | No (app vault only) | Abort (old vault intact) |
| 6 | **Restore** | Atomically merge the target's auth keys into `config.json`; delete auth keys that are not in the capture; delete `config.json.journal`; replace `Cookies`; delete `Cookies-journal` | **Yes** | **Rollback** from Snapshot |
| 7 | **Mcp** (optional) | Merge `mcpServers` (§11) | **Yes** | **Rollback** from Snapshot |
| 8 | **CliDefault** (optional) | Set the default `CLAUDE_CONFIG_DIR` env to the target profile (§12) | No | Restore the old env value |
| 9 | **Launch** | Re-run `detect()` for the exe path; make sure no processes are running; launch | — | **No rollback**: only move forward, show guidance |
| 10 | **Verify** | Wait for evidence written by Claude (a new journal/config with `bootSideSessions.accountUuid` = target), at most `verify_timeout_secs` | — | Timeout → status *Belum terverifikasi* (Unverified); different UUID → profile `Broken` + guidance |
| 11 | **Done** | Delete the switch journal, update `last_used_at`, release the lock | — | — |

If Claude is not running, step 1 is skipped. If the target is the same as the live account, the switch becomes a no-op (just make sure Claude is open).

### 8.2 State diagram

```mermaid
stateDiagram-v2
    [*] --> Preflight
    Preflight --> Quit: default instance running
    Preflight --> ConfirmClean: Claude not running
    Preflight --> Aborted: guard failed
    Quit --> ConfirmClean
    Quit --> Aborted: cancelled by user
    ConfirmClean --> Snapshot
    ConfirmClean --> Aborted: unclean quit or update
    Snapshot --> Identify
    Identify --> Capture
    Identify --> AskUser: live UUID unknown or conflicting
    AskUser --> Capture
    AskUser --> Aborted
    Capture --> Restore
    Restore --> Mcp: PerProfile policy
    Restore --> CliDefault
    Mcp --> CliDefault
    Restore --> RolledBack: error
    Mcp --> RolledBack: error
    CliDefault --> Launch
    Launch --> Verify
    Verify --> Done
    Verify --> Unverified: timeout
    Done --> [*]
    Aborted --> [*]
    RolledBack --> [*]
    Unverified --> [*]
```

### 8.3 Sequence diagram

```mermaid
sequenceDiagram
    autonumber
    actor U as User
    participant A as mca-app
    participant E as Engine (core)
    participant H as ClaudeHost
    participant D as Claude data dir
    participant V as Vault
    U->>A: select profile "Kantor"
    A->>E: switch(Kantor) on a background thread
    E->>E: Preflight (lock, re-detect, guard)
    E->>H: quit_gracefully(default instance)
    H-->>E: Exited
    E->>D: ConfirmClean (lastQuitCleanup, Cookies-journal)
    E->>V: Snapshot live to backups
    E->>D: Identify (UUID from the effective config)
    E->>V: Capture to the vault of the UUID's owner
    E->>D: Restore "Kantor" auth (atomic) and delete journal
    E->>H: launch(default)
    H-->>E: pid
    E->>D: Verify (wait for Claude's writes)
    E-->>A: Done
    A-->>U: notification "Sekarang aktif: Kantor" (Now active: Kantor)
```

### 8.4 Identification rules (step 4)

The live UUID `U` is read from the effective config (§8.6).

| Condition | Action |
|---|---|
| `U` = `account_uuid` of profile P | Capture to P |
| `U` matches no profile | Create a new profile with status `Unsaved` ("Akun belum disimpan · 3f2a…" (Unsaved account · 3f2a…)), capture to it, then ask the user to name it |
| `U` empty (the user logged out in Claude) | No capture. The last active profile is marked `NeedsLogin` (the token was probably revoked) |
| `U` = target UUID | No-op |

**Invariant:** no two profiles have the same `account_uuid`. Capture never writes to a profile whose `account_uuid` differs from `U`.

### 8.5 Engine invariants

1. **Never touch Claude's files while the default instance is still running.** The process check is repeated right before every write and before launch.
2. **Capture always before Restore.** Tokens can be rotated while Claude is running, so the latest live state is always saved first.
3. **Only the latest capture is restored.** Restoring an old refresh token after Claude has run risks being treated as *token reuse* and revoked by the server (proven in spike S3). The backup ring is only for disaster recovery and is labeled "mungkin perlu login ulang" (may need to log in again).
4. **Rollback only before Launch.** At that point the Snapshot is still the latest state, because Claude has not yet run with another login.
5. **Atomic writes.** Write to a temporary file in the same folder → `fsync` → rename → `fsync` the folder. Key order and the other keys in `config.json` are preserved (`serde_json` with the `preserve_order` feature).
6. **One account, one place.** An account that is live in the default data dir must not also be installed in a parallel data dir (§10).
7. **Opaque.** `oauth:*` values and the contents of `Cookies` are never decrypted, parsed, or logged.

### 8.6 Reading the effective config

```text
read_effective_config(dir):
  cfg = parse(config.json)
  if exists(config.json.journal):
      header, body = split_first_line(journal)
      [h_body, h_cfg, _] = header.split(' ')
      if sha256(body) == h_body and sha256(bytes(config.json)) == h_cfg:
          return parse(body)          # the journal is the newest version
      else:
          log.warn("inconsistent journal → use config.json")   # details tested in S1
  return cfg
```

### 8.7 Write-ahead journal & recovery

`state/switch-journal.jsonl` is append-only. Each line is `fsync`ed **before** its action runs (`intent`), then marked complete (`done`):

```json
{"switch_id":"…","to":"<profile-id>","snapshot":"backups/20261203T101500Z-…","ts":"…"}
{"step":"Snapshot","phase":"intent","ts":"…"}
{"step":"Snapshot","phase":"done","ts":"…"}
{"step":"Capture","phase":"intent","owner":"<profile-id>","ts":"…"}
…
```

When the app or CLI starts and finds a journal:

| Last step in the journal | Recovery action |
|---|---|
| No `Restore:intent` yet | Claude's files have not been touched → delete the leftover `vault.tmp`, delete the journal. Offer to open Claude |
| `Restore:intent` without `done`, or `Mcp:intent` without `done` | **Rollback**: copy the Snapshot back to live, delete the journal, notify the user |
| `Restore:done` (and `Mcp:done` if present) | **Forward**: continue CliDefault → Launch → Verify |
| `Launch:intent` or later | **Forward**: make sure Claude is running, run Verify, delete the journal |

## 9. Adding an account (Swap mode)

1. Run steps 0–5 as in a switch (the live account is captured to its owner).
2. **Clear** (recorded in the journal): atomically delete the auth keys from `config.json`, and delete `config.json.journal`, `Cookies`, and `Cookies-journal`. This is **not** a Sign out, so the previous account's token stays alive in the vault.
3. Launch Claude, then the user logs in in the Claude window (email code recommended).
4. The engine waits for the login (`Engine::wait_for_login`, polling the effective config). When the effective config contains a new UUID `U'`:
   - `U'` is unknown → "Akun baru terdeteksi" (New account detected) dialog → create a profile (name, color), active, `captured_at = None` (it will be captured on the next switch).
   - `U'` belongs to an existing profile → that profile becomes active. Its old vault is stale and will be replaced on the next capture.
5. If the user cancels the login → offer "Kembali ke akun sebelumnya" (Back to the previous account), which is a regular switch.

## 10. Launcher mode (own folder)

The default mode since [ADR-0005](adr/0005-launcher-as-default-mode.md). Internally its profiles use `ProfileMode::Parallel { data_dir }` (the old name); the code is in `mca-core/src/launcher.rs` and `parallel.rs`.

```mermaid
flowchart LR
    subgraph DEF["Main folder (main account, Swap)"]
        DD[("Claude-Data/claude_pzs8sxrjxfjjc")]
    end
    subgraph P1["Profile A (own folder)"]
        D1[("instances/A")]
    end
    subgraph P2["Profile B (own folder)"]
        D2[("instances/B")]
    end
    APP[mca-app] -->|"launch without arguments"| DEF
    APP -->|"user-data-dir = instances/A"| P1
    APP -->|"user-data-dir = instances/B"| P2
```

- **Location.** Windows: `%USERPROFILE%\.multi-account-claude\instances\<id>`. **Not AppData:** Claude MSIX 18 virtualizes new files it writes in AppData to `%LOCALAPPDATA%\Packages\Claude_pzs8sxrjxfjjc\LocalCache\Roaming`, except for the folders excluded in its package manifest (`Claude-Data`, `Claude-3p`, `Claude\logs`). macOS: `~/Library/Application Support/MultiAccountClaude/instances/<id>`.
- **Creating a profile.** Create the `instances/<id>` folder. On Windows, **copy `Local State` from the main folder** so the `os_crypt` key is identical and logins can move between modes without decryption (S7). On macOS this is not needed because the key is in the Keychain.
- **Never copied:** `ant-did`, `ant-device-registry.json`, `cowork-*`, `claude-code/`, caches (per `never_copy` in the manifest).
- **Add account** (`Engine::add_launcher_account`). Create a "Akun baru" (New account) profile (status needs login), close the other Claudes if `one_at_a_time`, then open Claude in that folder. `wait_for_login_at(folder)` waits for the UUID to appear. After that, `finish_launcher_login` records the account, or deletes the new profile + folder if that account is already owned by another profile. Cancel → the profile + folder are deleted. Timeout → the profile stays with status needs login.
- **Opening a profile** (`Engine::open_profile`). MSIX ≥ 3.1623.0 version gate and the "one account, one place" check (the account in this folder is not currently live in the main folder). If `parallel.one_at_a_time` (default), close the other Claudes first (`close_others`: the main folder + other profiles' folders; foreign `--user-data-dir` instances are left alone) via the same quit path as Swap. Then launch. If it is already running, Claude forwards the second launch to the existing window. If `cli_follows_active_profile`, the profile's Claude Code config folder becomes the default for new terminals.
- **Switching to the main-folder account.** `close_launchers_for_swap` closes the Launcher profiles' Claudes (if `one_at_a_time`), then `switch_to`. If that account is already live in the main folder, `switch_to` only opens Claude (no swap, no file changes).
- **Identity.** The app watcher calls `sync_launcher_identities` on every round when no operation is running: login in the folder → ready; logout → needs login (the recorded account is kept); account already owned by another profile → broken.
- **Launch.** Windows MSIX: `<InstalledLocation>\app\Claude.exe --user-data-dir=<dir>` (fallback: AUMID activation with arguments). Squirrel: the app exe. macOS: `open -n -a Claude --args --user-data-dir=<dir>`.
- **Instance identification.** Main process with the same `--user-data-dir` argument after path normalization (case-insensitive on Windows). Swap only closes the main instance; Launcher instances are closed only by `close_others`.
- **Converting main folder → own folder.** The account must not be live in the main folder. Restore the profile's vault to `instances/<id>` with the same Restore algorithm, empty the vault (**move**, not copy), then set the mode.
- **Converting own folder → main folder.** Close the profile's Claude, capture from `instances/<id>` to the vault, delete the login artifacts in that folder (or the whole folder after confirmation), then set `mode = Swap`.
- Conversion requires the same key fingerprint. If it differs, the user has to log in again.
- **Update watchdog.** The polling watcher records which profiles have Claude running. If all Claudes exit at the same time **and** the Claude version has changed:
  - Wait for the main Claude to come back up (or 30 seconds).
  - Reopen the Claudes of the profiles that were running before, per `relaunch_after_update` (ask/auto/never).
- **Limitations shown in the UI:** logging in should be done with email + code because the `claude://` deep link (Google/SSO login) is routed to the main Claude; a Claude opened from the Start menu always uses the main folder; Cowork works in only one Claude; MCP servers are configured per folder.

## 11. Per-profile MCP

- `claude_desktop_config.json` contains `mcpServers` **and** other settings (preferences, organization settings). The app manages **only** the `mcpServers` key. Other keys are never written.
- During a switch (step 7):
  1. Capture: the live `mcpServers` are saved to `profiles/<outgoing>/mcp.json` (if the outgoing profile is PerProfile) or to `mcp-shared.json` (if Shared). That way, changes made through the Claude UI are not lost.
  2. Restore: live `mcpServers` ← `profiles/<target>/mcp.json` (PerProfile) or `mcp-shared.json` (Shared).
  3. Write atomically with key order preserved.
- Parallel profiles use the `claude_desktop_config.json` in their own data dir. The editor in the app writes directly to that file and reminds the user that Claude needs to be reopened.
- The UI editor validates the JSON and the basic schema (`command` string, `args` array, `env` object) before saving.

## 12. Claude Code CLI

The full decision is in [ADR-0004](adr/0004-claude-code-cli-via-per-profile-config-dir.md).

**Default: per-profile `CLAUDE_CONFIG_DIR`**
- Each profile can have a `~/.claude-profiles/<slug>/` folder. The "main" profile may keep using `~/.claude` (env not set).
- **Sharing configuration.** Items shared from `~/.claude` (configurable): `settings.json`, `CLAUDE.md`, `commands/`, `agents/`, `skills/`.
  - Folders use a junction (Windows, no admin) or a symlink (macOS).
  - Files use a symlink if Developer Mode is on. Otherwise a hard link is used, and `mca doctor` checks that the link is still intact (editors that save via rename can break a hard link).
- **Log in once per profile:** `mca exec <profile> -- claude`, then run `/login` inside it.
- `mca exec <profile> -- <command…>` runs the command with `CLAUDE_CONFIG_DIR` set, inherits stdio, and returns the exit code.
- **Default account for new terminals** (`cli_follows_active_profile = true`): every Desktop switch also changes the default env (step 8).
  - Windows: `HKCU\Environment` + `WM_SETTINGCHANGE`. Terminals that are already open keep the old value.
  - macOS: `eval "$(mca env)"` in `~/.zshrc`.
- Running CLI sessions are **not disrupted**, and no credential files are shared.

**Optional: `GlobalSwap`** (for those who do not want separate config dirs)
- Swap `~/.claude/.credentials.json` (macOS: the Keychain item) + the `oauthAccount` key in `~/.claude.json`.
- **Allowed only when no Claude Code process at all is running**: the native CLI, the npm version (`node … claude-code`), the daemon, or ones launched by Desktop. If any are running, the CLI switch is refused with a list of those processes.
- `~/.claude.json` is patched with read-modify-write + a hash check, retrying up to 3×.
- Credentials are stored in `cli-secret.bin`, encrypted with `chacha20poly1305` using a key from `SecretStore`, because on Windows the original file is plaintext.

## 13. Export & import

- **`.mcaprofile` format** = a tar archive encrypted with `age` (passphrase, scrypt). Contents:
  - `export.json`: app version, OS, Claude version, key fingerprint, time.
  - `profile.toml`, `mcp.json`.
  - `vault/` (optional; included by default).
- **Import does not touch Claude's live data.** The rules:
  - Different fingerprint (another machine/user) → only metadata is imported (name, color, MCP), status `NeedsLogin`. The UI explains that tokens are bound to the OS user.
  - `account_uuid` already owned by another profile → ask: replace or skip.
  - `account_uuid` = live UUID → the vault is **not** imported, because live is always newer (invariants 3 & 6).
- The passphrase must be at least 12 characters. The passphrase is not stored.

## 14. GPUI, tray, and hotkey integration

**App structure**
- `AppModel` (a GPUI `Entity`) holds the profile list, live status, switch progress, and settings. This state lives **outside the window**, so the window can be closed and recreated.
- Views:
  - `MainWindow`: `ProfileList` + `ProfileDetail` with the tabs "Umum" (General) / MCP / Claude Code / "Lanjutan" (Advanced).
  - `QuickSwitcher`, `SwitchProgress`, `Onboarding`, `Settings`, `Recovery`.
- The engine runs via `cx.background_spawn`. Progress is sent to the UI through a channel, then `AppModel` is updated and `cx.notify()` is called.

**Tray & hotkeys** (see [ADR-0003](adr/0003-tray-and-hotkeys-outside-gpui.md))

```rust
// illustrative — gpui-pre 0.3.x API; adjust after spike S8
fn main() {
    let (tx, rx) = async_channel::unbounded::<UiEvent>();
    gpui_platform::application()
        .with_quit_mode(QuitMode::Explicit)          // stays alive without a window
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            let model = cx.new(|_| AppModel::load());
            // created on the main thread, inside the run callback
            let _tray = tray::install(&model, tx.clone());        // tray-icon + muda
            let _hotkeys = hotkeys::install(&model, tx.clone());  // global-hotkey
            // event handler (called on the main thread) → channel → GPUI task
            cx.spawn(async move |cx| {
                while let Ok(ev) = rx.recv().await {
                    let _ = cx.update(|cx| dispatch(ev, cx));
                }
            }).detach();
            windows::open_main_or_onboarding(cx, &model);
        });
}
```

- Tray/menu/hotkey events are delivered via `set_event_handler`, not by timer polling.
- Hotkeys are debounced (300 ms). A `RegisterHotKey` failure (a conflict with another application) is shown to the user, with an option to change the combination.
- **Windows:** GPUI's `hide()`/`activate()` are no-ops. Closing the window calls `remove_window`. A tray click or hotkey creates a new window, then calls `SetForegroundWindow` on its HWND (handle access via `raw-window-handle` verified in S8).
- **The tray menu** has its own modal loop. Heavy actions must not run directly in the handler; the handler only sends an event.
- **macOS:** *Accessory* activation policy (no Dock icon) by default, with a "tampilkan di Dock" (show in Dock) option.

## 15. Concurrency, locks, and IPC

- **Single GUI instance.** An `interprocess` local socket named `mca-<hash(user)>`: a named pipe on Windows with a DACL for the current user's SID only, or a `0600` unix socket on macOS. A second instance sends `Show` and then exits.
- **IPC protocol.** Versioned JSON lines: `Show`, `Switch{profile_id}`, `Status`, `Reload`. No command accepts an arbitrary path.
- **CLI.** `mca switch <name>` sends `Switch` over IPC if the app is running, then shows the streamed progress. If the app is not running, the engine runs directly in the CLI process.
- **`state/switch.lock`.** Locked with `std::fs::File::try_lock` (stable since Rust 1.89) by the process running the engine. This lock prevents two switches, from the app and the CLI, from running at the same time.
- **Monitoring.** A watcher thread in the app recomputes the status (effective config + Claude process list + profiles) every 2.5 seconds and only sends it to the UI when it changes. It is skipped while an engine operation is running. Polling was chosen over `notify` because the "active"/"running" status also depends on Claude's processes; its measured cost is ~0.07% CPU at idle. The same watcher runs `UpdateWatchdog` and `sync_launcher_identities` for Launcher profiles (§10).

## 16. Error handling & logging

- `mca-core` uses `thiserror`: `GuardError`, `HostError`, `VaultError`, `EngineError { step, source }`. The binaries use `anyhow` with context. User-facing messages are mapped from error kinds to text keys (i18n).
- `tracing` with a span per switch (`switch_id`). What is logged: step, duration, file name, size, truncated SHA-256. Token values are never logged.
- A `Secret<T>` type (crates `secrecy` + `zeroize`) wraps sensitive values. Its `Debug`/`Display` print `[redacted]`.
- Logs rotate daily (`tracing-appender`) and are kept for 7 days.

## 17. Doctor, compatibility guard, drift detector

- **Compatibility guard** (Preflight): the Claude version is within the layout's `claude_version` range, `config.json` can be parsed, `identity_key` is present, and the required files exist. If it fails, the switch is refused with a message that names the version and points to running `mca doctor`.
- **Drift detector** (after Capture): search for the outgoing account's UUID in files matching `drift_scan.globs` that are not listed in the manifest and not covered by `never_copy`. New findings → a warning banner + an entry in `mca doctor`.
- **`mca doctor [--json]`** reports:
  - The installations found, the selected data dir with the reason, version vs manifest.
  - Journal status (hash matches or not), `Cookies-journal` size, live UUID (truncated).
  - Status and fingerprint of each profile, running instances, number of Claude Code processes, CLI link health, drift scan results.

  The output is safe to share: no secrets, UUIDs are truncated, and the user name in paths is replaced with `~`.
