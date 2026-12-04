//! Fake host + mock data dir fixture for tests (`test-support` feature).
//! See `docs/07-testing.md` §2.
//!
//! Token blobs are dummy strings prefixed with `v10-` — **not** real tokens.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::config::{self, JsonMap};
use crate::engine::{Engine, FaultPlan};
use crate::error::HostError;
use crate::fsutil::join_rel;
use crate::host::{
    ClaudeHost, ClaudeInstall, ClaudeInstance, CliEnv, InstallKind, KeyFingerprint, LinkKind,
    ProcInfo, QuitOutcome, SecretStore,
};
use crate::manifest::{AuthManifest, Layout, Platform};
use crate::model::{AccountUuid, Fingerprint};
use crate::paths::AppPaths;
use crate::settings::Settings;
use crate::store::ProfileStore;

pub fn uuid(n: u8) -> AccountUuid {
    AccountUuid::parse(&format!(
        "{n:02x}{n:02x}{n:02x}{n:02x}-0000-4000-8000-0000000000{n:02x}"
    ))
    .unwrap()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuitBehavior {
    Exit,
    TimeoutOnce,
    TimeoutAlways,
    ExitForUpdate,
    ExitLeavingCookiesJournal,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchBehavior {
    /// Claude writes a journal with `bootSideSessions.accountUuid` = the account in the config.
    WriteBootSession,
    /// Writes nothing at all (Verify timeout).
    Nothing,
    /// Claude loads a different account.
    WriteOtherUuid(AccountUuid),
    /// Claude drops the login.
    LogOut,
}

#[derive(Debug)]
pub struct FakeState {
    pub install: ClaudeInstall,
    pub layout: Layout,
    pub default_running: bool,
    pub parallel_running: Vec<PathBuf>,
    pub quit: QuitBehavior,
    pub launch: LaunchBehavior,
    pub launches: Vec<Option<PathBuf>>,
    pub quits: u32,
    pub force_kills: u32,
    /// Token is rotated on quit (like the real Claude, which refreshes tokens while running).
    pub rotate_on_quit: bool,
    /// After N calls to `instances()`, the default instance comes alive again (simulated
    /// auto-start).
    pub respawn_after_checks: Option<usize>,
    pub instance_checks: usize,
    /// The account that "logs in" when Claude is opened while logged out (add account).
    pub next_login: Option<AccountUuid>,
    timeouts_left: u32,
}

pub struct FakeHost {
    pub state: Mutex<FakeState>,
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

impl FakeHost {
    pub fn new(data_dir: &Path, layout: Layout) -> Self {
        FakeHost {
            state: Mutex::new(FakeState {
                install: ClaudeInstall {
                    kind: InstallKind::MsixClaudeData,
                    version: Some("6.28899.6".into()),
                    exe: PathBuf::from(
                        "C:/Program Files/WindowsApps/Claude_6.28899.6.0_x64__pzs8sxrjxfjjc/app/Claude.exe",
                    ),
                    install_dir: PathBuf::from(
                        "C:/Program Files/WindowsApps/Claude_6.28899.6.0_x64__pzs8sxrjxfjjc",
                    ),
                    default_data_dir: data_dir.to_path_buf(),
                    aumid: Some("Claude_pzs8sxrjxfjjc!Claude".into()),
                    bundle_id: None,
                },
                layout,
                default_running: false,
                parallel_running: vec![],
                quit: QuitBehavior::Exit,
                launch: LaunchBehavior::WriteBootSession,
                launches: vec![],
                quits: 0,
                force_kills: 0,
                rotate_on_quit: true,
                respawn_after_checks: None,
                instance_checks: 0,
                next_login: None,
                timeouts_left: 1,
            }),
        }
    }

    pub fn set<R>(&self, f: impl FnOnce(&mut FakeState) -> R) -> R {
        f(&mut self.state.lock().unwrap())
    }

    /// Write a new valid journal (like Claude does); config.json is left unchanged.
    fn logged_out(dir: &Path, layout: &Layout) -> bool {
        config::read_effective(dir, &layout.minimal)
            .map(|e| e.identity(&layout.minimal).is_none())
            .unwrap_or(true)
    }

    /// The user logs in through the Claude window that uses `dir`.
    fn user_logs_in(dir: &Path, layout: &Layout, u: &AccountUuid) {
        let idk = layout.minimal.identity_key.clone();
        FakeHost::claude_writes(dir, layout, |m| {
            m.insert(
                "oauth:tokenCacheV2".into(),
                json!(format!("v10-tok-{}", u.as_str())),
            );
            m.insert(idk, json!(u.as_str()));
            m.insert(
                "bootSideSessions".into(),
                json!({"accountUuid": u.as_str(), "supported": true}),
            );
        });
        let cookies = join_rel(dir, &layout.minimal.files[0]);
        std::fs::create_dir_all(cookies.parent().unwrap()).unwrap();
        std::fs::write(cookies, format!("cookies-{}", u.as_str())).unwrap();
    }

    fn claude_writes(dir: &Path, layout: &Layout, f: impl FnOnce(&mut JsonMap)) {
        let mut eff = config::read_effective(dir, &layout.minimal).unwrap().map;
        f(&mut eff);
        let cfg_path = join_rel(dir, &layout.minimal.config_file);
        let cfg = std::fs::read(&cfg_path).unwrap_or_else(|_| {
            std::fs::write(&cfg_path, b"{}").unwrap();
            b"{}".to_vec()
        });
        let body = config::to_claude_json(&eff);
        std::fs::write(
            join_rel(dir, &layout.minimal.config_journal),
            config::build_journal(&body, &cfg),
        )
        .unwrap();
    }
}

impl ClaudeHost for FakeHost {
    fn detect(&self) -> Result<Vec<ClaudeInstall>, HostError> {
        Ok(vec![self.state.lock().unwrap().install.clone()])
    }

    fn instances(&self, _install: &ClaudeInstall) -> Result<Vec<ClaudeInstance>, HostError> {
        let mut s = self.state.lock().unwrap();
        s.instance_checks += 1;
        if s.respawn_after_checks == Some(s.instance_checks) {
            s.default_running = true;
        }
        let mut v = Vec::new();
        if s.default_running {
            v.push(ClaudeInstance {
                pid: 4242,
                started_at: 1,
                data_dir: None,
            });
        }
        for (i, d) in s.parallel_running.iter().enumerate() {
            v.push(ClaudeInstance {
                pid: 5000 + i as u32,
                started_at: 1,
                data_dir: Some(d.clone()),
            });
        }
        Ok(v)
    }

    fn quit_gracefully(
        &self,
        _install: &ClaudeInstall,
        inst: &ClaudeInstance,
        _timeout: Duration,
    ) -> Result<QuitOutcome, HostError> {
        let mut s = self.state.lock().unwrap();
        s.quits += 1;
        if let Some(d) = &inst.data_dir
            && !crate::fsutil::same_path(d, &s.install.default_data_dir)
        {
            s.parallel_running
                .retain(|p| !crate::fsutil::same_path(p, d));
            return Ok(QuitOutcome::Exited);
        }
        match s.quit {
            QuitBehavior::TimeoutAlways => return Ok(QuitOutcome::TimedOut),
            QuitBehavior::TimeoutOnce if s.timeouts_left > 0 => {
                s.timeouts_left -= 1;
                return Ok(QuitOutcome::TimedOut);
            }
            _ => {}
        }
        let dir = s.install.default_data_dir.clone();
        let rotate = s.rotate_on_quit;
        let for_update = s.quit == QuitBehavior::ExitForUpdate;
        FakeHost::claude_writes(&dir, &s.layout, |m| {
            if rotate && let Some(Value::String(t)) = m.get_mut("oauth:tokenCacheV2") {
                t.push_str("-r");
            }
            m.insert(
                "lastQuitCleanup".into(),
                json!({"completed": true, "for_update": for_update, "quit_epoch_ms": now_ms(), "quit_app_version": "6.28899.6"}),
            );
        });
        if s.quit == QuitBehavior::ExitLeavingCookiesJournal {
            let p = join_rel(&dir, &s.layout.minimal.must_be_empty_on_capture[0]);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"rollback-journal").unwrap();
        }
        s.default_running = false;
        Ok(QuitOutcome::Exited)
    }

    fn force_kill(&self, inst: &ClaudeInstance) -> Result<(), HostError> {
        let mut s = self.state.lock().unwrap();
        s.force_kills += 1;
        match &inst.data_dir {
            None => s.default_running = false,
            Some(d) => s.parallel_running.retain(|p| p != d),
        }
        Ok(())
    }

    fn launch(
        &self,
        _install: &ClaudeInstall,
        data_dir: Option<&Path>,
    ) -> Result<Option<u32>, HostError> {
        let mut s = self.state.lock().unwrap();
        s.launches.push(data_dir.map(Path::to_path_buf));
        let layout = s.layout.clone();
        if let Some(d) = data_dir {
            // A second launch is forwarded to the existing instance (single instance).
            if !s
                .parallel_running
                .iter()
                .any(|p| crate::fsutil::same_path(p, d))
            {
                s.parallel_running.push(d.to_path_buf());
            }
            if let Some(u) = s.next_login.take() {
                if FakeHost::logged_out(d, &layout) {
                    FakeHost::user_logs_in(d, &layout, &u);
                } else {
                    s.next_login = Some(u);
                }
            }
            return Ok(Some(5000));
        }
        s.default_running = true;
        let dir = s.install.default_data_dir.clone();
        let next_login = s.next_login.take();
        let behavior = s.launch.clone();
        let idk = layout.minimal.identity_key.clone();
        if FakeHost::logged_out(&dir, &layout)
            && let Some(u) = next_login
        {
            FakeHost::user_logs_in(&dir, &layout, &u);
            return Ok(Some(4242));
        }
        match behavior {
            LaunchBehavior::Nothing => {}
            LaunchBehavior::WriteBootSession => FakeHost::claude_writes(&dir, &layout, |m| {
                if let Some(u) = m.get(&idk).cloned() {
                    m.insert(
                        "bootSideSessions".into(),
                        json!({"accountUuid": u, "supported": true}),
                    );
                }
            }),
            LaunchBehavior::WriteOtherUuid(u) => FakeHost::claude_writes(&dir, &layout, |m| {
                m.insert(idk.clone(), json!(u.as_str()));
                m.insert(
                    "bootSideSessions".into(),
                    json!({"accountUuid": u.as_str(), "supported": true}),
                );
            }),
            LaunchBehavior::LogOut => FakeHost::claude_writes(&dir, &layout, |m| {
                for k in &layout.minimal.config_keys {
                    m.shift_remove(k);
                }
            }),
        }
        Ok(Some(4242))
    }
}

pub struct FakeKeys(pub Mutex<Option<Fingerprint>>);

impl Default for FakeKeys {
    fn default() -> Self {
        FakeKeys(Mutex::new(Some(Fingerprint("fp-uji-1".into()))))
    }
}

impl KeyFingerprint for FakeKeys {
    fn fingerprint(&self, _data_dir: &Path) -> Result<Option<Fingerprint>, HostError> {
        Ok(self.0.lock().unwrap().clone())
    }
}

pub struct FakeCli {
    pub home: PathBuf,
    pub default_dir: Mutex<Option<PathBuf>>,
    pub running: Mutex<Vec<ProcInfo>>,
}

impl FakeCli {
    pub fn new(home: &Path) -> Self {
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        FakeCli {
            home: home.to_path_buf(),
            default_dir: Mutex::new(None),
            running: Mutex::new(vec![]),
        }
    }

    pub fn credentials_path(&self) -> PathBuf {
        self.home.join(".claude").join(".credentials.json")
    }
}

impl CliEnv for FakeCli {
    fn home(&self) -> PathBuf {
        self.home.clone()
    }
    fn set_default_config_dir(&self, dir: Option<&Path>) -> Result<(), HostError> {
        *self.default_dir.lock().unwrap() = dir.map(Path::to_path_buf);
        Ok(())
    }
    fn default_config_dir(&self) -> Result<Option<PathBuf>, HostError> {
        Ok(self.default_dir.lock().unwrap().clone())
    }
    fn running_claude_code(&self) -> Result<Vec<ProcInfo>, HostError> {
        Ok(self.running.lock().unwrap().clone())
    }
    fn link(&self, src: &Path, dst: &Path) -> Result<LinkKind, HostError> {
        if src.is_dir() {
            crate::fsutil::copy_dir(src, dst)?;
        } else {
            std::fs::copy(src, dst)?;
        }
        Ok(LinkKind::Copy)
    }
    fn read_credentials(&self) -> Result<Option<Zeroizing<Vec<u8>>>, HostError> {
        match std::fs::read(self.credentials_path()) {
            Ok(b) => Ok(Some(Zeroizing::new(b))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    fn write_credentials(&self, data: Option<&[u8]>) -> Result<(), HostError> {
        match data {
            Some(d) => std::fs::write(self.credentials_path(), d)?,
            None => {
                crate::fsutil::remove_file_if_exists(&self.credentials_path())?;
            }
        }
        Ok(())
    }
}

pub struct FakeSecrets;
impl SecretStore for FakeSecrets {
    fn vault_key(&self) -> Result<Zeroizing<[u8; 32]>, HostError> {
        Ok(Zeroizing::new([42u8; 32]))
    }
}

/// Mock folders: Claude data dir + app folder.
pub struct Fixture {
    pub tmp: tempfile::TempDir,
    pub data_dir: PathBuf,
    pub paths: AppPaths,
    pub manifest: AuthManifest,
    pub layout: Layout,
    pub settings: Settings,
    pub host: FakeHost,
    pub keys: FakeKeys,
    pub cli: FakeCli,
    pub faults: FaultPlan,
}

impl Default for Fixture {
    fn default() -> Self {
        Self::new()
    }
}

impl Fixture {
    pub fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let data_dir = tmp.path().join("Claude-Data").join("claude_pzs8sxrjxfjjc");
        std::fs::create_dir_all(data_dir.join("Network")).unwrap();
        let manifest = AuthManifest::embedded();
        let layout = manifest
            .layout_for(Platform::Windows, InstallKind::MsixClaudeData)
            .unwrap()
            .clone();
        let paths = AppPaths::single(tmp.path().join("MultiAccountClaude"));
        paths.ensure().unwrap();
        // Files that must never be copied.
        std::fs::write(data_dir.join("ant-did"), "device-id-dummy").unwrap();
        std::fs::write(
            data_dir.join("Local State"),
            r#"{"os_crypt":{"encrypted_key":"RFBBUEkdummy"}}"#,
        )
        .unwrap();
        std::fs::write(
            data_dir.join("claude_desktop_config.json"),
            r#"{"preferences":{"sidebarMode":"chat"},"coworkHipaaRestricted":false}"#,
        )
        .unwrap();
        let settings = Settings {
            verify_timeout_secs: 2,
            quit_timeout_secs: 1,
            ..Settings::default()
        };
        let cli = FakeCli::new(&tmp.path().join("home"));
        Fixture {
            host: FakeHost::new(&data_dir, layout.clone()),
            data_dir,
            paths,
            manifest,
            layout,
            settings,
            keys: FakeKeys::default(),
            cli,
            faults: FaultPlan::default(),
            tmp,
        }
    }

    pub fn engine(&self) -> Engine<'_> {
        let mut e = Engine::new(
            &self.paths,
            &self.settings,
            &self.manifest,
            &self.host,
            &self.keys,
        );
        e.platform = Platform::Windows;
        e.poll = Duration::from_millis(5);
        e.faults = self.faults.clone();
        e.cli = Some(&self.cli);
        e.secrets = Some(&FakeSecrets);
        e
    }

    pub fn store(&self) -> ProfileStore {
        ProfileStore::load(&self.paths).unwrap()
    }

    /// Write a live login (config.json without a journal + Cookies).
    pub fn write_login(&self, account: &AccountUuid, token: &str) {
        let cfg = json!({
            "updaterLastSeenVersion": "6.28899.6",
            "locale": "id-ID",
            "dxt:allowlistEnabled:org": true,
            "lastKnownAccountUuid": account.as_str(),
            "bootSideSessions": {"accountUuid": account.as_str(), "supported": true},
            "oauth:tokenCacheV2": token,
            "lastQuitCleanup": {"completed": true, "for_update": false, "quit_epoch_ms": 1},
            "zzz_setting_lain": [1, 2, 3]
        });
        config::write_config(
            &self.data_dir,
            &self.layout.minimal,
            cfg.as_object().unwrap(),
        )
        .unwrap();
        crate::fsutil::remove_file_if_exists(&self.data_dir.join("config.json.journal")).unwrap();
        std::fs::write(self.cookies_path(), format!("cookies-{}", account.as_str())).unwrap();
    }

    pub fn cookies_path(&self) -> PathBuf {
        join_rel(&self.data_dir, &self.layout.minimal.files[0])
    }

    pub fn effective(&self) -> JsonMap {
        config::read_effective(&self.data_dir, &self.layout.minimal)
            .unwrap()
            .map
    }

    pub fn live_uuid(&self) -> Option<AccountUuid> {
        config::identity(&self.effective(), &self.layout.minimal.identity_key)
    }

    pub fn live_token(&self) -> Option<String> {
        self.effective()
            .get("oauth:tokenCacheV2")
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    pub fn live_cookies(&self) -> Option<String> {
        std::fs::read_to_string(self.cookies_path()).ok()
    }

    /// Live token and cookies are consistent for a single account (not mixed).
    pub fn live_consistent_for(&self) -> Option<AccountUuid> {
        let u = self.live_uuid()?;
        let token_ok = self
            .live_token()
            .is_some_and(|t| t.contains(&u.as_str()[..8]));
        let cookies_ok = self
            .live_cookies()
            .is_some_and(|c| c == format!("cookies-{}", u.as_str()));
        (token_ok && cookies_ok).then_some(u)
    }
}
