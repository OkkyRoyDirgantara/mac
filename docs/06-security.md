# 06 — Security & Privacy

## 1. Principles

1. **Never decrypt.** Tokens (`oauth:*`) and cookies are moved as encrypted blobs, as is. The app does not call DPAPI/Keychain to unlock Claude's key.
2. **No network.** No telemetry, online crash reporter, or automatic update check. Self-update in Phase 4 is opt-in and only downloads signed releases.
3. **Least privilege.** Runs as a regular user, no admin needed. The NSIS installer is per-user.
4. **No added attack surface.** The vault must not be easier to access than Claude's own data dir.
5. **Fail safe.** In doubt about the layout, a process, or an identity → stop before writing.

## 2. Assets & classification

| Asset | Location | Form | Sensitivity |
|---|---|---|---|
| Desktop login token (`oauth:tokenCacheV2`) | Live `config.json`, `vault/auth.json`, snapshot | Encrypted with `os_crypt` (DPAPI/Keychain) | High |
| Session cookies | Live `Cookies`, vault, snapshot | Values encrypted with `os_crypt` | High |
| Claude Code credentials (GlobalSwap) | `~/.claude/.credentials.json` (plaintext on Windows), `cli-secret.bin` | Vault: `chacha20poly1305` | High |
| Vault key | Credential Manager / Keychain via `keyring` | Random 256-bit | High |
| MCP config | `claude_desktop_config.json`, `mcp.json`, `mcp-shared.json` | Plaintext, may contain API keys in `env` | Medium–high |
| `.mcaprofile` export file | Location chosen by the user | `age` (scrypt) | High |
| Account UUID, profile name, email hint | `profile.toml` | Plaintext | Low–medium |
| Logs | `logs/` | Plaintext without secrets | Low |

## 3. Trust boundaries

```mermaid
flowchart LR
    subgraph User["Same OS user (trusted)"]
        APP[mca-app / mca]
        CLAUDE[Claude Desktop]
        VAULT[(Vault + snapshot)]
        DD[(Claude data dir)]
    end
    OTHER[Other OS users / unprivileged processes] -.->|denied by ACL| VAULT
    LOCALPROC[Local processes of the same user] -.->|limited IPC| APP
    FILE[External .mcaprofile file] -.->|requires passphrase| APP
```

Other processes running as the **same user** can basically read Claude's data dir too, so the app cannot protect against malware in the same account. That is out of scope, just as it is for Claude Desktop itself. What is guarded is that the app **does not make things worse**.

## 4. Threats & controls

| # | Threat | Impact | Control |
|---|---|---|---|
| T1 | Another OS user reads the vault | Session theft | App folder with a user-only ACL (Windows: explicit DACL for the user SID; macOS `0700`). Tokens stay bound to the original user's DPAPI/Keychain, so they are useless under another user |
| T2 | Export file leaks | Session theft (for the same user/machine) | `age` scrypt; passphrase ≥ 12 characters, not stored; including the vault in an export is optional; warning in the UI |
| T3 | Logs or the doctor report leak tokens | Session theft | Sensitive values wrapped in `Secret<T>` (`[redacted]`); logs record only key names, sizes, truncated SHA-256; doctor truncates UUIDs and replaces user paths with `~`; automated tests scan fixture logs for token patterns (`v10`, long base64) |
| T4 | Broken or mixed-up login | Loss of access, re-login needed | Snapshot before mutation, write-ahead journal, atomic writes, manifest guard, unique-UUID invariant (see [03 Architecture §8](03-architecture.md#8-switch-engine-swap-mode)) |
| T5 | Closing the wrong process (e.g. Claude Code CLI killed too) | Lost work | Process matching by exe path + arguments, never by name; force kill only after confirmation and only on the Claude Desktop process tree |
| T6 | Old refresh token used again (token reuse) | Server revokes the session | Only the latest capture is restored; rollback only before Claude runs; restoring an old snapshot shows a warning |
| T7 | Local process abuses the IPC | Unauthorized switch | Pipe/socket restricted to the current user; limited commands (`Show`, `Switch{id}`, `Status`, `Reload`); no commands with arbitrary paths; `profile_id` validation |
| T8 | Supply chain (malicious crate) | Full compromise | `Cargo.lock` committed, pinned versions, `cargo-deny` (advisories, licenses, sources limited to crates.io + allowlisted git), minimal dependencies, diff review when upgrading `gpui-kit` |
| T9 | Fake binary / tampering | Full compromise | Signed releases (Authenticode, Developer ID + notarization), SHA-256 checksums on GitHub Releases |
| T10 | `claude://` deep link hijacking (Phase 4) | Login ends up in the wrong instance | Routing is only active temporarily (≤ 10 minutes) during a user-initiated login flow; the handler restores the original registration; tested in spike S7 |
| T11 | Malicious manifest override (file in the app folder modified) | App copies the wrong files | The manifest can only point to paths **inside** the data dir; absolute paths or `..` are rejected; schema is validated |
| T12 | MCP secrets (API keys in `env`) copied to the app folder | Additional exposure | Stored with the same ACL; not included in exports unless selected; the UI flags servers that have `env` |

## 5. Cryptography

| Need | Choice | Notes |
|---|---|---|
| Profile export | `age` with a passphrase (scrypt, `age` default work factor) | Open format; can be opened with the `age`/`rage` CLI in an emergency |
| CLI secrets (GlobalSwap) | `chacha20poly1305` (XChaCha20-Poly1305, random 24-byte nonce) | Random 256-bit key in `keyring`; AAD = `profile_id` |
| Vault integrity | Per-file SHA-256 in `capture.json` | Checked before Restore; mismatch → abort |
| Claude key fingerprint | Truncated SHA-256 (16 hex) of the `encrypted_key` blob / Keychain attribute | Does not unlock the key |

Keys and secret buffers in memory use `zeroize`.

## 6. Logging

- Default level `info`. `debug` can only be enabled through a setting, with a warning.
- **Logged:** steps, durations, relative file names, sizes, truncated hashes, error codes, Claude version, profile ID.
- **Never logged:** `oauth:*` values, Cookies contents, `.credentials.json` contents, MCP `env` values, passphrases.
- Daily rotation, kept for 7 days, folder with a user ACL.

## 7. Legal & ethical position

- This app is **unofficial** and not affiliated with Anthropic. Its name, icon, and text do not use Anthropic logos or trademarks other than naming "Claude Desktop" as the supported app.
- The app only manages local files of accounts the user owns, on the user's own computer. It does not modify the Claude binary, does not bypass service limits, and does not share accounts between people.
- Users are responsible for using their accounts in line with Anthropic's terms of service and their organization's policies, for example Enterprise accounts with specific device rules.
- The README and onboarding explain the above briefly.

## 8. Security checklist per release

- [ ] `cargo deny check` passes.
- [ ] Secret-scanner test on fixture logs passes.
- [ ] No new HTTP dependencies (`cargo tree | grep -E "reqwest|hyper|ureq"` is empty).
- [ ] Binaries signed and verified (Windows `signtool verify`, macOS `spctl -a`).
- [ ] Checksums published.
- [ ] Changelog lists the changes to `auth_manifest.toml`.
