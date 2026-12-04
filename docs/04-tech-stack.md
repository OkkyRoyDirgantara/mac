# 04 — Tech Stack

Versi di bawah adalah versi terbaru per 2026-12-03 (hasil riset). Crate yang ditulis "stabil terbaru" belum dicek versinya secara spesifik dan akan dipin saat scaffold. Semua versi dikunci di `[workspace.dependencies]` dan `Cargo.lock` di-commit.

## 1. Toolchain

| Item | Keputusan | Catatan |
|---|---|---|
| Rust | `rust-toolchain.toml` dipin ke **1.100.0** (diputuskan saat implementasi, lihat S8) | `gpui-pre-macros 0.3.15` memakai `str::trim_prefix` yang belum stabil di 1.99.1 (galat E0658), jadi 1.100.0 adalah batas bawah. Batas bawah lain: `tray-icon` ≥ 1.92, `sysinfo` ≥ 1.95, `std::fs::File::lock` ≥ 1.89 |
| Edition | 2024 | |
| Target | `x86_64-pc-windows-msvc`, `aarch64-apple-darwin`, `x86_64-apple-darwin` | Windows ARM64 best-effort (GPUI lemah di sana) |
| Build Windows | MSVC + Windows SDK (VS Build Tools 2026 sudah terpasang) | GPUI memakai DirectX 11 + DirectWrite |
| Build macOS | Xcode command line tools | GPUI memakai Metal |

## 2. UI

| Crate | Versi | Peran | Alasan | Alternatif |
|---|---|---|---|---|
| `gpui-kit` | **=0.12.0** | Komponen UI (List, VirtualList, Input, Button, Dialog, Sheet, Notification, Tabs, Sidebar, Form, Select, Theme, TitleBar, Settings…) + re-export GPUI | Sekitar 80 komponen siap pakai, lintas platform, Apache-2.0, rilis mingguan, dipakai di aplikasi produksi (Longbridge Pro) | Membangun komponen sendiri di atas GPUI murni |
| `gpui-pre` (via `gpui-kit`) | 0.3.15 | Framework GPUI (snapshot mingguan Zed) | `gpui` 0.2.2 di crates.io sudah setahun tidak diperbarui | Git dependency ke `zed-industries/zed` (lebih rapuh: konflik trait `E0277` bila sumber GPUI tercampur) |

Detail keputusan ada di [ADR-0001](adr/0001-gpui-kit-sebagai-ui.md). Aturan upgrade: dipin **exact** (`=`) dan di-upgrade paling sering sebulan sekali lewat checklist (build kedua OS, tes view, smoke test manual).

## 3. Integrasi sistem

| Crate | Versi | Peran | Catatan |
|---|---|---|---|
| `tray-icon` | 0.28.0 | Ikon tray | Harus dibuat di thread yang punya message loop Win32 (main thread GPUI); main thread di macOS |
| `muda` | 0.22.1 (lewat `tray_icon::menu`) | Menu tray (native) | Dipakai lewat re-export `tray_icon::menu` supaya versinya selalu sama dengan `tray-icon` (handler muda hanya menerima event dari versi yang sama). Menu tray punya modal loop sendiri, jadi handler hanya mengirim event |
| `global-hotkey` | 0.11.0 | Hotkey global (`RegisterHotKey` / Carbon) | Kegagalan registrasi harus ditampilkan ke pengguna |
| `gpui-tray` | 0.3.0 | *Alternatif* tray berbasis event loop GPUI | Kompatibilitas dengan `gpui-pre 0.3.15` belum terverifikasi |
| `auto-launch` | 0.6.0 | Launch at login (registry Run / SMAppService) | |
| `interprocess` | 2.4.11 | Single instance + IPC (named pipe / unix socket) | Pengganti `single-instance` yang tidak terawat |
| `sysinfo` | 0.40.5 | Daftar proses + path exe + cmdline | MSRV 1.95 |
| ~~`notify`~~ | — | Tidak dipakai | Diganti polling ringan tiap 2,5 detik (lihat [03 §15](03-arsitektur.md#15-konkurensi-lock-dan-ipc)): status "aktif" juga bergantung pada proses Claude, yang tidak menghasilkan event file |
| `directories` | 6.0.0 | Lokasi folder app per OS | |
| `raw-window-handle` | 0.6 | HWND untuk `SetForegroundWindow` | Terverifikasi di Windows (jendela dibawa ke depan saat instance kedua / hotkey / tray) |
| `windows` | 0.101.0 | API Windows | Fitur: `Win32_Foundation`, `Win32_System_RestartManager`, `Win32_System_Threading`, `Win32_System_Com`, `Win32_UI_Shell` (IApplicationActivationManager), `Win32_UI_WindowsAndMessaging`, `Win32_System_Registry`, `Win32_Security_Authorization`, `Management_Deployment` (PackageManager) |
| `objc2`, `objc2-foundation`, `objc2-app-kit` | stabil terbaru | `NSRunningApplication`, `NSWorkspace`, activation policy | macOS saja |
| `security-framework` | stabil terbaru | Atribut item Keychain (fingerprint), Keychain Claude Code (GlobalSwap) | macOS saja |

## 4. Data, kriptografi, dan util

| Crate | Versi | Peran |
|---|---|---|
| `serde`, `serde_json` (fitur `preserve_order`) | stabil terbaru | Parse/tulis `config.json` tanpa mengubah urutan key |
| `toml` | stabil terbaru | `settings.toml`, `profile.toml`, `auth_manifest.toml` |
| `semver` | stabil terbaru | Rentang versi Claude di manifest |
| `uuid`, `chrono` | stabil terbaru | ID profil, waktu |
| `sha2` | stabil terbaru | Validasi header `config.json.journal`, checksum vault, fingerprint |
| `tempfile` | stabil terbaru | Penulisan atomik (temp di folder sama → persist) |
| `tar` | stabil terbaru | Arsip ekspor |
| `age` | stabil terbaru | Enkripsi ekspor dengan passphrase (scrypt) |
| `chacha20poly1305` | stabil terbaru | Enkripsi `cli-secret.bin` (GlobalSwap) |
| `keyring` | 4.2.0 | Kunci vault di Credential Manager / Keychain. Sejak v4 terpecah menjadi `keyring-core` + store per platform; fitur dipilih saat scaffold |
| `secrecy`, `zeroize` | stabil terbaru | Membungkus nilai sensitif (`[redacted]`), menghapus dari memori |
| `async-channel` | stabil terbaru | Jembatan event tray/hotkey/engine → task GPUI |

## 5. CLI, error, logging, i18n

| Crate | Peran |
|---|---|
| `clap` 4 (derive) | Binary `mca`: `list`, `switch`, `add`, `status`, `exec`, `env`, `export`, `import`, `doctor` |
| `thiserror` | Error bertipe di `mca-core` |
| `anyhow` | Error dengan konteks di binary |
| `tracing`, `tracing-subscriber`, `tracing-appender` | Log terstruktur, rolling harian |
| `rust-i18n` (opsional) | Teks ID/EN |

## 6. Pengujian & kualitas

| Alat | Peran |
|---|---|
| `cargo-nextest` | Runner tes |
| `insta` | Snapshot `config.json` hasil merge, output `doctor` |
| `assert_fs`, `tempfile` | Fixture data dir tiruan |
| `proptest` | Property test invarian (UUID unik, roundtrip) |
| GPUI test context (`#[gpui::test]`) | Tes state view |
| `cargo-deny` | Advisory, lisensi, sumber crate |
| `clippy`, `rustfmt` | Lint & format (CI wajib lulus) |

## 7. Packaging & distribusi

| Alat | Peran | Catatan |
|---|---|---|
| `cargo-packager` 0.11.8 | Windows: installer **NSIS per-user** (tanpa admin); macOS: `.app` + DMG, notarization via `notarytool`, staple | Terpakai untuk Windows: `scripts/package-windows.ps1`, konfigurasi di `crates/mca-app/Cargo.toml` ([09 — Rilis](09-rilis.md)). Juga punya modul updater |
| `winresource` 0.1 | Menanam ikon dan info versi ke `mca-app.exe` (`build.rs`) | Butuh `rc.exe` dari Windows SDK |
| Authenticode | Tanda tangan Windows (mengurangi peringatan SmartScreen) | Sertifikat OV atau layanan signing cloud |
| Apple Developer ID | Tanda tangan + notarization macOS | Kredensial via env `APPLE_*` di CI |
| GitHub Releases → winget, Homebrew cask | Distribusi | Draft rilis otomatis dari tag `v*` (`.github/workflows/release.yml`); winget/Homebrew belum |

> **Jangan mengemas aplikasi ini sebagai MSIX.** Virtualisasi file MSIX bisa mengalihkan penulisan ke AppData. Padahal aplikasi harus menulis ke data dir Claude dan `%APPDATA%\MultiAccountClaude\instances`. Jadi pakai NSIS (tanpa package).

## 8. Contoh `Cargo.toml` workspace

```toml
[workspace]
resolver = "3"
members = ["crates/mca-core", "crates/mca-platform", "crates/mca-cli", "crates/mca-app"]

[workspace.package]
edition = "2024"
rust-version = "1.100"          # gpui-pre-macros 0.3.15 butuh 1.100
license = "MIT OR Apache-2.0"   # keputusan terbuka, lihat 08 Roadmap

[workspace.dependencies]
# UI
gpui-kit = "=0.12.0"
# sistem
tray-icon = "0.28"
global-hotkey = "0.11"
auto-launch = "0.6"
interprocess = "2.4"
sysinfo = "0.40"
directories = "6"
keyring = "4.2"
windows = { version = "0.101", features = [
  "Win32_Foundation", "Win32_System_RestartManager", "Win32_System_Threading",
  "Win32_System_Com", "Win32_UI_Shell", "Win32_UI_WindowsAndMessaging",
  "Win32_System_Registry", "Win32_Security_Authorization", "Management_Deployment",
] }
# data
serde = { version = "1", features = ["derive"] }
serde_json = { version = "1", features = ["preserve_order"] }
# … daftar lengkap ada di Cargo.toml root
```

## 9. Yang sengaja tidak dipakai

| Tidak dipakai | Alasan |
|---|---|
| Tokio / runtime async lain di UI | GPUI punya executor sendiri; engine di core bersifat blocking dan dijalankan di thread latar |
| Electron / Tauri / egui / iced | Pengguna memilih GPUI. Tauri hanya dipakai crate-crate kecilnya (`tray-icon`, `muda`, `global-hotkey`) |
| Library pembaca Cookies/DPAPI (mis. dekripsi Chromium) | Melanggar prinsip "tidak pernah mendekripsi token" |
| Crate HTTP | Aplikasi tidak melakukan panggilan jaringan |
