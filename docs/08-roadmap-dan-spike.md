# 08 — Roadmap & Spike

Urutan kerja dibuat berdasarkan risiko. Bagian tersulit proyek ini adalah perilaku internal Claude Desktop yang tidak terdokumentasi, bukan UI atau Rust. Karena itu Fase 0 membuktikan asumsi terpenting sebelum kode produksi ditulis.

Estimasi di bawah adalah kasar, untuk satu pengembang.

## 1. Fase 0 — Spike

Spike dikerjakan dengan akun uji, sebaiknya di VM atau user OS terpisah, dengan backup data dir sebelum setiap percobaan. Hasil setiap spike dicatat di `docs/spike/Sx-*.md` dan memperbarui [02 Riset](02-riset-claude-desktop.md) serta `auth_manifest.toml`.

| ID | Pertanyaan | Metode | Lulus bila | Bila gagal | Timebox |
|---|---|---|---|---|---|
| **S1** | Bagaimana Claude memperlakukan `config.json.journal`? | Saat Claude tertutup: (a) ubah key non-auth hanya di `config.json`; (b) hapus journal; (c) rusak hash; (d) bandingkan nilai ketiga header antar penulisan. Buka Claude, amati nilai yang dipakai dan `main.log` | Ada prosedur tulis yang selalu dihormati Claude (dugaan: tulis `config.json` + hapus journal) | Regenerasi journal dengan header yang benar (perlu memahami nilai ketiga), atau tulis keduanya | 1 hari |
| **S2** | Cara menutup Claude yang paling bersih? | Bandingkan tray Quit (manual), Restart Manager `RmShutdown`, `WM_CLOSE`, `taskkill /F`; di macOS `terminate()`. Amati `lastQuitCleanup`, `interruptedByQuitAt`, proses anak, `Cookies-journal`, waktu keluar | RM (Win) / `terminate` (mac) menghasilkan quit bersih ≤ 10 detik dalam 20/20 percobaan | Pandu pengguna menutup lewat tray, atau force kill + wajib `Cookies-journal` kosong | 1 hari |
| **S3** | Apakah capture tetap valid setelah lama, dan apa akibat memulihkan capture basi? | Dua akun uji: A→B, tunggu ≥ 48 jam (idealnya 7 hari), B→A. Akun uji terpisah: sengaja pulihkan capture lama setelah token dirotasi | Capture terbaru tetap login setelah ≥ 48 jam; perilaku capture basi diketahui | Tampilkan masa berlaku perkiraan + alur login ulang; sarankan mode Paralel untuk akun jarang dipakai | 3 hari kalender (usaha kecil) |
| **S4** | Apa yang dilakukan Claude saat akun berganti? | Setelah restore B: periksa `IndexedDB`, `Local Storage`, `local-agent-mode-sessions`, `plan-usage-history.json`, `cowork-enabled-cli-ops.json`, setting org di `claude_desktop_config.json`; apakah data A terlihat di B | Keputusan tier `minimal` vs `full` dan isi manifest final | Masukkan file tambahan ke manifest atau hapus cache tertentu saat restore | 1 hari |
| **S5** | Bagaimana bila update terjadi di tengah switch? | Pasang versi lama lalu biarkan update; uji update-saat-quit (`for_update`), update MSIX saat tertutup, migrasi folder MSIX lama → `Claude-Data` | Guard dan `ConfirmClean` mendeteksi semua kasus; deteksi memilih folder baru setelah migrasi | Tambah kondisi pada guard; minta pengguna membuka Claude sekali setelah update | 1 hari |
| **S6** | Apakah `CLAUDE_CONFIG_DIR` mengisolasi login CLI sepenuhnya? | Dua folder config, login dua akun, jalankan bersamaan. Cek lokasi `.claude.json`, `.credentials.json`, nama item Keychain di macOS, file org (`policy-limits.json`). Uji berbagi `settings.json`/`skills` via junction/hard link/symlink. Cari sumber login Claude Code bawaan Desktop | Dua akun CLI berjalan bersamaan tanpa saling menimpa; link berbagi bertahan | Pakai mode GlobalSwap saja dengan syarat ketat; atau salin (bukan link) item yang dibagi | 1 hari |
| **S7** | Apakah mode Paralel layak? | Seed `Local State` ke data dir baru → login → pindahkan login antar data dir (konversi). Uji override handler `claude://` di `HKCU\Software\Classes` vs registrasi MSIX. Uji Cowork & MCP di instance non-default | Konversi tanpa login ulang; batasan Cowork/MCP terdokumentasi; routing deep link berhasil atau dinyatakan tidak layak | Konversi = login ulang; deep link dikeluarkan dari scope | 1,5 hari |
| **S8** | Apakah stack GPUI siap? | Hello world `gpui-kit 0.12` di Win + mac dengan rustc 1.99.1 dan 1.100.0; `tray-icon` + `muda` + `global-hotkey` di main thread dengan jembatan channel; tutup/buat ulang jendela; `SetForegroundWindow` via `raw-window-handle`; macOS Accessory; ukur RAM idle; verifikasi bundle id Claude di macOS | Semua berfungsi; RAM idle < 80 MB; versi toolchain diputuskan | Pakai `gpui-tray`; atau proses helper kecil untuk tray | 1,5 hari |

**Total Fase 0: ±2 minggu** (S3 berjalan paralel karena hanya menunggu waktu).

### Hasil S8 (Windows, 2026-12-03)

- `gpui-kit 0.12.0` terkompilasi dan berjalan dengan **Rust 1.100.0**. Rust 1.99.1 gagal (`gpui-pre-macros` memakai `str::trim_prefix`, E0658), jadi toolchain dipin ke 1.100.0.
- `tray-icon` + `global-hotkey` dibuat di main thread GPUI di dalam callback `run`; event diteruskan lewat `async-channel` ke `cx.spawn`. Menu memakai `tray_icon::menu` (muda versi yang sama).
- Jendela utama ditutup → aplikasi tetap hidup (`QuitMode::Explicit`); dibuat ulang dari tray/hotkey/instance kedua dan dibawa ke depan dengan `SetForegroundWindow` (HWND via `raw-window-handle`) setelah instance kedua memanggil `AllowSetForegroundWindow`.
- Quick switcher = jendela `WindowKind::PopUp` (di Windows: `WS_EX_TOOLWINDOW | WS_EX_TOPMOST`, tanpa tombol taskbar), tertutup saat kehilangan fokus.
- RAM (build debug): ±67 MB working set di tray, ±105 MB (64 MB private) dengan jendela terbuka; CPU idle ±0,07% dengan watcher polling 2,5 detik. Build rilis belum diukur.
- macOS **belum**: `gpui-pre-apple` menyusun shader Metal di build script, sehingga GUI tidak bisa dicek silang dari Windows. Diverifikasi lewat job `macos-latest` di CI dan uji manual di Mac.

### Status implementasi

Kode Fase 1–3 dan sebagian Fase 4 (ekspor/impor) sudah ditulis dan lolos tes otomatis dengan host palsu (lihat README). Yang belum: spike S1–S7 dengan Claude Desktop sungguhan, E2E manual, uji macOS, installer + penandatanganan, routing deep link, i18n EN.

## 2. Fase berikutnya

| Fase | Isi | Requirement | Estimasi |
|---|---|---|---|
| **1 — MVP** | `mca-core` (manifest, guard, config efektif, vault, engine Swap, journal, pemulihan, identifikasi), `mca-platform` (Win + mac), `mca` CLI (`list`, `switch`, `add`, `status`, `doctor`), GUI: onboarding, jendela utama, tambah akun, dialog progres, pemulihan, settings dasar. Build dev tanpa tanda tangan | FR-01 – FR-12 | 4–6 minggu |
| **2 — Akses cepat & integrasi** | Tray, hotkey global, quick switcher, autostart, MCP per profil + editor, Claude Code per profil (`mca exec`, `mca env`, env default, link berbagi), i18n ID/EN (opsional) | FR-13 – FR-17, FR-23 | 2–3 minggu |
| **3 — Paralel** | Data dir per profil, seeding `Local State`, launch paralel, identifikasi instance, update watchdog, konversi mode, peringatan Cowork/MCP | FR-18 – FR-20 | 2–3 minggu |
| **4 — Rilis publik** | Ekspor/impor `.mcaprofile`, routing deep link (bila S7 layak), penandatanganan + notarization, installer, winget/Homebrew cask, self-update opt-in | FR-21, FR-22, NFR-08 | 2 minggu |

## 3. Definisi selesai

**Semua fase**
- CI hijau di Windows dan macOS (fmt, clippy `-D warnings`, nextest, `cargo deny`).
- Dokumen di `docs/` diperbarui (termasuk manifest dan riset bila ada temuan baru).
- Tidak ada `TODO` tanpa nomor issue di kode yang di-merge.

**Fase 1 (tambahan)**
- Seluruh kasus uji [07 Pengujian §3](07-pengujian.md#3-kasus-uji-inti) dan matriks crash-injection lulus untuk semua layout.
- Checklist E2E bagian onboarding, tambah akun, switch 10×, kill di tengah switch, dan update saat quit lulus di Windows 11 MSIX dan macOS.
- `mca doctor` menghasilkan laporan tanpa secret (pemindai lulus).

**Fase 2**
- Tray dan hotkey berfungsi di kedua OS, termasuk saat app lain fokus dan saat hotkey bentrok.
- Dua akun Claude Code CLI berjalan bersamaan tanpa saling menimpa.

**Fase 3**
- Konversi Swap ↔ Paralel tanpa login ulang (Windows dan macOS).
- Watchdog teruji dengan update Claude sungguhan.

**Fase 4**
- Installer bertanda tangan, notarized, checksum dipublikasikan, checklist keamanan [06 §8](06-keamanan.md#8-checklist-keamanan-per-rilis) lulus.

## 4. Daftar risiko

| ID | Risiko | Peluang | Dampak | Mitigasi |
|---|---|---|---|---|
| R1 | Claude mengubah format/lokasi penyimpanan login | Tinggi | Tinggi | Manifest data-driven, guard versi, drift detector, `doctor`; perbarui manifest tanpa rilis kode |
| R2 | API GPUI / `gpui-kit` berubah drastis | Tinggi | Sedang | Pin exact, GPUI hanya di `mca-app`, upgrade terjadwal dengan checklist |
| R3 | Claude tidak bisa ditutup bersih secara terprogram | Sedang | Tinggi | Spike S2; fallback panduan manual + force kill dengan cek `Cookies-journal` |
| R4 | Rotasi token membuat capture cepat kedaluwarsa | Sedang | Tinggi | Capture-sebelum-restore, hanya capture terbaru, spike S3, status `NeedsLogin` yang jelas |
| R5 | Update MSIX merusak mode Paralel | Tinggi | Sedang | Watchdog, version gate, Paralel bersifat opsional |
| R6 | `tray-icon`/`global-hotkey` tidak akur dengan loop GPUI | Rendah | Sedang | Spike S8; alternatif `gpui-tray` atau proses helper |
| R7 | Bentrok nama proses menyebabkan proses salah ditutup | Sedang | Tinggi | Pencocokan path + argumen, tes khusus, konfirmasi force kill |
| R8 | Kebijakan/ketentuan Anthropic berubah terkait multi-akun | Rendah | Tinggi | Tidak menyentuh jaringan/token; posisi "tidak resmi" yang jelas; pantau ketentuan |
| R9 | Biaya & kerumitan signing/notarization | Sedang | Rendah | Ditunda ke Fase 4; build dev tanpa tanda tangan untuk pemakaian pribadi |
| R10 | Hotkey default bentrok dengan aplikasi lain | Sedang | Rendah | Bisa diubah, pesan saat gagal registrasi |

## 5. Keputusan yang masih terbuka

| Topik | Opsi | Kapan diputuskan |
|---|---|---|
| Nama final & ikon | "Multi Account Claude" (nama kerja) atau nama netral lain tanpa merek dagang | Sebelum Fase 4 |
| Lisensi | MIT OR Apache-2.0 (umum di ekosistem Rust) / proprietary | Sebelum repo publik |
| Kanal distribusi | GitHub Releases saja / + winget + Homebrew cask | Fase 4 |
| Versi macOS minimum | 13+ (target), tergantung GPUI | Setelah S8 |
| Dukungan Squirrel | Tetap didukung atau hanya MSIX | Setelah S5 (bila Anthropic berhenti mendistribusikan Squirrel) |
| Tier artefak default | `minimal` atau `full` | Setelah S4 |
| ~~Toolchain~~ | **Diputuskan: 1.100.0** (gpui-pre-macros 0.3.15 tidak terkompilasi di 1.99.1) | Selesai |
