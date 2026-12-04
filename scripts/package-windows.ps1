# Membuat installer Windows di dist\:
#   MultiAccountClaude_<versi>_x64-setup.exe  (NSIS, per-user, tanpa admin)
#   SHA256SUMS.txt
# Butuh: cargo-packager 0.11.8 (`cargo install cargo-packager --version 0.11.8 --locked`).
# Dipakai lokal dan oleh .github/workflows/release.yml. Lihat docs/09-rilis.md.
$ErrorActionPreference = "Stop"
Set-Location (Split-Path $PSScriptRoot -Parent)

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"(.+)"' |
    Select-Object -First 1).Matches[0].Groups[1].Value

# Membangun mca-app + mca (release) lewat before-packaging-command, lalu NSIS.
cargo packager --release -p mca-app
if ($LASTEXITCODE -ne 0) { throw "cargo packager gagal (exit $LASTEXITCODE)" }

$src = "dist\mca-app_${version}_x64-setup.exe"
$dst = "dist\MultiAccountClaude_${version}_x64-setup.exe"
Move-Item -Force $src $dst

$name = Split-Path $dst -Leaf
$hash = (Get-FileHash $dst -Algorithm SHA256).Hash.ToLower()
"$hash  $name" | Set-Content -Encoding ascii "dist\SHA256SUMS.txt"

Write-Output "Installer : $dst"
Write-Output "SHA-256   : $hash"
