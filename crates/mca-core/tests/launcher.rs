//! Tes mode Launcher (ADR-0005) dengan FakeHost: setiap akun di folder sendiri, file
//! login tidak pernah ditukar.

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use mca_core::engine::NullObserver;
use mca_core::launcher::{Keep, LauncherLogin, NEW_ACCOUNT_NAME};
use mca_core::model::{ProfileId, ProfileStatus};
use mca_core::testutil::{Fixture, uuid};

fn token(n: u8) -> String {
    format!("v10-{}", uuid(n).as_str())
}

/// Akun utama A tersimpan (Swap, folder default), Claude utama berjalan.
fn with_main() -> (Fixture, ProfileId) {
    let fx = Fixture::new();
    let mut store = fx.store();
    fx.write_login(&uuid(0xA), &token(0xA));
    let main = fx.engine().adopt_live(&mut store, "Utama", None).unwrap();
    // Claude asli me-refresh token saat ditutup; matikan supaya terlihat bahwa aplikasi
    // sendiri tidak menulis apa pun ke folder utama.
    fx.host.set(|s| {
        s.default_running = true;
        s.rotate_on_quit = false;
    });
    (fx, main)
}

/// Tambah akun Launcher yang login sebagai `n`. Mengembalikan id profilnya.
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
    // Kunci os_crypt di-seed; file identitas perangkat tidak pernah disalin.
    assert!(dir.join("Local State").is_file());
    assert!(!dir.join("ant-did").exists());
    // Login utama tidak berubah sedikit pun.
    assert_eq!(fx.live_uuid(), Some(uuid(0xA)));
    assert_eq!(fx.live_token(), Some(token(0xA)));
    // Satu Claude sekaligus (default): Claude utama ditutup, instance baru berjalan.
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

    // Membuka lagi profil yang sudah berjalan: tidak ada yang ditutup, hanya dibawa ke depan.
    let out = fx
        .engine()
        .open_profile(&mut store, b, &NullObserver)
        .unwrap();
    assert_eq!(out.closed, 0);
    assert!(out.already_running);
    assert_eq!(fx.host.set(|s| s.parallel_running.len()), 1);

    // Kembali ke akun utama: instance Launcher ditutup, lalu Claude utama dibuka tanpa swap.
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
        "Claude utama tetap berjalan"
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
    assert_eq!(closed, 1, "hanya Claude utama");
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

    // Pengguna login di jendela Claude profil ini.
    fx.host.set(|s| s.next_login = Some(uuid(0xD)));
    fx.engine().launch_parallel(&mut store, id).unwrap();
    assert!(fx.engine().sync_launcher_identities(&mut store).unwrap());
    let p = store.require(id).unwrap();
    assert_eq!(p.status, ProfileStatus::Ready);
    assert_eq!(p.account_uuid, Some(uuid(0xD)));

    // Logout di jendela itu: status perlu login, akun yang tercatat tetap.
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
