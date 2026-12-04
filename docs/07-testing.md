# 07 — Testing Strategy

The biggest risk in this project is **corrupting or mixing up logins**, not how the UI looks. That is why most tests focus on `mca-core` (engine, vault, journal, merge), which can be tested without the real Claude.

## 1. Test pyramid

| Layer | Coverage | Tools | Runs in CI |
|---|---|---|---|
| Unit (core) | Effective config parser, auth key merge, `mcpServers` merge, identification rules, state machine, journal, manifest/guard | `cargo-nextest`, `insta`, `proptest` | Yes (Win + mac) |
| Integration (core + fake host) | Full switch on a fake data dir, crash injection, recovery, add account, mode conversion | `assert_fs`, `tempfile`, `FakeHost` | Yes |
| Platform | Install detection, process matching, Restart Manager, launch | `#[ignore]` tests + the real Claude | Manual / dedicated runner |
| UI | `AppModel` state, quick switcher flow, progress dialog | GPUI test context | Yes |
| Manual E2E | Real accounts, Claude updates, extreme conditions | Checklist §6 | Before release |

## 2. Fake data dir fixtures

The `tests/fixtures` generator creates folders that mimic Claude's layout for every layout in the manifest (`windows-msix-claude-data`, `windows-msix-legacy`, `windows-squirrel`, `macos`):

- `config.json` with auth keys holding dummy blobs prefixed with `v10` (random, **not** real tokens), `lastKnownAccountUuid`, `bootSideSessions`, `lastQuitCleanup`, and other keys in a specific order.
- `config.json.journal` in several variants: valid hash, wrong body hash, wrong config hash, absent.
- `Network/Cookies` (a small SQLite file with dummy rows) + an empty/non-empty `Cookies-journal`.
- `Local State` with a dummy `os_crypt.encrypted_key`.
- `claude_desktop_config.json` with `mcpServers` + org keys.
- `never_copy` files (`ant-did`, `cowork-*`, `claude-code/`) to make sure those files are not copied.

`FakeHost` simulates the Claude process: running/stopped, a quit that times out, a quit with `for_update`, a launch that writes a new journal with `bootSideSessions.accountUuid` (for Verify), and a launch that writes nothing (timeout).

## 3. Core test cases

### 3.1 Effective config & merge
- Valid journal → capture reads the token from the journal, not from `config.json`.
- Journal with a mismatched hash → capture reads `config.json` + a warning.
- Restore keeps all non-auth keys along with their order (`insta` snapshot).
- Restore removes auth keys that are not in the capture (e.g. `oauth:tokenCache`).
- Restore deletes `config.json.journal` and `Cookies-journal`.
- Capture is rejected when `Cookies-journal` is non-empty.
- The restored `Cookies` bytes are identical to the vault (SHA-256).

### 3.2 Identification & invariants
- Live UUID matches → capture to that profile.
- Unknown live UUID → new `Unsaved` profile.
- Empty live UUID → no capture; the last active profile becomes `NeedsLogin`.
- Target = live UUID → no-op.
- **Property test:** a random sequence of operations (switch, add, remove, convert, import) never produces two profiles with the same `account_uuid`, and never writes a capture to a profile with a different UUID.
- **Property test:** a capture → restore → capture roundtrip produces an identical vault.

### 3.3 Guard & manifest
- Claude version out of range → switch rejected without touching files.
- Identity key missing → rejected.
- Manifest override with a `..` or absolute path → rejected on load.
- Different key fingerprint → profile `NeedsLogin`, restore rejected.

### 3.4 Processes
- `quit_gracefully` times out → the engine asks for a decision and writes nothing.
- `lastQuitCleanup.for_update = true` → abort.
- Process "comes back" between Capture and Restore (simulated auto-start) → the engine stops before Restore.
- Process matching: a fake process list containing `claude.exe` from `~/.local/bin` (CLI) and from the WindowsApps folder → only the latter is treated as Desktop.

### 3.5 MCP & CLI
- The `mcpServers` merge does not change org keys (`coworkHipaaRestricted`, etc.).
- `mcpServers` changes made in Claude are saved to the outgoing profile (PerProfile) or to `mcp-shared.json` (Shared).
- `mca exec` forwards the exit code and sets `CLAUDE_CONFIG_DIR`.
- GlobalSwap is rejected when `running_claude_code()` is not empty.

## 4. Crash-injection

The engine accepts a test-only `FaultPlan` that panics/aborts exactly **before** or **after** each step and each file write (including between writing the temp file and the rename). For each point:

1. Run the switch until the crash.
2. Run the recovery procedure ([03 Architecture §8.7](03-architecture.md#87-write-ahead-journal--recovery)).
3. Check the invariants:
   - The live data dir holds **exactly one** consistent login: the same as before the switch (rollback) or the same as the target (forward). No mixtures, for example token A with Cookies B.
   - No `vault.tmp` or other temp files are left behind.
   - The outgoing profile's vault holds the latest capture or the intact previous capture, never a half-written one.
   - The journal is deleted after recovery.

This matrix runs for every layout in the manifest.

## 5. UI tests

- `AppModel` reacts correctly to engine events (progress, success, failure, decision needed).
- Quick switcher: filter, arrow navigation, Enter, Esc.
- The Cancel button is disabled once a step that modifies files has started.
- The status badge matches `ProfileStatus`.

Tray, global hotkeys, and window focus are tested manually (§6), because they depend on the OS.

## 6. Manual E2E checklist (before release)

Run on Windows 11 (new MSIX), Windows 10 (Squirrel if still available), and macOS (Apple Silicon), with two to three real accounts.

- [ ] Onboarding from scratch: detection, save the active account.
- [ ] Add a second account without signing out; the first account stays usable.
- [ ] Switch A → B → A 10× in a row; each time, the account in Claude is correct (check the name in the lower-left corner).
- [ ] Switch while Claude is not running.
- [ ] Switch while Claude is answering a message; the conversation does not get stuck after switching back.
- [ ] Kill `mca-app` (Task Manager / `kill -9`) in the middle of a switch → open it again → recovery is correct.
- [ ] Power off the computer in the middle of a switch (VM) → recovery is correct.
- [ ] Claude installs an update on quit → the switch is aborted with the correct message.
- [ ] Wait 48 hours, then switch to an unused profile → still logged in (token rotation, S3).
- [ ] 3+ Claude Code CLI sessions running → a Desktop switch does not disturb those sessions; new terminals use the active profile.
- [ ] Tray: menu, quick switch, icon follows the active profile, light/dark theme.
- [ ] Global hotkey while another app has focus; conflicting hotkey → correct message.
- [ ] Parallel: two instances side by side, the default swap does not close the parallel instance.
- [ ] Parallel: Claude update → the watchdog offers to relaunch / relaunches the instance.
- [ ] Export → remove the profile → import → the profile works (same user).
- [ ] Import under another user → metadata only, status needs login.
- [ ] `mca doctor` contains no secrets (manual check + scanner).

## 7. CI

```yaml
# .github/workflows/ci.yml (condensed)
name: ci
on: [push, pull_request]
jobs:
  test:
    strategy:
      matrix:
        os: [windows-latest, macos-latest]
    runs-on: ${{ matrix.os }}
    steps:
      - uses: actions/checkout@v4
      - run: rustup toolchain install        # follows rust-toolchain.toml (1.100.0)
      - uses: Swatinem/rust-cache@v2
      - uses: taiki-e/install-action@v2
        with: { tool: cargo-nextest }
      - run: cargo fmt --all -- --check
      - run: cargo clippy --workspace --all-targets -- -D warnings
      - run: cargo nextest run --workspace
  deny:                                     # licenses, advisories, sources (deny.toml)
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: EmbarkStudios/cargo-deny-action@v2
```

The full file is in [`.github/workflows/ci.yml`](../.github/workflows/ci.yml); the list of allowed licenses in [`deny.toml`](../deny.toml) is derived from `cargo metadata`.

Release builds (`cargo packager`) and signing run in a separate workflow triggered by `v*` tags.
