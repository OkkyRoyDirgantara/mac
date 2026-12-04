# 09 — Installers (Windows & macOS) & GitHub release

## 1. What is produced

| File | Contents |
|---|---|
| `dist/MultiAccountClaude_<version>_x64-setup.exe` | NSIS installer (±10 MB). Per-user, **no admin**. Installs `mca-app.exe` (GUI) and `mca.exe` (CLI) into `%LOCALAPPDATA%\Multi Account Claude`, creates a Start menu shortcut (and a desktop shortcut if selected), and registers the uninstaller in Settings → Apps |
| `dist/SHA256SUMS.txt` | SHA-256 checksum of the installer, to be uploaded with the release |
| `dist/MultiAccountClaude_<version>_universal.dmg` | macOS disk image (±30 MB, universal: Apple Silicon + Intel, macOS 13+). Contains `Multi Account Claude.app` with `mca-app` (GUI) and `mca` (CLI) in `Contents/MacOS`. See §8 |
| `dist/SHA256SUMS-macos.txt` | SHA-256 checksum of the DMG; the release workflow merges it into `SHA256SUMS.txt` |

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
4. **Wait for CI to go green.** **Actions** tab → `ci` workflow (fmt, clippy, tests on Windows + macOS, `cargo-deny`). fmt, clippy, and the tests pass locally on macOS 27 with Xcode 26.4; the macOS job downloads the Metal Toolchain if the runner's Xcode lacks it.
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
   - builds the universal DMG on `macos-latest` with `scripts/package-macos.sh` (signed with a Developer ID and notarized if the secrets in §8 exist, otherwise ad-hoc);
   - creates a **draft** release containing the installer, the DMG, and one `SHA256SUMS.txt`, with release notes generated automatically from the list of commits/PRs. Both builds must succeed.
4. **Check the draft.** **Releases** tab → draft `v0.1.0` → **Edit**. Download the installer and the DMG, install them on Windows and on a Mac, and try the app. Write the release notes (example in §6).
5. **Publish release.** Tick *Set as a pre-release* while the version is still `0.x` and has not been tested E2E with real accounts.

If the workflow fails or you want to release from a locally built installer:

```powershell
./scripts/package-windows.ps1
gh release create v0.1.0 dist/MultiAccountClaude_0.1.0_x64-setup.exe dist/SHA256SUMS.txt --draft --prerelease --title "Multi Account Claude 0.1.0" --generate-notes
```

The DMG is built on a Mac with `./scripts/package-macos.sh` and added to the draft with `gh release upload v0.1.0 dist/MultiAccountClaude_0.1.0_universal.dmg`; append the line from `dist/SHA256SUMS-macos.txt` to `SHA256SUMS.txt` and upload it again with `--clobber`.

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
Initial (preview) release of an unofficial app for switching Claude Desktop accounts on Windows and macOS.

**Windows:** download `MultiAccountClaude_0.1.0_x64-setup.exe` and run it (no admin needed).
Windows SmartScreen will show a warning because the installer is not signed yet:
click **More info → Run anyway**.

**macOS 13+ (Apple Silicon & Intel):** download `MultiAccountClaude_0.1.0_universal.dmg`, open it, and drag
the app to Applications. The app is not notarized yet, so the first launch is blocked: click **Done**, then
**System Settings → Privacy & Security → Open Anyway**. The app lives in the menu bar.

Verify the checksums in `SHA256SUMS.txt`.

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

## 8. macOS DMG, signing, and notarization

### Building

Requirements: full **Xcode** with the **Metal Toolchain** (GPUI compiles its Metal shaders at build time; the Command Line Tools have no `metal`). If `xcrun -f metal` fails, select Xcode (`sudo xcode-select -s /Applications/Xcode.app` or `export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer`) and run `xcodebuild -downloadComponent MetalToolchain`.

```sh
./scripts/package-macos.sh            # universal (Apple Silicon + Intel), as in the release workflow
./scripts/package-macos.sh arm64      # faster, for local testing only
```

The script adds the Rust targets it needs (`aarch64-apple-darwin`, `x86_64-apple-darwin`), builds `mca-app` + `mca` with `MACOSX_DEPLOYMENT_TARGET=13.0` (`MIN_MACOS` to change it; GPUI's shaders need 12.0+), joins both architectures with `lipo`, assembles the bundle from [`packaging/macos/Info.plist`](../packaging/macos/Info.plist) and the icon from `assets/icons/app-1024.png`, signs it, optionally notarizes it, and creates the DMG with `hdiutil`. `cargo-packager` is not used on macOS: version 0.11.8 cannot take the signing identity from the environment and would rebuild for the host target only.

### Signing levels

| Level | What users see | Needed |
|---|---|---|
| Ad-hoc (default, `MACOS_SIGNING_IDENTITY` unset) | The first launch is blocked ("Apple could not verify…"); the user allows it once per version in **System Settings → Privacy & Security → Open Anyway**. macOS may also ask again for Keychain access after an update, because Keychain items are tied to the code signature | Nothing |
| Developer ID + notarization | Opens normally | Apple Developer Program membership (paid, yearly) and a **Developer ID Application** certificate |

The app is signed with the hardened runtime (required for notarization). No entitlements are needed: closing Claude through `NSRunningApplication.terminate()` works under the hardened runtime as is (tested).

Locally with a Developer ID (the certificate is in your login keychain):

```sh
xcrun notarytool store-credentials mca --apple-id <apple-id> --team-id <TEAMID>   # once; asks for an app-specific password
MACOS_SIGNING_IDENTITY="Developer ID Application: <Name> (<TEAMID>)" APPLE_KEYCHAIN_PROFILE=mca ./scripts/package-macos.sh
```

In GitHub Actions, add these repository secrets (Settings → Secrets and variables → Actions); without them the release workflow signs ad-hoc:

| Secret | Contents |
|---|---|
| `MACOS_SIGNING_IDENTITY` | `Developer ID Application: <Name> (<TEAMID>)` |
| `APPLE_CERTIFICATE` | The certificate + private key exported from Keychain Access as `.p12`, base64-encoded (`base64 -i cert.p12 \| pbcopy`) |
| `APPLE_CERTIFICATE_PASSWORD` | The `.p12` password |
| `APPLE_API_KEY` | Contents of the App Store Connect API key `AuthKey_<id>.p8` (Users and Access → Integrations → App Store Connect API; role Developer) |
| `APPLE_API_KEY_ID` | The key ID |
| `APPLE_API_ISSUER` | The issuer ID |

Check a build:

```sh
codesign --verify --deep --strict --verbose=2 "target/macos-package/stage/Multi Account Claude.app"
spctl --assess --type execute -vv "target/macos-package/stage/Multi Account Claude.app"   # "accepted" only when notarized
xcrun stapler validate dist/MultiAccountClaude_<version>_universal.dmg                   # only when notarized
```

### Uninstalling on macOS

Quit the app from the menu bar icon and drag it from Applications to the Trash. Turn off "Jalankan di tray saat masuk ke komputer" (Run in the tray when signing in to the computer) first if it was ever on; otherwise remove `~/Library/LaunchAgents/Multi Account Claude.plist`. App data (account list, saved logins, logs, and the Claude folders of "own folder" accounts) is in `~/Library/Application Support/MultiAccountClaude`; the vault key is the Keychain item `MultiAccountClaude`. Claude Desktop's own data is not touched.
