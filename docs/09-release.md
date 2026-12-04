# 09 — Windows installer & GitHub release

## 1. What is produced

| File | Contents |
|---|---|
| `dist/MultiAccountClaude_<version>_x64-setup.exe` | NSIS installer (±10 MB). Per-user, **no admin**. Installs `mca-app.exe` (GUI) and `mca.exe` (CLI) into `%LOCALAPPDATA%\Multi Account Claude`, creates a Start menu shortcut (and a desktop shortcut if selected), and registers the uninstaller in Settings → Apps |
| `dist/SHA256SUMS.txt` | SHA-256 checksum of the installer, to be uploaded with the release |

Installer behavior (the default NSIS template of `cargo-packager`):

- The language follows Windows: Indonesian (custom text in [`packaging/windows/Indonesian.nsh`](../packaging/windows/Indonesian.nsh)) or English.
- If Multi Account Claude is running, the installer/uninstaller offers to close it first.
- Installing a new version over an old one = update; settings and the account list are kept.
- Uninstall offers a checkbox (unchecked by default) "Hapus juga daftar akun dan login tersimpan" (Also delete the account list and saved logins). It deletes `%LOCALAPPDATA%\MultiAccountClaude` and `%USERPROFILE%\.multi-account-claude`. Claude Desktop's own data is not touched.
- Uninstall does not remove the autostart entry. Turn off "Jalankan di tray saat masuk ke komputer" (Run in the tray when signing in to the computer) in "Pengaturan" (Settings) before uninstalling if that option was ever turned on.
- **Not signed.** Windows SmartScreen will show "Windows protected your PC". See §5.

The configuration is in `[package.metadata.packager]` in [`crates/mca-app/Cargo.toml`](../crates/mca-app/Cargo.toml). The icon (`assets/icons/app.ico`) is embedded into `mca-app.exe` by [`crates/mca-app/build.rs`](../crates/mca-app/build.rs).

## 2. Building the installer on your own computer

Once:

```powershell
cargo install cargo-packager --version 0.11.8 --locked
```

Every time you build the installer (close Multi Account Claude first if it was run from `target\release`, because a running exe cannot be overwritten):

```powershell
./scripts/package-windows.ps1
```

This script builds `mca-app` + `mca` (release), runs NSIS (downloaded automatically by `cargo-packager` the first time), renames the installer, and writes `SHA256SUMS.txt`.

## 3. First time: putting the project on GitHub

The local repo already exists on branch `main` with one initial commit; the latest changes are not committed yet.

1. **Check what will be published.** Run `git status` and make sure there is no personal data. `target/` and `dist/` are already ignored via `.gitignore`.
2. **Commit the remaining changes:**
   ```powershell
   git add .
   git commit -m "Prepare first release of Multi Account Claude"
   ```
3. **Create the repo on GitHub and push.** With the GitHub CLI (already logged in on this machine):
   ```powershell
   gh repo create multi-account-claude --public --source . --remote origin --push --description "Quickly switch Claude Desktop accounts (unofficial)"
   ```
   Or on the web: github.com → **New repository** → name `multi-account-claude`, **without** README/.gitignore/license (already in the repo), then:
   ```powershell
   git remote add origin https://github.com/<username>/multi-account-claude.git
   git push -u origin main
   ```
   If the repo name or username is different, change `homepage` in `crates/mca-app/Cargo.toml`.
4. **Wait for CI to go green.** **Actions** tab → `ci` workflow (fmt, clippy, tests on Windows + macOS, `cargo-deny`). The macOS job has never been tried; if it fails, the Windows release can still run because the release workflow is separate.
5. **Workflow permissions.** Settings → Actions → General → *Workflow permissions*: make sure workflows are allowed to create releases. `release.yml` already requests `contents: write`, so the default setting is usually enough.

## 4. Every release

1. **Bump the version** in `Cargo.toml` (the `[workspace.package]` section, e.g. `0.1.0` → `0.2.0`) and commit:
   ```powershell
   cargo check            # updates Cargo.lock
   git commit -am "Version 0.2.0"
   git push
   ```
   For the first release, version `0.1.0` is already set.
2. **Create and push a tag** that exactly matches the version:
   ```powershell
   git tag v0.1.0
   git push origin v0.1.0
   ```
3. **Wait for the `release` workflow** (Actions tab, ±20–30 minutes; the GPUI release build takes a while). This workflow:
   - rejects a tag that does not match the version in `Cargo.toml`;
   - builds the installer on `windows-latest` with `scripts/package-windows.ps1`;
   - creates a **draft** release containing the installer + `SHA256SUMS.txt`, with release notes generated automatically from the list of commits/PRs.
4. **Check the draft.** **Releases** tab → draft `v0.1.0` → **Edit**. Download the installer, install it on Windows, and try the app. Write the release notes (example in §6).
5. **Publish release.** Tick *Set as a pre-release* while the version is still `0.x` and has not been tested E2E with real accounts.

If the workflow fails or you want to release from a locally built installer:

```powershell
./scripts/package-windows.ps1
gh release create v0.1.0 dist/MultiAccountClaude_0.1.0_x64-setup.exe dist/SHA256SUMS.txt --draft --prerelease --title "Multi Account Claude 0.1.0" --generate-notes
```

To try the installer build on GitHub without creating a release: Actions tab → `release` → **Run workflow**. The output is in the *Artifacts* section of that run.

## 5. SmartScreen and code signing

An unsigned installer triggers **"Windows protected your PC"**. Users can click **More info → Run anyway**; mention this in the release notes. To get rid of the warning:

| Option | Notes |
|---|---|
| SignPath Foundation | Free for eligible open source projects; signing via CI |
| Azure Trusted Signing | Monthly fee; requires identity verification; GitHub Actions integration |
| OV/EV code signing certificate from a CA | Annual fee; key on a hardware token/HSM |

Once you have a certificate, fill in `[package.metadata.packager.windows]` (`certificate-thumbprint` or `sign-command`) so that `cargo-packager` signs the exe and the installer. SmartScreen reputation still takes time to build up.

## 6. Example release notes

```markdown
Initial (preview) release of an unofficial app for switching Claude Desktop accounts on Windows.

**Install:** download `MultiAccountClaude_0.1.0_x64-setup.exe` and run it (no admin needed).
Windows SmartScreen will show a warning because the installer is not signed yet:
click **More info → Run anyway**. Verify the checksum in `SHA256SUMS.txt`.

**Notes**
- Each account has its own Claude data folder; logins are never swapped.
- In a new Claude window, it is best to log in with email + code (Google login may land in the main Claude).
- Not yet tested end-to-end with many real accounts. Keep a backup before using it for important accounts.
- Not affiliated with Anthropic.
```

## 7. Before going public: decisions to make

- **License.** `Cargo.toml` declares `MIT OR Apache-2.0`; the `LICENSE-MIT` and `LICENSE-APACHE` files already exist. Change them if you want a different license.
- **Name.** "Claude" is a trademark of Anthropic. The README and the app already state that it is unofficial/unaffiliated, but a name containing "Claude" can still be challenged by the trademark owner. Consider a name that does not start with someone else's trademark if this project will be distributed widely.
- **Status.** Launcher mode has not been tested end-to-end on Claude 18 yet (see [08 — Roadmap](08-roadmap-and-spikes.md)). Mark releases as *pre-release* until that is done.
