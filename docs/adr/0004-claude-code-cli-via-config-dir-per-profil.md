# ADR-0004 — Akun Claude Code CLI lewat `CLAUDE_CONFIG_DIR` per profil

| | |
|---|---|
| Status | Diterima (dikonfirmasi ulang setelah spike S6) |
| Tanggal | 2026-12-03 |
| Terkait | [02 Riset §7](../02-riset-claude-desktop.md#7-claude-code-cli), [03 Arsitektur §12](../03-arsitektur.md#12-claude-code-cli) |

## Konteks

Pengguna ingin akun Claude Code CLI ikut berganti saat profil Desktop diganti. Fakta yang relevan:
- Login CLI tersimpan di `~/.claude/.credentials.json` (Windows/Linux; plaintext) atau Keychain "Claude Code-credentials" (macOS), ditambah `oauthAccount` di `~/.claude.json`.
- Di mesin pengembang ada **5 proses CLI + daemon** yang aktif bersamaan. Setiap refresh token menulis ulang file kredensial dan `~/.claude.json`. Mengganti file tersebut saat sesi masih berjalan akan **tertimpa atau tercampur**.
- File yang terkait organisasi (`policy-limits.json`, `remote-settings.json`) juga terikat akun.
- Claude Code mendukung `CLAUDE_CONFIG_DIR` untuk memakai folder konfigurasi lain.

## Opsi

| Opsi | Ringkasan | Masalah |
|---|---|---|
| A. Swap global kredensial | Tukar `.credentials.json`/Keychain + `oauthAccount` | Bentrok dengan sesi yang berjalan; file org tertinggal di akun lama |
| **B. `CLAUDE_CONFIG_DIR` per profil** | Setiap profil punya folder config sendiri; "switch" = mengganti env default untuk terminal baru + `mca exec` | Riwayat/setting terpisah per profil (diatasi dengan link berbagi) |
| C. `CLAUDE_CODE_OAUTH_TOKEN` (token jangka panjang dari `claude setup-token`) | Env token per profil | Token jangka panjang disimpan di env/disk: risiko lebih besar; tidak semua fitur akun ikut |
| D. User OS terpisah | Isolasi total | Terlalu berat |

## Keputusan

**Opsi B sebagai default.** Opsi A tersedia sebagai mode lanjutan dengan syarat ketat. Rinciannya:

- Folder profil: `~/.claude-profiles/<slug>/`. Profil utama boleh tetap memakai `~/.claude`.
- **Berbagi item** dari `~/.claude`: `settings.json`, `CLAUDE.md`, `commands/`, `agents/`, `skills/` (daftar bisa diatur).
  - Folder memakai junction (Windows) atau symlink (macOS).
  - File memakai symlink bila memungkinkan, kalau tidak hard link + pemeriksaan di `mca doctor`.
- `mca exec <profil> -- <perintah>` menjalankan perintah dengan env yang tepat.
- **Env default untuk terminal baru** mengikuti profil Desktop aktif (bisa dimatikan):
  - Windows: `HKCU\Environment` + `WM_SETTINGCHANGE`.
  - macOS: `eval "$(mca env)"` di shell rc.
- **GlobalSwap (opsi A)** hanya dijalankan bila tidak ada satu pun proses Claude Code: CLI native, versi npm, daemon, maupun yang diluncurkan Desktop. Patch `~/.claude.json` memakai read-modify-write dengan cek hash. Kredensial di vault dienkripsi.

## Konsekuensi

- (+) Sesi CLI yang sedang berjalan tidak pernah terganggu, dan tidak ada kredensial yang saling menimpa.
- (+) Dua akun CLI bisa dipakai bersamaan di terminal berbeda.
- (−) Terminal yang sudah terbuka tidak ikut berganti. Hal ini dijelaskan di UI.
- (−) Bergantung pada perilaku `CLAUDE_CONFIG_DIR` (lokasi `.claude.json`, nama item Keychain di macOS), yang harus dibuktikan di S6.
- (−) Riwayat sesi CLI terpisah per profil. Ini disengaja, karena riwayat terikat akun.
