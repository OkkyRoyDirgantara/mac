# Multi Account Claude

Aplikasi desktop **tidak resmi** untuk berpindah akun **Claude Desktop** (dan akun Claude Code CLI) dengan cepat di Windows dan macOS, dibangun dengan **Rust + GPUI** (via `gpui-kit`).

> Proyek ini tidak berafiliasi dengan Anthropic. Aplikasi hanya mengelola file lokal milik akun pengguna sendiri, tidak mendekripsi token, tidak pernah melakukan *Sign out*, dan tidak melakukan panggilan jaringan.

## Status

**Terimplementasi; belum diuji end-to-end dengan akun sungguhan.** Diagnostik dan guard sudah dijalankan terhadap Claude Desktop MSIX 18.35363.0 di mesin pengembang (hanya membaca nama key). Spike S1–S7 (lihat [08 — Roadmap](docs/08-roadmap-dan-spike.md)) masih perlu dijalankan dengan akun uji sebelum dipakai untuk akun penting.

**Mode default: Launcher** ([ADR-0005](docs/adr/0005-launcher-sebagai-mode-default.md)). Setiap akun punya folder data Claude sendiri, dan aplikasi ini yang membuka Claude Desktop dengan `--user-data-dir`. File login tidak pernah disalin atau ditukar, jadi update Claude tidak memutus pindah akun. Akun utama tetap di folder bawaan Claude. Mode Swap (tukar login di folder utama) tetap tersedia di Pengaturan.

| Bagian | Isi | Verifikasi |
|---|---|---|
| `mca-core` | Manifest artefak login, guard versi, config efektif (`config.json` + `config.json.journal`), vault, snapshot/backup, mode Launcher (buka profil, tutup Claude lain, tambah akun ke folder baru, sinkron identitas), switch engine Swap dengan write-ahead journal + pemulihan, update watchdog, MCP per profil, Claude Code per profil (`CLAUDE_CONFIG_DIR` / swap global terenkripsi), ekspor/impor `.mcaprofile` (age), doctor, drift detector, protokol IPC | 34 unit test + 20 test engine + 7 test Launcher dengan host palsu (termasuk matriks crash-injection di setiap titik tulis) + property test invarian |
| `mca-platform` | Windows: deteksi MSIX (`PackageManager`) & Squirrel, quit via Restart Manager, launch via AUMID / `--user-data-dir`, env `HKCU\Environment`, junction/symlink, keyring. macOS: `NSRunningApplication`, `open -a`, Keychain. Pencocokan proses berdasarkan path exe (bukan nama). Single instance + IPC (`interprocess`) | Unit test pencocokan proses; Windows dijalankan; macOS lolos `cargo check` silang |
| `mca` (CLI) | `list`, `status`, `save`, `switch`, `add`, `rename`, `set`, `delete`, `exec`, `env`, `code`, `mcp`, `parallel`, `export`, `import`, `doctor`, `recover`, `backups`, `paths` | Smoke test di Windows |
| `mca-app` (GUI) | Jendela utama satu kolom (daftar akun dengan monogram warna, editor di bawah baris: nama, email, warna, MCP + editor JSON, Claude Code, folder data, ekspor, hapus), layar akun pertama, alur tambah akun, progres di baris akun + keputusan "Claude belum tertutup", pemberitahuan pemulihan, pengaturan (termasuk impor), diagnostik, pemilih cepat, tray berwarna sesuai profil aktif, hotkey global, autostart, single instance | Dijalankan di Windows: render, quick switcher, single-instance, `Reload` via IPC dari CLI. RAM debug build: ±67 MB (tray saja) / ±105 MB working set dengan jendela; CPU idle ±0,07%. **Belum pernah dikompilasi untuk macOS** (shader Metal GPUI hanya bisa di-build di macOS; dicek oleh job `macos-latest` di CI) |

Installer Windows (NSIS, per-user) sudah ada: lihat [09 — Rilis](docs/09-rilis.md). Belum dikerjakan: penandatanganan kode/notarization, installer macOS, routing deep link `claude://` ke folder profil (login Google/SSO), i18n EN, self-update.

## Instalasi (Windows)

Unduh `MultiAccountClaude_<versi>_x64-setup.exe` dari halaman **Releases**, lalu jalankan. Tidak butuh hak admin; aplikasi terpasang di `%LOCALAPPDATA%\Multi Account Claude` dan muncul di Start menu. Installer belum bertanda tangan, jadi Windows SmartScreen akan memperingatkan: klik **More info → Run anyway**. Checksum ada di `SHA256SUMS.txt`.

## Build

Toolchain dipin di [`rust-toolchain.toml`](rust-toolchain.toml) ke **Rust 1.100.0** (`gpui-pre-macros 0.3.15` tidak terkompilasi di 1.99). Rustup memasangnya otomatis.

```sh
# Windows: butuh MSVC + Windows SDK. macOS: Xcode command line tools.
cargo build --release              # mca-core, mca-platform, mca (CLI)
cargo build --release -p mca-app   # GUI (GPUI; kompilasi pertama lama)
cargo test --workspace             # semua tes
```

Hasil: `target/release/mca(.exe)` dan `target/release/mca-app(.exe)`. Installer Windows: `./scripts/package-windows.ps1` (lihat [09 — Rilis](docs/09-rilis.md)).

## Pemakaian

**GUI.** Jalankan `mca-app`.

1. Pertama kali: simpan akun yang sedang login di Claude sebagai **akun utama**. Akun ini tetap di folder bawaan Claude (yang dibuka dari Start menu / Dock) dan file-nya tidak diubah.
2. **Tambah akun**: aplikasi membuat folder Claude baru dan membukanya. Login di jendela itu lewat **email + kode**; login Google/SSO kembali lewat `claude://` dan bisa masuk ke Claude utama. Login terdeteksi otomatis, lalu beri nama akunnya.
3. Pindah akun: klik **Buka** di daftar, atau pilih akun di tray / pemilih cepat. Secara default Claude akun lain ditutup dulu; matikan "Tutup Claude akun lain saat membuka akun" di Pengaturan untuk menjalankan beberapa akun bersamaan.
4. **Ubah** di baris akun membuka nama, email, dan warna; **Lanjutan** berisi MCP, Claude Code, folder data, dan ekspor.

- Menutup jendela tidak menutup aplikasi. Aplikasi tetap di tray: klik ikon untuk membuka, klik kanan untuk memilih akun.
- **Ctrl+Alt+C** (macOS: **⌘⌥C**) membuka pemilih cepat. Opsional: **Ctrl+Alt+1..9** langsung membuka akun ke-n.
- `mca-app --hidden` mulai di tray (dipakai autostart). `mca-app --quick` membuka pemilih cepat. Bila aplikasi sudah berjalan, instance kedua meneruskan perintah lalu keluar.

**CLI.**

```sh
mca save "Kerja"                 # simpan akun yang sedang login (akun utama)
mca add --name "Pribadi"         # folder Claude baru + login di jendela itu (--mode swap untuk tukar login)
mca list
mca switch Pribadi               # buka / pindah; lewat GUI bila berjalan (satu engine), atau langsung
mca exec Kerja -- claude         # Claude Code dengan akun profil (setelah `mca code setup Kerja`)
mca doctor                       # diagnostik, aman dibagikan
mca recover                      # pulihkan switch yang terputus
```

Data aplikasi (profil, vault login, cadangan, log) berada di `%LOCALAPPDATA%\MultiAccountClaude` (Windows) atau `~/Library/Application Support/MultiAccountClaude` (macOS). Folder data Claude per profil berada di `%USERPROFILE%\.multi-account-claude\instances` (Windows; sengaja di luar AppData karena Claude MSIX memvirtualisasi tulisan ke AppData) atau `…/MultiAccountClaude/instances` (macOS). Setiap folder bisa mengunduh `claude-code/` sendiri (±800 MB). Lokasinya bisa dipindah dengan env `MCA_HOME` (berguna untuk uji coba). `mca paths` menampilkan lokasinya.

**Sebelum dipakai untuk akun penting:** cadangkan folder data Claude Desktop, uji dengan dua akun uji, dan jalankan `mca doctor` bila ada yang aneh. Tukar login (mode Swap) ditolak otomatis bila versi Claude di luar rentang yang tercatat di [`assets/auth_manifest.toml`](assets/auth_manifest.toml); mode Launcher tidak terkena guard ini.

## Struktur

```
crates/
  mca-core      domain, vault, switch engine, journal (tanpa UI / API OS; dites dengan host palsu)
  mca-platform  implementasi trait per OS (windows.rs / macos.rs), proses, IPC, keyring
  mca-cli       binary `mca`
  mca-app       binary GUI: GPUI + tray-icon + global-hotkey
assets/auth_manifest.toml   artefak login per layout instalasi + rentang versi teruji
docs/                       rancangan (PRD, riset, arsitektur, keamanan, pengujian, roadmap, ADR)
```

## Peta dokumen

| Dokumen | Isi |
|---|---|
| [01 — PRD](docs/01-prd.md) | Tujuan, non-goals, persona, user stories, requirement fungsional & non-fungsional |
| [02 — Riset Claude Desktop](docs/02-riset-claude-desktop.md) | Di mana dan bagaimana Claude Desktop menyimpan login, per platform & jenis instalasi; status verifikasi setiap klaim |
| [03 — Arsitektur](docs/03-arsitektur.md) | Workspace, trait, model data, storage, switch engine, mode paralel, MCP, Claude Code CLI, integrasi GPUI |
| [04 — Tech stack](docs/04-tech-stack.md) | Daftar crate, versi pin, alasan, alternatif, toolchain, packaging |
| [05 — UI/UX](docs/05-ui-ux.md) | Wireframe setiap layar, tray menu, hotkey, onboarding, teks pesan |
| [06 — Keamanan](docs/06-keamanan.md) | Threat model, kontrol, kriptografi vault & ekspor, logging, catatan legal |
| [07 — Pengujian](docs/07-pengujian.md) | Strategi tes, fixture, crash-injection, E2E manual, CI |
| [08 — Roadmap & spike](docs/08-roadmap-dan-spike.md) | Spike berbasis risiko, fase, definisi selesai, daftar risiko |
| [09 — Rilis](docs/09-rilis.md) | Installer Windows, langkah rilis di GitHub, tanda tangan kode |
| [ADR-0001](docs/adr/0001-gpui-kit-sebagai-ui.md) | Memakai `gpui-kit` sebagai distribusi GPUI |
| [ADR-0002](docs/adr/0002-mode-hybrid-swap-paralel.md) | Mode hybrid Swap + Paralel |
| [ADR-0003](docs/adr/0003-integrasi-tray-hotkey-di-luar-gpui.md) | Tray & hotkey memakai crate tauri-apps di luar GPUI |
| [ADR-0004](docs/adr/0004-claude-code-cli-via-config-dir-per-profil.md) | Akun Claude Code CLI lewat `CLAUDE_CONFIG_DIR` per profil |
| [ADR-0005](docs/adr/0005-launcher-sebagai-mode-default.md) | Launcher (folder sendiri per akun) sebagai mode default; folder profil di luar AppData |

## Langkah berikutnya

1. Uji mode Launcher end-to-end di Claude 18 (spike S7): login lewat email + kode di folder baru, peluncuran kedua membawa jendela ke depan, update MSIX + watchdog, Cowork di folder di luar AppData.
2. Jalankan spike S1–S6 untuk mode Swap dengan akun uji (dimulai dari S1 `config.json.journal` dan S2 cara menutup Claude), lalu perbarui `auth_manifest.toml` dan [02 — Riset](docs/02-riset-claude-desktop.md).
3. Jalankan checklist E2E manual di [07 — Pengujian](docs/07-pengujian.md) di Windows dan macOS.
4. Fase 4: penandatanganan kode + notarization, installer macOS (DMG).

## Lisensi

MIT atau Apache-2.0, pilih salah satu ([LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE)).
