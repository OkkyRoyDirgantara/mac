# ADR-0005 — Launcher (folder sendiri per akun) sebagai mode default

| | |
|---|---|
| Status | Diterima — menggantikan sebagian [ADR-0002](0002-mode-hybrid-swap-paralel.md) (mode inti) |
| Tanggal | 2026-12-04 |
| Terkait | [03 Arsitektur §10](../03-arsitektur.md#10-mode-launcher-folder-sendiri), [02 Riset §6](../02-riset-claude-desktop.md#6-multi-instance---user-data-dir), `crates/mca-core/src/launcher.rs` |

## Konteks

ADR-0002 menjadikan **Swap** (menukar artefak login di folder data Claude utama) sebagai mode inti. Pada 2026-12-04 Claude Desktop di mesin pengembang naik dari 6.28899.6 ke **18.35363.0**:

- Guard versi Swap (`<7.0.0`) langsung memblokir semua aksi aplikasi. Swap bergantung pada format penyimpanan login internal Claude (`config.json` + journal, `Cookies`, key `oauth:*`), dan versi 18 menambah key baru (`oauth:staleSessionLatch`). Setiap rilis Claude berpotensi memutus Swap.
- Pengguna mengusulkan model *launcher*: aplikasi ini yang menjalankan Claude Desktop untuk setiap akun.

Mekanisme itu sudah ada sebagai mode **Paralel** (`--user-data-dir` per profil). Yang berubah adalah posisinya: dari opsi lanjutan menjadi default.

## Keputusan

1. **Akun baru default-nya disimpan di folder data Claude sendiri** (`Settings.new_account_mode = "launcher"`). Aplikasi membuka Claude dengan `--user-data-dir=<folder profil>`. File login **tidak pernah** disalin atau ditukar; Claude sendiri yang menulisnya saat pengguna login di jendela itu.
2. **Akun utama tetap di folder default** (yang dibuka Start menu / Dock). Onboarding menyimpannya sebagai profil folder utama; selama hanya ada satu akun di folder utama, tidak ada swap yang terjadi.
3. **Satu Claude sekaligus** (`parallel.one_at_a_time = true`, default): membuka profil menutup Claude milik profil lain (folder utama + folder profil lain; instance `--user-data-dir` asing tidak disentuh). Penutupan memakai jalur quit yang sama dengan Swap (Restart Manager, keputusan "tunggu / paksa / batal"). Bisa dimatikan untuk menjalankan beberapa akun bersamaan.
4. **Swap tetap tersedia** sebagai pilihan (`new_account_mode = "swap"` atau "Pindahkan ke folder utama"), dengan guard versi seperti sebelumnya. Banner guard hanya tampil bila Swap benar-benar dipakai.
5. **Lokasi folder profil di Windows: `%USERPROFILE%\.multi-account-claude\instances\<id>`**, bukan AppData. Manifest paket MSIX Claude 18 mengaktifkan `FileSystemWriteVirtualization` dengan pengecualian hanya untuk `%LOCALAPPDATA%\Claude-Data`, `Claude-3p`, `Claude\logs`, dan folder Office. File baru yang ditulis Claude di AppData lain dialihkan ke `%LOCALAPPDATA%\Packages\Claude_pzs8sxrjxfjjc\LocalCache\Roaming\…`, sehingga login di folder profil di AppData tidak terlihat oleh aplikasi ini. `Claude-Data` sendiri tidak dipakai karena milik Claude (README-nya melarang mengubah isinya, dan "Reset App Data" menghapusnya). macOS tetap di `~/Library/Application Support/MultiAccountClaude/instances`.
6. **Identitas profil Launcher dibaca dari foldernya**, bukan dari capture: watcher aplikasi memanggil `sync_launcher_identities` (login → siap, logout → perlu login, akun yang sudah dimiliki profil lain → rusak). Tambah akun: profil "Akun baru" dibuat, Claude dibuka, `wait_for_login_at` menunggu login, lalu `finish_launcher_login` menyimpan akunnya. Bila akun itu sudah punya profil, profil baru dan foldernya dihapus (satu akun satu tempat).

## Konsekuensi

**Positif**
- Tidak bergantung pada format login internal Claude; update Claude tidak memblokir pindah akun.
- Tidak ada penulisan ke file login, journal, atau risiko *refresh token reuse*. Mode Launcher tidak memakai write-ahead journal karena tidak ada file Claude yang diubah.
- MCP (`claude_desktop_config.json`) otomatis per profil karena per folder.

**Negatif / risiko** (belum diverifikasi E2E di Claude 18, lihat spike S7)
- Login Google/SSO kembali lewat `claude://`, yang diarahkan ke Claude utama. UI menyarankan login dengan email + kode.
- Claude yang dibuka dari Start menu, taskbar, notifikasi, atau autostart Claude sendiri selalu memakai folder utama.
- Update MSIX menutup semua Claude dan hanya membuka yang utama (watchdog menawarkan membuka lagi).
- Ruang disk: setiap folder bisa mengunduh `claude-code/` sendiri (±800 MB di mesin pengembang).
- Cowork: satu VM per user Windows; perilaku Cowork di folder di luar AppData belum diuji.
- Membuka profil yang sudah berjalan meluncurkan Claude lagi dengan folder yang sama; diasumsikan Claude meneruskannya ke jendela yang ada (single instance per folder).

## Alternatif yang ditolak

| Alternatif | Alasan |
|---|---|
| Tetap Swap sebagai default | Rapuh terhadap update Claude (terbukti 6.x → 18.x) dan menyentuh file login |
| Folder profil di `%APPDATA%` (keputusan ADR-0002) | Tulisan Claude MSIX divirtualisasi; aplikasi tidak bisa membaca login di folder itu |
| Folder profil di `%LOCALAPPDATA%\Claude-Data` | Dikecualikan dari virtualisasi, tetapi milik Claude dan ikut terhapus oleh "Reset App Data" |
| Menyematkan Claude di jendela aplikasi ini | Claude Desktop adalah aplikasi Electron terpisah; tidak bisa disematkan, dan klien buatan sendiri di luar cakupan |
