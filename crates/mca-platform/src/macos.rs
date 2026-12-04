//! macOS implementation (see `docs/03-architecture.md` §4).
//!
//! Status: compiles for the macOS target, but not yet tested on a real Mac
//! (spikes S2/S6/S8). The bundle id and Keychain item names are verified during the spikes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use mca_core::HostError;
use mca_core::fsutil;
use mca_core::host::{
    ClaudeHost, ClaudeInstall, ClaudeInstance, CliEnv, InstallKind, KeyFingerprint, LinkKind,
    ProcInfo, QuitOutcome,
};
use objc2_app_kit::NSRunningApplication;
use sha2::Digest;

use crate::procs;

pub const DEFAULT_BUNDLE_ID: &str = "com.anthropic.claudefordesktop";
const SAFE_STORAGE: &str = "Claude Safe Storage";
const CODE_KEYCHAIN_SERVICE: &str = "Claude Code-credentials";

fn os(e: impl std::fmt::Display) -> HostError {
    HostError::Os(e.to_string())
}

type PlistKey = (PathBuf, String, Option<std::time::SystemTime>);

/// `Info.plist` value via `defaults read`, cached per file mtime (the watcher calls
/// `detect` every few seconds; an app update changes the mtime, so the cache stays fresh).
fn plist_value(app: &Path, key: &str) -> Option<String> {
    static CACHE: Mutex<Option<HashMap<PlistKey, Option<String>>>> = Mutex::new(None);
    let plist = app.join("Contents").join("Info.plist");
    let mtime = std::fs::metadata(&plist).and_then(|m| m.modified()).ok();
    let k = (app.to_path_buf(), key.to_string(), mtime);
    if let Some(v) = CACHE
        .lock()
        .ok()
        .and_then(|c| c.as_ref().and_then(|m| m.get(&k).cloned()))
    {
        return v;
    }
    let v = Command::new("/usr/bin/defaults")
        .arg("read")
        .arg(app.join("Contents").join("Info"))
        .arg(key)
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string());
    if let Ok(mut c) = CACHE.lock() {
        c.get_or_insert_with(HashMap::new).insert(k, v.clone());
    }
    v
}

fn app_candidates() -> Vec<PathBuf> {
    vec![
        PathBuf::from("/Applications/Claude.app"),
        crate::paths::home().join("Applications").join("Claude.app"),
    ]
}

#[derive(Default)]
pub struct MacHost;

impl ClaudeHost for MacHost {
    fn detect(&self) -> Result<Vec<ClaudeInstall>, HostError> {
        let data_dir = crate::paths::home()
            .join("Library")
            .join("Application Support")
            .join("Claude");
        Ok(app_candidates()
            .into_iter()
            .filter(|a| a.join("Contents").join("Info.plist").is_file())
            .map(|app| ClaudeInstall {
                kind: InstallKind::MacApp,
                version: plist_value(&app, "CFBundleShortVersionString"),
                // Process matching compares against this exact path (see `instances`).
                exe: app.join("Contents").join("MacOS").join(
                    plist_value(&app, "CFBundleExecutable").unwrap_or_else(|| "Claude".into()),
                ),
                bundle_id: plist_value(&app, "CFBundleIdentifier")
                    .or(Some(DEFAULT_BUNDLE_ID.into())),
                install_dir: app,
                default_data_dir: data_dir.clone(),
                aumid: None,
            })
            .collect())
    }

    fn instances(&self, install: &ClaudeInstall) -> Result<Vec<ClaudeInstance>, HostError> {
        // Only `Contents/MacOS/Claude` is Claude itself; helpers and the crash reporter live
        // in the same bundle.
        Ok(procs::claude_instances(
            &procs::snapshot(),
            &install.install_dir,
            Some(&install.exe),
        ))
    }

    fn quit_gracefully(
        &self,
        _install: &ClaudeInstall,
        inst: &ClaudeInstance,
        timeout: Duration,
    ) -> Result<QuitOutcome, HostError> {
        let pid = inst.pid as i32;
        // NSRunningApplication.terminate() = the "quit" Apple Event, same as Cmd+Q.
        let sent = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
            .map(|app| app.terminate())
            .unwrap_or(false);
        if !sent {
            // Already gone between listing and quitting (e.g. it was closed by hand).
            if !procs::is_alive(inst.pid) {
                return Ok(QuitOutcome::Exited);
            }
            return Err(HostError::Os(format!(
                "tidak bisa mengirim quit ke pid {pid}"
            )));
        }
        let deadline = Instant::now() + timeout;
        loop {
            if !procs::is_alive(inst.pid) {
                return Ok(QuitOutcome::Exited);
            }
            if Instant::now() > deadline {
                return Ok(QuitOutcome::TimedOut);
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    fn force_kill(&self, inst: &ClaudeInstance) -> Result<(), HostError> {
        let ok = NSRunningApplication::runningApplicationWithProcessIdentifier(inst.pid as i32)
            .map(|app| app.forceTerminate())
            .unwrap_or(false);
        if ok || !procs::is_alive(inst.pid) {
            Ok(())
        } else {
            Err(HostError::Os("forceTerminate gagal".into()))
        }
    }

    fn launch(
        &self,
        install: &ClaudeInstall,
        data_dir: Option<&Path>,
    ) -> Result<Option<u32>, HostError> {
        let mut cmd = Command::new("/usr/bin/open");
        match data_dir {
            None => {
                cmd.arg("-a").arg(&install.install_dir);
            }
            Some(dir) => {
                cmd.arg("-n")
                    .arg("-a")
                    .arg(&install.install_dir)
                    .arg("--args")
                    .arg(format!("--user-data-dir={}", dir.display()));
            }
        }
        let status = cmd.status().map_err(os)?;
        if !status.success() {
            return Err(HostError::Os(format!("open gagal: {status}")));
        }
        Ok(None)
    }
}

/// Fingerprint = hash of the "Claude Safe Storage" Keychain item's attributes (account,
/// service, creation date). The secret is not read (`security` without `-w`/`-g`).
pub struct MacKeys;

/// Last fingerprint + its timestamp; `security` is not called more often than this.
const FINGERPRINT_TTL: Duration = Duration::from_secs(30);
type CachedFingerprint = (Instant, Option<mca_core::Fingerprint>);
static FINGERPRINT_CACHE: Mutex<Option<CachedFingerprint>> = Mutex::new(None);

impl KeyFingerprint for MacKeys {
    fn fingerprint(&self, data_dir: &Path) -> Result<Option<mca_core::Fingerprint>, HostError> {
        if let Ok(c) = FINGERPRINT_CACHE.lock()
            && let Some((t, fp)) = c.as_ref()
            && t.elapsed() < FINGERPRINT_TTL
        {
            return Ok(fp.clone());
        }
        let fp = keychain_fingerprint(data_dir)?;
        if let Ok(mut c) = FINGERPRINT_CACHE.lock() {
            *c = Some((Instant::now(), fp.clone()));
        }
        Ok(fp)
    }
}

fn keychain_fingerprint(_data_dir: &Path) -> Result<Option<mca_core::Fingerprint>, HostError> {
    let out = Command::new("/usr/bin/security")
        .args(["find-generic-password", "-s", SAFE_STORAGE])
        .output()
        .map_err(os)?;
    if !out.status.success() {
        return Ok(None);
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let attrs: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| {
            l.starts_with("\"acct\"") || l.starts_with("\"svce\"") || l.starts_with("\"cdat\"")
        })
        .collect();
    if attrs.is_empty() {
        return Ok(None);
    }
    let digest = sha2::Sha256::digest(attrs.join("\n").as_bytes());
    Ok(Some(mca_core::Fingerprint(
        hex::encode(digest)[..16].to_string(),
    )))
}

#[derive(Default)]
pub struct MacCliEnv;

fn env_file() -> PathBuf {
    crate::paths::home().join(".config").join("mca").join("env")
}

fn keychain_account() -> String {
    std::env::var("USER").unwrap_or_default()
}

impl CliEnv for MacCliEnv {
    fn home(&self) -> PathBuf {
        crate::paths::home()
    }

    /// Written to `~/.config/mca/env`; the shell reads it via `eval "$(mca env)"`.
    fn set_default_config_dir(&self, dir: Option<&Path>) -> Result<(), HostError> {
        let p = env_file();
        match dir {
            Some(d) => fsutil::write_atomic(&p, d.display().to_string().as_bytes())?,
            None => {
                fsutil::remove_file_if_exists(&p)?;
            }
        }
        Ok(())
    }

    fn default_config_dir(&self) -> Result<Option<PathBuf>, HostError> {
        match std::fs::read_to_string(env_file()) {
            Ok(s) if !s.trim().is_empty() => Ok(Some(PathBuf::from(s.trim()))),
            Ok(_) => Ok(None),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn running_claude_code(&self) -> Result<Vec<ProcInfo>, HostError> {
        let dirs: Vec<PathBuf> = MacHost
            .detect()
            .unwrap_or_default()
            .into_iter()
            .map(|i| i.install_dir)
            .collect();
        Ok(procs::claude_code_processes(&procs::snapshot(), &dirs))
    }

    fn link(&self, src: &Path, dst: &Path) -> Result<LinkKind, HostError> {
        std::os::unix::fs::symlink(src, dst)?;
        Ok(LinkKind::Symlink)
    }

    fn read_credentials(&self) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, HostError> {
        match security_framework::passwords::get_generic_password(
            CODE_KEYCHAIN_SERVICE,
            &keychain_account(),
        ) {
            Ok(b) => Ok(Some(zeroize::Zeroizing::new(b))),
            Err(e) if e.code() == -25300 => Ok(None), // errSecItemNotFound
            Err(e) => Err(os(e)),
        }
    }

    fn write_credentials(&self, data: Option<&[u8]>) -> Result<(), HostError> {
        let acct = keychain_account();
        match data {
            Some(d) => {
                security_framework::passwords::set_generic_password(CODE_KEYCHAIN_SERVICE, &acct, d)
                    .map_err(os)
            }
            None => match security_framework::passwords::delete_generic_password(
                CODE_KEYCHAIN_SERVICE,
                &acct,
            ) {
                Ok(()) => Ok(()),
                Err(e) if e.code() == -25300 => Ok(()),
                Err(e) => Err(os(e)),
            },
        }
    }
}
