# 02 — Research: How Claude Desktop Stores the Login

This document collects everything known about Claude Desktop internals that is relevant to switching accounts. The research was done on 2026-12-03 on the developer's Windows 11 machine (by inspecting the folder structure, without reading token values) and from web sources.

**Status legend:**
- ✅ **This machine**: verified directly on the developer machine (Windows 11, Claude Desktop MSIX).
- 🌐 **Web**: from public sources (see [§10](#10-sources)). Most are community reports or GitHub issues, not official documentation.
- ❓ **Unconfirmed**: must be proven by a spike (spike IDs refer to [08 Roadmap](08-roadmap-and-spikes.md#1-phase-0--spikes)).

> Claude Desktop is a closed-source Electron app. Every detail below can change in any version. That is why the app uses a data manifest and a compatibility guard ([03 Architecture §7](03-architecture.md#7-auth-manifest)).

## 1. Installation types & data locations

| Platform / installation | Executable | Data dir (Electron `userData`) | Status |
|---|---|---|---|
| Windows, **new MSIX** (≥ ±2.42304 / 3.1623) | `<InstallLocation>\app\Claude.exe` in `C:\Program Files\WindowsApps\Claude_<ver>_…_pzs8sxrjxfjjc\` | `%LOCALAPPDATA%\Claude-Data\claude_pzs8sxrjxfjjc\` | ✅ This machine (folder + README.txt present) · 🌐 |
| Windows, old MSIX | same | `%LOCALAPPDATA%\Packages\Claude_pzs8sxrjxfjjc\LocalCache\Roaming\Claude\` (MSIX redirect) | 🌐 |
| Windows, Squirrel (old installer) | `%LOCALAPPDATA%\AnthropicClaude\app-<ver>\claude.exe` | `%APPDATA%\Claude\` | 🌐 (exe path ❓) |
| macOS | `/Applications/Claude.app` | `~/Library/Application Support/Claude/` | 🌐 |

Notes:
- On the new MSIX, the "user-data-move" feature moves data from the old location to `Claude-Data` on first launch. It leaves a marker file `.user-data-left.claude_pzs8sxrjxfjjc` and logs `[user-data-move]` in `main.log`. The package manifest excludes `Claude-Data` from the MSIX redirect. 🌐
- The README.txt in `Claude-Data` (✅) says that uninstalling does **not** delete this folder and that old files may remain in `%APPDATA%\Claude`. So there can be **more than one** candidate folder. Detection must pick the folder that is actually in use (see [03 Architecture §4](03-architecture.md#4-traits-and-module-boundaries)).
- Junctions/symlinks on `%APPDATA%\Claude` **break silently** inside the MSIX package. Do not use symlink tricks for swapping. 🌐
- Claude's logs are in `%LOCALAPPDATA%\Claude\logs\` (`main.log`, `mcp.log`, …). ✅

## 2. Launching Claude Desktop

| Method | Can arguments be passed? | Status |
|---|---|---|
| AUMID `shell:AppsFolder\Claude_pzs8sxrjxfjjc!Claude` (the `!App` form fails in some reports) | Via `IApplicationActivationManager::ActivateApplication` ❓; not via the Start menu shortcut | 🌐 · ❓ S2/S7 |
| App execution alias `claude-desktop.exe` | ❓ | 🌐 |
| Exe directly from `InstallLocation` (obtained from `Get-AppxPackage` / `PackageManager`) | Yes, including `--user-data-dir` (MSIX ≥ 3.1623.0) | 🌐 |
| Squirrel `app-<ver>\claude.exe` | Yes | 🌐 |
| macOS `open -a Claude` / `open -n -a Claude --args --user-data-dir=…` | Yes, with `-n` (a normal double-click drops the flag) | 🌐 |

On this machine, `Get-AppxPackage *Claude*` and `Get-StartApps` did not find Claude Desktop during the research (probably already uninstalled, while the data dir remained). This underlines that **an existing data dir ≠ an installed app**. ✅

## 3. Data dir anatomy

Results of inspecting the structure of `%LOCALAPPDATA%\Claude-Data\claude_pzs8sxrjxfjjc\` (✅ this machine), along with how the app treats each entry:

| Entry | Contents | Treatment |
|---|---|---|
| `config.json` | App settings + **login**: `oauth:tokenCacheV2`, `lastKnownAccountUuid`, `bootSideSessions` (contains `accountUuid`), `lastQuitCleanup`, `locale`, … | **Login artifact** (only the auth keys are swapped) |
| `config.json.journal` | Full JSON snapshot newer than `config.json` (see §4.2) | **Login artifact** (read on capture, deleted on restore) |
| `Network/Cookies`, `Network/Cookies-journal` | Chromium cookies (SQLite, rollback journal) | **Login artifact** |
| `Local State` | `os_crypt` key (Windows: DPAPI-protected `encrypted_key`), `uninstall_metrics` | **Do not overwrite** in Swap mode; copied as a *seed* in Parallel mode |
| `claude_desktop_config.json` | `mcpServers` + preferences + organization settings (`coworkHipaaRestricted`, `orgWorkAcrossAppsDisabled`, …) | Only the `mcpServers` key is managed (per-profile MCP) |
| `ant-did`, `ant-device-registry.json` | Device ID; local history is scoped per device ID; the registry contains the account UUID | **Do not copy** between data dirs |
| `cowork-enabled-cli-ops.json` | Contains `ownerAccountId` | Watched by the drift detector; ❓ S4 whether it also needs to be swapped |
| `Local Storage/`, `IndexedDB/`, `Session Storage/`, `WebStorage/` | Web renderer state (claude.ai) | Optional `full` tier; ❓ S4 |
| `local-agent-mode-sessions/`, `claude-code-sessions/` | Local agent/Claude Code sessions | Not touched |
| `claude-code/` (±370 MB) | Claude Code binary bundled with Desktop | Not touched, never copied |
| `Cache/`, `Code Cache/`, `GPUCache/`, `*ShaderCache/`, `Dawn*Cache/` | Cache | Ignored |
| `window-state.json`, `plan-usage-history.json`, `git-worktrees.json`, `fcache`, `sentry/`, `rpm/` | Miscellaneous | Ignored (❓ S4 for `plan-usage-history.json`) |

## 4. Login data details

### 4.1 Login keys in `config.json`

- ✅ Keys present on this machine: `oauth:tokenCacheV2`, `lastKnownAccountUuid`.
- 🌐 The `oauth:tokenCache` key (older versions) is also reported, but is **not present** on this machine. Consequence: on restore, auth keys that are not in the capture must be **deleted** from live, not left in place.
- 🌐 Token values start with `v10`, the Chromium `os_crypt` format (AES-GCM with a key from `Local State`).
- `lastKnownAccountUuid` is plaintext and serves as the **account identity** the app uses to match profiles.

### 4.2 `config.json.journal`

✅ Results of the structure inspection on this machine:
- Size 8.9 KB, larger than `config.json` (2.5 KB), and newer (mtime 09:51 vs 08:37).
- The first line has the form `sha256(body) sha256(config.json) <third-value>`. The rest is a **full JSON snapshot**, including `oauth:tokenCacheV2` and `lastKnownAccountUuid`.

Implications:
- **Capture** must read the *effective config*. If the first hash matches the body **and** the second hash matches the current `config.json`, the journal is the latest version, so take the data from the journal. Otherwise take it from `config.json`. Reading only `config.json` can save a token that has **already been rotated**.
- **Restore** writes the merge result to `config.json` atomically and then **deletes** `config.json.journal`. If the journal is left behind, Claude can load the old account from it.
- ❓ **S1**: when Claude merges the journal, what the third value means, and how Claude behaves when the journal is missing or the hashes do not match.

### 4.3 Cookies

- 🌐 Windows: `Network/Cookies`; macOS: `Cookies` directly in the data dir root.
- ✅ `Cookies-journal` exists. SQLite uses a **rollback journal**, not WAL. The rules:
  - Capture may only happen when `Cookies-journal` is empty or absent. A non-empty journal indicates an unfinished transaction or an unclean quit.
  - On restore, the target's `Cookies-journal` **must be deleted**. Otherwise SQLite will apply the old database's journal to the new file and corrupt it.

### 4.4 Encryption key

| Platform | Key location | Consequence |
|---|---|---|
| Windows | `Local State` → `os_crypt.encrypted_key`, wrapped with DPAPI (per Windows user) | ✅ `os_crypt` key present. Logins are only valid for the same Windows user. **Every data dir creates its own key**, so login artifacts cannot be moved between data dirs unless `Local State` is copied too. |
| macOS | Keychain item "Claude Safe Storage"; `Local State` does not contain `encrypted_key` | 🌐 The key is shared by all data dirs of the same user. The fingerprint must be taken from the Keychain item's attributes, not from `Local State`. |

The app **never** decrypts anything. The key fingerprint (a truncated SHA-256 hash of the still-encrypted `encrypted_key`, or Keychain attributes) is only used to detect that Claude has replaced the key. If it changes, the profile is marked `NeedsLogin`.

### 4.5 Account UUID in other files

✅ The account UUID also appears in `bootSideSessions.accountUuid` (config.json), `cowork-enabled-cli-ops.json` (`ownerAccountId`), `ant-device-registry.json`, and `claude_desktop_config.json`. As a result:
- **Verify** after a switch uses values **written by Claude itself** after launch (new journal / `bootSideSessions.accountUuid`). The `lastKnownAccountUuid` written by the app during restore proves nothing.
- **Drift detector**: after a capture, the app searches small files outside the manifest for the outgoing account's UUID. If Claude adds a new location, the user is warned.

## 5. Process lifecycle

- 🌐 Closing the window or sending `WM_CLOSE` only **hides Claude to the tray**. Community tools close Claude with the "installer" signal (Windows Restart Manager / end-session).
- ✅ Claude writes `lastQuitCleanup{completed, for_update}` to the config. This value is used to confirm a clean quit, and to **abort the switch** when that quit is installing an update.
- 🌐 Conversations interrupted by a switch can get stuck unless they are marked `interruptedByQuitAt`. A graceful quit lets Claude mark them itself. ❓ S2.
- ✅ **Process name clash**: Claude Code CLI on this machine is also named `claude.exe` (`~\.local\bin\claude.exe`; 5 active processes during the research). Claude Desktop processes **must** be identified by exe path (folder `WindowsApps\Claude_*` or `AnthropicClaude\app-*`) and arguments. The main process has no `--type=` argument. Non-default instances have `--user-data-dir=`.

## 6. Multi-instance (`--user-data-dir`)

| Fact | Status |
|---|---|
| The Chromium single-instance lock applies per data dir, so a different data dir = a separate instance | 🌐 |
| Squirrel & macOS: `--user-data-dir` works | 🌐 |
| MSIX 2.42304.x: the flag is ignored (regression); fixed in **3.1623.0** (log `stay_chosen_folder`) | 🌐 |
| The `CLAUDE_USER_DATA_DIR` env var is removed at startup by signed builds, so it cannot be used | 🌐 |
| An MSIX update closes **all** instances and only reopens the default one | 🌐 (open issue) |
| `claude://` deep links are routed to the instance that registered last, so a login via link can go astray. Workaround: log in with an email code | 🌐 |
| Cowork can run only one VM per Windows user | 🌐 |
| A data dir outside `%APPDATA%` breaks Cowork | 🌐 · ❓ probably outdated: since MSIX 18 the default data folder itself is in `%LOCALAPPDATA%\Claude-Data` |
| MSIX 18.35363.0 enables `FileSystemWriteVirtualization`: new files Claude writes in AppData are redirected to `%LOCALAPPDATA%\Packages\Claude_pzs8sxrjxfjjc\LocalCache\Roaming`, except `%LOCALAPPDATA%\Claude-Data`, `Claude-3p`, `Claude\logs`, and Office folders. As a result, a `--user-data-dir` folder in AppData cannot be read from outside the package; profile folders are placed in `%USERPROFILE%\.multi-account-claude` ([ADR-0005](adr/0005-launcher-as-default-mode.md)) | ✅ `AppxManifest.xml` on this machine (2026-12-04) |
| MSIX 18: new auth key `oauth:staleSessionLatch` (encrypted string) in `config.json`; `lastQuitCleanup` is absent while Claude is running | ✅ key names on this machine (2026-12-04) |
| Each instance runs its own MCP servers, so ports/locks can clash | Design analysis · ❓ S7 |
| A Squirrel update from one instance replaces files used by other instances | Design analysis |

## 7. Claude Code CLI

| Fact | Status |
|---|---|
| Credentials: `~/.claude/.credentials.json` (Windows/Linux); on macOS in the Keychain service "Claude Code-credentials" | ✅ (file present) · 🌐 |
| Account info: `oauthAccount` key in `~/.claude.json` (a large file the CLI rewrites often) | ✅ |
| Every token refresh rewrites these files. With many active CLI sessions, a global swap can be overwritten or mixed up | Analysis + ✅ (5 CLI processes + daemon active) |
| Org files such as `policy-limits.json` and `remote-settings.json` are also tied to the account | Design review · ❓ S6 |
| `CLAUDE_CONFIG_DIR` moves the entire config (including `.claude.json` and credentials) to another folder | ❓ S6 (including the Keychain item name on macOS) |
| Login source of the Claude Code bundled with Desktop (`claude-code/`, Code tab) | ❓ S6 |

## 8. Existing community tools

| Tool | Platform | Technique | Lessons |
|---|---|---|---|
| SnlperStripes/claude-account-switcher | Windows (tray, WinGet) | Swaps 3 `config.json` keys + `Network/Cookies` while Claude is closed; 10 backups | Close with the installer signal; **don't Sign out**; deleted chats can reappear |
| vodongha/claude-desktop-clone | Windows (PowerShell) | `--user-data-dir`, exe path from `Get-AppxPackage` | Exe path is looked up at runtime |
| ajc3xc/dual-claude-launcher | Windows | `--user-data-dir` | — |
| LemongrassSteak/claude-accounts | Windows | `--user-data-dir` + rewriting the `claude://` handler for 10 minutes to log in | Deep link routing idea (Phase 4) |
| sypnose-cloud/claude-desktop-multi | Windows | Copies the app out of WindowsApps (robocopy, admin) | The copy goes stale after updates, so **not** adopted |
| jmdarre-v/claude-multiprofile, sarhej/claude-fix, bnimit/duplex | macOS | `open -n -a … --args --user-data-dir` + login link router | A wrapper is needed on macOS |
| lugia19/Claude-WebExtension-Launcher | Cross-platform | Launcher that patches the app (`--instance <name>`) | Patching the app is out of scope (non-goal) |

## 9. Summary of open questions → spikes

| Question | Spike |
|---|---|
| `config.json.journal` semantics (when it is merged, what the third hash means, behavior when missing/mismatched) | S1 |
| Cleanest quit method; whether Restart Manager makes Claude really exit; `lastQuitCleanup`, `interruptedByQuitAt`, child processes, `Cookies-journal` | S2 |
| Refresh token rotation: whether an old capture stays valid after ≥ 48 hours; whether restoring a stale capture revokes the session | S3 |
| Claude's reaction when the account changes (deletes local data? re-syncs org settings? is the `full` tier needed?) | S4 |
| Update in the middle of a switch / during quit; data dir migration | S5 |
| `CLAUDE_CONFIG_DIR` isolation; macOS Keychain; login of the Claude Code bundled with Desktop | S6 |
| Seeding `Local State` across data dirs; deep link routing; Cowork & MCP in parallel mode | S7 |
| gpui-kit + tray + hotkey + window focus on both OSes; rustc version; macOS bundle id | S8 |

## 10. Sources

Accessed 2026-12-03. Except for the Anthropic page, all are community reports.

- Anthropic — Claude Desktop (third-party) data storage: https://claude.com/docs/third-party/claude-desktop/data-storage
- "Where Claude Desktop keeps your sign-in and how I switch accounts": https://dev.to/arnoldgym/where-claude-desktop-keeps-your-sign-in-and-how-i-switch-accounts-3o6i
- MSIX redirect & broken junctions: https://github.com/anthropics/claude-code/issues/91409
- Move to `Claude-Data`: https://github.com/anthropics/claude-code/issues/103860 · https://github.com/anthropics/claude-code/issues/26073 · https://github.com/CodeZeno/Claude-Code-Usage-Monitor/issues/183
- AUMID & MSIX launch: https://github.com/anthropics/claude-code/issues/55465 · https://github.com/anthropics/claude-code/issues/104138
- MSIX `--user-data-dir` regression (fixed in 3.1623.0): https://github.com/anthropics/claude-code/issues/103068
- Update closes all instances: https://github.com/anthropics/claude-code/issues/104138 · https://github.com/anthropics/claude-code/issues/104139
- Cowork single VM: https://github.com/anthropics/claude-code/issues/98613
- Tools: https://github.com/SnlperStripes/claude-account-switcher · https://github.com/vodongha/claude-desktop-clone · https://github.com/ajc3xc/dual-claude-launcher · https://techbytes.app/posts/simple-claude-account-manager-for-windows/ · https://github.com/sypnose-cloud/claude-desktop-multi · https://github.com/jmdarre-v/claude-multiprofile · https://melkon.tech/blog/two-claude-accounts-mac · https://github.com/lugia19/Claude-WebExtension-Launcher
