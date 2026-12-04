# ADR-0005 — Launcher (own folder per account) as the default mode

| | |
|---|---|
| Status | Accepted — partially supersedes [ADR-0002](0002-hybrid-swap-and-parallel-modes.md) (core mode) |
| Date | 2026-12-04 |
| Related | [03 Architecture §10](../03-architecture.md#10-launcher-mode-own-folder), [02 Research §6](../02-claude-desktop-research.md#6-multi-instance---user-data-dir), `crates/mca-core/src/launcher.rs` |

## Context

ADR-0002 made **Swap** (swapping login artifacts in the data folder of the main Claude) the core mode. On 2026-12-04, Claude Desktop on the developer machine went from 6.28899.6 to **18.35363.0**:

- The Swap version guard (`<7.0.0`) immediately blocked every action in the app. Swap depends on Claude's internal login storage format (`config.json` + journal, `Cookies`, `oauth:*` keys), and version 18 adds a new key (`oauth:staleSessionLatch`). Any Claude release can potentially break Swap.
- The user proposed a *launcher* model: this app is the one that runs Claude Desktop for each account.

That mechanism already existed as **Parallel** mode (per-profile `--user-data-dir`). What changes is its position: from an advanced option to the default.

## Decision

1. **New accounts are stored in their own Claude data folder by default** (`Settings.new_account_mode = "launcher"`). The app opens Claude with `--user-data-dir=<profile folder>`. Login files are **never** copied or swapped; Claude itself writes them when the user logs in in that window.
2. **The main account stays in the default folder** (the one opened by the Start menu / Dock). Onboarding saves it as the main-folder profile; as long as there is only one account in the main folder, no swap takes place.
3. **One Claude at a time** (`parallel.one_at_a_time = true`, default): opening a profile closes the Claude of other profiles (the main folder + other profile folders; foreign `--user-data-dir` instances are not touched). Closing uses the same quit path as Swap (Restart Manager, the "wait / force / cancel" decision). It can be turned off to run several accounts at the same time.
4. **Swap remains available** as an option (`new_account_mode = "swap"` or "Pindahkan ke folder utama" (Move to the main folder)), with the same version guard as before. The guard banner only appears when Swap is actually used.
5. **Profile folder location on Windows: `%USERPROFILE%\.multi-account-claude\instances\<id>`**, not AppData. The package manifest of MSIX Claude 18 enables `FileSystemWriteVirtualization` with exclusions only for `%LOCALAPPDATA%\Claude-Data`, `Claude-3p`, `Claude\logs`, and Office folders. New files that Claude writes elsewhere in AppData are redirected to `%LOCALAPPDATA%\Packages\Claude_pzs8sxrjxfjjc\LocalCache\Roaming\…`, so a login in a profile folder inside AppData is not visible to this app. `Claude-Data` itself is not used because it belongs to Claude (its README forbids changing its contents, and "Reset App Data" deletes it). macOS stays at `~/Library/Application Support/MultiAccountClaude/instances`.
6. **A Launcher profile's identity is read from its folder**, not from a capture: the app's watcher calls `sync_launcher_identities` (login → ready, logout → needs login, account already owned by another profile → broken). Add account: a profile named "Akun baru" (New account) is created, Claude is opened, `wait_for_login_at` waits for the login, then `finish_launcher_login` saves the account. If that account already has a profile, the new profile and its folder are deleted (one account, one place).

## Consequences

**Positive**
- No dependency on Claude's internal login format; Claude updates do not block account switching.
- No writes to login files or the journal, and no *refresh token reuse* risk. Launcher mode does not use the write-ahead journal because no Claude files are modified.
- MCP (`claude_desktop_config.json`) is automatically per profile because it is per folder.

**Negative / risks** (not yet verified E2E on Claude 18, see spike S7)
- Google/SSO login comes back through `claude://`, which is routed to the main Claude. The UI recommends logging in with email + code.
- Claude opened from the Start menu, the taskbar, a notification, or Claude's own autostart always uses the main folder.
- An MSIX update closes every Claude and reopens only the main one (the watchdog offers to open them again).
- Disk space: each folder may download its own `claude-code/` (±800 MB on the developer machine).
- Cowork: one VM per Windows user; Cowork's behavior in a folder outside AppData has not been tested.
- Opening a profile that is already running launches Claude again with the same folder; Claude is assumed to forward this to the existing window (single instance per folder).

## Rejected alternatives

| Alternative | Reason |
|---|---|
| Keep Swap as the default | Fragile against Claude updates (proven by 6.x → 18.x) and touches login files |
| Profile folders in `%APPDATA%` (the ADR-0002 decision) | Writes by MSIX Claude are virtualized; the app cannot read the login in that folder |
| Profile folders in `%LOCALAPPDATA%\Claude-Data` | Excluded from virtualization, but owned by Claude and wiped by "Reset App Data" |
| Embedding Claude in this app's window | Claude Desktop is a separate Electron app; it cannot be embedded, and a home-made client is out of scope |
