# 07 — Strategi Pengujian

Risiko terbesar proyek ini adalah **merusak atau mencampur login**, bukan tampilan UI. Karena itu sebagian besar tes difokuskan pada `mca-core` (engine, vault, journal, merge) yang bisa dites tanpa Claude asli.

## 1. Piramida tes

| Lapisan | Cakupan | Alat | Berjalan di CI |
|---|---|---|---|
| Unit (core) | Parser config efektif, merge key auth, merge `mcpServers`, aturan identifikasi, state machine, journal, manifest/guard | `cargo-nextest`, `insta`, `proptest` | Ya (Win + mac) |
| Integrasi (core + fake host) | Switch penuh pada data dir tiruan, crash-injection, pemulihan, tambah akun, konversi mode | `assert_fs`, `tempfile`, `FakeHost` | Ya |
| Platform | Deteksi instalasi, pencocokan proses, Restart Manager, launch | Tes `#[ignore]` + Claude asli | Manual / runner khusus |
| UI | State `AppModel`, alur quick switcher, dialog progres | GPUI test context | Ya |
| E2E manual | Akun nyata, update Claude, kondisi ekstrem | Checklist §6 | Sebelum rilis |

## 2. Fixture data dir tiruan

Generator `tests/fixtures` membuat folder yang meniru layout Claude untuk setiap layout di manifest (`windows-msix-claude-data`, `windows-msix-legacy`, `windows-squirrel`, `macos`):

- `config.json` dengan key auth berisi blob dummy berawalan `v10` (acak, **bukan** token asli), `lastKnownAccountUuid`, `bootSideSessions`, `lastQuitCleanup`, dan key lain dengan urutan tertentu.
- `config.json.journal` dalam beberapa varian: hash valid, hash body salah, hash config salah, tidak ada.
- `Network/Cookies` (SQLite kecil berisi baris dummy) + `Cookies-journal` kosong/terisi.
- `Local State` dengan `os_crypt.encrypted_key` dummy.
- `claude_desktop_config.json` dengan `mcpServers` + key org.
- File `never_copy` (`ant-did`, `cowork-*`, `claude-code/`) untuk memastikan file-file itu tidak tersalin.

`FakeHost` mensimulasikan proses Claude: hidup/mati, quit yang timeout, quit dengan `for_update`, launch yang menulis journal baru dengan `bootSideSessions.accountUuid` (untuk Verify), serta launch yang tidak menulis apa pun (timeout).

## 3. Kasus uji inti

### 3.1 Config efektif & merge
- Journal valid → capture membaca token dari journal, bukan `config.json`.
- Journal dengan hash tidak cocok → capture membaca `config.json` + peringatan.
- Restore mempertahankan semua key non-auth beserta urutannya (snapshot `insta`).
- Restore menghapus key auth yang tidak ada di capture (mis. `oauth:tokenCache`).
- Restore menghapus `config.json.journal` dan `Cookies-journal`.
- Capture ditolak bila `Cookies-journal` berisi.
- Byte `Cookies` hasil restore identik dengan vault (SHA-256).

### 3.2 Identifikasi & invarian
- UUID live cocok → capture ke profil itu.
- UUID live tidak dikenal → profil `Unsaved` baru.
- UUID live kosong → tidak ada capture; profil terakhir aktif menjadi `NeedsLogin`.
- Target = UUID live → no-op.
- **Property test:** urutan acak operasi (switch, tambah, hapus, konversi, impor) tidak pernah menghasilkan dua profil dengan `account_uuid` sama, dan tidak pernah menulis capture ke profil dengan UUID berbeda.
- **Property test:** roundtrip capture → restore → capture menghasilkan vault identik.

### 3.3 Guard & manifest
- Versi Claude di luar rentang → switch ditolak tanpa menyentuh file.
- Key identitas tidak ada → ditolak.
- Manifest override dengan path `..` atau absolut → ditolak saat dimuat.
- Fingerprint kunci berbeda → profil `NeedsLogin`, restore ditolak.

### 3.4 Proses
- `quit_gracefully` timeout → engine meminta keputusan dan tidak menulis apa pun.
- `lastQuitCleanup.for_update = true` → batal.
- Proses "muncul lagi" di antara Capture dan Restore (simulasi auto-start) → engine berhenti sebelum Restore.
- Pencocokan proses: daftar proses palsu berisi `claude.exe` dari `~/.local/bin` (CLI) dan dari folder WindowsApps → hanya yang terakhir yang dianggap Desktop.

### 3.5 MCP & CLI
- Merge `mcpServers` tidak mengubah key org (`coworkHipaaRestricted`, dll.).
- Perubahan `mcpServers` yang dibuat di Claude tersimpan ke profil keluar (PerProfile) atau ke `mcp-shared.json` (Shared).
- `mca exec` meneruskan exit code dan men-set `CLAUDE_CONFIG_DIR`.
- GlobalSwap ditolak bila `running_claude_code()` tidak kosong.

## 4. Crash-injection

Engine menerima `FaultPlan` khusus tes yang membuat panic/abort tepat **sebelum** atau **sesudah** setiap langkah dan setiap penulisan file (termasuk di antara tulis temp dan rename). Untuk setiap titik:

1. Jalankan switch sampai crash.
2. Jalankan prosedur pemulihan ([03 Arsitektur §8.7](03-arsitektur.md#87-write-ahead-journal--pemulihan)).
3. Periksa invarian:
   - Data dir live berisi **tepat satu** login yang konsisten: sama dengan sebelum switch (rollback) atau sama dengan target (maju). Tidak boleh campuran, misalnya token A dengan Cookies B.
   - Tidak ada `vault.tmp` atau file temp yang tertinggal.
   - Vault profil keluar berisi capture terbaru atau capture sebelumnya yang utuh, tidak pernah setengah tertulis.
   - Journal terhapus setelah pemulihan.

Matriks ini dijalankan untuk setiap layout di manifest.

## 5. Tes UI

- `AppModel` bereaksi benar terhadap event engine (progres, sukses, gagal, butuh keputusan).
- Quick switcher: filter, navigasi panah, Enter, Esc.
- Tombol Batal nonaktif setelah langkah yang mengubah file dimulai.
- Status badge sesuai `ProfileStatus`.

Tray, hotkey global, dan fokus jendela diuji manual (§6), karena bergantung pada OS.

## 6. Checklist E2E manual (sebelum rilis)

Dijalankan di Windows 11 (MSIX baru), Windows 10 (Squirrel bila masih tersedia), dan macOS (Apple Silicon), memakai dua sampai tiga akun nyata.

- [ ] Onboarding dari nol: deteksi, simpan akun aktif.
- [ ] Tambah akun kedua tanpa Sign out; akun pertama tetap bisa dipakai.
- [ ] Switch A → B → A sebanyak 10× berturut-turut; setiap kali, akun di Claude sesuai (cek nama di pojok kiri bawah).
- [ ] Switch saat Claude tidak berjalan.
- [ ] Switch saat Claude sedang menjawab pesan; percakapan tidak macet setelah kembali.
- [ ] Kill `mca-app` (Task Manager / `kill -9`) di tengah switch → buka lagi → pemulihan benar.
- [ ] Matikan komputer di tengah switch (VM) → pemulihan benar.
- [ ] Claude memasang update saat quit → switch dibatalkan dengan pesan yang benar.
- [ ] Biarkan 48 jam, lalu switch ke profil yang tidak dipakai → masih login (rotasi token, S3).
- [ ] Ada 3+ sesi Claude Code CLI berjalan → switch Desktop tidak mengganggu sesi itu; terminal baru memakai profil aktif.
- [ ] Tray: menu, quick switch, ikon mengikuti profil aktif, tema terang/gelap.
- [ ] Hotkey global saat app lain fokus; hotkey bentrok → pesan yang benar.
- [ ] Paralel: dua instance berdampingan, swap default tidak menutup instance paralel.
- [ ] Paralel: update Claude → watchdog menawarkan/menjalankan ulang instance.
- [ ] Ekspor → hapus profil → impor → profil berfungsi (user yang sama).
- [ ] Impor di user lain → hanya metadata, status perlu login.
- [ ] `mca doctor` tidak memuat secret (periksa manual + pemindai).

## 7. CI

```yaml
# .github/workflows/ci.yml (ringkas)
name: ci
on: [push, pull_request]
jobs:
  test:
    strategy:
      matrix:
        os: [windows-latest, macos-latest]
    runs-on: ${{ matrix.os }}
    steps:
      - uses: actions/checkout@v4
      - run: rustup toolchain install        # mengikuti rust-toolchain.toml (1.100.0)
      - uses: Swatinem/rust-cache@v2
      - uses: taiki-e/install-action@v2
        with: { tool: cargo-nextest }
      - run: cargo fmt --all -- --check
      - run: cargo clippy --workspace --all-targets -- -D warnings
      - run: cargo nextest run --workspace
  deny:                                     # lisensi, advisory, sumber (deny.toml)
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: EmbarkStudios/cargo-deny-action@v2
```

File lengkapnya ada di [`.github/workflows/ci.yml`](../.github/workflows/ci.yml); daftar lisensi yang diizinkan di [`deny.toml`](../deny.toml) diturunkan dari `cargo metadata`.

Build rilis (`cargo packager`) dan penandatanganan dijalankan di workflow terpisah yang dipicu tag `v*`.
