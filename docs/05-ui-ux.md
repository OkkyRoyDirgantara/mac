# 05 — UI/UX

Components are built with `gpui-kit` (see [04 Tech stack](04-tech-stack.md#2-ui)). This document describes the UI implemented in `crates/mca-app/src/ui/` (updated 2026-12-04). Example emails use `nama@contoh.com`.

## 1. Principles

1. **One list, one action.** The main window contains only the account list. Each row has one primary action ("Buka" (Open)). Per-account settings appear below the row on request ("Ubah" (Edit)), not in a separate panel.
2. **Accounts are recognized by their monogram.** A colored square with the first letter of the account name is used in the list and the quick switcher; its color also becomes the tray icon color. Color always comes with the name and never stands alone.
3. **The user's words, not internal terms.** The UI says "akun" (account), "folder sendiri" (own folder), "folder utama" (main folder), "tukar login" (login swap). The terms Launcher/Swap/Parallel/profile exist only in code and technical documents.
4. **Notices only when action is needed.** A notice is a single window-wide row below the toolbar, holding a sentence and its buttons. It disappears as soon as the matter is resolved. Action results appear as a brief notification.
5. **No decoration.** No bordered cards, uppercase labels, status emoji, or text joined with middle dots. The only prominent color is the account color.

## 2. Screen map

```mermaid
flowchart LR
    Start([App opened]) --> First{Any accounts in the list?}
    First -- no --> OB[Save the signed-in account]
    First -- yes --> List[Account list]
    OB --> List
    List --> Edit[Editor below the row: name, email, color]
    Edit --> Adv[Advanced: MCP, Claude Code, data folder, export]
    List --> Set[Settings]
    Set --> Doc[Diagnostics]
    Tray([Tray]) --> QS[Quick switcher]
    Hotkey([Hotkey]) --> QS
    Tray --> List
```

## 3. Main window

Initial size 540 × 640, minimum 420 × 440.

```
┌──────────────────────────────────────────────────┐
│ Akun                                [Tambah akun] │  toolbar
├──────────────────────────────────────────────────┤
│ Akun 9c1e… belum ada di daftar. [Nama akun][Simpan]│  notice (if any)
├──────────────────────────────────────────────────┤
│ [K] Kerja                          [Buka]   Ubah │
│     nama@kantor.contoh                           │
├──────────────────────────────────────────────────┤
│ [P] Pribadi                     Tampilkan   Ubah │  row with the account color as background:
│     Sedang terbuka                               │  this account's Claude is running
├──────────────────────────────────────────────────┤
│ [K] Klien Acme                     [Login]  Ubah │
│     Perlu login                                  │
│                                                  │
├──────────────────────────────────────────────────┤
│ Ctrl+Alt+C  pindah akun dari mana saja Pengaturan│  footer
└──────────────────────────────────────────────────┘
```

- **Second line** shows a status when attention is needed ("Perlu login" (needs login), "Login belum disimpan" (login unsaved), "Bermasalah: …" (problem: …)), "Sedang terbuka" (currently open) when that account's Claude is running, otherwise the email or account id.
- **Row button**: "Buka" (Open) (or "Login" for an account that needs login). For an account that is currently open: "Tampilkan" (Show), which brings its Claude window to the front. A main-folder account that needs a login swap is disabled, with a tooltip giving the reason, when the version guard is active.
- **Progress** is shown in the row of the account being opened: the current step ("Menutup Claude…" (Closing Claude…)) and "Batal" (Cancel) as long as Claude's files have not been changed yet. Operations not tied to one account (export, import, recovery) are shown as a notice.
- **Tambah akun** (Add account) follows the "Akun baru disimpan di" (New accounts are stored in) setting. While waiting for login, the app window does not steal focus from the Claude window.

### Account editor ("Ubah")

```
│ [K] Kerja                          [Buka] Selesai│
│     nama@kantor.contoh                           │
│     [Kerja              ] [nama@kantor.contoh  ] │
│     ● ● ● ● ● ● ● ●                              │
│     [Simpan]  ↑ ↓                      Lanjutan  │
│     Hapus dari daftar…                           │
```

- The color is saved as soon as it is clicked; name and email are saved with "Simpan" (Save).
- "Tutup Claude akun ini" (Close this account's Claude) appears when the Claude of an own-folder account is running.
- "Hapus dari daftar…" (Remove from list…) asks for confirmation in place: "Hapus "Kerja" dari daftar? Login yang tersimpan ikut dihapus; akunnya tidak di-Sign out." (Remove "Kerja" from the list? The saved login is deleted too; the account is not signed out.) Disabled (with a tooltip) when the account is the one logged in to the main Claude or its Claude is running.

**Lanjutan** (Advanced) is hidden until requested; each section consists of a title, a one-sentence explanation, then the controls:

| Section | Controls |
|---|---|
| Server MCP (MCP servers) | Toggle "Daftar server sendiri" (own server list); when on, "Ubah daftar server" (Edit server list) opens a JSON editor for `mcpServers` |
| Claude Code di terminal (Claude Code in the terminal) | "Pakai folder sendiri" (Use own folder) / "Perbaiki folder" (Repair folder), "Kembali ke ~/.claude" (Back to ~/.claude), "Tukar ~/.claude saat pindah" (Swap ~/.claude when switching). The explanation mentions the command `mca exec "<nama>" -- claude` |
| Folder data (Data folder) | "Pindahkan ke folder utama" (Move to main folder) or "Pindahkan ke folder sendiri" (Move to own folder) |
| Ekspor ke file (Export to file) | "Ekspor…" (Export…) opens a passphrase field (min. 12 characters), a "Sertakan login" (Include login) toggle, then "Pilih lokasi dan simpan" (Choose location and save) |

### Notices

| Situation | Text | Buttons |
|---|---|---|
| Claude won't close | "Claude belum tertutup. Mungkin ada pekerjaan yang belum disimpan di sana." | Tunggu (Wait), Tutup paksa (Force close), Batal (Cancel) |
| Waiting for the new account's login (own folder) | "Login dengan akun baru di jendela Claude yang baru terbuka. Pakai email dan kode: login lewat Google bisa nyasar ke Claude utama." | Batal |
| Waiting for the new account's login (main folder) | "Claude dibuka tanpa login. Login dengan akun berikutnya; login sebelumnya sudah disimpan." | Batal |
| New login detected | "Login berhasil. Beri nama:" + input field | Simpan (Save) |
| No login in the new window | "Belum ada login di jendela "Akun baru"." | Buka lagi (Open again), Hapus (Remove), Nanti saja (Later) |
| Account switch interrupted | "Pindah akun sebelumnya terputus di tengah jalan. Pulihkan dulu sebelum pindah lagi." | Pulihkan (Recover) |
| Claude update closed accounts | "Update Claude menutup jendela "Kerja" dan "Klien Acme"." | Buka lagi (Open again), Abaikan (Ignore) |
| Version guard (only when login swap is used) | "Tukar login di folder utama dimatikan untuk versi Claude ini. …" | — |
| Unknown live account | "Akun 7b40… belum ada di daftar." + name field | Simpan |
| App data broken / Claude missing | "Daftar akun tidak terbaca: …" / "Claude Desktop tidak ditemukan. …" | — |

## 4. When there are no accounts yet

A single text column, without numbered steps:

- **Claude not logged in:** "Login dulu di Claude Desktop" + "Buka Claude Desktop dan login dengan akun pertama. Akun itu muncul di sini dalam beberapa detik." (Log in to Claude Desktop first; open it and log in with the first account, which shows up here within a few seconds.)
- **Claude logged in:** "Simpan akun yang sedang login" (Save the signed-in account) + an explanation that this account stays in Claude's default folder, a name field, "Simpan" (Save). Below it: "Setelah itu, Tambah akun membuka jendela Claude baru untuk akun berikutnya." (After that, Add account opens a new Claude window for the next account.)
- **Claude not installed:** "Claude Desktop belum terpasang" + "Pasang Claude Desktop, login sekali, lalu buka aplikasi ini lagi." (Claude Desktop is not installed; install it, log in once, then open this app again.)

## 5. Quick switcher (hotkey / tray)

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

- The initial selection is the account after the currently open one, so the hotkey followed by Enter switches right away.
- Typing filters by name and email; typing a list number selects that account.
- Closes on Esc, after a selection, or when it loses focus.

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

- The first line shows the running operation ("Membuka "Kerja"…" (Opening "Kerja"…)) or the open account.
- The tray icon takes the color of the open account; gray when there is none.
- Left click (Windows) opens the quick switcher; right click opens the menu. On macOS, a click opens the menu.

## 7. Hotkeys

| Action | Windows | macOS | Scope |
|---|---|---|---|
| Open the quick switcher | `Ctrl+Alt+C` | `Cmd+Opt+C` | Global (configurable in `settings.toml`) |
| Open the n-th account | `Ctrl+Alt+1…9` | `Cmd+Opt+1…9` | Global (optional, off by default) |
| Select / open / close in the quick switcher | arrows, `Enter`, `Esc` | arrows, `Enter`, `Esc` | Quick switcher |

Shortcuts inside the main window (search, add account, settings) are not implemented yet.

## 8. Settings

A single page with a "Kembali" (Back) button. Groups have plain titles, without boxes:

| Group | Contents |
|---|---|
| Membuka akun (Opening accounts) | Toggle "Tutup Claude akun lain saat membuka akun" (Close other accounts' Claude when opening an account) (on by default) |
| Akun baru disimpan di (New accounts are stored in) | Choice of "Folder sendiri (disarankan)" (Own folder, recommended) / "Folder utama Claude, login ditukar saat pindah" (Claude's main folder, login swapped when switching) |
| Setelah Claude ter-update (After Claude updates) | Choice of "Tanya dulu" (Ask first) / "Buka lagi akun yang tadi terbuka" (Reopen the accounts that were open) / "Biarkan tertutup" (Leave closed) |
| Pintasan (Shortcuts) | Quick switcher hotkey, n-th account hotkey toggle, toggle "Jalankan di tray saat masuk ke komputer" (Run in the tray when signing in to the computer) |
| Claude Code | Toggle "Terminal baru memakai Claude Code akun yang terbuka" (New terminals use the open account's Claude Code) |
| Tukar login di folder utama (Login swap in the main folder) | Toggles "Buka Claude setelah menukar login" (Open Claude after swapping the login), "Izinkan di versi Claude yang belum diuji (berisiko)" (Allow on untested Claude versions (risky)) |
| Data | Claude version, app data folder, buttons Buka folder (Open folder), Buka log (Open log), Diagnostik (Diagnostics), Pulihkan pindah akun yang terputus (Recover interrupted account switch), Impor dari file… (Import from file…); a statement that the app is unofficial |

**Diagnostik** (Diagnostics) shows the `doctor` report (safe to share: no tokens, cookies, or emails) with a "Salin" (Copy) button.

## 9. Account colors

Eight colors, dark enough for white letters on the monogram. A new account gets the first unused color, in this order: blue `#2F6BD8`, green `#1D8251`, purple `#7646D1`, orange `#C2580A`, teal `#0B7F76`, pink `#C2366F`, red `#CF3A3F`, gray `#646874`.

## 10. Accessibility & appearance

- Buttons and fields are reachable with Tab; focus is visible (`gpui-kit` default style).
- An account color always comes with the name and its first letter.
- Buttons and single-line fields are 34 px tall, so a field and its button line up in one row. Every button has a visible edge: bordered by default, filled for the main action ("Buka" (Open), "Simpan" (Save)), a red outline for entry points to deletion, filled red to confirm it. Ghost (borderless) buttons are not used. The stock light theme's button and field border (neutral-200) is darkened to `#B9B9C1` at startup (`ui::tune_theme`).
- Light theme only: `gpui_kit::init` starts in light mode and the app does not follow the system setting yet.
- Sizing follows the system DPI scale; checked at 150%.
- On Windows, the GUI binary uses an 8 MB main-thread stack (`crates/mca-app/build.rs`): GPUI debug builds can overflow the default 1 MB stack when the editor and the advanced section are open.
