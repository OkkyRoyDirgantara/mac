//! `mca` — the headless Multi Account Claude CLI.
//!
//! If the GUI app is running, `mca switch` forwards the command over IPC so that there
//! is only one engine. Otherwise the engine runs directly in this process.

use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand, ValueEnum};
use mca_core::cli::{self as cc, Shell};
use mca_core::engine::{
    Engine, LiveStatus, Observer, QuitDecision, RecoveryOutcome, Step, VerifyOutcome,
};
use mca_core::export::{self, ConflictPolicy};
use mca_core::ipc::{Request, Response};
use mca_core::launcher::LauncherLogin;
use mca_core::manifest::AuthManifest;
use mca_core::model::{AccountUuid, CliLink, McpPolicy, ProfileColor, ProfileId, ProfileMode};
use mca_core::paths::AppPaths;
use mca_core::settings::{AccountMode, Settings};
use mca_core::store::ProfileStore;
use mca_core::{Profile, mcp};

#[derive(Parser)]
#[command(
    name = "mca",
    version,
    about = "Multi Account Claude — quickly switch Claude Desktop & Claude Code accounts"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List profiles
    List {
        #[arg(long)]
        json: bool,
    },
    /// Active account and Claude's state
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Save the account currently logged in to Claude as a profile (onboarding)
    Save {
        name: String,
        #[arg(long)]
        color: Option<String>,
    },
    /// Open / switch to a profile (name, list number, or id prefix). Own-folder profiles
    /// are opened with their folder; main-folder profiles get a login swap.
    Switch {
        profile: String,
        /// Force-close Claude if it does not close within the time limit
        #[arg(long)]
        force_kill: bool,
        /// Run the engine in this process even if the GUI app is running
        #[arg(long)]
        direct: bool,
    },
    /// Add an account. Default (Launcher): a new Claude folder, then log in in that window.
    /// `--mode swap`: save the active account, clear the login (not Sign out), wait for a new login
    Add {
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        color: Option<String>,
        /// Override `new_account_mode` in settings.toml
        #[arg(long, value_enum)]
        mode: Option<ModeArg>,
        /// Time limit for waiting for a login (seconds)
        #[arg(long, default_value_t = 600)]
        timeout: u64,
    },
    /// Rename a profile
    Rename { profile: String, name: String },
    /// Change profile attributes
    Set {
        profile: String,
        #[arg(long)]
        color: Option<String>,
        #[arg(long)]
        email: Option<String>,
        #[arg(long, value_enum)]
        mcp: Option<McpArg>,
        /// Direct hotkey for the profile, e.g. "ctrl-alt-2" (empty to remove)
        #[arg(long)]
        hotkey: Option<String>,
        /// Move to position N (1-based)
        #[arg(long)]
        position: Option<usize>,
    },
    /// Delete a profile along with its saved login
    Delete {
        profile: String,
        #[arg(long)]
        yes: bool,
    },
    /// Run a command with the profile's Claude Code account (CLAUDE_CONFIG_DIR)
    Exec {
        profile: String,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        command: Vec<String>,
    },
    /// Print an env script for the shell, e.g. `eval "$(mca env)"`
    Env {
        /// Profile; empty = the default account for new terminals
        profile: Option<String>,
        #[arg(long)]
        shell: Option<String>,
    },
    /// Per-profile Claude Code account
    #[command(subcommand)]
    Code(CodeCmd),
    /// Per-profile MCP servers
    #[command(subcommand)]
    Mcp(McpCmd),
    /// Profiles with their own Claude folder (Launcher mode; formerly "parallel")
    #[command(subcommand, alias = "parallel")]
    Launcher(ParallelCmd),
    /// Export an encrypted profile (.mcaprofile). Passphrase from a prompt or env MCA_PASSPHRASE
    Export {
        profile: String,
        #[arg(short, long)]
        output: PathBuf,
        /// Metadata only (name, color, MCP), without the login
        #[arg(long)]
        no_vault: bool,
    },
    /// Import a profile from a .mcaprofile file
    Import {
        file: PathBuf,
        /// Replace a profile that already has the same account
        #[arg(long)]
        replace: bool,
    },
    /// Diagnostics (safe to share: no secrets)
    Doctor {
        #[arg(long)]
        json: bool,
    },
    /// Recover an interrupted switch
    Recover,
    /// List pre-switch backups
    Backups,
    /// App folder locations
    Paths,
}

#[derive(Subcommand)]
enum CodeCmd {
    /// Create a Claude Code config folder for the profile and share items from ~/.claude
    Setup {
        profile: String,
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Detach the profile from its own config folder (back to ~/.claude)
    Unlink { profile: String },
    /// Swap the global ~/.claude credentials on switch (only when no Claude Code session runs)
    GlobalSwap { profile: String },
    /// Check the links of shared items
    Check { profile: String },
}

#[derive(Subcommand)]
enum McpCmd {
    /// Show the profile's mcpServers
    Show { profile: String },
    /// Set mcpServers from a JSON file (object of name → server)
    Set { profile: String, file: PathBuf },
}

#[derive(Subcommand)]
enum ParallelCmd {
    /// Move a main-folder profile to its own folder (the login is moved, not copied)
    Enable { profile: String },
    /// Move a profile back to the main folder (Swap)
    Disable {
        profile: String,
        #[arg(long)]
        remove_dir: bool,
    },
    /// Create an empty own-folder profile and open it (log in in the new window)
    New { name: String },
    /// Open the profile's Claude (same as `mca switch`)
    Launch { profile: String },
    /// Close the profile's Claude
    Quit { profile: String },
}

#[derive(Clone, Copy, ValueEnum)]
enum ModeArg {
    Launcher,
    Swap,
}

#[derive(Clone, Copy, ValueEnum)]
enum McpArg {
    Shared,
    PerProfile,
}

struct Ctx {
    paths: AppPaths,
    settings: Settings,
    manifest: AuthManifest,
    sys: mca_platform::System,
}

impl Ctx {
    fn load() -> Result<Self> {
        let paths = mca_platform::paths::app_paths();
        paths
            .ensure()
            .with_context(|| format!("membuat {}", paths.root.display()))?;
        let settings = Settings::load(&paths.settings()).map_err(|e| anyhow!(e))?;
        let manifest = AuthManifest::load(&paths.manifest_override())?;
        Ok(Ctx {
            paths,
            settings,
            manifest,
            sys: mca_platform::system(),
        })
    }

    fn engine(&self) -> Engine<'_> {
        let mut e = Engine::new(
            &self.paths,
            &self.settings,
            &self.manifest,
            &*self.sys.host,
            &*self.sys.keys,
        );
        e.cli = Some(&*self.sys.cli);
        e.secrets = Some(&*self.sys.secrets);
        e
    }

    fn store(&self) -> Result<ProfileStore> {
        Ok(ProfileStore::load(&self.paths)?)
    }
}

/// Same rule as the GUI: the profile's Claude is running; if no Claude is running,
/// the account in the main folder counts as active.
fn is_active(s: &LiveStatus, id: ProfileId) -> bool {
    if s.parallel_running.contains(&id) {
        return true;
    }
    let any = s.running || !s.parallel_running.is_empty();
    s.active_profile == Some(id) && (s.running || !any)
}

/// Profile name from the argument, a prompt (terminal), or `fallback`.
fn ask_name(given: Option<String>, uuid: &AccountUuid, fallback: String) -> Result<String> {
    if let Some(n) = given {
        return Ok(n);
    }
    if !std::io::stdin().is_terminal() {
        return Ok(fallback);
    }
    eprint!("Akun baru terdeteksi ({}). Nama profil: ", uuid.short());
    let _ = std::io::stderr().flush();
    let mut l = String::new();
    std::io::stdin().lock().read_line(&mut l)?;
    let l = l.trim().to_string();
    Ok(if l.is_empty() { fallback } else { l })
}

/// `mca add` in Launcher mode: a new Claude folder, with the login done in that window.
fn add_launcher(
    engine: &Engine<'_>,
    ctx: &Ctx,
    name: Option<String>,
    color: Option<ProfileColor>,
    timeout: u64,
) -> Result<ExitCode> {
    let mut store = ctx.store()?;
    let obs = CliObserver { force_kill: false };
    let id = engine.add_launcher_account(&mut store, &obs)?;
    let dir = store
        .require(id)?
        .parallel_dir()
        .cloned()
        .ok_or_else(|| anyhow!("folder profil baru tidak tercatat"))?;
    println!(
        "Claude dibuka dengan folder baru. Login di jendela itu lewat email + kode \
         (login Google bisa kembali ke Claude utama)."
    );
    let cancel = AtomicBool::new(false);
    let Some(_) = engine.wait_for_login_at(&dir, None, Duration::from_secs(timeout), &cancel)?
    else {
        let p = store.require(id)?;
        println!("Belum ada login dalam {timeout} detik.");
        println!(
            "Profil \"{}\" tetap ada (perlu login). Buka lagi: mca switch \"{}\" · hapus: mca delete \"{}\"",
            p.name, p.name, p.name
        );
        return Ok(ExitCode::from(3));
    };
    match engine.finish_launcher_login(&mut store, id, &obs)? {
        LauncherLogin::Saved(uuid) => {
            let current = store.require(id)?.name.clone();
            let name = ask_name(name, &uuid, current)?;
            store.update(id, |p| {
                p.name = name.trim().to_string();
                if let Some(c) = color {
                    p.color = c;
                }
            })?;
            println!(
                "Profil \"{}\" ditambahkan (folder sendiri).",
                store.require(id)?.name
            );
            Ok(ExitCode::SUCCESS)
        }
        LauncherLogin::Duplicate { existing } => {
            println!("Akun itu sudah tersimpan sebagai \"{existing}\"; folder baru dihapus.");
            Ok(ExitCode::from(4))
        }
    }
}

/// `mca add --mode swap`: save the active account, clear the login in the main folder, wait for
/// a new login.
fn add_swap(
    engine: &Engine<'_>,
    ctx: &Ctx,
    name: Option<String>,
    color: Option<ProfileColor>,
    timeout: u64,
) -> Result<ExitCode> {
    let mut store = ctx.store()?;
    eprintln!("Menambah akun. Login yang sekarang disimpan dulu (tidak Sign out).");
    let out = engine.add_account(&mut store, &CliObserver { force_kill: false })?;
    println!(
        "Claude dibuka tanpa login. Login dengan akun baru di jendela Claude (disarankan lewat kode email)."
    );
    let cancel = AtomicBool::new(false);
    match engine.wait_for_login(
        out.previous_uuid.as_ref(),
        Duration::from_secs(timeout),
        &cancel,
    )? {
        Some(uuid) => {
            let fallback = format!("Akun {}", &uuid.as_str()[..4]);
            let name = ask_name(name, &uuid, fallback)?;
            let id = engine.register_login(&mut store, uuid, &name, color)?;
            println!(
                "Profil \"{}\" ditambahkan dan aktif.",
                store.require(id)?.name
            );
            Ok(ExitCode::SUCCESS)
        }
        None => {
            println!("Belum ada login dalam {timeout} detik.");
            if let Some(prev) = out.previous.and_then(|id| store.get(id).cloned()) {
                println!(
                    "Kembali ke akun sebelumnya dengan: mca switch \"{}\"",
                    prev.name
                );
            }
            Ok(ExitCode::from(3))
        }
    }
}

fn find(store: &ProfileStore, q: &str) -> Result<Profile> {
    store.find(q).cloned().ok_or_else(|| {
        let names: Vec<_> = store.list().iter().map(|p| p.name.as_str()).collect();
        anyhow!(
            "profil \"{q}\" tidak ditemukan. Profil: {}",
            if names.is_empty() {
                "(belum ada)".into()
            } else {
                names.join(", ")
            }
        )
    })
}

fn parse_color(s: Option<&str>) -> Result<Option<ProfileColor>> {
    s.map(|c| ProfileColor::parse(c).ok_or_else(|| anyhow!("warna tidak dikenal: {c}")))
        .transpose()
}

/// Progress to stderr; the quit-timeout decision via a prompt.
struct CliObserver {
    force_kill: bool,
}

impl Observer for CliObserver {
    fn step(&self, step: Step, detail: &str) {
        eprintln!(
            "  · {}{}",
            step.label(),
            if detail.is_empty() {
                String::new()
            } else {
                format!(" — {detail}")
            }
        );
    }
    fn warn(&self, msg: &str) {
        eprintln!("  ! {msg}");
    }
    fn quit_timed_out(&self) -> QuitDecision {
        if self.force_kill {
            return QuitDecision::ForceKill;
        }
        if !std::io::stdin().is_terminal() {
            return QuitDecision::Cancel;
        }
        eprint!("Claude belum menutup. [t]unggu / [p]aksa tutup / [b]atal? ");
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        let _ = std::io::stdin().lock().read_line(&mut line);
        match line.trim().to_lowercase().as_str() {
            "t" | "tunggu" => QuitDecision::Wait,
            "p" | "paksa" => QuitDecision::ForceKill,
            _ => QuitDecision::Cancel,
        }
    }
}

fn verify_text(v: &VerifyOutcome) -> &'static str {
    match v {
        VerifyOutcome::Verified => "terverifikasi",
        VerifyOutcome::Unverified => {
            "belum terverifikasi (Claude belum menulis bukti dalam batas waktu)"
        }
        VerifyOutcome::Mismatch(_) => "GAGAL: Claude memuat akun lain",
        VerifyOutcome::LoggedOut => "Claude meminta login ulang",
        VerifyOutcome::Skipped => "Claude tidak dibuka",
    }
}

fn passphrase(confirm: bool) -> Result<String> {
    if let Ok(p) = std::env::var("MCA_PASSPHRASE") {
        return Ok(p);
    }
    let p = rpassword::prompt_password("Passphrase: ")?;
    if confirm {
        let q = rpassword::prompt_password("Ulangi passphrase: ")?;
        if p != q {
            bail!("passphrase tidak sama");
        }
    }
    Ok(p)
}

fn init_logging(paths: &AppPaths) -> Option<tracing_appender::non_blocking::WorkerGuard> {
    use tracing_subscriber::prelude::*;
    let filter =
        tracing_subscriber::EnvFilter::try_from_env("MCA_LOG").unwrap_or_else(|_| "warn".into());
    let file = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("mca")
        .filename_suffix("log")
        .max_log_files(7)
        .build(paths.logs_dir())
        .ok();
    let (file_layer, guard) = match file {
        Some(f) => {
            let (nb, guard) = tracing_appender::non_blocking(f);
            (
                Some(
                    tracing_subscriber::fmt::layer()
                        .with_ansi(false)
                        .with_writer(nb)
                        .with_filter(tracing_subscriber::EnvFilter::new("info")),
                ),
                Some(guard),
            )
        }
        None => (None, None),
    };
    let _ = tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_target(false)
                .with_filter(filter),
        )
        .with(file_layer)
        .try_init();
    guard
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("galat: {e:#}");
            ExitCode::from(1)
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    let ctx = Ctx::load()?;
    let _log = init_logging(&ctx.paths);
    let engine = ctx.engine();
    match cli.cmd {
        Cmd::List { json } => {
            let store = ctx.store()?;
            let status = engine.status(&store);
            if json {
                let v: Vec<_> = store
                    .list()
                    .iter()
                    .map(|p| {
                        serde_json::json!({
                            "id": p.id, "name": p.name, "color": p.color, "status": p.status.label(),
                            "mode": if p.is_parallel() { "launcher" } else { "swap" },
                            "account": p.account_uuid.as_ref().map(|u| u.short()),
                            "active": is_active(&status, p.id),
                            "running_parallel": status.parallel_running.contains(&p.id),
                            "last_used_at": p.last_used_at,
                        })
                    })
                    .collect();
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else if store.list().is_empty() {
                println!(
                    "Belum ada profil. Login di Claude Desktop lalu jalankan `mca save <nama>`, \
                     kemudian `mca add` untuk akun berikutnya."
                );
            } else {
                for (i, p) in store.list().iter().enumerate() {
                    let active = is_active(&status, p.id);
                    println!(
                        "{} {:>2}. {:<28} {:<14} {:<15} {}",
                        if active { "●" } else { "○" },
                        i + 1,
                        p.display_name(),
                        p.status.label(),
                        if p.is_parallel() {
                            "folder sendiri"
                        } else {
                            "folder utama"
                        },
                        p.account_uuid
                            .as_ref()
                            .map(|u| u.short())
                            .unwrap_or_default()
                    );
                }
            }
        }
        Cmd::Status { json } => {
            let store = ctx.store()?;
            let s = engine.status(&store);
            let active = s
                .active_profile
                .and_then(|id| store.get(id))
                .map(|p| p.name.clone());
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "active_profile": active, "live_account": s.live_uuid.as_ref().map(|u| u.short()),
                        "claude_running": s.running, "install": s.install.as_ref().map(|i| i.kind.label()),
                        "version": s.install.as_ref().and_then(|i| i.version.clone()),
                        "guard": s.guard_error, "pending_recovery": s.pending_recovery,
                    }))?
                );
            } else {
                println!(
                    "Aktif        : {}",
                    active.unwrap_or_else(|| match &s.live_uuid {
                        Some(u) => format!("akun belum disimpan ({})", u.short()),
                        None => "— (Claude belum login)".into(),
                    })
                );
                println!(
                    "Claude       : {}",
                    match &s.install {
                        Some(i) => format!(
                            "{} {} · {}",
                            i.kind.label(),
                            i.version.clone().unwrap_or_default(),
                            if s.running { "berjalan" } else { "tertutup" }
                        ),
                        None => "tidak ditemukan".into(),
                    }
                );
                if let Some(g) = s.guard_error {
                    println!("Peringatan   : {g}");
                }
                if s.pending_recovery {
                    println!("Ada switch yang terputus: jalankan `mca recover`.");
                }
            }
        }
        Cmd::Save { name, color } => {
            let mut store = ctx.store()?;
            let id = engine.adopt_live(&mut store, &name, parse_color(color.as_deref())?)?;
            let p = store.require(id)?;
            println!(
                "Tersimpan: {} ({}){}",
                p.name,
                p.account_uuid
                    .as_ref()
                    .map(|u| u.short())
                    .unwrap_or_default(),
                if store.has_vault(id) {
                    ""
                } else {
                    " — login akan disimpan saat switch berikutnya"
                }
            );
            let _ = mca_platform::ipc::send(Request::Reload, |_| {});
        }
        Cmd::Switch {
            profile,
            force_kill,
            direct,
        } => {
            let mut store = ctx.store()?;
            let p = find(&store, &profile)?;
            if !direct {
                let mut failed = None;
                let routed =
                    mca_platform::ipc::send(Request::Switch { profile_id: p.id }, |r| match r {
                        Response::Progress { step } => eprintln!("  · {step}"),
                        Response::Warning { message } => eprintln!("  ! {message}"),
                        Response::Done { message } => println!("{message}"),
                        Response::Error { message } => failed = Some(message),
                        _ => {}
                    });
                if let Ok(Some(())) = routed {
                    return match failed {
                        Some(m) => Err(anyhow!(m)),
                        None => Ok(ExitCode::SUCCESS),
                    };
                }
            }
            let obs = CliObserver { force_kill };
            if p.is_parallel() {
                eprintln!("Membuka \"{}\"…", p.name);
                let out = engine.open_profile(&mut store, p.id, &obs)?;
                for w in &out.warnings {
                    eprintln!("  ! {w}");
                }
                println!(
                    "\"{}\" {}{}",
                    p.name,
                    if out.already_running {
                        "dibawa ke depan."
                    } else {
                        "dibuka."
                    },
                    if out.closed > 0 {
                        format!(" {} Claude lain ditutup.", out.closed)
                    } else {
                        String::new()
                    }
                );
                let _ = mca_platform::ipc::send(Request::Reload, |_| {});
                return Ok(ExitCode::SUCCESS);
            }
            eprintln!("Pindah ke \"{}\"…", p.name);
            let closed = engine.close_launchers_for_swap(&store, &obs)?;
            if closed > 0 {
                eprintln!("  · {closed} Claude lain ditutup");
            }
            let out = engine.switch_to(&mut store, p.id, &obs)?;
            for w in &out.warnings {
                eprintln!("  ! {w}");
            }
            if out.noop {
                println!("\"{}\" sudah aktif.", p.name);
            } else {
                println!("Sekarang aktif: {} — {}", p.name, verify_text(&out.verify));
            }
            let _ = mca_platform::ipc::send(Request::Reload, |_| {});
            if matches!(out.verify, VerifyOutcome::Mismatch(_)) {
                return Ok(ExitCode::from(2));
            }
        }
        Cmd::Add {
            name,
            color,
            mode,
            timeout,
        } => {
            let mode = match mode {
                Some(ModeArg::Launcher) => AccountMode::Launcher,
                Some(ModeArg::Swap) => AccountMode::Swap,
                None => ctx.settings.new_account_mode,
            };
            let color = parse_color(color.as_deref())?;
            let code = match mode {
                AccountMode::Launcher => add_launcher(&engine, &ctx, name, color, timeout)?,
                AccountMode::Swap => add_swap(&engine, &ctx, name, color, timeout)?,
            };
            let _ = mca_platform::ipc::send(Request::Reload, |_| {});
            if code != ExitCode::SUCCESS {
                return Ok(code);
            }
        }
        Cmd::Rename { profile, name } => {
            let mut store = ctx.store()?;
            let p = find(&store, &profile)?;
            store.update(p.id, |x| {
                x.name = name.trim().to_string();
                if x.status == mca_core::ProfileStatus::Unsaved {
                    x.status = mca_core::ProfileStatus::Ready;
                }
            })?;
            println!("\"{}\" → \"{}\"", p.name, name.trim());
            let _ = mca_platform::ipc::send(Request::Reload, |_| {});
        }
        Cmd::Set {
            profile,
            color,
            email,
            mcp: mcp_policy,
            hotkey,
            position,
        } => {
            let mut store = ctx.store()?;
            let p = find(&store, &profile)?;
            let color = parse_color(color.as_deref())?;
            store.update(p.id, |x| {
                if let Some(c) = color {
                    x.color = c;
                }
                if let Some(e) = &email {
                    x.email_hint = (!e.trim().is_empty()).then(|| e.trim().to_string());
                }
                if let Some(m) = mcp_policy {
                    x.mcp = match m {
                        McpArg::Shared => McpPolicy::Shared,
                        McpArg::PerProfile => McpPolicy::PerProfile,
                    };
                }
                if let Some(h) = &hotkey {
                    x.hotkey = (!h.trim().is_empty()).then(|| h.trim().to_lowercase());
                }
            })?;
            if let Some(pos) = position {
                store.move_to(p.id, pos.saturating_sub(1))?;
            }
            println!("Profil \"{}\" diperbarui.", p.name);
            let _ = mca_platform::ipc::send(Request::Reload, |_| {});
        }
        Cmd::Delete { profile, yes } => {
            let mut store = ctx.store()?;
            let p = find(&store, &profile)?;
            let s = engine.status(&store);
            if s.active_profile == Some(p.id) {
                bail!(
                    "\"{}\" sedang aktif di Claude. Switch ke profil lain dulu",
                    p.name
                );
            }
            if s.parallel_running.contains(&p.id) {
                bail!("instance paralel \"{}\" masih berjalan", p.name);
            }
            if !yes {
                eprint!(
                    "Hapus \"{}\" beserta login tersimpannya? Ketik 'ya': ",
                    p.name
                );
                let _ = std::io::stderr().flush();
                let mut l = String::new();
                std::io::stdin().lock().read_line(&mut l)?;
                if l.trim() != "ya" {
                    bail!("dibatalkan");
                }
            }
            if let Some(dir) = p.parallel_dir() {
                mca_core::fsutil::remove_dir_if_exists(dir)?;
            }
            store.delete(p.id)?;
            println!(
                "Profil \"{}\" dihapus. (Akun tidak di-Sign out; token lama tetap berlaku di server.)",
                p.name
            );
            let _ = mca_platform::ipc::send(Request::Reload, |_| {});
        }
        Cmd::Exec { profile, command } => {
            let store = ctx.store()?;
            let p = find(&store, &profile)?;
            let (prog, args) = command
                .split_first()
                .ok_or_else(|| anyhow!("perintah kosong"))?;
            let mut cmd = std::process::Command::new(prog);
            cmd.args(args);
            match cc::exec_env(&p) {
                Some((k, v)) => {
                    cmd.env(k, v);
                }
                None => {
                    cmd.env_remove(cc::ENV_VAR);
                }
            }
            let status = cmd
                .status()
                .with_context(|| format!("menjalankan {prog}"))?;
            return Ok(ExitCode::from(
                status.code().unwrap_or(1).clamp(0, 255) as u8
            ));
        }
        Cmd::Env { profile, shell } => {
            let shell = match shell {
                Some(s) => Shell::parse(&s).ok_or_else(|| anyhow!("shell tidak dikenal: {s}"))?,
                None => Shell::default_for_platform(),
            };
            let dir = match profile {
                Some(q) => {
                    let store = ctx.store()?;
                    cc::exec_env(&find(&store, &q)?).map(|(_, d)| d)
                }
                None => ctx.sys.cli.default_config_dir()?,
            };
            print!("{}", cc::env_script(shell, dir.as_deref()));
        }
        Cmd::Code(sub) => code_cmd(&ctx, &engine, sub)?,
        Cmd::Mcp(sub) => {
            let mut store = ctx.store()?;
            match sub {
                McpCmd::Show { profile } => {
                    let p = find(&store, &profile)?;
                    let servers =
                        mcp::read_store(&mcp::store_path(&ctx.paths, &p))?.unwrap_or_default();
                    println!(
                        "Policy: {}",
                        if p.mcp == McpPolicy::PerProfile {
                            "per profil"
                        } else {
                            "bersama"
                        }
                    );
                    println!("{}", serde_json::to_string_pretty(&servers)?);
                }
                McpCmd::Set { profile, file } => {
                    let p = find(&store, &profile)?;
                    let text = std::fs::read_to_string(&file)?;
                    let servers =
                        mcp::parse_editor_text(&text).map_err(|e| anyhow!(e.join("\n")))?;
                    if p.mcp == McpPolicy::Shared {
                        store.update(p.id, |x| x.mcp = McpPolicy::PerProfile)?;
                    }
                    mcp::write_store(&ctx.paths.profile_mcp(p.id), &servers)?;
                    // Active / parallel profile: also write to the live data dir (Claude must be
                    // reopened).
                    let s = engine.status(&store);
                    if let Some(dir) = p.parallel_dir() {
                        mcp::write_live(dir, &servers)?;
                        println!("Disimpan. Buka ulang instance paralel agar berlaku.");
                    } else if s.active_profile == Some(p.id)
                        && let Some(d) = s.data_dir
                    {
                        mcp::write_live(&d, &servers)?;
                        println!("Disimpan ke Claude aktif. Buka ulang Claude agar berlaku.");
                    } else {
                        println!("Disimpan; berlaku saat switch ke \"{}\".", p.name);
                    }
                }
            }
        }
        Cmd::Launcher(sub) => {
            let mut store = ctx.store()?;
            match sub {
                ParallelCmd::Enable { profile } => {
                    let p = find(&store, &profile)?;
                    engine.convert_to_parallel(&mut store, p.id)?;
                    println!(
                        "\"{}\" sekarang memakai folder Claude sendiri. Buka dengan: mca switch \"{}\"",
                        p.name, p.name
                    );
                    println!(
                        "Catatan: Cowork hanya bisa di satu Claude; server MCP diatur per folder."
                    );
                }
                ParallelCmd::Disable {
                    profile,
                    remove_dir,
                } => {
                    let p = find(&store, &profile)?;
                    engine.convert_to_swap(&mut store, p.id, remove_dir)?;
                    println!("\"{}\" kembali ke folder utama (Swap).", p.name);
                }
                ParallelCmd::New { name } => {
                    let id = engine.create_parallel_profile(&mut store, &name)?;
                    engine.open_profile(&mut store, id, &CliObserver { force_kill: false })?;
                    println!(
                        "Claude dibuka dengan folder baru. Login di jendela itu (email + kode), lalu jalankan `mca list`."
                    );
                }
                ParallelCmd::Launch { profile } => {
                    let p = find(&store, &profile)?;
                    engine.open_profile(&mut store, p.id, &CliObserver { force_kill: false })?;
                    println!("Claude \"{}\" dibuka.", p.name);
                }
                ParallelCmd::Quit { profile } => {
                    let p = find(&store, &profile)?;
                    engine.quit_parallel(&store, p.id)?;
                    engine.refresh_parallel_identity(&mut store, p.id)?;
                    println!("Claude \"{}\" ditutup.", p.name);
                }
            }
            let _ = mca_platform::ipc::send(Request::Reload, |_| {});
        }
        Cmd::Export {
            profile,
            output,
            no_vault,
        } => {
            let store = ctx.store()?;
            let p = find(&store, &profile)?;
            let pass = passphrase(true)?;
            let s = engine.status(&store);
            let mut out = output;
            if out.extension().is_none() {
                out.set_extension(export::EXTENSION);
            }
            export::export_profile(
                &ctx.paths,
                &p,
                &pass,
                !no_vault,
                s.install.and_then(|i| i.version),
                s.fingerprint,
                &out,
            )?;
            println!("Diekspor ke {}.", out.display());
            println!(
                "Login di dalamnya hanya berlaku untuk user ini di komputer ini; di tempat lain hanya metadata yang terpakai."
            );
        }
        Cmd::Import { file, replace } => {
            let mut store = ctx.store()?;
            let pass = passphrase(false)?;
            let bundle = export::read_bundle(&file, &pass)?;
            let s = engine.status(&store);
            let rep = export::import_bundle(
                &mut store,
                bundle,
                s.fingerprint.as_ref(),
                s.live_uuid.as_ref(),
                if replace {
                    ConflictPolicy::Replace
                } else {
                    ConflictPolicy::Skip
                },
            )?;
            println!(
                "{}: {}{}",
                rep.name,
                if rep.profile_id.is_some() {
                    "diimpor"
                } else {
                    "dilewati"
                },
                if rep.vault_imported {
                    " (dengan login)"
                } else {
                    ""
                }
            );
            for n in rep.notes {
                println!("  · {n}");
            }
            let _ = mca_platform::ipc::send(Request::Reload, |_| {});
        }
        Cmd::Doctor { json } => {
            let store = ctx.store()?;
            let home = ctx.sys.cli.home();
            let r = mca_core::doctor::run(&engine, &store, Some(&home));
            if json {
                println!("{}", serde_json::to_string_pretty(&r)?);
            } else {
                print!("{r}");
            }
        }
        Cmd::Recover => {
            let mut store = ctx.store()?;
            let out = engine.recover(&mut store, &CliObserver { force_kill: false })?;
            println!(
                "{}",
                match out {
                    RecoveryOutcome::Nothing => "Tidak ada switch yang terputus.".to_string(),
                    RecoveryOutcome::Discarded =>
                        "Switch terputus sebelum file Claude diubah; dibersihkan.".into(),
                    RecoveryOutcome::RolledBack =>
                        "File Claude dikembalikan ke kondisi sebelum switch.".into(),
                    RecoveryOutcome::Completed(v) =>
                        format!("Switch diselesaikan — {}", verify_text(&v)),
                }
            );
        }
        Cmd::Backups => {
            for (path, meta) in mca_core::backup::list(&ctx.paths.backups_dir()) {
                println!(
                    "{}  {}  akun {}  ({})",
                    meta.created_at.format("%Y-%m-%d %H:%M:%S UTC"),
                    path.file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    meta.live_account.unwrap_or_else(|| "—".into()),
                    meta.layout_id
                );
            }
            println!(
                "Cadangan dipakai untuk pemulihan bencana; token di dalamnya mungkin sudah tidak berlaku."
            );
        }
        Cmd::Paths => {
            println!("App          : {}", ctx.paths.root.display());
            println!("Settings     : {}", ctx.paths.settings().display());
            println!("Profil       : {}", ctx.paths.profiles_dir().display());
            println!("Folder Claude: {}", ctx.paths.instances_root.display());
            println!("Log          : {}", ctx.paths.logs_dir().display());
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn code_cmd(ctx: &Ctx, engine: &Engine, sub: CodeCmd) -> Result<()> {
    let mut store = ctx.store()?;
    let home = ctx.sys.cli.home();
    match sub {
        CodeCmd::Setup { profile, dir } => {
            let p = find(&store, &profile)?;
            let dir = dir.unwrap_or_else(|| cc::suggested_dir(&ctx.settings, &home, &p));
            let report =
                cc::setup_config_dir(&ctx.settings, &*ctx.sys.cli, &dir).map_err(|e| anyhow!(e))?;
            store.update(p.id, |x| x.cli = CliLink::ConfigDir { dir: dir.clone() })?;
            println!("Folder Claude Code \"{}\": {}", p.name, dir.display());
            for r in report {
                println!(
                    "  · {:<14} {}{}",
                    r.item,
                    r.note,
                    r.kind.map(|k| format!(" ({k:?})")).unwrap_or_default()
                );
            }
            println!(
                "Login sekali: mca exec \"{}\" -- claude   lalu jalankan /login",
                p.name
            );
            if ctx.settings.cli_follows_active_profile
                && engine.status(&store).active_profile == Some(p.id)
            {
                ctx.sys.cli.set_default_config_dir(Some(&dir))?;
                println!("Terminal baru sekarang memakai profil ini.");
            }
        }
        CodeCmd::Unlink { profile } => {
            let p = find(&store, &profile)?;
            store.update(p.id, |x| x.cli = CliLink::None)?;
            if engine.status(&store).active_profile == Some(p.id) {
                ctx.sys.cli.set_default_config_dir(None)?;
            }
            println!(
                "\"{}\" memakai ~/.claude lagi. Folder lama tidak dihapus.",
                p.name
            );
        }
        CodeCmd::GlobalSwap { profile } => {
            let p = find(&store, &profile)?;
            store.update(p.id, |x| x.cli = CliLink::GlobalSwap)?;
            println!(
                "\"{}\" memakai swap kredensial global. Swap hanya dijalankan bila tidak ada sesi Claude Code.",
                p.name
            );
        }
        CodeCmd::Check { profile } => {
            let p = find(&store, &profile)?;
            match &p.cli {
                CliLink::ConfigDir { dir } => {
                    for l in cc::check_links(&ctx.settings, &home, dir) {
                        println!(
                            "  {} {:<14} {}",
                            if l.ok { "✓" } else { "✗" },
                            l.item,
                            l.note
                        );
                    }
                }
                other => println!("Profil tidak memakai folder sendiri ({other:?})."),
            }
        }
    }
    let _ = mca_platform::ipc::send(Request::Reload, |_| {});
    Ok(())
}

#[allow(dead_code)]
fn _assert_types(_: ProfileId, _: ProfileMode) {}
