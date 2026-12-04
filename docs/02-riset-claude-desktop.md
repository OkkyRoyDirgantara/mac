# 02 — Riset: Cara Claude Desktop Menyimpan Login

Dokumen ini mengumpulkan semua yang diketahui tentang internal Claude Desktop yang relevan untuk berpindah akun. Riset dilakukan pada 2026-12-03 di mesin Windows 11 pengembang (lewat inspeksi struktur folder, tanpa membaca nilai token) dan dari sumber web.

**Legenda status:**
- ✅ **Mesin ini**: diverifikasi langsung di mesin pengembang (Windows 11, Claude Desktop MSIX).
- 🌐 **Web**: dari sumber publik (lihat [§10](#10-sumber)). Kebanyakan adalah laporan komunitas atau issue GitHub, bukan dokumentasi resmi.
- ❓ **Belum pasti**: harus dibuktikan lewat spike (ID spike merujuk ke [08 Roadmap](08-roadmap-dan-spike.md#1-fase-0--spike)).

> Claude Desktop adalah aplikasi Electron yang tertutup. Semua detail di bawah bisa berubah di versi mana pun. Karena itu aplikasi memakai manifest data dan compatibility guard ([03 Arsitektur §7](03-arsitektur.md#7-auth-manifest)).

## 1. Jenis instalasi & lokasi data

| Platform / instalasi | Executable | Data dir (Electron `userData`) | Status |
|---|---|---|---|
| Windows, **MSIX baru** (≥ ±2.42304 / 3.1623) | `<InstallLocation>\app\Claude.exe` di `C:\Program Files\WindowsApps\Claude_<ver>_…_pzs8sxrjxfjjc\` | `%LOCALAPPDATA%\Claude-Data\claude_pzs8sxrjxfjjc\` | ✅ Mesin ini (folder + README.txt ada) · 🌐 |
| Windows, MSIX lama | sama | `%LOCALAPPDATA%\Packages\Claude_pzs8sxrjxfjjc\LocalCache\Roaming\Claude\` (redirect MSIX) | 🌐 |
| Windows, Squirrel (installer lama) | `%LOCALAPPDATA%\AnthropicClaude\app-<ver>\claude.exe` | `%APPDATA%\Claude\` | 🌐 (path exe ❓) |
| macOS | `/Applications/Claude.app` | `~/Library/Application Support/Claude/` | 🌐 |

Catatan:
- Pada MSIX baru, fitur "user-data-move" memindahkan data dari lokasi lama ke `Claude-Data` saat launch pertama. Fitur ini meninggalkan file penanda `.user-data-left.claude_pzs8sxrjxfjjc` dan mencatat log `[user-data-move]` di `main.log`. Manifest package mengecualikan `Claude-Data` dari redirect MSIX. 🌐
- README.txt di `Claude-Data` (✅) menyebut bahwa uninstall **tidak** menghapus folder ini dan file lama mungkin tertinggal di `%APPDATA%\Claude`. Artinya bisa ada **lebih dari satu** kandidat folder. Deteksi harus memilih folder yang benar-benar dipakai (lihat [03 Arsitektur §4](03-arsitektur.md#4-trait-dan-batas-modul)).
- Junction/symlink pada `%APPDATA%\Claude` **rusak diam-diam** di dalam package MSIX. Jangan memakai trik symlink untuk swap. 🌐
- Log Claude ada di `%LOCALAPPDATA%\Claude\logs\` (`main.log`, `mcp.log`, …). ✅

## 2. Cara meluncurkan Claude Desktop

| Cara | Argumen bisa diteruskan? | Status |
|---|---|---|
| AUMID `shell:AppsFolder\Claude_pzs8sxrjxfjjc!Claude` (bentuk `!App` gagal di beberapa laporan) | Lewat `IApplicationActivationManager::ActivateApplication` ❓; lewat shortcut Start menu tidak | 🌐 · ❓ S2/S7 |
| App execution alias `claude-desktop.exe` | ❓ | 🌐 |
| Exe langsung dari `InstallLocation` (didapat dari `Get-AppxPackage` / `PackageManager`) | Ya, termasuk `--user-data-dir` (MSIX ≥ 3.1623.0) | 🌐 |
| Squirrel `app-<ver>\claude.exe` | Ya | 🌐 |
| macOS `open -a Claude` / `open -n -a Claude --args --user-data-dir=…` | Ya, dengan `-n` (klik ganda biasa membuang flag) | 🌐 |

Di mesin ini, `Get-AppxPackage *Claude*` dan `Get-StartApps` tidak menemukan Claude Desktop saat riset (kemungkinan sudah di-uninstall, sementara data dir tetap ada). Hal ini mempertegas bahwa **keberadaan data dir ≠ aplikasi terpasang**. ✅

## 3. Anatomi data dir

Hasil inspeksi struktur `%LOCALAPPDATA%\Claude-Data\claude_pzs8sxrjxfjjc\` (✅ mesin ini), beserta perlakuannya di aplikasi:

| Entri | Isi | Perlakuan |
|---|---|---|
| `config.json` | Setelan app + **login**: `oauth:tokenCacheV2`, `lastKnownAccountUuid`, `bootSideSessions` (memuat `accountUuid`), `lastQuitCleanup`, `locale`, … | **Artefak login** (hanya key auth yang di-swap) |
| `config.json.journal` | Snapshot JSON penuh yang lebih baru dari `config.json` (lihat §4.2) | **Artefak login** (dibaca saat capture, dihapus saat restore) |
| `Network/Cookies`, `Network/Cookies-journal` | Cookie Chromium (SQLite, rollback journal) | **Artefak login** |
| `Local State` | Key `os_crypt` (Windows: `encrypted_key` terproteksi DPAPI), `uninstall_metrics` | **Jangan ditimpa** di mode Swap; disalin sebagai *seed* di mode Paralel |
| `claude_desktop_config.json` | `mcpServers` + preferensi + setting organisasi (`coworkHipaaRestricted`, `orgWorkAcrossAppsDisabled`, …) | Hanya key `mcpServers` yang dikelola (MCP per profil) |
| `ant-did`, `ant-device-registry.json` | ID perangkat; riwayat lokal di-scope per device ID; registry memuat UUID akun | **Jangan disalin** antar data dir |
| `cowork-enabled-cli-ops.json` | Memuat `ownerAccountId` | Dipantau oleh drift detector; ❓ S4 apakah perlu ikut di-swap |
| `Local Storage/`, `IndexedDB/`, `Session Storage/`, `WebStorage/` | State web renderer (claude.ai) | Tier `full` opsional; ❓ S4 |
| `local-agent-mode-sessions/`, `claude-code-sessions/` | Sesi agent/Claude Code lokal | Tidak disentuh |
| `claude-code/` (±370 MB) | Binary Claude Code bawaan Desktop | Tidak disentuh, tidak pernah disalin |
| `Cache/`, `Code Cache/`, `GPUCache/`, `*ShaderCache/`, `Dawn*Cache/` | Cache | Diabaikan |
| `window-state.json`, `plan-usage-history.json`, `git-worktrees.json`, `fcache`, `sentry/`, `rpm/` | Lain-lain | Diabaikan (❓ S4 untuk `plan-usage-history.json`) |

## 4. Detail data login

### 4.1 Key login di `config.json`

- ✅ Key yang ada di mesin ini: `oauth:tokenCacheV2`, `lastKnownAccountUuid`.
- 🌐 Key `oauth:tokenCache` (versi lama) juga dilaporkan, tetapi **tidak ada** di mesin ini. Konsekuensinya: saat restore, key auth yang tidak ada di capture harus **dihapus** dari live, bukan dibiarkan.
- 🌐 Nilai token diawali `v10`, yaitu format Chromium `os_crypt` (AES-GCM dengan kunci dari `Local State`).
- `lastKnownAccountUuid` berupa plaintext dan menjadi **identitas akun** yang dipakai aplikasi untuk mencocokkan profil.

### 4.2 `config.json.journal`

✅ Hasil inspeksi struktur di mesin ini:
- Ukuran 8,9 KB, lebih besar dari `config.json` (2,5 KB), dan lebih baru (mtime 09:51 vs 08:37).
- Baris pertama berbentuk `sha256(body) sha256(config.json) <nilai-ketiga>`. Sisanya adalah **snapshot JSON penuh**, termasuk `oauth:tokenCacheV2` dan `lastKnownAccountUuid`.

Implikasi:
- **Capture** harus membaca *config efektif*. Kalau hash pertama cocok dengan body **dan** hash kedua cocok dengan `config.json` saat ini, journal adalah versi terbaru, jadi ambil dari journal. Kalau tidak cocok, ambil dari `config.json`. Membaca `config.json` saja bisa menyimpan token yang **sudah dirotasi**.
- **Restore** menulis hasil merge ke `config.json` secara atomik lalu **menghapus** `config.json.journal`. Kalau journal ditinggal, Claude bisa memuat akun lama darinya.
- ❓ **S1**: kapan Claude menggabungkan journal, apa arti nilai ketiga, dan bagaimana perilaku Claude bila journal hilang atau hash tidak cocok.

### 4.3 Cookies

- 🌐 Windows: `Network/Cookies`; macOS: `Cookies` langsung di root data dir.
- ✅ Ada `Cookies-journal`. SQLite memakai **rollback journal**, bukan WAL. Aturannya:
  - Capture hanya boleh dilakukan saat `Cookies-journal` kosong atau tidak ada. Journal yang berisi menandakan transaksi belum selesai atau quit tidak bersih.
  - Saat restore, `Cookies-journal` target **wajib dihapus**. Kalau tidak, SQLite akan menerapkan journal milik database lama ke file baru dan merusaknya.

### 4.4 Kunci enkripsi

| Platform | Lokasi kunci | Konsekuensi |
|---|---|---|
| Windows | `Local State` → `os_crypt.encrypted_key`, dibungkus DPAPI (per user Windows) | ✅ key `os_crypt` ada. Login hanya valid untuk user Windows yang sama. **Setiap data dir membuat kunci sendiri**, sehingga artefak login tidak bisa dipindah antar data dir kecuali `Local State` ikut disalin. |
| macOS | Keychain item "Claude Safe Storage"; `Local State` tidak memuat `encrypted_key` | 🌐 Kunci dipakai bersama oleh semua data dir milik user yang sama. Fingerprint harus diambil dari atribut item Keychain, bukan dari `Local State`. |

Aplikasi **tidak pernah** mendekripsi apa pun. Fingerprint kunci (hash SHA-256 terpotong dari `encrypted_key` yang masih terenkripsi, atau atribut Keychain) hanya dipakai untuk mendeteksi bahwa kunci telah diganti Claude. Kalau berubah, profil ditandai `NeedsLogin`.

### 4.5 UUID akun di file lain

✅ UUID akun juga muncul di `bootSideSessions.accountUuid` (config.json), `cowork-enabled-cli-ops.json` (`ownerAccountId`), `ant-device-registry.json`, dan `claude_desktop_config.json`. Akibatnya:
- **Verify** setelah switch memakai nilai yang **ditulis Claude sendiri** setelah launch (journal baru / `bootSideSessions.accountUuid`). `lastKnownAccountUuid` yang ditulis aplikasi saat restore tidak membuktikan apa-apa.
- **Drift detector**: setelah capture, aplikasi mencari UUID akun keluar di file kecil di luar manifest. Kalau Claude menambah lokasi baru, pengguna diberi peringatan.

## 5. Siklus hidup proses

- 🌐 Menutup jendela atau mengirim `WM_CLOSE` hanya **menyembunyikan Claude ke tray**. Tool komunitas menutup Claude dengan sinyal "installer" (Windows Restart Manager / end-session).
- ✅ Claude menulis `lastQuitCleanup{completed, for_update}` di config. Nilai ini dipakai untuk memastikan quit bersih, dan untuk **membatalkan switch** bila quit tersebut sedang memasang update.
- 🌐 Percakapan yang terputus oleh switch bisa macet kecuali ditandai `interruptedByQuitAt`. Quit yang graceful membiarkan Claude menandainya sendiri. ❓ S2.
- ✅ **Bentrok nama proses**: Claude Code CLI di mesin ini juga bernama `claude.exe` (`~\.local\bin\claude.exe`; 5 proses aktif saat riset). Proses Claude Desktop **wajib** dikenali dari path exe (folder `WindowsApps\Claude_*` atau `AnthropicClaude\app-*`) dan argumen. Main process tidak punya argumen `--type=`. Instance non-default punya `--user-data-dir=`.

## 6. Multi-instance (`--user-data-dir`)

| Fakta | Status |
|---|---|
| Lock single-instance Chromium berlaku per data dir, jadi data dir berbeda = instance terpisah | 🌐 |
| Squirrel & macOS: `--user-data-dir` berfungsi | 🌐 |
| MSIX 2.42304.x: flag diabaikan (regresi); diperbaiki di **3.1623.0** (log `stay_chosen_folder`) | 🌐 |
| Env `CLAUDE_USER_DATA_DIR` dihapus saat startup oleh build bertanda tangan, jadi tidak bisa dipakai | 🌐 |
| Update MSIX menutup **semua** instance dan hanya membuka ulang yang default | 🌐 (issue terbuka) |
| Deep link `claude://` diarahkan ke instance yang terakhir mendaftar, sehingga login lewat link bisa nyasar. Solusi: login memakai kode email | 🌐 |
| Cowork hanya bisa satu VM per user Windows | 🌐 |
| Data dir di luar `%APPDATA%` merusak Cowork | 🌐 · ❓ kemungkinan usang: sejak MSIX 18 folder data bawaan sendiri ada di `%LOCALAPPDATA%\Claude-Data` |
| MSIX 18.35363.0 mengaktifkan `FileSystemWriteVirtualization`: file baru yang ditulis Claude di AppData dialihkan ke `%LOCALAPPDATA%\Packages\Claude_pzs8sxrjxfjjc\LocalCache\Roaming`, kecuali `%LOCALAPPDATA%\Claude-Data`, `Claude-3p`, `Claude\logs`, dan folder Office. Akibatnya folder `--user-data-dir` di AppData tidak terbaca dari luar paket; folder profil ditaruh di `%USERPROFILE%\.multi-account-claude` ([ADR-0005](adr/0005-launcher-sebagai-mode-default.md)) | ✅ `AppxManifest.xml` di mesin ini (2026-12-04) |
| MSIX 18: key auth baru `oauth:staleSessionLatch` (string terenkripsi) di `config.json`; `lastQuitCleanup` tidak ada selama Claude berjalan | ✅ nama key di mesin ini (2026-12-04) |
| Setiap instance menjalankan MCP server-nya sendiri, sehingga bisa bentrok port/lock | Analisis desain · ❓ S7 |
| Update Squirrel dari satu instance mengganti file yang dipakai instance lain | Analisis desain |

## 7. Claude Code CLI

| Fakta | Status |
|---|---|
| Kredensial: `~/.claude/.credentials.json` (Windows/Linux); macOS di Keychain service "Claude Code-credentials" | ✅ (file ada) · 🌐 |
| Info akun: key `oauthAccount` di `~/.claude.json` (file besar yang sering ditulis ulang CLI) | ✅ |
| Setiap refresh token menulis ulang file-file tersebut. Dengan banyak sesi CLI aktif, swap global bisa tertimpa atau tercampur | Analisis + ✅ (5 proses CLI + daemon aktif) |
| File org seperti `policy-limits.json` dan `remote-settings.json` ikut terikat akun | Tinjauan desain · ❓ S6 |
| `CLAUDE_CONFIG_DIR` memindahkan seluruh config (termasuk `.claude.json` dan kredensial) ke folder lain | ❓ S6 (termasuk nama item Keychain di macOS) |
| Sumber login Claude Code bawaan Desktop (`claude-code/`, tab Code) | ❓ S6 |

## 8. Tool komunitas yang sudah ada

| Tool | Platform | Teknik | Pelajaran |
|---|---|---|---|
| SnlperStripes/claude-account-switcher | Windows (tray, WinGet) | Swap 3 key `config.json` + `Network/Cookies` saat Claude tertutup; 10 backup | Tutup dengan sinyal installer; **jangan Sign out**; chat terhapus bisa muncul lagi |
| vodongha/claude-desktop-clone | Windows (PowerShell) | `--user-data-dir`, path exe dari `Get-AppxPackage` | Path exe dicari saat runtime |
| ajc3xc/dual-claude-launcher | Windows | `--user-data-dir` | — |
| LemongrassSteak/claude-accounts | Windows | `--user-data-dir` + menulis ulang handler `claude://` selama 10 menit untuk login | Ide routing deep link (Fase 4) |
| sypnose-cloud/claude-desktop-multi | Windows | Menyalin app dari WindowsApps (robocopy, admin) | Salinan basi setelah update, jadi **tidak** ditiru |
| jmdarre-v/claude-multiprofile, sarhej/claude-fix, bnimit/duplex | macOS | `open -n -a … --args --user-data-dir` + router link login | Wrapper diperlukan di macOS |
| lugia19/Claude-WebExtension-Launcher | Lintas | Launcher yang mem-patch app (`--instance <name>`) | Patching app di luar cakupan (non-goal) |

## 9. Ringkasan hal yang belum pasti → spike

| Pertanyaan | Spike |
|---|---|
| Semantik `config.json.journal` (kapan di-merge, arti hash ketiga, perilaku bila hilang/tidak cocok) | S1 |
| Metode quit paling bersih; apakah Restart Manager membuat Claude benar-benar keluar; `lastQuitCleanup`, `interruptedByQuitAt`, proses anak, `Cookies-journal` | S2 |
| Rotasi refresh token: apakah capture lama tetap valid setelah ≥ 48 jam; apakah restore capture basi mencabut sesi | S3 |
| Reaksi Claude saat akun berganti (menghapus data lokal? sinkron ulang setting org? perlukah tier `full`?) | S4 |
| Update di tengah switch / saat quit; migrasi data dir | S5 |
| Isolasi `CLAUDE_CONFIG_DIR`; Keychain macOS; login Claude Code bawaan Desktop | S6 |
| Seeding `Local State` lintas data dir; routing deep link; Cowork & MCP di mode paralel | S7 |
| gpui-kit + tray + hotkey + fokus jendela di kedua OS; versi rustc; bundle id macOS | S8 |

## 10. Sumber

Diakses 2026-12-03. Kecuali halaman Anthropic, semuanya laporan komunitas.

- Anthropic — Claude Desktop (third-party) data storage: https://claude.com/docs/third-party/claude-desktop/data-storage
- "Where Claude Desktop keeps your sign-in and how I switch accounts": https://dev.to/arnoldgym/where-claude-desktop-keeps-your-sign-in-and-how-i-switch-accounts-3o6i
- Redirect MSIX & junction rusak: https://github.com/anthropics/claude-code/issues/91409
- Pemindahan ke `Claude-Data`: https://github.com/anthropics/claude-code/issues/103860 · https://github.com/anthropics/claude-code/issues/26073 · https://github.com/CodeZeno/Claude-Code-Usage-Monitor/issues/183
- AUMID & launch MSIX: https://github.com/anthropics/claude-code/issues/55465 · https://github.com/anthropics/claude-code/issues/104138
- Regresi `--user-data-dir` MSIX (fixed 3.1623.0): https://github.com/anthropics/claude-code/issues/103068
- Update menutup semua instance: https://github.com/anthropics/claude-code/issues/104138 · https://github.com/anthropics/claude-code/issues/104139
- Cowork satu VM: https://github.com/anthropics/claude-code/issues/98613
- Tool: https://github.com/SnlperStripes/claude-account-switcher · https://github.com/vodongha/claude-desktop-clone · https://github.com/ajc3xc/dual-claude-launcher · https://techbytes.app/posts/simple-claude-account-manager-for-windows/ · https://github.com/sypnose-cloud/claude-desktop-multi · https://github.com/jmdarre-v/claude-multiprofile · https://melkon.tech/blog/two-claude-accounts-mac · https://github.com/lugia19/Claude-WebExtension-Launcher
