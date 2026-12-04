# 01 — Product Requirements (PRD)

| | |
|---|---|
| Produk | Multi Account Claude (nama kerja; binary `mca`) |
| Versi dokumen | 0.1 — 2026-12-03 |
| Status | Rancangan |
| Dokumen terkait | [02 Riset](02-riset-claude-desktop.md) · [03 Arsitektur](03-arsitektur.md) · [05 UI/UX](05-ui-ux.md) · [08 Roadmap](08-roadmap-dan-spike.md) |

## 1. Latar belakang

Claude Desktop hanya mendukung **satu akun yang login** per user OS. Orang yang punya lebih dari satu akun (misalnya akun pribadi Pro dan akun kantor Team/Enterprise) harus **Sign out → Sign in** setiap kali pindah. Cara itu lambat dan butuh verifikasi email/SSO ulang. Ada juga efek samping yang tidak terlihat: *Sign out* mencabut token di sisi server.

Claude Desktop menyimpan login sebagai file lokal di folder data aplikasi (detail di [02 Riset](02-riset-claude-desktop.md)). Karena itu perpindahan akun bisa dilakukan dengan dua cara tanpa logout:

1. **Swap**: menukar file login saat Claude tertutup.
2. **Paralel**: menjalankan Claude dengan folder data terpisah per akun.

Beberapa tool komunitas sudah membuktikan kedua teknik ini. Namun belum ada aplikasi yang sekaligus native, lintas platform, aman terhadap crash, dan sadar akan detail internal Claude seperti `config.json.journal`, rotasi token, dan konflik nama proses dengan Claude Code CLI.

## 2. Tujuan

| ID | Tujuan | Ukuran keberhasilan |
|---|---|---|
| G1 | Pindah akun Claude Desktop dalam satu aksi | ≤ 5 detik di luar waktu startup Claude (p95) |
| G2 | Tidak pernah merusak atau mencampur login | 0 kasus profil berisi akun yang salah dalam 100 switch uji E2E; setiap mutasi punya snapshot |
| G3 | Tahan terhadap perubahan versi Claude | Versi yang tidak dikenali → switch ditolak dengan pesan jelas, bukan merusak data |
| G4 | Cepat diakses kapan saja | Tray + hotkey global; aplikasi idle < 80 MB RAM, ~0% CPU |
| G5 | Akun Claude Code CLI ikut terkelola per profil | Terminal baru otomatis memakai akun profil aktif; sesi CLI yang sedang berjalan tidak terganggu |

## 3. Non-goals

- **Bukan** alat berbagi akun antar orang atau antar komputer. Token terikat ke user OS (DPAPI/Keychain) dan tidak akan dipindahkan.
- **Tidak** mendekripsi, membaca, atau mengirim token ke mana pun. Aplikasi **tidak melakukan panggilan jaringan**.
- **Tidak** memodifikasi binary Claude Desktop, menyuntik kode, atau mem-patch `app.asar`.
- **Tidak** melewati batas pemakaian, kebijakan organisasi, atau ketentuan layanan Anthropic.
- **Tidak** menyinkronkan profil ke cloud.
- **Tidak** mendukung Linux di rencana awal. Claude Desktop resmi tidak tersedia untuk Linux, tetapi arsitekturnya tidak menutup kemungkinan itu.

## 4. Persona

| Persona | Kebutuhan utama |
|---|---|
| **Dev hybrid**: punya akun pribadi (Pro/Max) + akun kantor (Team/Enterprise) | Pindah beberapa kali sehari; MCP server berbeda (kantor punya MCP internal); Claude Code CLI ikut akun kantor saat jam kerja |
| **Konsultan**: satu akun per klien/organisasi | Isolasi ketat antar klien; ingin melihat dua akun berdampingan (mode Paralel) |
| **Power user**: akun utama + akun cadangan saat limit habis | Pindah secepat mungkin lewat hotkey tanpa membuka jendela |

## 5. User stories

| ID | Sebagai… | Saya ingin… | Agar… | Fase |
|---|---|---|---|---|
| US-01 | pengguna baru | aplikasi mendeteksi Claude Desktop dan menyimpan akun yang sedang login sebagai profil pertama | tidak perlu login ulang | 1 |
| US-02 | pengguna | menambah akun kedua tanpa *Sign out* | token akun pertama tetap hidup | 1 |
| US-03 | pengguna | klik satu profil lalu Claude tertutup dan terbuka lagi dengan akun itu | pindah akun cepat | 1 |
| US-04 | pengguna | melihat langkah switch dan bisa membatalkan sebelum data diubah | merasa aman | 1 |
| US-05 | pengguna | aplikasi pulih otomatis kalau crash di tengah switch | login tidak hilang | 1 |
| US-06 | pengguna | diberi tahu kalau akun yang login di Claude tidak cocok dengan profil aktif | tidak menimpa profil yang salah | 1 |
| US-07 | pengguna | memakai `mca switch kantor` dari terminal/skrip | bisa otomatisasi | 1 |
| US-08 | pengguna | memilih akun dari tray atau hotkey `Ctrl+Alt+C` | tidak perlu membuka jendela | 2 |
| US-09 | pengguna | setiap profil punya daftar MCP server sendiri | tool kantor tidak muncul di akun pribadi | 2 |
| US-10 | developer | terminal baru memakai akun Claude Code milik profil aktif, dan `mca exec klien-a -- claude` untuk akun lain | CLI dan Desktop konsisten | 2 |
| US-11 | konsultan | membuka dua akun Claude berdampingan | membandingkan/bekerja paralel | 3 |
| US-12 | konsultan | instance paralel dibuka lagi otomatis setelah Claude update | tidak kehilangan setup | 3 |
| US-13 | pengguna | mengekspor profil ke file terenkripsi password | punya backup | 4 |

## 6. Requirement fungsional

| ID | Requirement | Fase |
|---|---|---|
| FR-01 | Mendeteksi instalasi Claude Desktop: MSIX baru (`Claude-Data`), MSIX lama (`Packages\…\LocalCache`), Squirrel (`%APPDATA%\Claude`), macOS. Lokasi bisa di-override manual. Deteksi diulang setiap sebelum launch. | 1 |
| FR-02 | Onboarding: menyimpan akun yang sedang login sebagai profil pertama, plus penjelasan "jangan Sign out". | 1 |
| FR-03 | Tambah akun: capture akun aktif → bersihkan artefak login live (bukan Sign out) → buka Claude → deteksi UUID akun baru → simpan sebagai profil. | 1 |
| FR-04 | Daftar profil: nama, warna, petunjuk email (diisi manual), mode, status (`Ready`/`NeedsLogin`/`Unsaved`/`Broken`), terakhir dipakai. | 1 |
| FR-05 | Switch mode Swap sesuai state machine di [03 Arsitektur §8](03-arsitektur.md#8-switch-engine-mode-swap), dengan dialog progres per langkah. | 1 |
| FR-06 | Menutup Claude secara graceful (Windows Restart Manager, macOS `terminate`). Kalau timeout, tanya pengguna: tunggu / paksa tutup / batal. | 1 |
| FR-07 | Verifikasi pasca-switch berdasarkan data yang ditulis Claude sendiri. | 1 |
| FR-08 | Snapshot otomatis sebelum setiap mutasi (ring 10, bisa diatur) dan layar pemulihan. | 1 |
| FR-09 | Pemulihan crash via write-ahead journal saat aplikasi dibuka lagi. | 1 |
| FR-10 | Rename, ubah warna, hapus profil (hapus = hapus vault, dengan konfirmasi). | 1 |
| FR-11 | Compatibility guard: switch ditolak bila layout/versi di luar `auth_manifest.toml`. | 1 |
| FR-12 | `mca` CLI: `list`, `switch`, `add`, `status`, `doctor`. `doctor` mendiagnosis lokasi, layout, drift UUID, status profil. | 1 |
| FR-13 | Tray icon dengan menu quick-switch dan status akun aktif. | 2 |
| FR-14 | Hotkey global untuk quick switcher (default `Ctrl+Alt+C` / `Cmd+Opt+C`) dan hotkey per profil opsional. | 2 |
| FR-15 | Launch at login (opsional). | 2 |
| FR-16 | MCP per profil: policy `Shared` atau `PerProfile` (hanya key `mcpServers`), editor dengan validasi JSON. | 2 |
| FR-17 | Claude Code CLI per profil via `CLAUDE_CONFIG_DIR`: `mca exec <profil> -- <cmd>`, env default untuk terminal baru, berbagi settings/skills lewat link. | 2 |
| FR-18 | Mode Launcher (default, [ADR-0005](adr/0005-launcher-sebagai-mode-default.md)): setiap akun punya folder data Claude sendiri dan dibuka oleh aplikasi; opsi "satu Claude sekaligus" (default) atau berjalan bersamaan. | 1 |
| FR-19 | Update watchdog: menjalankan ulang instance paralel setelah Claude update. | 3 |
| FR-20 | Konversi profil Swap ↔ Paralel (memindahkan login, bukan menyalin). | 3 |
| FR-21 | Ekspor/impor profil terenkripsi (`.mcaprofile`, `age` passphrase). | 4 |
| FR-22 | Routing deep link `claude://` ke instance yang sedang login (opsional, bila spike S7 berhasil). | 4 |
| FR-23 | Antarmuka dwibahasa ID/EN. | 2 (opsional) |

## 7. Requirement non-fungsional

| ID | Kategori | Requirement |
|---|---|---|
| NFR-01 | Kinerja | Switch ≤ 5 detik di luar waktu startup Claude (p95). Timeout quit default 15 detik. App siap < 1 detik setelah dibuka. |
| NFR-02 | Sumber daya | Idle < 80 MB RAM, ~0% CPU. Tidak ada polling agresif: status dipantau dengan polling ringan tiap 2,5 detik (terukur ~0,07% CPU). |
| NFR-03 | Integritas | Tidak ada mutasi file Claude tanpa snapshot; penulisan atomik; crash di langkah mana pun dapat dipulihkan. |
| NFR-04 | Privasi | Tanpa panggilan jaringan. Log tidak pernah memuat nilai token, cookie, atau isi kredensial. |
| NFR-05 | Kompatibilitas | Windows 10 22H2+ / 11 (x64; ARM64 best-effort), macOS 13+ (Apple Silicon & Intel; batas bawah dikonfirmasi di spike S8). |
| NFR-06 | Ketahanan update | Lokasi artefak login didefinisikan di manifest data (`auth_manifest.toml`), bukan hard-code. Layout tidak dikenal → fail-safe. |
| NFR-07 | Aksesibilitas | Semua aksi bisa dilakukan dengan keyboard; fokus terlihat; kontras cukup di tema terang/gelap. |
| NFR-08 | Distribusi | Installer < 30 MB; Windows ditandatangani Authenticode, macOS Developer ID + notarization (Fase 4). |
| NFR-09 | Observabilitas | Log berputar harian (simpan 7 hari) di folder app, plus `mca doctor` untuk laporan diagnostik yang aman dibagikan. |

## 8. Asumsi & batasan

- Pengguna adalah pemilik semua akun yang dikelola dan memakainya sesuai ketentuan Anthropic.
- Satu user OS = satu set profil. Token tidak bisa dipakai lintas user OS atau lintas mesin.
- Struktur data Claude Desktop bisa berubah tanpa pemberitahuan. Aplikasi harus mendeteksi perubahan dan berhenti dengan aman.
- **Jangan pernah klik *Sign out* di Claude** untuk akun yang sudah tersimpan, karena token di server ikut dicabut. Aplikasi menjelaskan ini saat onboarding.
- Mode Paralel bergantung pada dukungan `--user-data-dir` (MSIX ≥ 3.1623.0) dan punya keterbatasan bawaan: Cowork hanya bisa 1, update menutup semua instance, deep link bisa nyasar.

## 9. Glosarium

| Istilah | Arti |
|---|---|
| **Profil** | Satu akun Claude yang dikelola aplikasi beserta setelannya (nama, warna, mode, MCP, CLI) |
| **Data dir** | Folder data Claude Desktop (Electron `userData`), misalnya `%LOCALAPPDATA%\Claude-Data\claude_pzs8sxrjxfjjc` |
| **Instance default** | Claude Desktop yang berjalan dengan data dir bawaan (tanpa `--user-data-dir`) |
| **Artefak login** | File/key yang mewakili sesi login: key `oauth:*` + `lastKnownAccountUuid` di `config.json`, `Cookies`, dst. |
| **Capture** | Menyalin artefak login dari data dir live ke vault profil |
| **Restore** | Memasang artefak login dari vault profil ke data dir live |
| **Vault** | Folder penyimpanan artefak login per profil milik aplikasi ini |
| **Snapshot** | Salinan utuh artefak login live yang dibuat sebelum setiap switch, untuk pemulihan |
| **Swap** | Mode satu akun aktif: login ditukar saat Claude tertutup |
| **Paralel** | Mode beberapa akun berjalan bersamaan, masing-masing dengan data dir sendiri |
