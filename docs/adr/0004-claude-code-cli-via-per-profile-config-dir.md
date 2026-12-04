# ADR-0004 — Claude Code CLI accounts via per-profile `CLAUDE_CONFIG_DIR`

| | |
|---|---|
| Status | Accepted (reconfirmed after spike S6) |
| Date | 2026-12-03 |
| Related | [02 Research §7](../02-claude-desktop-research.md#7-claude-code-cli), [03 Architecture §12](../03-architecture.md#12-claude-code-cli) |

## Context

The user wants the Claude Code CLI account to switch along with the Desktop profile. Relevant facts:
- The CLI login is stored in `~/.claude/.credentials.json` (Windows/Linux; plaintext) or the Keychain item "Claude Code-credentials" (macOS), plus `oauthAccount` in `~/.claude.json`.
- On the developer machine there are **5 CLI processes + a daemon** running at the same time. Every token refresh rewrites the credentials file and `~/.claude.json`. Replacing those files while sessions are still running gets them **overwritten or mixed up**.
- Organization-related files (`policy-limits.json`, `remote-settings.json`) are also tied to the account.
- Claude Code supports `CLAUDE_CONFIG_DIR` for using a different config folder.

## Options

| Option | Summary | Problem |
|---|---|---|
| A. Global credential swap | Swap `.credentials.json`/Keychain + `oauthAccount` | Conflicts with running sessions; org files are left behind on the old account |
| **B. Per-profile `CLAUDE_CONFIG_DIR`** | Each profile has its own config folder; "switch" = changing the default env for new terminals + `mca exec` | History/settings are separate per profile (addressed with shared links) |
| C. `CLAUDE_CODE_OAUTH_TOKEN` (long-lived token from `claude setup-token`) | Per-profile token env | Long-lived token stored in env/on disk: higher risk; not all account features carry over |
| D. Separate OS users | Full isolation | Too heavy |

## Decision

**Option B as the default.** Option A is available as an advanced mode under strict conditions. Details:

- Profile folder: `~/.claude-profiles/<slug>/`. The main profile may keep using `~/.claude`.
- **Shared items** from `~/.claude`: `settings.json`, `CLAUDE.md`, `commands/`, `agents/`, `skills/` (the list is configurable).
  - Folders use a junction (Windows) or a symlink (macOS).
  - Files use a symlink when possible, otherwise a hard link + a check in `mca doctor`.
- `mca exec <profile> -- <command>` runs the command with the right env.
- **The default env for new terminals** follows the active Desktop profile (can be turned off):
  - Windows: `HKCU\Environment` + `WM_SETTINGCHANGE`.
  - macOS: `eval "$(mca env)"` in the shell rc.
- **GlobalSwap (option A)** only runs when there is not a single Claude Code process: native CLI, npm version, daemon, or one launched by Desktop. Patching `~/.claude.json` uses read-modify-write with a hash check. Credentials in the vault are encrypted.

## Consequences

- (+) Running CLI sessions are never disrupted, and no credentials overwrite each other.
- (+) Two CLI accounts can be used at the same time in different terminals.
- (−) Terminals that are already open do not switch. This is explained in the UI.
- (−) Depends on the behavior of `CLAUDE_CONFIG_DIR` (location of `.claude.json`, Keychain item name on macOS), which must be proven in S6.
- (−) CLI session history is separate per profile. This is intentional, because history is tied to the account.
