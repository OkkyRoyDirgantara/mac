# ADR-0003 — Tray & hotkey global memakai crate tauri-apps di luar GPUI

| | |
|---|---|
| Status | Diterima (dikonfirmasi ulang setelah spike S8) |
| Tanggal | 2026-12-03 |
| Terkait | [03 Arsitektur §14](../03-arsitektur.md#14-integrasi-gpui-tray-dan-hotkey), [05 UI/UX §8–9](../05-ui-ux.md#6-tray-menu) |

## Konteks

Fitur tray dan hotkey global adalah permintaan pengguna. GPUI tidak menyediakan keduanya:
- `App` tidak punya API tray maupun hotkey global. PR tray ke Zed ditolak pada 2024.
- Di Windows, `Platform::hide()` dan `activate()` berupa no-op.
- Yang tersedia: `remove_window`, `minimize_window`, dan `QuitMode::Explicit` (app tetap hidup tanpa jendela).

Di Windows, loop GPUI (`GetMessageW(None, …)`) memproses pesan untuk semua jendela di main thread. Akibatnya objek Win32 yang dibuat di main thread, termasuk jendela tersembunyi milik `tray-icon`/`global-hotkey`, ikut dilayani. Di macOS keduanya juga harus berada di main thread.

## Opsi

| Opsi | Kelebihan | Kekurangan |
|---|---|---|
| **A. `tray-icon` 0.28 + `muda` 0.22 + `global-hotkey` 0.11 di main thread GPUI**, event lewat `set_event_handler` → `async-channel` → `cx.spawn` | Crate matang dan aktif dirawat (tauri-apps); menu native; lintas platform | Belum ada contoh resmi integrasi dengan GPUI (dibuktikan di S8) |
| B. `gpui-tray` 0.3 (berbasis event loop GPUI) | Integrasi alami | Kompatibilitas dengan `gpui-pre 0.3.15` belum pasti; perawat tunggal; tidak mencakup hotkey |
| C. Fork GPUI (`rgpui`, `fc-gpui`, `adabraka-gpui`) | Tray/hotkey sudah built-in | Keluar dari jalur `gpui-kit`; risiko konflik sumber GPUI |
| D. Proses helper terpisah untuk tray | Terisolasi dari GPUI | Dua proses, IPC tambahan, lebih rumit dipaketkan |

## Keputusan

Memakai **opsi A**. Opsi B menjadi cadangan pertama dan D cadangan kedua bila S8 gagal. Aturan implementasi:

1. Tray, menu, dan hotkey dibuat **di dalam callback `run`** (main thread), dan objeknya disimpan selama app hidup.
2. Event handler hanya mengirim `UiEvent` ke channel. Tidak ada kerja berat di handler, karena menu tray punya modal loop sendiri.
3. Task `cx.spawn` menerima event lalu men-dispatch action GPUI.
4. **Hide-to-tray** = `remove_window` + `QuitMode::Explicit`. State aplikasi hidup di `AppModel`, di luar jendela.
5. **Menampilkan kembali** = buat jendela baru, lalu panggil `SetForegroundWindow` (Windows) pada HWND-nya, segera setelah input hotkey/klik tray, karena Windows hanya mengizinkan foreground saat ada input pengguna.
6. macOS: activation policy *Accessory* secara default.
7. Hotkey di-debounce. Kegagalan `RegisterHotKey` dilaporkan ke UI.

## Konsekuensi

- (+) Fitur tray/hotkey memakai crate yang paling banyak dipakai di ekosistem Rust desktop.
- (+) Tidak perlu fork GPUI.
- (−) Ada sedikit kode "lem" yang bergantung pada detail loop GPUI per OS, sehingga harus diuji ulang setiap upgrade `gpui-kit`.
- (−) Membuat ulang jendela (bukan hide) sedikit lebih lambat. Masih bisa diterima untuk jendela kecil.
