//! Launcher mode (ADR-0005) tests with FakeHost: every account in its own folder, login
//! files are never swapped.

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use mca_core::engine::NullObserver;
use mca_core::launcher::{Keep, LauncherLogin, NEW_ACCOUNT_NAME};
use mca_core::model::{ProfileId, ProfileStatus};
use mca_core::testutil::{Fixture, uuid};

fn token(n: u8) -> String {
    format!("v10-{}", uuid(n).as_str())
}

/// Main account A is saved (Swap, default folder), the main Claude is running.
fn with_main() -> (Fixture, ProfileId) {
    let fx = Fixture::new();
    let mut store = fx.store();
    fx.write_login(&uuid(0xA), &token(0xA));
    let main = fx.engine().adopt_live(&mut store, "Utama", None).unwrap();
    // The real Claude refreshes the token when closed; turn that off so it is clear that the
    // app itself writes nothing to the main folder.
    fx.host.set(|s| {
        s.default_running = true;
        s.rotate_on_quit = false;
    });
    (fx, main)
}

/// Add a Launcher account that logs in as `n`. Returns its profile id.
fn add_launcher(fx: &Fixture, n: u8) -> ProfileId {
    let mut store = fx.store();
    fx.host.set(|s| s.next_login = Some(uuid(n)));
    let id = fx
        .engine()
        .add_launcher_account(&mut store, &NullObserver)
        .unwrap();
    let dir = store.require(id).unwrap().parallel_dir().unwrap().clone();
    let got = fx
        .engine()
        .wait_for_login_at(&dir, None, Duration::from_secs(1), &AtomicBool::new(false))
        .unwrap();
    assert_eq!(got, Some(uuid(n)));
    assert_eq!(
        fx.engine()
            .finish_launcher_login(&mut store, id, &NullObserver)
            .unwrap(),
        LauncherLogin::Saved(uuid(n))
    );
    id
}

#[test]
fn add_creates_own_folder_and_never_touches_main_login() {
    let (fx, _main) = with_main();
    let id = add_launcher(&fx, 0xC);
    let store = fx.store();
    let p = store.require(id).unwrap();
    let dir = p.parallel_dir().unwrap().clone();

    assert_eq!(p.name, NEW_ACCOUNT_NAME);
    assert_eq!(p.status, ProfileStatus::Ready);
    assert_eq!(p.account_uuid, Some(uuid(0xC)));
    assert!(dir.starts_with(&fx.paths.instances_root));
    // The os_crypt key is seeded; the device identity file is never copied.
    assert!(dir.join("Local State").is_file());
    assert!(!dir.join("ant-did").exists());
    // The main login does not change in the slightest.
    assert_eq!(fx.live_uuid(), Some(uuid(0xA)));
    assert_eq!(fx.live_token(), Some(token(0xA)));
    // One Claude at a time (default): the main Claude is closed, the new instance runs.
    let (default_running, running, launches) = fx.host.set(|s| {
        (
            s.default_running,
            s.parallel_running.clone(),
            s.launches.clone(),
        )
    });
    assert!(!default_running);
    assert_eq!(running, vec![dir.clone()]);
    assert_eq!(launches, vec![Some(dir)]);
}

#[test]
fn open_profile_closes_other_claudes_when_one_at_a_time() {
    let (fx, main) = with_main();
    let b = add_launcher(&fx, 0xB);
    let c = add_launcher(&fx, 0xC);
    let mut store = fx.store();
    let dir_b = store.require(b).unwrap().parallel_dir().unwrap().clone();
    let dir_c = store.require(c).unwrap().parallel_dir().unwrap().clone();
    assert_eq!(
        fx.host.set(|s| s.parallel_running.clone()),
        vec![dir_c.clone()]
    );

    let out = fx
        .engine()
        .open_profile(&mut store, b, &NullObserver)
        .unwrap();
    assert_eq!(out.closed, 1);
    assert!(!out.already_running);
    assert_eq!(
        fx.host.set(|s| s.parallel_running.clone()),
        vec![dir_b.clone()]
    );

    // Reopening a profile that is already running: nothing is closed, only brought to front.
    let out = fx
        .engine()
        .open_profile(&mut store, b, &NullObserver)
        .unwrap();
    assert_eq!(out.closed, 0);
    assert!(out.already_running);
    assert_eq!(fx.host.set(|s| s.parallel_running.len()), 1);

    // Back to the main account: the Launcher instance is closed, then the main Claude opens
    // without a swap.
    let closed = fx
        .engine()
        .close_launchers_for_swap(&store, &NullObserver)
        .unwrap();
    assert_eq!(closed, 1);
    let sw = fx
        .engine()
        .switch_to(&mut store, main, &NullObserver)
        .unwrap();
    assert!(sw.noop);
    let (default_running, running) = fx
        .host
        .set(|s| (s.default_running, s.parallel_running.clone()));
    assert!(default_running);
    assert!(running.is_empty());
    assert_eq!(fx.live_token(), Some(token(0xA)));
}

#[test]
fn open_profile_keeps_others_when_parallel_allowed() {
    let (mut fx, _main) = with_main();
    fx.settings.parallel.one_at_a_time = false;
    fx.host.set(|s| s.default_running = true);
    let b = add_launcher(&fx, 0xB);
    assert!(
        fx.host.set(|s| s.default_running),
        "the main Claude keeps running"
    );
    let mut store = fx.store();
    fx.engine()
        .open_profile(&mut store, b, &NullObserver)
        .unwrap();
    assert!(fx.host.set(|s| s.default_running));
    assert_eq!(
        fx.engine()
            .close_launchers_for_swap(&store, &NullObserver)
            .unwrap(),
        0
    );
}

#[test]
fn close_others_ignores_foreign_instances() {
    let (fx, _main) = with_main();
    let b = add_launcher(&fx, 0xB);
    let foreign = fx.tmp.path().join("alat-lain");
    fx.host.set(|s| {
        s.default_running = true;
        s.parallel_running.push(foreign.clone());
    });
    let store = fx.store();
    let dir_b = store.require(b).unwrap().parallel_dir().unwrap().clone();
    let closed = fx
        .engine()
        .close_others(&store, Keep::Dir(&dir_b), &NullObserver)
        .unwrap();
    assert_eq!(closed, 1, "only the main Claude");
    let running = fx.host.set(|s| s.parallel_running.clone());
    assert!(running.contains(&foreign));
    assert!(running.contains(&dir_b));
}

#[test]
fn duplicate_login_discards_new_profile() {
    let (fx, _main) = with_main();
    let mut store = fx.store();
    fx.host.set(|s| s.next_login = Some(uuid(0xA)));
    let id = fx
        .engine()
        .add_launcher_account(&mut store, &NullObserver)
        .unwrap();
    let dir = store.require(id).unwrap().parallel_dir().unwrap().clone();
    let res = fx
        .engine()
        .finish_launcher_login(&mut store, id, &NullObserver)
        .unwrap();
    assert_eq!(
        res,
        LauncherLogin::Duplicate {
            existing: "Utama".into()
        }
    );
    assert!(store.get(id).is_none());
    assert!(!dir.exists());
    assert!(fx.host.set(|s| s.parallel_running.is_empty()));
}

#[test]
fn sync_tracks_login_and_logout_in_launcher_folder() {
    let (fx, _main) = with_main();
    let mut store = fx.store();
    let id = fx
        .engine()
        .create_parallel_profile(&mut store, "Klien")
        .unwrap();
    assert!(!fx.engine().sync_launcher_identities(&mut store).unwrap());
    assert_eq!(store.require(id).unwrap().status, ProfileStatus::NeedsLogin);

    // The user logs in through this profile's Claude window.
    fx.host.set(|s| s.next_login = Some(uuid(0xD)));
    fx.engine().launch_parallel(&mut store, id).unwrap();
    assert!(fx.engine().sync_launcher_identities(&mut store).unwrap());
    let p = store.require(id).unwrap();
    assert_eq!(p.status, ProfileStatus::Ready);
    assert_eq!(p.account_uuid, Some(uuid(0xD)));

    // Logout in that window: status becomes needs login, the recorded account stays.
    let dir = p.parallel_dir().unwrap().clone();
    std::fs::write(dir.join("config.json"), "{}").unwrap();
    std::fs::remove_file(dir.join("config.json.journal")).unwrap();
    assert!(fx.engine().sync_launcher_identities(&mut store).unwrap());
    let p = store.require(id).unwrap();
    assert_eq!(p.status, ProfileStatus::NeedsLogin);
    assert_eq!(p.account_uuid, Some(uuid(0xD)));
    assert!(!fx.engine().sync_launcher_identities(&mut store).unwrap());
}

#[test]
fn sync_marks_duplicate_login_as_broken() {
    let (fx, _main) = with_main();
    let mut store = fx.store();
    let id = fx
        .engine()
        .create_parallel_profile(&mut store, "Salah")
        .unwrap();
    fx.host.set(|s| s.next_login = Some(uuid(0xA)));
    fx.engine().launch_parallel(&mut store, id).unwrap();
    assert!(fx.engine().sync_launcher_identities(&mut store).unwrap());
    assert!(matches!(
        store.require(id).unwrap().status,
        ProfileStatus::Broken { .. }
    ));
    assert!(!fx.engine().sync_launcher_identities(&mut store).unwrap());
}

/// Claude newer than the manifest's tested range (e.g. Claude 18 on macOS): Launcher mode keeps
/// working, including onboarding (saving the main account) and bringing up the main account.
/// Only a real login swap in the main folder is refused, and the main login is not captured.
#[test]
fn untested_claude_version_only_blocks_login_swap() {
    let fx = Fixture::new();
    fx.host.set(|s| s.install.version = Some("99.0.0".into()));
    fx.write_login(&uuid(0xA), &token(0xA));
    let mut store = fx.store();
    let main = fx.engine().adopt_live(&mut store, "Utama", None).unwrap();
    assert_eq!(store.require(main).unwrap().account_uuid, Some(uuid(0xA)));
    assert!(
        !store.has_vault(main),
        "no vault capture on an untested version"
    );

    let b = add_launcher(&fx, 0xB);
    let mut store = fx.store();
    fx.engine()
        .open_profile(&mut store, b, &NullObserver)
        .unwrap();

    // The main account is the live login: opening it only starts Claude.
    let out = fx
        .engine()
        .switch_to(&mut store, main, &NullObserver)
        .unwrap();
    assert!(out.noop);

    // A second main-folder account would need a swap: refused, files untouched.
    fx.write_login(&uuid(0xC), &token(0xC));
    let other = fx.engine().adopt_live(&mut store, "Kedua", None).unwrap();
    fx.host.set(|s| s.default_running = false);
    let err = fx
        .engine()
        .switch_to(&mut store, main, &NullObserver)
        .unwrap_err();
    assert!(
        matches!(
            err,
            mca_core::EngineError::Guard(mca_core::GuardError::UntestedVersion { .. })
        ),
        "{err:?}"
    );
    assert_eq!(fx.live_uuid(), Some(uuid(0xC)));
    assert_eq!(fx.live_token(), Some(token(0xC)));
    assert!(!store.has_vault(other));
}
