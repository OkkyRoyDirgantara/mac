# 05 — UI/UX

Komponen dibangun dengan `gpui-kit` (lihat [04 Tech stack](04-tech-stack.md#2-ui)). Dokumen ini menggambarkan UI yang terimplementasi di `crates/mca-app/src/ui/` (pembaruan 2026-12-04). Contoh email memakai `nama@contoh.com`.

## 1. Prinsip

1. **Satu daftar, satu aksi.** Jendela utama hanya berisi daftar akun. Setiap baris punya satu aksi utama ("Buka"). Pengaturan per akun muncul di bawah barisnya saat diminta ("Ubah"), bukan di panel terpisah.
2. **Akun dikenali dari monogram.** Kotak berwarna berisi huruf pertama nama akun dipakai di daftar dan pemilih cepat; warnanya juga menjadi warna ikon tray. Warna selalu disertai nama, tidak pernah berdiri sendiri.
3. **Kata-kata pengguna, bukan istilah internal.** UI menyebut "akun", "folder sendiri", "folder utama", "tukar login". Istilah Launcher/Swap/Paralel/profil hanya ada di kode dan dokumen teknis.
4. **Pemberitahuan hanya saat perlu tindakan.** Pemberitahuan adalah satu baris selebar jendela di bawah toolbar, berisi kalimat dan tombolnya. Hilang begitu urusannya selesai. Hasil aksi muncul sebagai notifikasi singkat.
5. **Tidak ada hiasan.** Tidak ada kartu berbingkai, label huruf kapital, emoji status, atau teks yang digabung dengan titik tengah. Satu-satunya warna yang menonjol adalah warna akun.

## 2. Peta layar

```mermaid
flowchart LR
    Start([Aplikasi dibuka]) --> First{Ada akun di daftar?}
    First -- belum --> OB[Simpan akun yang sedang login]
    First -- sudah --> List[Daftar akun]
    OB --> List
    List --> Edit[Editor di bawah baris: nama, email, warna]
    Edit --> Adv[Lanjutan: MCP, Claude Code, folder data, ekspor]
    List --> Set[Pengaturan]
    Set --> Doc[Diagnostik]
    Tray([Tray]) --> QS[Pemilih cepat]
    Hotkey([Hotkey]) --> QS
    Tray --> List
```

## 3. Jendela utama

Ukuran awal 540 × 640, minimum 420 × 440.

```
┌──────────────────────────────────────────────────┐
│ Akun                                [Tambah akun] │  toolbar
├──────────────────────────────────────────────────┤
│ Akun 9c1e… belum ada di daftar. [Nama akun][Simpan]│  pemberitahuan (bila ada)
├──────────────────────────────────────────────────┤
│ [K] Kerja                          [Buka]   Ubah │
│     nama@kantor.contoh                           │
├──────────────────────────────────────────────────┤
│ [P] Pribadi                     Tampilkan   Ubah │  baris berlatar warna akun:
│     Sedang terbuka                               │  Claude akun ini berjalan
├──────────────────────────────────────────────────┤
│ [K] Klien Acme                     [Login]  Ubah │
│     Perlu login                                  │
│                                                  │
├──────────────────────────────────────────────────┤
│ Ctrl+Alt+C  pindah akun dari mana saja Pengaturan│  footer
└──────────────────────────────────────────────────┘
```

- **Baris kedua** berisi status bila perlu perhatian ("Perlu login", "Login belum disimpan", "Bermasalah: …"), "Sedang terbuka" bila Claude akun itu berjalan, selain itu email atau id akun.
- **Tombol baris**: "Buka" (atau "Login" untuk akun yang perlu login). Untuk akun yang sedang terbuka: "Tampilkan", yang membawa jendela Claude-nya ke depan. Akun di folder utama yang butuh tukar login dinonaktifkan dengan tooltip alasan bila guard versi aktif.
- **Progres** tampil di baris akun yang sedang dibuka: langkah saat ini ("Menutup Claude…") dan "Batal" selama file Claude belum diubah. Operasi yang tidak terikat ke satu akun (ekspor, impor, pemulihan) tampil sebagai pemberitahuan.
- **Tambah akun** mengikuti Pengaturan "Akun baru disimpan di". Saat menunggu login, jendela aplikasi tidak merebut fokus dari jendela Claude.

### Editor akun ("Ubah")

```
│ [K] Kerja                          [Buka] Selesai│
│     nama@kantor.contoh                           │
│     [Kerja              ] [nama@kantor.contoh  ] │
│     ● ● ● ● ● ● ● ●                              │
│     [Simpan]  ↑ ↓                      Lanjutan  │
│     Hapus dari daftar…                           │
```

- Warna langsung tersimpan saat diklik; nama dan email tersimpan dengan "Simpan".
- "Tutup Claude akun ini" muncul bila Claude akun folder sendiri sedang berjalan.
- "Hapus dari daftar…" meminta konfirmasi di tempat: "Hapus "Kerja" dari daftar? Login yang tersimpan ikut dihapus; akunnya tidak di-Sign out." Dinonaktifkan (dengan tooltip) bila akun sedang login di Claude utama atau Claude-nya berjalan.

**Lanjutan** (tersembunyi sampai diminta), masing-masing berupa judul, satu kalimat penjelasan, lalu kontrol:

| Bagian | Kontrol |
|---|---|
| Server MCP | Sakelar "Daftar server sendiri"; bila aktif, "Ubah daftar server" membuka editor JSON `mcpServers` |
| Claude Code di terminal | "Pakai folder sendiri" / "Perbaiki folder", "Kembali ke ~/.claude", "Tukar ~/.claude saat pindah". Penjelasan menyebut perintah `mca exec "<nama>" -- claude` |
| Folder data | "Pindahkan ke folder utama" atau "Pindahkan ke folder sendiri" |
| Ekspor ke file | "Ekspor…" membuka frasa sandi (min. 12 karakter), sakelar "Sertakan login", lalu "Pilih lokasi dan simpan" |

### Pemberitahuan

| Situasi | Teks | Tombol |
|---|---|---|
| Claude tidak mau menutup | "Claude belum tertutup. Mungkin ada pekerjaan yang belum disimpan di sana." | Tunggu, Tutup paksa, Batal |
| Menunggu login akun baru (folder sendiri) | "Login dengan akun baru di jendela Claude yang baru terbuka. Pakai email dan kode: login lewat Google bisa nyasar ke Claude utama." | Batal |
| Menunggu login akun baru (folder utama) | "Claude dibuka tanpa login. Login dengan akun berikutnya; login sebelumnya sudah disimpan." | Batal |
| Login baru terdeteksi | "Login berhasil. Beri nama:" + isian | Simpan |
| Tidak ada login di jendela baru | "Belum ada login di jendela "Akun baru"." | Buka lagi, Hapus, Nanti saja |
| Pindah akun terputus | "Pindah akun sebelumnya terputus di tengah jalan. Pulihkan dulu sebelum pindah lagi." | Pulihkan |
| Update Claude menutup akun | "Update Claude menutup jendela "Kerja" dan "Klien Acme"." | Buka lagi, Abaikan |
| Guard versi (hanya bila tukar login dipakai) | "Tukar login di folder utama dimatikan untuk versi Claude ini. …" | — |
| Akun live tidak dikenal | "Akun 7b40… belum ada di daftar." + isian nama | Simpan |
| Data aplikasi rusak / Claude hilang | "Daftar akun tidak terbaca: …" / "Claude Desktop tidak ditemukan. …" | — |

## 4. Saat belum ada akun

Satu kolom teks, tanpa langkah bernomor:

- **Claude belum login:** "Login dulu di Claude Desktop" + "Buka Claude Desktop dan login dengan akun pertama. Akun itu muncul di sini dalam beberapa detik."
- **Claude sedang login:** "Simpan akun yang sedang login" + penjelasan bahwa akun ini tetap di folder Claude bawaan, isian nama, "Simpan". Di bawahnya: "Setelah itu, Tambah akun membuka jendela Claude baru untuk akun berikutnya."
- **Claude tidak terpasang:** "Claude Desktop belum terpasang" + "Pasang Claude Desktop, login sekali, lalu buka aplikasi ini lagi."

## 5. Pemilih cepat (hotkey / tray)

```
┌──────────────────────────────────────┐
│ [Cari akun                         ] │
│ [K] Kerja                          1 │
│     nama@kantor.contoh               │
│ [P] Pribadi                        2 │
│     Sedang terbuka                   │
├──────────────────────────────────────┤
│ Enter buka   Esc tutup               │
└──────────────────────────────────────┘
```

- Pilihan awal adalah akun setelah akun yang sedang terbuka, jadi hotkey lalu Enter langsung berpindah.
- Mengetik menyaring nama dan email; mengetik nomor urut memilih akun itu.
- Tertutup saat Esc, setelah memilih, atau saat kehilangan fokus.

## 6. Tray menu

```
Terbuka: Pribadi
────────────────────────
✓ Kerja
  Pribadi
  Klien Acme (perlu login)
────────────────────────
Pindah cepat…        Ctrl+Alt+C
Tambah akun…
Buka Multi Account Claude
────────────────────────
Keluar
```

- Baris pertama menunjukkan operasi yang berjalan ("Membuka "Kerja"…") atau akun yang terbuka.
- Ikon tray berwarna akun yang terbuka; abu-abu bila tidak ada.
- Klik kiri (Windows) membuka pemilih cepat; klik kanan membuka menu. Di macOS, klik membuka menu.

## 7. Hotkey

| Aksi | Windows | macOS | Cakupan |
|---|---|---|---|
| Buka pemilih cepat | `Ctrl+Alt+C` | `Cmd+Opt+C` | Global (bisa diubah di `settings.toml`) |
| Buka akun ke-n | `Ctrl+Alt+1…9` | `Cmd+Opt+1…9` | Global (opsional, default mati) |
| Pilih / buka / tutup di pemilih cepat | panah, `Enter`, `Esc` | panah, `Enter`, `Esc` | Pemilih cepat |

Pintasan di dalam jendela utama (cari, tambah akun, pengaturan) belum diimplementasikan.

## 8. Pengaturan

Satu halaman dengan tombol "Kembali". Kelompok diberi judul biasa, tanpa kotak:

| Kelompok | Isi |
|---|---|
| Membuka akun | Sakelar "Tutup Claude akun lain saat membuka akun" (default aktif) |
| Akun baru disimpan di | Pilihan "Folder sendiri (disarankan)" / "Folder utama Claude, login ditukar saat pindah" |
| Setelah Claude ter-update | Pilihan "Tanya dulu" / "Buka lagi akun yang tadi terbuka" / "Biarkan tertutup" |
| Pintasan | Hotkey pemilih cepat, sakelar hotkey akun ke-n, sakelar "Jalankan di tray saat masuk ke komputer" |
| Claude Code | Sakelar "Terminal baru memakai Claude Code akun yang terbuka" |
| Tukar login di folder utama | Sakelar "Buka Claude setelah menukar login", "Izinkan di versi Claude yang belum diuji (berisiko)" |
| Data | Versi Claude, folder data aplikasi, tombol Buka folder, Buka log, Diagnostik, Pulihkan pindah akun yang terputus, Impor dari file…; pernyataan aplikasi tidak resmi |

**Diagnostik** menampilkan laporan `doctor` (aman dibagikan: tanpa token, cookie, atau email) dengan tombol "Salin".

## 9. Warna akun

Delapan warna, cukup gelap untuk huruf putih di monogram. Akun baru memakai warna pertama yang belum terpakai, berurutan: biru `#2F6BD8`, hijau `#1D8251`, ungu `#7646D1`, oranye `#C2580A`, teal `#0B7F76`, merah muda `#C2366F`, merah `#CF3A3F`, abu-abu `#646874`.

## 10. Aksesibilitas & tampilan

- Tombol dan isian bisa dicapai dengan Tab; fokus terlihat (gaya bawaan `gpui-kit`).
- Warna akun selalu disertai nama dan huruf pertamanya.
- Tema terang/gelap mengikuti sistem (fitur theme `gpui-kit`).
- Ukuran mengikuti skala DPI sistem; diperiksa di 150%.
- Di Windows, binary GUI memakai stack main thread 8 MB (`crates/mca-app/build.rs`): build debug GPUI bisa melewati stack bawaan 1 MB saat editor dan bagian lanjutan terbuka.
