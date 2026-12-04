# ADR-0002 — Mode hybrid: Swap sebagai inti, Paralel sebagai opsi

| | |
|---|---|
| Status | Sebagian digantikan [ADR-0005](0005-launcher-sebagai-mode-default.md): mode default kini Launcher (folder sendiri), dan folder profil di Windows tidak lagi di `%APPDATA%` |
| Tanggal | 2026-12-03 |
| Terkait | [02 Riset §6](../02-riset-claude-desktop.md#6-multi-instance---user-data-dir), [03 Arsitektur §8 & §10](../03-arsitektur.md#8-switch-engine-mode-swap) |

## Konteks

Ada empat cara memakai beberapa akun Claude Desktop di satu komputer:

| Cara | Ringkasan |
|---|---|
| **Swap** | Tutup Claude, tukar artefak login di data dir default, buka lagi. Satu akun aktif dalam satu waktu |
| **Paralel** | Jalankan Claude dengan `--user-data-dir` berbeda per akun. Beberapa akun aktif bersamaan |
| User OS terpisah | Setiap akun di user Windows/macOS berbeda |
| Patch aplikasi | Modifikasi Claude (mis. launcher yang mem-patch app) |

Fakta dari riset:
- **Swap** berfungsi di semua jenis instalasi dan tidak butuh fitur khusus Claude. Risikonya ada pada detail penulisan file: `config.json.journal`, `Cookies-journal`, dan rotasi token.
- **Paralel** butuh MSIX ≥ 3.1623.0 (regresi di 2.42304.x) dan punya beberapa keterbatasan:
  - Update MSIX menutup semua instance dan hanya membuka yang default.
  - Deep link login bisa nyasar ke instance lain.
  - Cowork hanya bisa satu.
  - Setiap data dir memakan ruang dan menjalankan MCP-nya sendiri.
- User OS terpisah terlalu berat untuk pindah akun sehari-hari.
- Patch aplikasi melanggar prinsip proyek (non-goal).

Pengguna memilih **Hybrid**.

## Keputusan

- **Swap adalah mode inti** dan menjadi bagian MVP (Fase 1) di Windows dan macOS.
- **Paralel adalah opsi per profil** di Fase 3, dengan version gate dan peringatan batasan di UI.
- Kedua mode berbagi engine, manifest, dan vault yang sama:
  - Restore/Capture ditulis sebagai fungsi yang menerima *data dir target*, sehingga dipakai oleh Swap (data dir default) maupun Paralel (`instances/<id>`).
  - Di Windows, `Local State` data dir paralel di-seed dari data dir default supaya kunci `os_crypt` sama dan login bisa dipindah antar mode tanpa dekripsi.
  - **Satu akun hanya hidup di satu tempat.** Konversi memindahkan login, tidak menyalinnya.
  - Swap hanya menutup instance default dan tidak pernah menyentuh instance paralel.

## Alternatif yang ditolak

| Alternatif | Alasan |
|---|---|
| Swap saja | Tidak melayani persona konsultan yang butuh dua akun berdampingan |
| Paralel saja | Rapuh terhadap update Claude, butuh versi MSIX tertentu, dan Cowork terbatas. Tidak cocok sebagai satu-satunya mode |
| User OS terpisah | Pengalaman buruk; tidak bisa diotomatiskan dengan wajar |
| Patch aplikasi | Di luar cakupan dan berisiko |

## Konsekuensi

- (+) MVP bisa dikirim lebih cepat dengan mode yang paling stabil.
- (+) Pengguna yang butuh akun berdampingan tetap terlayani.
- (−) Dua jalur launch dan identifikasi instance harus dirawat.
- (−) Ada invarian tambahan (satu akun satu tempat, seeding `Local State`) yang harus diuji (S7, crash-injection konversi).
