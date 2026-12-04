# Builds the Windows installer in dist\:
#   MultiAccountClaude_<version>_x64-setup.exe  (NSIS, per-user, no admin)
#   SHA256SUMS.txt
# Requires: cargo-packager 0.11.8 (`cargo install cargo-packager --version 0.11.8 --locked`).
# Used locally and by .github/workflows/release.yml. See docs/09-release.md.
$ErrorActionPreference = "Stop"
Set-Location (Split-Path $PSScriptRoot -Parent)

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"(.+)"' |
    Select-Object -First 1).Matches[0].Groups[1].Value

# Builds mca-app + mca (release) via before-packaging-command, then NSIS.
cargo packager --release -p mca-app
if ($LASTEXITCODE -ne 0) { throw "cargo packager failed (exit $LASTEXITCODE)" }

$src = "dist\mca-app_${version}_x64-setup.exe"
$dst = "dist\MultiAccountClaude_${version}_x64-setup.exe"
Move-Item -Force $src $dst

$name = Split-Path $dst -Leaf
$hash = (Get-FileHash $dst -Algorithm SHA256).Hash.ToLower()
"$hash  $name" | Set-Content -Encoding ascii "dist\SHA256SUMS.txt"

Write-Output "Installer : $dst"
Write-Output "SHA-256   : $hash"
