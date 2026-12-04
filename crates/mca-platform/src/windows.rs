//! Windows implementation (see `docs/03-architecture.md` §4).

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use mca_core::HostError;
use mca_core::fsutil;
use mca_core::host::{
    ClaudeHost, ClaudeInstall, ClaudeInstance, CliEnv, InstallKind, KeyFingerprint, LinkKind,
    ProcInfo, QuitOutcome,
};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_SUCCESS, FILETIME, LPARAM, WIN32_ERROR, WPARAM,
};
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_EXPAND_SZ, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::Win32::System::RestartManager::{
    CCH_RM_SESSION_KEY, RM_UNIQUE_PROCESS, RmEndSession, RmRegisterResources, RmShutdown,
    RmStartSession,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::{
    AO_NONE, ApplicationActivationManager, IApplicationActivationManager,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

use crate::paths::{local_data_dir, roaming_data_dir};
use crate::procs;

pub const PACKAGE_FAMILY: &str = "Claude_pzs8sxrjxfjjc";
pub const AUMID: &str = "Claude_pzs8sxrjxfjjc!Claude";
const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

fn os(e: impl std::fmt::Display) -> HostError {
    HostError::Os(e.to_string())
}

/// COM/WinRT on this thread (MTA). Uninitialized on drop if we initialized it.
struct ComGuard(bool);
impl ComGuard {
    fn new() -> Self {
        // S_OK/S_FALSE → needs uninit; RPC_E_CHANGED_MODE → thread is already STA, use as is.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        ComGuard(hr.is_ok())
    }
}
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

// ---------------------------------------------------------------- detection

struct MsixPackage {
    install_dir: PathBuf,
    version: String,
}

fn msix_packages() -> Result<Vec<MsixPackage>, HostError> {
    use windows::Management::Deployment::PackageManager;
    let _com = ComGuard::new();
    let pm = PackageManager::new().map_err(os)?;
    let pkgs = pm
        .FindPackagesByUserSecurityIdPackageFamilyName(
            &HSTRING::new(),
            &HSTRING::from(PACKAGE_FAMILY),
        )
        .map_err(os)?;
    let mut out = Vec::new();
    for p in pkgs {
        let Ok(path) = p.InstalledPath() else {
            continue;
        };
        let version = p
            .Id()
            .and_then(|id| id.Version())
            .map(|v| format!("{}.{}.{}", v.Major, v.Minor, v.Build))
            .unwrap_or_default();
        out.push(MsixPackage {
            install_dir: PathBuf::from(path.to_os_string()),
            version,
        });
    }
    Ok(out)
}

fn has_left_marker(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten().any(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".user-data-left")
            })
        })
        .unwrap_or(false)
}

fn config_mtime(dir: &Path) -> Option<std::time::SystemTime> {
    ["config.json.journal", "config.json"]
        .iter()
        .filter_map(|f| std::fs::metadata(dir.join(f)).ok()?.modified().ok())
        .max()
}

/// Pick the MSIX data dir (§4): Claude-Data → Packages\…\Roaming\Claude. Candidates with a
/// `.user-data-left.*` marker or without `config.json` are ignored; of the rest, the newest wins.
fn msix_data_dir() -> (InstallKind, PathBuf) {
    let local = local_data_dir();
    let candidates = [
        (
            InstallKind::MsixClaudeData,
            local.join("Claude-Data").join("claude_pzs8sxrjxfjjc"),
        ),
        (
            InstallKind::MsixLegacy,
            local
                .join("Packages")
                .join(PACKAGE_FAMILY)
                .join("LocalCache")
                .join("Roaming")
                .join("Claude"),
        ),
    ];
    candidates
        .iter()
        .filter(|(_, d)| d.join("config.json").is_file() && !has_left_marker(d))
        .max_by_key(|(_, d)| config_mtime(d))
        .cloned()
        .unwrap_or_else(|| candidates[0].clone())
}

fn squirrel() -> Option<ClaudeInstall> {
    let root = local_data_dir().join("AnthropicClaude");
    let stub = root.join("claude.exe");
    let mut versions: Vec<(semver::Version, String)> = std::fs::read_dir(&root)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let v = name.strip_prefix("app-")?.to_string();
            Some((mca_core::manifest::parse_claude_version(&v)?, v))
        })
        .collect();
    versions.sort();
    let (_, version) = versions.pop()?;
    let exe = if stub.is_file() {
        stub
    } else {
        root.join(format!("app-{version}")).join("claude.exe")
    };
    Some(ClaudeInstall {
        kind: InstallKind::Squirrel,
        version: Some(version),
        exe,
        install_dir: root,
        default_data_dir: roaming_data_dir().join("Claude"),
        aumid: None,
        bundle_id: None,
    })
}

// ---------------------------------------------------------------- host

#[derive(Default)]
pub struct WinHost;

impl ClaudeHost for WinHost {
    fn detect(&self) -> Result<Vec<ClaudeInstall>, HostError> {
        let mut out = Vec::new();
        match msix_packages() {
            Ok(pkgs) => {
                for p in pkgs {
                    let (kind, data_dir) = msix_data_dir();
                    let app_exe = p.install_dir.join("app").join("claude.exe");
                    let exe = if app_exe.is_file() {
                        app_exe
                    } else {
                        p.install_dir.join("claude.exe")
                    };
                    out.push(ClaudeInstall {
                        kind,
                        version: Some(p.version).filter(|v| !v.is_empty()),
                        exe,
                        install_dir: p.install_dir,
                        default_data_dir: data_dir,
                        aumid: Some(AUMID.into()),
                        bundle_id: None,
                    });
                }
            }
            Err(e) => tracing::warn!("PackageManager failed: {e}"),
        }
        out.extend(squirrel());
        Ok(out)
    }

    fn instances(&self, install: &ClaudeInstall) -> Result<Vec<ClaudeInstance>, HostError> {
        Ok(procs::claude_instances(
            &procs::snapshot(),
            &install.install_dir,
            None,
        ))
    }

    fn quit_gracefully(
        &self,
        _install: &ClaudeInstall,
        inst: &ClaudeInstance,
        timeout: Duration,
    ) -> Result<QuitOutcome, HostError> {
        let tree = procs::tree(&procs::snapshot(), inst.pid);
        restart_manager_shutdown(inst.pid)?;
        let deadline = Instant::now() + timeout;
        loop {
            let alive: Vec<u32> = procs::snapshot()
                .iter()
                .filter(|p| tree.contains(&p.pid))
                .map(|p| p.pid)
                .collect();
            if alive.is_empty() {
                return Ok(QuitOutcome::Exited);
            }
            if Instant::now() > deadline {
                return Ok(QuitOutcome::TimedOut);
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    fn force_kill(&self, inst: &ClaudeInstance) -> Result<(), HostError> {
        let snap = procs::snapshot();
        let tree = procs::tree(&snap, inst.pid);
        let mut sys = sysinfo::System::new().map_err(os)?;
        sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
        // Children first, parent last.
        for pid in tree.iter().rev() {
            if let Some(p) = sys.process(sysinfo::Pid::from_u32(*pid)) {
                p.kill();
            }
        }
        Ok(())
    }

    fn launch(
        &self,
        install: &ClaudeInstall,
        data_dir: Option<&Path>,
    ) -> Result<Option<u32>, HostError> {
        match (data_dir, &install.aumid) {
            (None, Some(aumid)) => activate(aumid, "").map(Some),
            (None, None) => spawn_detached(&install.exe, &[]).map(Some),
            (Some(dir), aumid) => {
                let arg = format!("--user-data-dir={}", dir.display());
                match spawn_detached(&install.exe, std::slice::from_ref(&arg)) {
                    Ok(pid) => Ok(Some(pid)),
                    Err(e) => match aumid {
                        // Fallback: activate the package with arguments.
                        Some(a) => activate(a, &format!("\"{arg}\"")).map(Some),
                        None => Err(e),
                    },
                }
            }
        }
    }
}

fn activate(aumid: &str, args: &str) -> Result<u32, HostError> {
    let _com = ComGuard::new();
    unsafe {
        let mgr: IApplicationActivationManager =
            CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)
                .map_err(os)?;
        mgr.ActivateApplication(&HSTRING::from(aumid), &HSTRING::from(args), AO_NONE)
            .map_err(os)
    }
}

fn spawn_detached(exe: &Path, args: &[String]) -> Result<u32, HostError> {
    let child = std::process::Command::new(exe)
        .args(args)
        .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| HostError::Os(format!("{}: {e}", exe.display())))?;
    Ok(child.id())
}

fn process_start_time(pid: u32) -> Result<FILETIME, HostError> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).map_err(os)?;
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let r = GetProcessTimes(h, &mut creation, &mut exit, &mut kernel, &mut user);
        let _ = CloseHandle(h);
        r.map_err(os)?;
        Ok(creation)
    }
}

fn check(code: WIN32_ERROR, what: &str) -> Result<(), HostError> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(HostError::Os(format!("{what}: kode {}", code.0)))
    }
}

/// Ask the process to exit cleanly, the way an installer does (Restart Manager).
fn restart_manager_shutdown(pid: u32) -> Result<(), HostError> {
    let start = process_start_time(pid)?;
    let mut session = 0u32;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    unsafe {
        check(
            RmStartSession(&mut session, None, PWSTR(key.as_mut_ptr())),
            "RmStartSession",
        )?;
        let res = (|| {
            let app = RM_UNIQUE_PROCESS {
                dwProcessId: pid,
                ProcessStartTime: start,
            };
            check(
                RmRegisterResources(session, None, Some(&[app]), None),
                "RmRegisterResources",
            )?;
            // 0 = no forcing: the app gets a chance to close itself.
            check(RmShutdown(session, 0, None), "RmShutdown")
        })();
        let _ = RmEndSession(session);
        res
    }
}

// ---------------------------------------------------------------- fingerprint

pub struct WinKeys;

impl KeyFingerprint for WinKeys {
    fn fingerprint(&self, data_dir: &Path) -> Result<Option<mca_core::Fingerprint>, HostError> {
        Ok(crate::local_state_fingerprint(data_dir))
    }
}

// ---------------------------------------------------------------- Claude Code CLI

#[derive(Default)]
pub struct WinCliEnv;

const ENV_KEY: PCWSTR = w!("Environment");

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn broadcast_env_change() {
    unsafe {
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(w!("Environment").as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            3000,
            None,
        );
    }
}

impl CliEnv for WinCliEnv {
    fn home(&self) -> PathBuf {
        crate::paths::home()
    }

    fn set_default_config_dir(&self, dir: Option<&Path>) -> Result<(), HostError> {
        let name = wide(mca_core::cli::ENV_VAR);
        unsafe {
            match dir {
                Some(d) => {
                    let value = wide(&d.display().to_string());
                    check(
                        RegSetKeyValueW(
                            HKEY_CURRENT_USER,
                            ENV_KEY,
                            PCWSTR(name.as_ptr()),
                            REG_EXPAND_SZ.0,
                            Some(value.as_ptr().cast()),
                            (value.len() * 2) as u32,
                        ),
                        "RegSetKeyValueW",
                    )?;
                }
                None => {
                    let r = RegDeleteKeyValueW(HKEY_CURRENT_USER, ENV_KEY, PCWSTR(name.as_ptr()));
                    // No value = already as desired.
                    if r != ERROR_SUCCESS && r.0 != 2 {
                        check(r, "RegDeleteKeyValueW")?;
                    }
                }
            }
        }
        broadcast_env_change();
        Ok(())
    }

    fn default_config_dir(&self) -> Result<Option<PathBuf>, HostError> {
        let name = wide(mca_core::cli::ENV_VAR);
        let mut buf = vec![0u16; 1024];
        let mut size = (buf.len() * 2) as u32;
        let r = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                ENV_KEY,
                PCWSTR(name.as_ptr()),
                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if r.0 == 2 {
            return Ok(None);
        }
        check(r, "RegGetValueW")?;
        let len = (size as usize / 2).saturating_sub(1);
        let s = String::from_utf16_lossy(&buf[..len]);
        Ok((!s.is_empty()).then(|| PathBuf::from(s)))
    }

    fn running_claude_code(&self) -> Result<Vec<ProcInfo>, HostError> {
        let dirs: Vec<PathBuf> = WinHost
            .detect()
            .unwrap_or_default()
            .into_iter()
            .map(|i| i.install_dir)
            .collect();
        Ok(procs::claude_code_processes(&procs::snapshot(), &dirs))
    }

    fn link(&self, src: &Path, dst: &Path) -> Result<LinkKind, HostError> {
        if src.is_dir() {
            junction::create(src, dst).map_err(|e| HostError::Os(format!("junction: {e}")))?;
            return Ok(LinkKind::Junction);
        }
        if std::os::windows::fs::symlink_file(src, dst).is_ok() {
            return Ok(LinkKind::Symlink);
        }
        if std::fs::hard_link(src, dst).is_ok() {
            return Ok(LinkKind::HardLink);
        }
        std::fs::copy(src, dst)?;
        Ok(LinkKind::Copy)
    }

    fn read_credentials(&self) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, HostError> {
        let p = self.home().join(".claude").join(".credentials.json");
        match std::fs::read(&p) {
            Ok(b) => Ok(Some(zeroize::Zeroizing::new(b))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn write_credentials(&self, data: Option<&[u8]>) -> Result<(), HostError> {
        let p = self.home().join(".claude").join(".credentials.json");
        match data {
            Some(d) => fsutil::write_atomic(&p, d)?,
            None => {
                fsutil::remove_file_if_exists(&p)?;
            }
        }
        Ok(())
    }
}
