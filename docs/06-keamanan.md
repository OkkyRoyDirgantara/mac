# 06 — Keamanan & Privasi

## 1. Prinsip

1. **Tidak pernah mendekripsi.** Token (`oauth:*`) dan cookie dipindahkan sebagai blob terenkripsi apa adanya. Aplikasi tidak memanggil DPAPI/Keychain untuk membuka kunci Claude.
2. **Tidak ada jaringan.** Tidak ada telemetry, crash reporter online, atau cek update otomatis. Self-update di Fase 4 bersifat opt-in dan hanya mengunduh rilis bertanda tangan.
3. **Hak akses minimal.** Berjalan sebagai user biasa, tidak butuh admin. Installer NSIS bersifat per-user.
4. **Tidak menambah permukaan serangan.** Vault tidak boleh lebih mudah diakses daripada data dir Claude sendiri.
5. **Gagal dengan aman.** Ragu tentang layout, proses, atau identitas → berhenti sebelum menulis.

## 2. Aset & klasifikasi

| Aset | Lokasi | Bentuk | Sensitivitas |
|---|---|---|---|
| Token login Desktop (`oauth:tokenCacheV2`) | `config.json` live, `vault/auth.json`, snapshot | Terenkripsi `os_crypt` (DPAPI/Keychain) | Tinggi |
| Cookie sesi | `Cookies` live, vault, snapshot | Nilai terenkripsi `os_crypt` | Tinggi |
| Kredensial Claude Code (GlobalSwap) | `~/.claude/.credentials.json` (plaintext di Windows), `cli-secret.bin` | Vault: `chacha20poly1305` | Tinggi |
| Kunci vault | Credential Manager / Keychain via `keyring` | 256-bit acak | Tinggi |
| Config MCP | `claude_desktop_config.json`, `mcp.json`, `mcp-shared.json` | Plaintext, bisa memuat API key di `env` | Sedang–tinggi |
| File ekspor `.mcaprofile` | Lokasi pilihan pengguna | `age` (scrypt) | Tinggi |
| UUID akun, nama profil, email hint | `profile.toml` | Plaintext | Rendah–sedang |
| Log | `logs/` | Plaintext tanpa secret | Rendah |

## 3. Batas kepercayaan

```mermaid
flowchart LR
    subgraph User["User OS yang sama (dipercaya)"]
        APP[mca-app / mca]
        CLAUDE[Claude Desktop]
        VAULT[(Vault + snapshot)]
        DD[(Data dir Claude)]
    end
    OTHER[User OS lain / proses lain tanpa hak] -.->|ditolak ACL| VAULT
    LOCALPROC[Proses lokal user sama] -.->|IPC terbatas| APP
    FILE[File .mcaprofile di luar] -.->|perlu passphrase| APP
```

Proses lain yang berjalan sebagai **user yang sama** pada dasarnya bisa membaca data dir Claude juga, sehingga aplikasi tidak bisa melindungi dari malware di akun yang sama. Itu di luar cakupan, sama seperti untuk Claude Desktop sendiri. Yang dijaga adalah agar aplikasi **tidak membuat keadaan lebih buruk**.

## 4. Ancaman & kontrol

| # | Ancaman | Dampak | Kontrol |
|---|---|---|---|
| T1 | User OS lain membaca vault | Pencurian sesi | Folder app dengan ACL hanya user (Windows: DACL eksplisit SID user; macOS `0700`). Token tetap terikat DPAPI/Keychain user asal, sehingga tidak berguna di user lain |
| T2 | File ekspor bocor | Pencurian sesi (pada user/mesin yang sama) | `age` scrypt; passphrase ≥ 12 karakter, tidak disimpan; vault di ekspor bersifat opsional; peringatan di UI |
| T3 | Log atau laporan doctor membocorkan token | Pencurian sesi | Nilai sensitif dibungkus `Secret<T>` (`[redacted]`); log hanya mencatat nama key, ukuran, SHA-256 terpotong; doctor memotong UUID dan mengganti path user dengan `~`; tes otomatis memindai log fixture untuk pola token (`v10`, base64 panjang) |
| T4 | Login rusak atau tercampur | Kehilangan akses, perlu login ulang | Snapshot sebelum mutasi, write-ahead journal, penulisan atomik, guard manifest, invarian UUID unik (lihat [03 Arsitektur §8](03-arsitektur.md#8-switch-engine-mode-swap)) |
| T5 | Salah menutup proses (mis. Claude Code CLI ikut terbunuh) | Kehilangan kerja | Pencocokan proses lewat path exe + argumen, tidak pernah berdasarkan nama; force kill hanya setelah konfirmasi dan hanya pada pohon proses Claude Desktop |
| T6 | Refresh token lama dipakai lagi (token reuse) | Server mencabut sesi | Hanya capture terbaru yang dipulihkan; rollback hanya sebelum Claude berjalan; restore snapshot lama diberi peringatan |
| T7 | Proses lokal menyalahgunakan IPC | Switch tanpa izin | Pipe/socket dibatasi ke user saat ini; perintah terbatas (`Show`, `Switch{id}`, `Status`, `Reload`); tidak ada perintah dengan path bebas; validasi `profile_id` |
| T8 | Supply chain (crate berbahaya) | Kompromi penuh | `Cargo.lock` di-commit, versi dipin, `cargo-deny` (advisory, lisensi, sumber hanya crates.io + git yang di-allowlist), dependensi minimal, review diff saat upgrade `gpui-kit` |
| T9 | Binary palsu / tampering | Kompromi penuh | Rilis ditandatangani (Authenticode, Developer ID + notarization), checksum SHA-256 di GitHub Releases |
| T10 | Pembajakan deep link `claude://` (Fase 4) | Login masuk ke instance yang salah | Routing hanya aktif sementara (≤ 10 menit) selama alur login yang dimulai pengguna; handler mengembalikan registrasi asli; diuji di spike S7 |
| T11 | Manifest override berbahaya (file di folder app diubah) | Aplikasi menyalin file yang salah | Manifest hanya bisa menunjuk path **di dalam** data dir; path absolut atau `..` ditolak; skema divalidasi |
| T12 | Secret MCP (API key di `env`) tersalin ke folder app | Paparan tambahan | Disimpan dengan ACL yang sama; tidak ikut ekspor kecuali dipilih; UI menandai server yang punya `env` |

## 5. Kriptografi

| Kebutuhan | Pilihan | Catatan |
|---|---|---|
| Ekspor profil | `age` dengan passphrase (scrypt, work factor default `age`) | Format terbuka; bisa dibuka dengan CLI `age`/`rage` untuk keperluan darurat |
| Secret CLI (GlobalSwap) | `chacha20poly1305` (XChaCha20-Poly1305, nonce acak 24 byte) | Kunci 256-bit acak di `keyring`; AAD = `profile_id` |
| Integritas vault | SHA-256 per file di `capture.json` | Diperiksa sebelum Restore; tidak cocok → batal |
| Fingerprint kunci Claude | SHA-256 terpotong (16 hex) dari blob `encrypted_key` / atribut Keychain | Tidak membuka kunci |

Kunci dan buffer secret di memori memakai `zeroize`.

## 6. Logging

- Level default `info`. `debug` hanya bisa diaktifkan lewat setting, dengan peringatan.
- **Yang dicatat:** langkah, durasi, nama file relatif, ukuran, hash terpotong, kode error, versi Claude, ID profil.
- **Yang tidak pernah dicatat:** nilai `oauth:*`, isi Cookies, isi `.credentials.json`, nilai `env` MCP, passphrase.
- Rotasi harian, simpan 7 hari, folder dengan ACL user.

## 7. Posisi legal & etika

- Aplikasi ini **tidak resmi** dan tidak berafiliasi dengan Anthropic. Nama, ikon, dan teks tidak memakai logo atau merek dagang Anthropic selain menyebut "Claude Desktop" sebagai aplikasi yang didukung.
- Aplikasi hanya mengelola file lokal milik akun yang dimiliki pengguna, di komputernya sendiri. Aplikasi tidak memodifikasi binary Claude, tidak melewati batasan layanan, dan tidak berbagi akun antar orang.
- Pengguna bertanggung jawab memakai akun sesuai ketentuan layanan Anthropic dan kebijakan organisasinya, misalnya akun Enterprise dengan aturan perangkat tertentu.
- README dan onboarding menjelaskan hal di atas secara singkat.

## 8. Checklist keamanan per rilis

- [ ] `cargo deny check` lulus.
- [ ] Tes pemindai secret pada log fixture lulus.
- [ ] Tidak ada dependensi HTTP baru (`cargo tree | grep -E "reqwest|hyper|ureq"` kosong).
- [ ] Binary ditandatangani dan diverifikasi (Windows `signtool verify`, macOS `spctl -a`).
- [ ] Checksum dipublikasikan.
- [ ] Changelog mencantumkan perubahan pada `auth_manifest.toml`.
