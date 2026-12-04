# 09 — Installer Windows & rilis GitHub

## 1. Yang dihasilkan

| File | Isi |
|---|---|
| `dist/MultiAccountClaude_<versi>_x64-setup.exe` | Installer NSIS (±10 MB). Per-user, **tanpa admin**. Memasang `mca-app.exe` (GUI) dan `mca.exe` (CLI) ke `%LOCALAPPDATA%\Multi Account Claude`, membuat pintasan Start menu (dan desktop bila dipilih), dan mendaftarkan uninstaller di Settings → Apps |
| `dist/SHA256SUMS.txt` | Checksum SHA-256 installer, untuk diunggah bersama rilis |

Perilaku installer (template NSIS bawaan `cargo-packager`):

- Bahasa mengikuti Windows: Indonesia (teks khusus di [`packaging/windows/Indonesian.nsh`](../packaging/windows/Indonesian.nsh)) atau Inggris.
- Bila Multi Account Claude sedang berjalan, installer/uninstaller menawarkan menutupnya dulu.
- Memasang versi baru di atas versi lama = update; pengaturan dan daftar akun tetap.
- Uninstall menyediakan kotak centang (tidak dicentang secara bawaan) "Hapus juga daftar akun dan login tersimpan". Kotak ini menghapus `%LOCALAPPDATA%\MultiAccountClaude` dan `%USERPROFILE%\.multi-account-claude`. Data Claude Desktop sendiri tidak disentuh.
- Uninstall tidak menghapus entri autostart. Matikan "Jalankan di tray saat masuk ke komputer" di Pengaturan sebelum uninstall bila opsi itu pernah dinyalakan.
- **Tidak bertanda tangan.** Windows SmartScreen akan menampilkan "Windows protected your PC". Lihat §5.

Konfigurasi ada di `[package.metadata.packager]` di [`crates/mca-app/Cargo.toml`](../crates/mca-app/Cargo.toml). Ikon (`assets/icons/app.ico`) ditanam ke `mca-app.exe` oleh [`crates/mca-app/build.rs`](../crates/mca-app/build.rs).

## 2. Membuat installer di komputer sendiri

Sekali saja:

```powershell
cargo install cargo-packager --version 0.11.8 --locked
```

Setiap kali membuat installer (tutup Multi Account Claude dulu bila dijalankan dari `target\release`, karena exe yang sedang berjalan tidak bisa ditimpa):

```powershell
./scripts/package-windows.ps1
```

Skrip ini membangun `mca-app` + `mca` (release), menjalankan NSIS (diunduh otomatis oleh `cargo-packager` saat pertama kali), mengganti nama installer, dan menulis `SHA256SUMS.txt`.

## 3. Pertama kali: menaruh proyek di GitHub

Repo lokal sudah ada (`git init`) tetapi belum punya commit.

1. **Periksa yang akan dipublikasikan.** `git status` lalu pastikan tidak ada data pribadi. `target/` dan `dist/` sudah diabaikan lewat `.gitignore`.
2. **Commit pertama dan ganti nama branch ke `main`:**
   ```powershell
   git add .
   git commit -m "Rilis awal Multi Account Claude"
   git branch -M main
   ```
3. **Buat repo di GitHub dan push.** Lewat GitHub CLI (sudah login di mesin ini):
   ```powershell
   gh repo create multi-account-claude --public --source . --remote origin --push --description "Pindah akun Claude Desktop dengan cepat (tidak resmi)"
   ```
   Atau lewat web: github.com → **New repository** → nama `multi-account-claude`, **tanpa** README/.gitignore/license (sudah ada di repo), lalu:
   ```powershell
   git remote add origin https://github.com/<username>/multi-account-claude.git
   git push -u origin main
   ```
   Bila nama repo atau username berbeda, ubah `homepage` di `crates/mca-app/Cargo.toml`.
4. **Tunggu CI hijau.** Tab **Actions** → workflow `ci` (fmt, clippy, tes di Windows + macOS, `cargo-deny`). Job macOS belum pernah dicoba; bila gagal, rilis Windows tetap bisa jalan karena workflow rilis terpisah.
5. **Izin workflow.** Settings → Actions → General → *Workflow permissions*: pastikan workflow boleh membuat rilis. `release.yml` sudah meminta `contents: write`, jadi pengaturan bawaan biasanya cukup.

## 4. Setiap rilis

1. **Naikkan versi** di `Cargo.toml` (bagian `[workspace.package]`, mis. `0.1.0` → `0.2.0`) lalu commit:
   ```powershell
   cargo check            # memperbarui Cargo.lock
   git commit -am "Versi 0.2.0"
   git push
   ```
   Untuk rilis pertama, versi `0.1.0` sudah terisi.
2. **Buat dan dorong tag** yang sama persis dengan versinya:
   ```powershell
   git tag v0.1.0
   git push origin v0.1.0
   ```
3. **Tunggu workflow `release`** (tab Actions, ±20–30 menit; build GPUI release cukup lama). Workflow ini:
   - menolak tag yang tidak sama dengan versi di `Cargo.toml`;
   - membangun installer di `windows-latest` dengan `scripts/package-windows.ps1`;
   - membuat **draft** rilis berisi installer + `SHA256SUMS.txt`, dengan catatan rilis otomatis dari daftar commit/PR.
4. **Periksa draft.** Tab **Releases** → draft `v0.1.0` → **Edit**. Unduh installer, pasang di Windows, coba aplikasinya. Tulis catatan rilis (contoh di §6).
5. **Publish release.** Centang *Set as a pre-release* selama versi masih `0.x` dan belum diuji E2E dengan akun sungguhan.

Bila workflow gagal atau Anda ingin merilis dari installer lokal:

```powershell
./scripts/package-windows.ps1
gh release create v0.1.0 dist/MultiAccountClaude_0.1.0_x64-setup.exe dist/SHA256SUMS.txt --draft --prerelease --title "Multi Account Claude 0.1.0" --generate-notes
```

Mencoba build installer di GitHub tanpa membuat rilis: tab Actions → `release` → **Run workflow**. Hasilnya ada di bagian *Artifacts* run tersebut.

## 5. SmartScreen dan tanda tangan kode

Installer yang tidak bertanda tangan memunculkan **"Windows protected your PC"**. Pengguna bisa klik **More info → Run anyway**; tulis ini di catatan rilis. Untuk menghilangkannya:

| Pilihan | Catatan |
|---|---|
| SignPath Foundation | Gratis untuk proyek open source yang memenuhi syarat; signing lewat CI |
| Azure Trusted Signing | Berbayar bulanan; butuh verifikasi identitas; integrasi GitHub Actions |
| Sertifikat code signing OV/EV dari CA | Berbayar tahunan; kunci di token hardware/HSM |

Setelah punya sertifikat, isi `[package.metadata.packager.windows]` (`certificate-thumbprint` atau `sign-command`) supaya `cargo-packager` menandatangani exe dan installer. Reputasi SmartScreen tetap perlu waktu untuk terbentuk.

## 6. Contoh catatan rilis

```markdown
Rilis awal (pratinjau) aplikasi tidak resmi untuk berpindah akun Claude Desktop di Windows.

**Pasang:** unduh `MultiAccountClaude_0.1.0_x64-setup.exe`, jalankan (tidak butuh admin).
Windows SmartScreen akan memperingatkan karena installer belum bertanda tangan:
klik **More info → Run anyway**. Cek checksum di `SHA256SUMS.txt`.

**Catatan**
- Setiap akun punya folder data Claude sendiri; login tidak pernah ditukar.
- Login di jendela Claude baru sebaiknya lewat email + kode (login Google bisa masuk ke Claude utama).
- Belum diuji end-to-end dengan banyak akun sungguhan. Simpan cadangan sebelum dipakai untuk akun penting.
- Tidak berafiliasi dengan Anthropic.
```

## 7. Sebelum publik: hal yang perlu diputuskan

- **Lisensi.** `Cargo.toml` menyatakan `MIT OR Apache-2.0`; file `LICENSE-MIT` dan `LICENSE-APACHE` sudah ada. Ganti bila ingin lisensi lain.
- **Nama.** "Claude" adalah merek dagang Anthropic. README dan aplikasi sudah menyatakan tidak resmi/tidak berafiliasi, tetapi nama yang memuat "Claude" tetap bisa dipermasalahkan pemilik merek. Pertimbangkan nama yang tidak diawali merek orang lain bila proyek ini akan disebarluaskan.
- **Status.** Mode Launcher belum diuji end-to-end di Claude 18 (lihat [08 — Roadmap](08-roadmap-dan-spike.md)). Tandai rilis sebagai *pre-release* sampai itu dilakukan.
