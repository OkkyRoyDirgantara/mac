# ADR-0001 — Memakai `gpui-kit` sebagai distribusi GPUI

| | |
|---|---|
| Status | Diterima (dikonfirmasi ulang setelah spike S8) |
| Tanggal | 2026-12-03 |
| Terkait | [04 Tech stack](../04-tech-stack.md), [03 Arsitektur §14](../03-arsitektur.md#14-integrasi-gpui-tray-dan-hotkey) |

## Konteks

Pengguna memilih **Rust + GPUI** (framework UI milik Zed). Per Desember 2026 ada tiga cara memakai GPUI:

1. **`gpui` di crates.io.** Versi 0.2.2 dirilis 2025-10-22 dan tidak diperbarui sejak itu. Di repo Zed, GPUI sudah dipecah menjadi `gpui`, `gpui_platform`, `gpui_web`, `gpui_macros`, yang tidak dipublikasikan.
2. **Git dependency ke `zed-industries/zed`.** Paling baru, tetapi harus mengunci commit sendiri. Bila sumber GPUI tercampur (mis. komponen pihak ketiga memakai versi lain), muncul error trait mismatch `E0277`.
3. **`gpui-kit`** (sebelumnya `gpui-component`, oleh Longbridge). Versi 0.12.0 (2026-11-30) me-re-export `gpui-pre 0.3.15`, yaitu snapshot mingguan Zed. Isinya sekitar 80 komponen (List, VirtualList, Input, Dialog, Sheet, Notification, Tabs, Sidebar, Form, Settings, Theme, TitleBar…), mendukung Windows/macOS/Linux, berlisensi Apache-2.0, dan dipakai di aplikasi produksi.

Aplikasi ini butuh daftar, form, dialog, tab, tema terang/gelap, dan notifikasi. Membangun semua itu dari primitive GPUI memakan waktu yang lebih baik dipakai untuk engine switch.

## Keputusan

Memakai **`gpui-kit = "=0.12.0"`** sebagai satu-satunya sumber GPUI. Ketentuannya:
- Versi dipin **exact** dan `Cargo.lock` di-commit.
- Tidak boleh ada dependensi lain yang menarik GPUI dari sumber berbeda (diperiksa dengan `cargo tree -d` dan `cargo deny`).
- Hanya crate `mca-app` yang bergantung pada GPUI.
- Upgrade paling sering sebulan sekali melalui checklist: build Win + mac, tes view, smoke test manual (tray, hotkey, switch).

## Alternatif yang ditolak

| Alternatif | Alasan ditolak |
|---|---|
| `gpui` 0.2.2 crates.io | Usang; API berbeda dari GPUI terkini (`Application::new()` vs `gpui_platform::application()`); ekosistem komponen sudah pindah |
| Git dependency Zed | Beban mengunci & menyelaraskan commit sendiri; tanpa pustaka komponen |
| Framework lain (egui, iced, Slint, Tauri) | Tidak sesuai permintaan pengguna |

## Konsekuensi

- (+) Komponen siap pakai, theming, dan rilis yang mengikuti Zed secara rutin.
- (+) Bila GPUI berubah drastis, dampaknya terbatas pada `mca-app`.
- (−) Bergantung pada pihak ketiga (Longbridge) untuk penerbitan snapshot GPUI.
- (−) GPUI tidak menyediakan tray, hotkey global, atau hide-to-tray, sehingga butuh crate tambahan ([ADR-0003](0003-integrasi-tray-hotkey-di-luar-gpui.md)).
- (−) Dukungan Windows GPUI masih yang paling sedikit diuji (butuh GPU DirectX 11; ARM64 lemah). Hal ini diuji di S8.
