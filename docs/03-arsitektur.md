# 03 — Arsitektur

Dokumen ini menjelaskan bentuk teknis aplikasi: pembagian crate, trait, model data, penyimpanan, dan alur utama. Fakta tentang Claude Desktop yang menjadi dasar desain ada di [02 Riset](02-riset-claude-desktop.md), sedangkan pilihan crate di [04 Tech stack](04-tech-stack.md).

> Potongan kode Rust di dokumen ini bersifat **ilustratif**. Nama tipe dan signature akan disesuaikan saat implementasi, terutama API GPUI yang berubah cepat.

## 1. Gambaran sistem

```mermaid
flowchart LR
    U[Pengguna] -->|klik / tray / hotkey| APP[mca-app GUI]
    U -->|terminal| CLI[mca CLI]
    CLI <-->|IPC local socket| APP
    APP --> CORE[mca-core]
    CLI --> CORE
    CORE --> PLAT[mca-platform]
    PLAT -->|deteksi / quit / launch| CD[Claude Desktop]
    CORE -->|capture / restore| DD[(Data dir Claude)]
    CORE -->|baca / tulis| VAULT[(Vault profil)]
    CORE -->|config dir / env| CC[Claude Code CLI]
```

Prinsip:
1. **Core tanpa UI dan tanpa API OS.** Semua logika switch ada di `mca-core` dan bisa dites dengan fake + folder sementara.
2. **Data live adalah sumber kebenaran.** Identitas akun yang aktif selalu dibaca dari data dir Claude, bukan dari database aplikasi.
3. **Fail-safe.** Ragu → berhenti sebelum mengubah file Claude.
4. **Opaque blob.** Token dan cookie dipindahkan apa adanya, tidak pernah didekripsi.

## 2. Struktur workspace

```
multi-account-claude/
├─ Cargo.toml                 [workspace] + [workspace.dependencies] (versi dipin di satu tempat)
├─ Cargo.lock                 di-commit
├─ rust-toolchain.toml        dipin (lihat 04 Tech stack)
├─ deny.toml                  cargo-deny: advisories, licenses, sources
├─ assets/
│  ├─ auth_manifest.toml      layout artefak login per platform/versi (di-embed + bisa di-override)
│  └─ icons/                  ikon app & tray (terang/gelap)
├─ crates/
│  ├─ mca-core/               domain, vault, switch engine, journal, manifest, MCP merge, ekspor
│  ├─ mca-platform/           impl trait per OS: src/windows/*.rs, src/macos/*.rs
│  ├─ mca-cli/                binary `mca`
│  └─ mca-app/                binary GUI (GPUI + gpui-kit + tray + hotkey)
├─ tests/fixtures/            generator data dir tiruan (lihat 07 Pengujian)
└─ docs/
```

## 3. Aturan dependensi

```mermaid
flowchart TD
    app[mca-app] --> core[mca-core]
    app --> platform[mca-platform]
    cli[mca-cli] --> core
    cli --> platform
    platform --> core
```

- `mca-core` mendefinisikan trait. `mca-platform` mengimplementasikannya (dependency inversion). Binary (`mca-app`, `mca-cli`) merangkai keduanya.
- Hanya `mca-app` yang bergantung pada GPUI. Karena itu perubahan API GPUI tidak menyentuh logika inti.
- `mca-core` tidak memakai async runtime. Fungsi engine bersifat blocking dan dijalankan di thread latar oleh pemanggil.

## 4. Trait dan batas modul

```rust
// mca-core::host
pub enum InstallKind { MsixClaudeData, MsixLegacy, Squirrel, MacApp }

pub struct ClaudeInstall {
    pub kind: InstallKind,
    pub version: semver::Version,       // mis. 3.1623.0
    pub exe: PathBuf,                   // selalu di-resolve ulang sebelum launch
    pub default_data_dir: PathBuf,
    pub aumid: Option<String>,          // MSIX: "Claude_pzs8sxrjxfjjc!Claude"
    pub bundle_id: Option<String>,      // macOS (diverifikasi di spike S8)
}

pub struct ClaudeInstance {
    pub pid: u32,
    pub started_at: u64,                // untuk Restart Manager (RM_UNIQUE_PROCESS)
    pub data_dir: Option<PathBuf>,      // None = instance default
}

pub enum QuitOutcome { Exited, TimedOut }

pub trait ClaudeHost: Send + Sync {
    fn detect(&self) -> Result<Vec<ClaudeInstall>, HostError>;
    /// Main process saja (tanpa `--type=`), dicocokkan lewat path exe + `--user-data-dir`.
    fn instances(&self, install: &ClaudeInstall) -> Result<Vec<ClaudeInstance>, HostError>;
    fn quit_gracefully(&self, inst: &ClaudeInstance, timeout: Duration) -> Result<QuitOutcome, HostError>;
    fn force_kill(&self, inst: &ClaudeInstance) -> Result<(), HostError>;
    fn launch(&self, install: &ClaudeInstall, data_dir: Option<&Path>) -> Result<u32, HostError>;
}

pub trait KeyFingerprint: Send + Sync {
    /// Windows: SHA-256 terpotong dari `os_crypt.encrypted_key` (masih terenkripsi).
    /// macOS: hash atribut item Keychain "Claude Safe Storage" (tanpa membaca secret).
    fn fingerprint(&self, data_dir: &Path) -> Result<Fingerprint, HostError>;
}

pub trait CliEnv: Send + Sync {
    fn set_default_config_dir(&self, dir: Option<&Path>) -> Result<(), HostError>;
    fn running_claude_code(&self) -> Result<Vec<ProcInfo>, HostError>;
}

pub trait SecretStore: Send + Sync {
    fn vault_key(&self) -> Result<zeroize::Zeroizing<[u8; 32]>, HostError>; // dibuat sekali, disimpan di keyring
}
```

### Implementasi per OS (`mca-platform`)

| Fungsi | Windows | macOS |
|---|---|---|
| `detect` | `PackageManager::FindPackagesByPackageFamilyName("Claude_pzs8sxrjxfjjc")` untuk user saat ini → `InstalledLocation` + versi. Squirrel: `%LOCALAPPDATA%\AnthropicClaude\app-*` versi tertinggi. | `NSWorkspace` URL untuk bundle id, versi dari `Info.plist` |
| Pemilihan data dir | Urutan kandidat: `Claude-Data\claude_pzs8sxrjxfjjc` → `Packages\…\LocalCache\Roaming\Claude` → `%APPDATA%\Claude`. Kandidat yang punya penanda `.user-data-left.*` atau tanpa `config.json` diabaikan. Kalau masih ada lebih dari satu, ambil yang `config.json`/journal-nya paling baru, lalu minta konfirmasi pengguna. Bisa di-override di settings. | `~/Library/Application Support/Claude` |
| `instances` | `sysinfo` (exe + cmdline). Exe harus berada di `InstalledLocation` / `AnthropicClaude\app-*`. **Tidak pernah** mencocokkan berdasarkan nama `claude.exe`, karena bentrok dengan Claude Code CLI. | `NSRunningApplication.runningApplicationsWithBundleIdentifier` + cmdline dari `sysinfo` |
| `quit_gracefully` | **Restart Manager**: `RmStartSession` → `RmRegisterResources` (RM_UNIQUE_PROCESS = pid + waktu start) → `RmShutdown(0)` → `RmEndSession`. Setelah itu tunggu seluruh pohon proses keluar. | `NSRunningApplication.terminate()` (Apple Event quit), tunggu sampai `isTerminated` |
| `force_kill` | `TerminateProcess` pada pohon proses (hanya setelah persetujuan pengguna) | `forceTerminate()` |
| `launch` default | `IApplicationActivationManager::ActivateApplication(aumid)` (MSIX); exe (Squirrel) | `open -a Claude` |
| `launch` paralel | `<InstalledLocation>\app\Claude.exe --user-data-dir=<dir>` (MSIX ≥ 3.1623.0) | `open -n -a Claude --args --user-data-dir=<dir>` |
| `fingerprint` | Baca `Local State` JSON → `os_crypt.encrypted_key` → SHA-256 → 16 hex pertama | `security-framework`: atribut item (service, account, tanggal buat) → hash |
| `set_default_config_dir` | `HKCU\Environment\CLAUDE_CONFIG_DIR` + broadcast `WM_SETTINGCHANGE("Environment")` | Tulis `~/.config/mca/env`, dibaca oleh `eval "$(mca env)"` di shell rc |
| `vault_key` | `keyring` (Windows Credential Manager) | `keyring` (Keychain) |

Semua panggilan COM/WinRT dijalankan di thread latar yang memanggil `CoInitializeEx` sendiri, tidak di thread UI.

## 5. Model data

```rust
pub struct Profile {
    pub id: ProfileId,                       // UUID v4 milik aplikasi
    pub name: String,
    pub color: ProfileColor,
    pub email_hint: Option<String>,          // diisi pengguna; tidak dibaca dari token
    pub account_uuid: Option<AccountUuid>,   // dari lastKnownAccountUuid; UNIK antar profil
    pub mode: ProfileMode,
    pub mcp: McpPolicy,
    pub cli: CliLink,
    pub status: ProfileStatus,
    pub key_fingerprint: Option<Fingerprint>,
    pub captured_at: Option<DateTime<Utc>>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub hotkey: Option<String>,              // mis. "ctrl-alt-2"
}

pub enum ProfileMode   { Swap, Parallel { data_dir: PathBuf } }
pub enum McpPolicy     { Shared, PerProfile }
pub enum CliLink       { None, ConfigDir { dir: PathBuf }, GlobalSwap }
pub enum ProfileStatus { Ready, NeedsLogin, Unsaved, Broken(String) }
// "Aktif" tidak disimpan: dihitung dari UUID live == account_uuid.
```

`settings.toml`:

```toml
schema = 1
data_dir_override = ""            # kosong = deteksi otomatis
auth_tier = "minimal"             # minimal | full
backup_keep = 10
quit_timeout_secs = 15
verify_timeout_secs = 60
launch_after_switch = true
cli_follows_active_profile = true # env default terminal baru ikut profil aktif
autostart = false
language = "id"                   # id | en
[hotkeys]
quick_switcher = "ctrl-alt-c"     # macOS: "cmd-alt-c"
[parallel]
relaunch_after_update = "ask"     # ask | auto | never
```

`profiles/<id>/profile.toml` berisi serialisasi `Profile` (tanpa secret).

## 6. Layout penyimpanan

```
%LOCALAPPDATA%\MultiAccountClaude\                (macOS: ~/Library/Application Support/MultiAccountClaude/)
├─ settings.toml
├─ mcp-shared.json                 mcpServers untuk profil ber-policy Shared
├─ profiles\
│  └─ <profile-id>\
│     ├─ profile.toml
│     ├─ vault\                    capture TERBARU saja (diganti atomik: vault.tmp → vault)
│     │  ├─ auth.json              { "<key>": <nilai terenkripsi apa adanya> } dari config efektif
│     │  ├─ Cookies                salinan byte-identik
│     │  └─ capture.json           versi Claude, layout id, tier, sha256 tiap file, fingerprint, waktu
│     ├─ mcp.json                  mcpServers (policy PerProfile)
│     └─ cli-secret.bin            hanya untuk CliLink::GlobalSwap (chacha20poly1305, kunci di keyring)
├─ backups\<UTC-timestamp>-<switch-id>\   snapshot pra-switch, ring N (default 10)
├─ state\
│  ├─ switch-journal.jsonl         write-ahead journal switch yang sedang berjalan
│  └─ switch.lock                  lock eksklusif (dipakai bersama app & CLI)
└─ logs\mca.YYYY-MM-DD.log         rolling harian, simpan 7

%USERPROFILE%\.multi-account-claude\instances\<profile-id>\   folder data Claude profil Launcher (Windows; di luar AppData, lihat §10)
~/Library/Application Support/MultiAccountClaude/instances/<profile-id>/   (macOS)
~/.claude-profiles/<slug>/                            CLAUDE_CONFIG_DIR per profil (Claude Code CLI)
```

Folder aplikasi dibuat dengan ACL hanya untuk user saat ini (Windows: DACL eksplisit untuk SID user; macOS: `0700`).

## 7. Auth manifest

Lokasi artefak login didefinisikan sebagai **data**, bukan kode. Versi default di-embed ke binary, dan file di folder app bisa menimpanya, sehingga penyesuaian untuk versi Claude baru tidak perlu rilis ulang.

```toml
schema = 1

[[layout]]
id = "windows-msix-claude-data"
platform = "windows"
installs = ["MsixClaudeData"]
claude_version = ">=3.1623.0, <4.0.0"        # rentang teruji; di luar ini → guard menolak

[layout.minimal]
config_file = "config.json"
config_journal = "config.json.journal"         # dibaca saat capture bila hash valid, dihapus saat restore
config_keys = ["oauth:tokenCacheV2", "oauth:tokenCache", "lastKnownAccountUuid"]
identity_key = "lastKnownAccountUuid"
files = ["Network/Cookies"]
delete_on_restore = ["config.json.journal", "Network/Cookies-journal"]
must_be_empty_on_capture = ["Network/Cookies-journal"]

[layout.full]                                   # opsional, menunggu hasil spike S4
dirs = ["Local Storage", "IndexedDB", "Session Storage", "WebStorage"]

[layout.verify]
fields = ["bootSideSessions.accountUuid"]       # bukti yang ditulis Claude setelah launch
clean_quit_field = "lastQuitCleanup"

[layout.never_copy]
paths = ["ant-did", "ant-device-registry.json", "cowork-*", "claude-code", "*Cache*", "Crashpad"]

[layout.drift_scan]
globs = ["*.json"]                              # file root < 1 MB, dicari UUID akun
```

Layout lain (`windows-msix-legacy`, `windows-squirrel`, `macos`) memakai struktur yang sama. Di macOS, cookie ada di `Cookies`, bukan `Network/Cookies`.

## 8. Switch engine (mode Swap)

### 8.1 Langkah

| # | Langkah | Aksi | Mengubah file Claude? | Bila gagal |
|---|---|---|---|---|
| 0 | **Preflight** | Ambil `switch.lock`; `detect()` ulang; guard manifest (versi + key wajib ada); target `Ready` dan fingerprint kunci cocok; tidak ada journal switch tertunda | Tidak | Batal |
| 1 | **Quit** | Bila instance default hidup: `quit_gracefully` → tunggu seluruh proses keluar. Timeout → tanya pengguna (tunggu / paksa / batal) | Tidak | Batal |
| 2 | **ConfirmClean** | Baca `lastQuitCleanup`: `for_update=true` → batal ("Claude sedang update"). `Cookies-journal` berisi → batal ("buka dan tutup Claude sekali lagi"). Pastikan tidak ada proses | Tidak | Batal (+ buka Claude lagi) |
| 3 | **Snapshot** | Salin artefak login live utuh ke `backups/…` + fsync | Tidak | Batal |
| 4 | **Identify** | Baca config efektif → UUID live → tentukan pemilik (§8.4) | Tidak | Batal |
| 5 | **Capture** | Tulis `vault.tmp` profil pemilik → fsync → rename jadi `vault` | Tidak (vault app saja) | Batal (vault lama utuh) |
| 6 | **Restore** | Merge key auth target ke `config.json` secara atomik; hapus key auth yang tidak ada di capture; hapus `config.json.journal`; ganti `Cookies`; hapus `Cookies-journal` | **Ya** | **Rollback** dari Snapshot |
| 7 | **Mcp** (opsional) | Merge `mcpServers` (§11) | **Ya** | **Rollback** dari Snapshot |
| 8 | **CliDefault** (opsional) | Set env `CLAUDE_CONFIG_DIR` default ke profil target (§12) | Tidak | Kembalikan nilai env lama |
| 9 | **Launch** | `detect()` ulang path exe; pastikan tidak ada proses; launch | — | **Tidak ada rollback**: maju saja, tampilkan panduan |
| 10 | **Verify** | Tunggu bukti tulisan Claude (journal/config baru dengan `bootSideSessions.accountUuid` = target), maksimal `verify_timeout_secs` | — | Timeout → status *Belum terverifikasi*; UUID beda → profil `Broken` + panduan |
| 11 | **Done** | Hapus journal switch, perbarui `last_used_at`, lepas lock | — | — |

Kalau Claude memang tidak sedang berjalan, langkah 1 dilewati. Kalau target sama dengan akun live, switch menjadi no-op (cukup pastikan Claude terbuka).

### 8.2 Diagram state

```mermaid
stateDiagram-v2
    [*] --> Preflight
    Preflight --> Quit: instance default hidup
    Preflight --> ConfirmClean: Claude tidak berjalan
    Preflight --> Aborted: guard gagal
    Quit --> ConfirmClean
    Quit --> Aborted: dibatalkan pengguna
    ConfirmClean --> Snapshot
    ConfirmClean --> Aborted: quit tidak bersih atau update
    Snapshot --> Identify
    Identify --> Capture
    Identify --> AskUser: UUID live tidak dikenal atau bentrok
    AskUser --> Capture
    AskUser --> Aborted
    Capture --> Restore
    Restore --> Mcp: policy PerProfile
    Restore --> CliDefault
    Mcp --> CliDefault
    Restore --> RolledBack: error
    Mcp --> RolledBack: error
    CliDefault --> Launch
    Launch --> Verify
    Verify --> Done
    Verify --> Unverified: timeout
    Done --> [*]
    Aborted --> [*]
    RolledBack --> [*]
    Unverified --> [*]
```

### 8.3 Diagram urutan

```mermaid
sequenceDiagram
    autonumber
    actor U as Pengguna
    participant A as mca-app
    participant E as Engine (core)
    participant H as ClaudeHost
    participant D as Data dir Claude
    participant V as Vault
    U->>A: pilih profil "Kantor"
    A->>E: switch(Kantor) di thread latar
    E->>E: Preflight (lock, detect ulang, guard)
    E->>H: quit_gracefully(instance default)
    H-->>E: Exited
    E->>D: ConfirmClean (lastQuitCleanup, Cookies-journal)
    E->>V: Snapshot live ke backups
    E->>D: Identify (UUID dari config efektif)
    E->>V: Capture ke vault pemilik UUID
    E->>D: Restore auth "Kantor" (atomik) dan hapus journal
    E->>H: launch(default)
    H-->>E: pid
    E->>D: Verify (tunggu tulisan Claude)
    E-->>A: Done
    A-->>U: notifikasi "Sekarang aktif: Kantor"
```

### 8.4 Aturan identifikasi (langkah 4)

UUID live `U` dibaca dari config efektif (§8.6).

| Kondisi | Tindakan |
|---|---|
| `U` = `account_uuid` profil P | Capture ke P |
| `U` tidak cocok dengan profil mana pun | Buat profil baru berstatus `Unsaved` ("Akun belum disimpan · 3f2a…"), capture ke sana, lalu minta pengguna memberi nama |
| `U` kosong (pengguna logout di Claude) | Tidak ada capture. Profil yang terakhir aktif ditandai `NeedsLogin` (token kemungkinan dicabut) |
| `U` = UUID target | No-op |

**Invarian:** tidak ada dua profil dengan `account_uuid` yang sama. Capture tidak pernah menulis ke profil yang `account_uuid`-nya berbeda dari `U`.

### 8.5 Invarian engine

1. **Tidak menyentuh file Claude selama instance default masih hidup.** Pengecekan proses diulang tepat sebelum setiap penulisan dan sebelum launch.
2. **Capture selalu sebelum Restore.** Token bisa dirotasi selama Claude berjalan, jadi kondisi live terbaru selalu disimpan dulu.
3. **Hanya capture terbaru yang dipulihkan.** Mengembalikan refresh token lama setelah Claude sempat berjalan berisiko dianggap *token reuse* lalu dicabut server (dibuktikan di spike S3). Ring backup dipakai untuk pemulihan bencana saja dan diberi label "mungkin perlu login ulang".
4. **Rollback hanya sebelum Launch.** Snapshot pada titik itu masih merupakan kondisi terbaru, karena Claude belum berjalan dengan login lain.
5. **Penulisan atomik.** Tulis ke file sementara di folder yang sama → `fsync` → rename → `fsync` folder. Urutan key dan key lain di `config.json` dipertahankan (`serde_json` dengan fitur `preserve_order`).
6. **Satu akun, satu tempat.** Akun yang sedang live di data dir default tidak boleh sekaligus dipasang di data dir paralel (§10).
7. **Opaque.** Nilai `oauth:*` dan isi `Cookies` tidak pernah didekripsi, di-parse, atau di-log.

### 8.6 Membaca config efektif

```text
read_effective_config(dir):
  cfg = parse(config.json)
  if exists(config.json.journal):
      header, body = split_first_line(journal)
      [h_body, h_cfg, _] = header.split(' ')
      if sha256(body) == h_body and sha256(bytes(config.json)) == h_cfg:
          return parse(body)          # journal adalah versi terbaru
      else:
          log.warn("journal tidak konsisten → pakai config.json")   # detail diuji di S1
  return cfg
```

### 8.7 Write-ahead journal & pemulihan

`state/switch-journal.jsonl` bersifat append-only. Setiap baris di-`fsync` **sebelum** aksinya dijalankan (`intent`), lalu ditandai selesai (`done`):

```json
{"switch_id":"…","to":"<profile-id>","snapshot":"backups/20261203T101500Z-…","ts":"…"}
{"step":"Snapshot","phase":"intent","ts":"…"}
{"step":"Snapshot","phase":"done","ts":"…"}
{"step":"Capture","phase":"intent","owner":"<profile-id>","ts":"…"}
…
```

Saat aplikasi atau CLI dibuka dan journal ditemukan:

| Langkah terakhir di journal | Tindakan pemulihan |
|---|---|
| Belum ada `Restore:intent` | File Claude belum disentuh → hapus `vault.tmp` sisa, hapus journal. Tawarkan untuk membuka Claude |
| `Restore:intent` tanpa `done`, atau `Mcp:intent` tanpa `done` | **Rollback**: salin Snapshot kembali ke live, hapus journal, beri tahu pengguna |
| `Restore:done` (dan `Mcp:done` bila ada) | **Maju**: lanjutkan CliDefault → Launch → Verify |
| `Launch:intent` atau lebih | **Maju**: pastikan Claude berjalan, jalankan Verify, hapus journal |

## 9. Menambah akun (mode Swap)

1. Jalankan langkah 0–5 seperti switch (akun live di-capture ke pemiliknya).
2. **Clear** (dicatat di journal): hapus key auth dari `config.json` secara atomik, hapus `config.json.journal`, `Cookies`, dan `Cookies-journal`. Ini **bukan** Sign out, jadi token akun sebelumnya tetap hidup di vault.
3. Launch Claude, lalu pengguna login di jendela Claude (kode email disarankan).
4. Engine menunggu login (`Engine::wait_for_login`, polling config efektif). Saat config efektif memuat UUID baru `U'`:
   - `U'` belum dikenal → dialog "Akun baru terdeteksi" → buat profil (nama, warna), aktif, `captured_at = None` (akan di-capture saat switch berikutnya).
   - `U'` milik profil yang ada → profil itu menjadi aktif. Vault lamanya sudah usang dan akan diganti pada capture berikutnya.
5. Kalau pengguna batal login → tawarkan "Kembali ke akun sebelumnya" (switch biasa).

## 10. Mode Launcher (folder sendiri)

Mode default sejak [ADR-0005](adr/0005-launcher-sebagai-mode-default.md). Secara internal profilnya bermode `ProfileMode::Parallel { data_dir }` (nama lama); kode ada di `mca-core/src/launcher.rs` dan `parallel.rs`.

```mermaid
flowchart LR
    subgraph DEF["Folder utama (akun utama, Swap)"]
        DD[("Claude-Data/claude_pzs8sxrjxfjjc")]
    end
    subgraph P1["Profil A (folder sendiri)"]
        D1[("instances/A")]
    end
    subgraph P2["Profil B (folder sendiri)"]
        D2[("instances/B")]
    end
    APP[mca-app] -->|"launch tanpa argumen"| DEF
    APP -->|"user-data-dir = instances/A"| P1
    APP -->|"user-data-dir = instances/B"| P2
```

- **Lokasi.** Windows: `%USERPROFILE%\.multi-account-claude\instances\<id>`. **Bukan AppData:** Claude MSIX 18 memvirtualisasi file baru yang ditulisnya di AppData ke `%LOCALAPPDATA%\Packages\Claude_pzs8sxrjxfjjc\LocalCache\Roaming`, kecuali folder yang dikecualikan di manifest paketnya (`Claude-Data`, `Claude-3p`, `Claude\logs`). macOS: `~/Library/Application Support/MultiAccountClaude/instances/<id>`.
- **Membuat profil.** Buat folder `instances/<id>`. Di Windows, **salin `Local State` dari folder utama** supaya kunci `os_crypt` identik dan login bisa dipindah antar mode tanpa dekripsi (S7). Di macOS tidak perlu karena kuncinya ada di Keychain.
- **Tidak pernah disalin:** `ant-did`, `ant-device-registry.json`, `cowork-*`, `claude-code/`, cache (sesuai `never_copy` di manifest).
- **Tambah akun** (`Engine::add_launcher_account`). Buat profil "Akun baru" (status perlu login), tutup Claude lain bila `one_at_a_time`, lalu buka Claude di folder itu. `wait_for_login_at(folder)` menunggu UUID muncul. Setelah itu `finish_launcher_login` mencatat akunnya, atau menghapus profil + folder baru bila akun itu sudah dimiliki profil lain. Batal → profil + folder dihapus. Batas waktu habis → profil tetap ada dengan status perlu login.
- **Buka profil** (`Engine::open_profile`). Version gate MSIX ≥ 3.1623.0 dan cek "satu akun satu tempat" (akun di folder ini tidak sedang live di folder utama). Bila `parallel.one_at_a_time` (default), tutup Claude lain dulu (`close_others`: folder utama + folder profil lain; instance `--user-data-dir` asing dibiarkan) lewat jalur quit yang sama dengan Swap. Lalu launch. Bila sudah berjalan, launch kedua diteruskan Claude ke jendela yang ada. Bila `cli_follows_active_profile`, folder config Claude Code profil dijadikan default terminal baru.
- **Pindah ke akun folder utama.** `close_launchers_for_swap` menutup Claude profil Launcher (bila `one_at_a_time`), lalu `switch_to`. Bila akun itu sudah live di folder utama, `switch_to` hanya membuka Claude (tanpa swap, tanpa menyentuh file).
- **Identitas.** Watcher aplikasi memanggil `sync_launcher_identities` di setiap putaran saat tidak ada operasi: login di folder → siap; logout → perlu login (akun yang tercatat tetap); akun yang sudah dimiliki profil lain → rusak.
- **Launch.** Windows MSIX: `<InstalledLocation>\app\Claude.exe --user-data-dir=<dir>` (cadangan: aktivasi AUMID dengan argumen). Squirrel: exe app. macOS: `open -n -a Claude --args --user-data-dir=<dir>`.
- **Identifikasi instance.** Main process dengan argumen `--user-data-dir` yang sama setelah path dinormalisasi (case-insensitive di Windows). Swap hanya menutup instance utama; instance Launcher ditutup hanya oleh `close_others`.
- **Konversi folder utama → folder sendiri.** Akun tidak boleh sedang live di folder utama. Restore vault profil ke `instances/<id>` dengan algoritma Restore yang sama, kosongkan vault (**pindah**, bukan salin), lalu set mode.
- **Konversi folder sendiri → folder utama.** Tutup Claude profil, capture dari `instances/<id>` ke vault, hapus artefak login di folder itu (atau seluruh folder setelah konfirmasi), lalu set `mode = Swap`.
- Konversi mensyaratkan fingerprint kunci sama. Kalau berbeda, pengguna harus login ulang.
- **Update watchdog.** Watcher polling mencatat profil yang Claude-nya berjalan. Bila semua Claude mati bersamaan **dan** versi Claude berubah:
  - Tunggu Claude utama hidup kembali (atau 30 detik).
  - Buka lagi Claude profil yang sebelumnya berjalan, sesuai `relaunch_after_update` (ask/auto/never).
- **Batasan yang ditampilkan di UI:** login sebaiknya lewat email + kode karena deep link `claude://` (login Google/SSO) diarahkan ke Claude utama; Claude yang dibuka dari Start menu selalu memakai folder utama; Cowork hanya bisa di satu Claude; server MCP diatur per folder.

## 11. MCP per profil

- `claude_desktop_config.json` memuat `mcpServers` **dan** setting lain (preferensi, setting organisasi). Aplikasi **hanya** mengelola key `mcpServers`. Key lain tidak pernah ditulis.
- Saat switch (langkah 7):
  1. Capture: `mcpServers` live disimpan ke `profiles/<keluar>/mcp.json` (bila keluar = PerProfile) atau ke `mcp-shared.json` (bila Shared). Dengan begitu, perubahan yang dibuat lewat UI Claude tidak hilang.
  2. Restore: `mcpServers` live ← `profiles/<target>/mcp.json` (PerProfile) atau `mcp-shared.json` (Shared).
  3. Tulis atomik dengan urutan key dipertahankan.
- Profil paralel memakai `claude_desktop_config.json` di data dir-nya sendiri. Editor di aplikasi menulis langsung ke file itu dan mengingatkan bahwa Claude perlu dibuka ulang.
- Editor di UI memvalidasi JSON dan skema dasar (`command` string, `args` array, `env` object) sebelum menyimpan.

## 12. Claude Code CLI

Keputusan lengkap ada di [ADR-0004](adr/0004-claude-code-cli-via-config-dir-per-profil.md).

**Default: `CLAUDE_CONFIG_DIR` per profil**
- Setiap profil bisa punya folder `~/.claude-profiles/<slug>/`. Profil "utama" boleh tetap memakai `~/.claude` (env tidak di-set).
- **Berbagi konfigurasi.** Item yang dibagi dari `~/.claude` (bisa diatur): `settings.json`, `CLAUDE.md`, `commands/`, `agents/`, `skills/`.
  - Folder memakai junction (Windows, tanpa admin) atau symlink (macOS).
  - File memakai symlink bila Developer Mode aktif. Kalau tidak, dipakai hard link, dan `mca doctor` memeriksa bahwa link masih utuh (editor yang menyimpan via rename bisa memutus hard link).
- **Login sekali per profil:** `mca exec <profil> -- claude`, lalu jalankan `/login` di dalamnya.
- `mca exec <profil> -- <perintah…>` menjalankan perintah dengan `CLAUDE_CONFIG_DIR` diset, mewarisi stdio, dan mengembalikan exit code.
- **Akun default untuk terminal baru** (`cli_follows_active_profile = true`): setiap switch Desktop juga mengubah env default (langkah 8).
  - Windows: `HKCU\Environment` + `WM_SETTINGCHANGE`. Terminal yang sudah terbuka tetap memakai nilai lama.
  - macOS: `eval "$(mca env)"` di `~/.zshrc`.
- Sesi CLI yang sedang berjalan **tidak terganggu**, dan tidak ada file kredensial yang dipakai bersama.

**Opsional: `GlobalSwap`** (untuk yang tidak mau memakai config dir terpisah)
- Swap `~/.claude/.credentials.json` (macOS: item Keychain) + key `oauthAccount` di `~/.claude.json`.
- **Hanya diizinkan bila tidak ada satu pun proses Claude Code yang berjalan**: CLI native, versi npm (`node … claude-code`), daemon, maupun yang diluncurkan oleh Desktop. Kalau ada, switch CLI ditolak dengan daftar prosesnya.
- `~/.claude.json` di-patch dengan read-modify-write + cek hash, retry hingga 3×.
- Kredensial disimpan di `cli-secret.bin`, dienkripsi `chacha20poly1305` dengan kunci dari `SecretStore`, karena di Windows file aslinya plaintext.

## 13. Ekspor & impor

- **Format `.mcaprofile`** = arsip tar yang dienkripsi `age` (passphrase, scrypt). Isinya:
  - `export.json`: versi app, OS, versi Claude, fingerprint kunci, waktu.
  - `profile.toml`, `mcp.json`.
  - `vault/` (opsional; default ikut).
- **Impor tidak menyentuh data live Claude.** Aturannya:
  - Fingerprint berbeda (mesin/user lain) → hanya metadata yang diimpor (nama, warna, MCP), status `NeedsLogin`. UI menjelaskan bahwa token terikat ke user OS.
  - `account_uuid` sudah dimiliki profil lain → tanya: ganti atau lewati.
  - `account_uuid` = UUID live → vault **tidak** diimpor, karena live selalu lebih baru (invarian 3 & 6).
- Passphrase minimal 12 karakter. Passphrase tidak disimpan.

## 14. Integrasi GPUI, tray, dan hotkey

**Struktur aplikasi**
- `AppModel` (GPUI `Entity`) menyimpan daftar profil, status live, progres switch, dan settings. State ini hidup **di luar jendela**, sehingga jendela boleh ditutup dan dibuat ulang.
- View:
  - `MainWindow`: `ProfileList` + `ProfileDetail` dengan tab Umum / MCP / Claude Code / Lanjutan.
  - `QuickSwitcher`, `SwitchProgress`, `Onboarding`, `Settings`, `Recovery`.
- Engine dijalankan lewat `cx.background_spawn`. Progres dikirim ke UI melalui channel, lalu `AppModel` di-update dan `cx.notify()` dipanggil.

**Tray & hotkey** (lihat [ADR-0003](adr/0003-integrasi-tray-hotkey-di-luar-gpui.md))

```rust
// ilustratif — API gpui-pre 0.3.x; sesuaikan setelah spike S8
fn main() {
    let (tx, rx) = async_channel::unbounded::<UiEvent>();
    gpui_platform::application()
        .with_quit_mode(QuitMode::Explicit)          // tetap hidup tanpa jendela
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            let model = cx.new(|_| AppModel::load());
            // dibuat di main thread, di dalam callback run
            let _tray = tray::install(&model, tx.clone());        // tray-icon + muda
            let _hotkeys = hotkeys::install(&model, tx.clone());  // global-hotkey
            // event handler (dipanggil di main thread) → channel → task GPUI
            cx.spawn(async move |cx| {
                while let Ok(ev) = rx.recv().await {
                    let _ = cx.update(|cx| dispatch(ev, cx));
                }
            }).detach();
            windows::open_main_or_onboarding(cx, &model);
        });
}
```

- Event tray/menu/hotkey dikirim lewat `set_event_handler`, bukan polling timer.
- Hotkey di-debounce (300 ms). Kegagalan `RegisterHotKey` (bentrok dengan aplikasi lain) ditampilkan ke pengguna, dengan opsi mengganti kombinasi.
- **Windows:** `hide()`/`activate()` milik GPUI adalah no-op. Menutup jendela memanggil `remove_window`. Klik tray atau hotkey membuat jendela baru, lalu memanggil `SetForegroundWindow` pada HWND-nya (akses handle via `raw-window-handle` diverifikasi di S8).
- **Menu tray** punya modal loop sendiri. Aksi berat tidak boleh dijalankan langsung di handler; handler hanya mengirim event.
- **macOS:** activation policy *Accessory* (tanpa ikon Dock) secara default, dengan opsi "tampilkan di Dock".

## 15. Konkurensi, lock, dan IPC

- **Single instance GUI.** Local socket `interprocess` bernama `mca-<hash(user)>`, berupa named pipe di Windows dengan DACL hanya untuk SID user saat ini, atau unix socket `0600` di macOS. Instance kedua mengirim `Show` lalu keluar.
- **Protokol IPC.** JSON lines berversi: `Show`, `Switch{profile_id}`, `Status`, `Reload`. Tidak ada perintah yang menerima path bebas.
- **CLI.** `mca switch <nama>` mengirim `Switch` lewat IPC bila app berjalan, lalu menampilkan progres yang di-stream. Kalau app tidak berjalan, engine dijalankan langsung di proses CLI.
- **`state/switch.lock`.** Dikunci dengan `std::fs::File::try_lock` (stabil sejak Rust 1.89) oleh proses yang menjalankan engine. Lock ini mencegah dua switch berjalan bersamaan dari app dan CLI.
- **Pemantauan.** Thread watcher di app menghitung ulang status (config efektif + daftar proses Claude + profil) tiap 2,5 detik dan hanya mengirim ke UI bila berubah. Dilewati selama operasi engine berjalan. Polling dipilih alih-alih `notify` karena status "aktif"/"berjalan" juga bergantung pada proses Claude; biayanya terukur ~0,07% CPU saat idle. Watcher yang sama menjalankan `UpdateWatchdog` dan `sync_launcher_identities` untuk profil Launcher (§10).

## 16. Error handling & logging

- `mca-core` memakai `thiserror`: `GuardError`, `HostError`, `VaultError`, `EngineError { step, source }`. Binary memakai `anyhow` dengan konteks. Pesan untuk pengguna dipetakan dari jenis error ke kunci teks (i18n).
- `tracing` dengan span per switch (`switch_id`). Yang dicatat: langkah, durasi, nama file, ukuran, SHA-256 terpotong. Nilai token tidak pernah dicatat.
- Tipe `Secret<T>` (crate `secrecy` + `zeroize`) membungkus nilai sensitif. `Debug`/`Display`-nya mencetak `[redacted]`.
- Log berputar harian (`tracing-appender`) dan disimpan 7 hari.

## 17. Doctor, compatibility guard, drift detector

- **Compatibility guard** (Preflight): versi Claude berada di rentang `claude_version` layout, `config.json` bisa di-parse, `identity_key` ada, dan file wajib ada. Kalau gagal, switch ditolak dengan pesan yang menyebut versi dan arahan menjalankan `mca doctor`.
- **Drift detector** (setelah Capture): cari UUID akun keluar di file sesuai `drift_scan.globs` yang tidak tercantum di manifest dan tidak termasuk `never_copy`. Temuan baru → banner peringatan + entri di `mca doctor`.
- **`mca doctor [--json]`** melaporkan:
  - Instalasi yang ditemukan, data dir terpilih beserta alasannya, versi vs manifest.
  - Status journal (hash cocok/tidak), ukuran `Cookies-journal`, UUID live (terpotong).
  - Status dan fingerprint setiap profil, instance yang berjalan, jumlah proses Claude Code, kesehatan link CLI, hasil drift scan.

  Outputnya aman dibagikan: tanpa secret, UUID dipotong, dan nama user di path diganti `~`.
