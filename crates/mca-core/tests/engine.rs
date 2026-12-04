//! Engine integration tests with FakeHost + a mock data dir (docs/07-testing.md §3–§4).

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use mca_core::engine::{
    FaultPlan, NullObserver, Observer, QuitDecision, RecoveryOutcome, Step, VerifyOutcome,
};
use mca_core::export::{self, ConflictPolicy};
use mca_core::model::{CliLink, McpPolicy, ProfileId, ProfileStatus};
use mca_core::store::ProfileStore;
use mca_core::testutil::{Fixture, LaunchBehavior, QuitBehavior, uuid};
use mca_core::{EngineError, mcp, vault};
use serde_json::json;

fn token(n: u8) -> String {
    format!("v10-{}", uuid(n).as_str())
}

/// Fixture with profiles A (vault) and B (live, vault). Live = B, Claude is running.
fn two_profiles() -> (Fixture, ProfileId, ProfileId) {
    let fx = Fixture::new();
    let mut store = fx.store();
    fx.write_login(&uuid(0xA), &token(0xA));
    let a = fx.engine().adopt_live(&mut store, "Pribadi", None).unwrap();
    fx.write_login(&uuid(0xB), &token(0xB));
    let b = fx.engine().adopt_live(&mut store, "Kantor", None).unwrap();
    assert!(store.has_vault(a) && store.has_vault(b));
    fx.host.set(|s| s.default_running = true);
    (fx, a, b)
}

fn no_temp_leftovers(fx: &Fixture, store: &ProfileStore) {
    for p in store.list() {
        let v = fx.paths.vault(p.id);
        assert!(
            !v.with_file_name("vault.tmp").exists(),
            "vault.tmp left behind"
        );
        assert!(
            !v.with_file_name("vault.old").exists(),
            "vault.old left behind"
        );
        if v.exists() {
            vault::verify(&v).expect("vault intact");
        }
    }
    assert!(!fx.paths.switch_journal().exists(), "journal left behind");
}

#[test]
fn switch_swaps_login_and_captures_latest_from_journal() {
    let (fx, a, b) = two_profiles();
    let mut store = fx.store();
    let out = fx.engine().switch_to(&mut store, a, &NullObserver).unwrap();

    assert_eq!(out.from, Some(b));
    assert_eq!(out.verify, VerifyOutcome::Verified);
    assert_eq!(fx.live_consistent_for(), Some(uuid(0xA)));
    // Capture of B reads the journal (token rotated on quit), not the old config.json.
    let auth = vault::read_auth(&fx.paths.vault(b)).unwrap();
    assert_eq!(
        auth["oauth:tokenCacheV2"],
        json!(format!("{}-r", token(0xB)))
    );
    // Other keys & their order are preserved; never_copy files are untouched.
    let eff = fx.effective();
    let keys: Vec<_> = eff.keys().cloned().collect();
    assert_eq!(
        &keys[..3],
        &[
            "updaterLastSeenVersion",
            "locale",
            "dxt:allowlistEnabled:org"
        ]
    );
    assert_eq!(eff["zzz_setting_lain"], json!([1, 2, 3]));
    assert_eq!(
        std::fs::read_to_string(fx.data_dir.join("ant-did")).unwrap(),
        "device-id-dummy"
    );
    assert!(
        !vault::list_files(&fx.paths.vault(b))
            .unwrap()
            .iter()
            .any(|p| p.to_string_lossy().contains("ant-did"))
    );
    no_temp_leftovers(&fx, &store);
    assert!(store.get(a).unwrap().last_used_at.is_some());

    // And back to B again.
    let out = fx.engine().switch_to(&mut store, b, &NullObserver).unwrap();
    assert_eq!(out.verify, VerifyOutcome::Verified);
    assert_eq!(fx.live_consistent_for(), Some(uuid(0xB)));
}

#[test]
fn switch_to_live_is_noop() {
    let (fx, _a, b) = two_profiles();
    let mut store = fx.store();
    let quits_before = fx.host.set(|s| s.quits);
    let out = fx.engine().switch_to(&mut store, b, &NullObserver).unwrap();
    assert!(out.noop);
    assert_eq!(fx.host.set(|s| s.quits), quits_before);
}

#[test]
fn unknown_live_account_becomes_unsaved_profile() {
    let (fx, a, _b) = two_profiles();
    fx.write_login(&uuid(0xC), &token(0xC));
    let mut store = fx.store();
    let out = fx.engine().switch_to(&mut store, a, &NullObserver).unwrap();
    let c = store.find_by_uuid(&uuid(0xC)).expect("new profile");
    assert_eq!(c.status, ProfileStatus::Unsaved);
    assert!(store.has_vault(c.id));
    assert!(!out.warnings.is_empty());
}

#[test]
fn logged_out_live_marks_last_used_needs_login() {
    let (fx, a, b) = two_profiles();
    let mut store = fx.store();
    store.mark_used(b).unwrap();
    // User signs out in Claude: the auth keys are gone.
    let mut m = fx.effective();
    for k in &fx.layout.minimal.config_keys {
        m.shift_remove(k);
    }
    mca_core::config::write_config(&fx.data_dir, &fx.layout.minimal, &m).unwrap();
    fx.engine().switch_to(&mut store, a, &NullObserver).unwrap();
    assert_eq!(store.get(b).unwrap().status, ProfileStatus::NeedsLogin);
    assert_eq!(fx.live_consistent_for(), Some(uuid(0xA)));
}

struct Decide(QuitDecision);
impl Observer for Decide {
    fn quit_timed_out(&self) -> QuitDecision {
        self.0
    }
}

#[test]
fn quit_timeout_cancel_touches_nothing_and_force_kill_proceeds() {
    let (fx, a, _b) = two_profiles();
    fx.host.set(|s| s.quit = QuitBehavior::TimeoutAlways);
    let mut store = fx.store();
    let before = std::fs::read(fx.data_dir.join("config.json")).unwrap();
    let err = fx
        .engine()
        .switch_to(&mut store, a, &Decide(QuitDecision::Cancel))
        .unwrap_err();
    assert!(
        matches!(
            err,
            EngineError::Step {
                step: Step::Quit,
                ..
            }
        ),
        "{err:?}"
    );
    assert_eq!(
        std::fs::read(fx.data_dir.join("config.json")).unwrap(),
        before
    );
    assert!(!fx.paths.switch_journal().exists());

    fx.engine()
        .switch_to(&mut store, a, &Decide(QuitDecision::ForceKill))
        .unwrap();
    assert_eq!(fx.host.set(|s| s.force_kills), 1);
    assert_eq!(fx.live_consistent_for(), Some(uuid(0xA)));
}

#[test]
fn quit_for_update_aborts() {
    let (fx, a, _b) = two_profiles();
    fx.host.set(|s| s.quit = QuitBehavior::ExitForUpdate);
    let mut store = fx.store();
    let err = fx
        .engine()
        .switch_to(&mut store, a, &NullObserver)
        .unwrap_err();
    assert!(matches!(err, EngineError::UpdateInProgress), "{err:?}");
    assert_eq!(fx.live_uuid(), Some(uuid(0xB)));
}

#[test]
fn dirty_cookies_journal_aborts_capture() {
    let (fx, a, _b) = two_profiles();
    fx.host
        .set(|s| s.quit = QuitBehavior::ExitLeavingCookiesJournal);
    let mut store = fx.store();
    let err = fx
        .engine()
        .switch_to(&mut store, a, &NullObserver)
        .unwrap_err();
    assert!(
        matches!(err, EngineError::Vault(mca_core::VaultError::NotEmpty(_))),
        "{err:?}"
    );
    assert_eq!(fx.live_uuid(), Some(uuid(0xB)));
}

#[test]
fn claude_respawning_before_restore_stops_engine() {
    let (fx, a, _b) = two_profiles();
    // instances() is called: quit (1), wait for exit (2), confirm clean (3), before restore (4).
    fx.host
        .set(|s| s.respawn_after_checks = Some(s.instance_checks + 4));
    let mut store = fx.store();
    let err = fx
        .engine()
        .switch_to(&mut store, a, &NullObserver)
        .unwrap_err();
    assert!(matches!(err, EngineError::ClaudeRunning), "{err:?}");
    assert_eq!(fx.live_consistent_for(), Some(uuid(0xB)));
    no_temp_leftovers(&fx, &store);
}

#[test]
fn verify_outcomes() {
    let (fx, a, b) = two_profiles();
    let mut store = fx.store();
    fx.host.set(|s| s.launch = LaunchBehavior::Nothing);
    let out = fx.engine().switch_to(&mut store, a, &NullObserver).unwrap();
    assert_eq!(out.verify, VerifyOutcome::Unverified);

    fx.host
        .set(|s| s.launch = LaunchBehavior::WriteOtherUuid(uuid(0xD)));
    let out = fx.engine().switch_to(&mut store, b, &NullObserver).unwrap();
    assert_eq!(out.verify, VerifyOutcome::Mismatch(uuid(0xD)));
    assert!(matches!(
        store.get(b).unwrap().status,
        ProfileStatus::Broken { .. }
    ));
}

#[test]
fn verify_logged_out_marks_needs_login() {
    let (fx, a, _b) = two_profiles();
    let mut store = fx.store();
    fx.host.set(|s| s.launch = LaunchBehavior::LogOut);
    let out = fx.engine().switch_to(&mut store, a, &NullObserver).unwrap();
    assert_eq!(out.verify, VerifyOutcome::LoggedOut);
    assert_eq!(store.get(a).unwrap().status, ProfileStatus::NeedsLogin);
}

#[test]
fn guard_rejects_untested_version_and_fingerprint_change() {
    let (fx, a, _b) = two_profiles();
    let mut store = fx.store();
    fx.host.set(|s| s.install.version = Some("99.0.0".into()));
    let err = fx
        .engine()
        .switch_to(&mut store, a, &NullObserver)
        .unwrap_err();
    assert!(
        matches!(
            err,
            EngineError::Guard(mca_core::GuardError::UntestedVersion { .. })
        ),
        "{err:?}"
    );
    assert_eq!(fx.host.set(|s| s.quits), 0);

    fx.host
        .set(|s| s.install.version = Some("6.28899.6".into()));
    *fx.keys.0.lock().unwrap() = Some(mca_core::Fingerprint("fp-lain".into()));
    let err = fx
        .engine()
        .switch_to(&mut store, a, &NullObserver)
        .unwrap_err();
    assert!(
        matches!(err, EngineError::FingerprintMismatch(_)),
        "{err:?}"
    );
    assert_eq!(store.get(a).unwrap().status, ProfileStatus::NeedsLogin);
    assert_eq!(fx.live_uuid(), Some(uuid(0xB)));
}

#[test]
fn needs_login_and_parallel_targets_are_rejected() {
    let (fx, a, _b) = two_profiles();
    let mut store = fx.store();
    store.set_status(a, ProfileStatus::NeedsLogin).unwrap();
    assert!(matches!(
        fx.engine().switch_to(&mut store, a, &NullObserver),
        Err(EngineError::TargetNotReady { .. })
    ));
}

/// Collect all fault points passed by a normal switch.
fn fault_points() -> Vec<String> {
    let (fx, a, _b) = two_profiles();
    let mut store = fx.store();
    fx.engine().switch_to(&mut store, a, &NullObserver).unwrap();
    fx.faults.hits()
}

#[test]
fn crash_injection_every_point_recovers_consistently() {
    let points = fault_points();
    assert!(points.len() > 20, "too few fault points: {points:?}");
    for point in points {
        let (mut fx, a, b) = two_profiles();
        fx.faults = FaultPlan::crash_at(point.clone());
        let mut store = fx.store();
        let res = fx.engine().switch_to(&mut store, a, &NullObserver);
        assert!(
            matches!(res, Err(EngineError::InjectedCrash(_))),
            "{point}: {res:?}"
        );

        // "Restart": a new process reloads the store, then recovery.
        let mut store = fx.store();
        let outcome = fx.engine().recover(&mut store, &NullObserver).unwrap();
        let live = fx.live_consistent_for();
        assert!(
            live == Some(uuid(0xA)) || live == Some(uuid(0xB)),
            "{point}: login mixed/broken after {outcome:?}"
        );
        match outcome {
            RecoveryOutcome::RolledBack | RecoveryOutcome::Discarded | RecoveryOutcome::Nothing => {
                assert_eq!(live, Some(uuid(0xB)), "{point}: {outcome:?}");
            }
            RecoveryOutcome::Completed(_) => assert_eq!(live, Some(uuid(0xA)), "{point}"),
        }
        no_temp_leftovers(&fx, &store);
        // Vault B (outgoing profile) is always intact and belongs to B.
        let meta = vault::verify(&fx.paths.vault(b)).unwrap();
        assert_eq!(meta.account_uuid, Some(uuid(0xB)), "{point}");

        // After recovery, the next switch still succeeds.
        let next = if live == Some(uuid(0xA)) { b } else { a };
        fx.faults = FaultPlan::default();
        fx.host.set(|s| s.default_running = true);
        fx.engine()
            .switch_to(&mut store, next, &NullObserver)
            .unwrap_or_else(|e| panic!("{point}: {e}"));
    }
}

#[test]
fn add_account_clears_without_sign_out_and_registers_new_login() {
    let (fx, a, b) = two_profiles();
    let mut store = fx.store();
    fx.host.set(|s| s.next_login = Some(uuid(0xC)));
    let out = fx.engine().add_account(&mut store, &NullObserver).unwrap();
    assert_eq!(out.previous, Some(b));
    let cancel = AtomicBool::new(false);
    let new = fx
        .engine()
        .wait_for_login(out.previous_uuid.as_ref(), Duration::from_secs(1), &cancel)
        .unwrap()
        .expect("new login");
    assert_eq!(new, uuid(0xC));
    let c = fx
        .engine()
        .register_login(&mut store, new, "Klien", None)
        .unwrap();
    assert_eq!(store.get(c).unwrap().name, "Klien");
    // B stays saved and can be used again; C is captured as well when it is switched out.
    fx.engine().switch_to(&mut store, b, &NullObserver).unwrap();
    assert_eq!(fx.live_consistent_for(), Some(uuid(0xB)));
    assert!(store.has_vault(c));
    fx.engine().switch_to(&mut store, c, &NullObserver).unwrap();
    assert_eq!(fx.live_consistent_for(), Some(uuid(0xC)));
    fx.engine().switch_to(&mut store, a, &NullObserver).unwrap();
    assert_eq!(fx.live_consistent_for(), Some(uuid(0xA)));
}

#[test]
fn mcp_per_profile_switch_keeps_org_settings() {
    let (fx, a, b) = two_profiles();
    let mut store = fx.store();
    store.update(a, |p| p.mcp = McpPolicy::PerProfile).unwrap();
    store.update(b, |p| p.mcp = McpPolicy::PerProfile).unwrap();
    let servers_b = json!({"fs-kantor": {"command": "npx", "args": ["fs"]}});
    mcp::write_live(&fx.data_dir, servers_b.as_object().unwrap()).unwrap();
    let servers_a = json!({"notes": {"command": "notes-mcp"}});
    mcp::write_store(&fx.paths.profile_mcp(a), servers_a.as_object().unwrap()).unwrap();

    fx.engine().switch_to(&mut store, a, &NullObserver).unwrap();
    assert_eq!(
        mcp::read_live(&fx.data_dir).unwrap().unwrap(),
        *servers_a.as_object().unwrap()
    );
    assert_eq!(
        mcp::read_store(&fx.paths.profile_mcp(b)).unwrap().unwrap(),
        *servers_b.as_object().unwrap()
    );
    let doc: serde_json::Value = serde_json::from_slice(
        &std::fs::read(fx.data_dir.join("claude_desktop_config.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(doc["coworkHipaaRestricted"], false);
    assert_eq!(doc["preferences"]["sidebarMode"], "chat");
}

#[test]
fn cli_default_follows_active_profile() {
    let (fx, a, b) = two_profiles();
    let mut store = fx.store();
    let dir_a = fx
        .tmp
        .path()
        .join("home")
        .join(".claude-profiles")
        .join("pribadi");
    store
        .update(a, |p| p.cli = CliLink::ConfigDir { dir: dir_a.clone() })
        .unwrap();
    fx.engine().switch_to(&mut store, a, &NullObserver).unwrap();
    assert_eq!(*fx.cli.default_dir.lock().unwrap(), Some(dir_a));
    fx.engine().switch_to(&mut store, b, &NullObserver).unwrap();
    assert_eq!(*fx.cli.default_dir.lock().unwrap(), None);
}

#[test]
fn global_swap_refuses_with_running_sessions_and_swaps_otherwise() {
    let (fx, a, b) = two_profiles();
    let mut store = fx.store();
    store.update(a, |p| p.cli = CliLink::GlobalSwap).unwrap();
    store.update(b, |p| p.cli = CliLink::GlobalSwap).unwrap();
    std::fs::write(fx.cli.credentials_path(), b"{\"creds\":\"B\"}").unwrap();
    std::fs::write(
        fx.cli.home.join(".claude.json"),
        br#"{"oauthAccount":{"who":"B"},"numStartups":1}"#,
    )
    .unwrap();

    fx.cli
        .running
        .lock()
        .unwrap()
        .push(mca_core::host::ProcInfo {
            pid: 1,
            name: "claude.exe".into(),
            exe: None,
        });
    let out = fx.engine().switch_to(&mut store, a, &NullObserver).unwrap();
    assert!(
        out.warnings
            .iter()
            .any(|w| w.contains("proses Claude Code")),
        "{:?}",
        out.warnings
    );
    assert_eq!(
        std::fs::read(fx.cli.credentials_path()).unwrap(),
        b"{\"creds\":\"B\"}"
    );

    // No running sessions: B's credentials are stored encrypted, then restored on return.
    fx.cli.running.lock().unwrap().clear();
    fx.host.set(|s| s.default_running = true);
    fx.engine().switch_to(&mut store, b, &NullObserver).unwrap(); // A leaves: save live credentials
    let secret = std::fs::read(fx.paths.cli_secret(a)).unwrap();
    assert!(
        !String::from_utf8_lossy(&secret).contains("creds"),
        "secret must be encrypted"
    );
}

#[test]
fn export_import_roundtrip_and_foreign_fingerprint() {
    let (fx, a, _b) = two_profiles();
    let mut store = fx.store();
    let out = fx.tmp.path().join("pribadi.mcaprofile");
    let profile = store.get(a).unwrap().clone();
    let fp = Some(mca_core::Fingerprint("fp-uji-1".into()));
    export::export_profile(
        &fx.paths,
        &profile,
        "passphrase-yang-panjang",
        true,
        None,
        fp.clone(),
        &out,
    )
    .unwrap();
    assert!(export::read_bundle(&out, "salah-passphrase-x").is_err());

    store.delete(a).unwrap();
    let bundle = export::read_bundle(&out, "passphrase-yang-panjang").unwrap();
    let rep = export::import_bundle(
        &mut store,
        bundle,
        fp.as_ref(),
        Some(&uuid(0xB)),
        ConflictPolicy::Skip,
    )
    .unwrap();
    assert!(rep.vault_imported, "{:?}", rep.notes);
    let id = rep.profile_id.unwrap();
    assert_eq!(store.get(id).unwrap().status, ProfileStatus::Ready);
    fx.engine()
        .switch_to(&mut store, id, &NullObserver)
        .unwrap();
    assert_eq!(fx.live_consistent_for(), Some(uuid(0xA)));

    // Another machine/user: metadata only.
    let bundle = export::read_bundle(&out, "passphrase-yang-panjang").unwrap();
    let other_fp = mca_core::Fingerprint("fp-mesin-lain".into());
    let rep = export::import_bundle(
        &mut store,
        bundle,
        Some(&other_fp),
        None,
        ConflictPolicy::Replace,
    )
    .unwrap();
    assert!(!rep.vault_imported);
    assert!(rep.replaced);
    assert_eq!(
        store.get(rep.profile_id.unwrap()).unwrap().status,
        ProfileStatus::NeedsLogin
    );
}

#[test]
fn parallel_conversion_moves_login_and_launches_instance() {
    let (fx, a, _b) = two_profiles();
    let mut store = fx.store();
    fx.engine().convert_to_parallel(&mut store, a).unwrap();
    let p = store.get(a).unwrap().clone();
    let dir = p.parallel_dir().unwrap().clone();
    assert!(!store.has_vault(a), "conversion must move, not copy");
    assert!(
        dir.join("Local State").is_file(),
        "Local State is seeded (Windows)"
    );
    assert!(!dir.join("ant-did").exists());
    let eff = mca_core::config::read_effective(&dir, &fx.layout.minimal).unwrap();
    assert_eq!(eff.identity(&fx.layout.minimal), Some(uuid(0xA)));
    // Switching to a parallel profile is rejected.
    assert!(matches!(
        fx.engine().switch_to(&mut store, a, &NullObserver),
        Err(EngineError::TargetIsParallel(_))
    ));

    fx.engine().launch_parallel(&mut store, a).unwrap();
    assert!(fx.host.set(|s| s.parallel_running.len()) == 1);
    assert!(fx.engine().parallel_running(&store, a).unwrap());
    // A default swap does not close parallel instances.
    let quits = fx.host.set(|s| s.quits);
    fx.engine().quit_parallel(&store, a).unwrap();
    assert_eq!(fx.host.set(|s| s.quits), quits + 1);

    fx.engine().convert_to_swap(&mut store, a, true).unwrap();
    assert!(store.has_vault(a));
    assert!(!dir.exists());
    fx.engine().switch_to(&mut store, a, &NullObserver).unwrap();
    assert_eq!(fx.live_consistent_for(), Some(uuid(0xA)));
}

#[test]
fn pending_journal_blocks_switch_until_recovered() {
    let (mut fx, a, _b) = two_profiles();
    fx.faults = FaultPlan::crash_at("Restore:intent");
    let mut store = fx.store();
    assert!(fx.engine().switch_to(&mut store, a, &NullObserver).is_err());
    fx.faults = FaultPlan::default();
    assert!(matches!(
        fx.engine().switch_to(&mut store, a, &NullObserver),
        Err(EngineError::PendingRecovery)
    ));
    assert!(fx.engine().pending().unwrap().is_some());
    assert_eq!(
        fx.engine().recover(&mut store, &NullObserver).unwrap(),
        RecoveryOutcome::RolledBack
    );
    fx.engine().switch_to(&mut store, a, &NullObserver).unwrap();
}
