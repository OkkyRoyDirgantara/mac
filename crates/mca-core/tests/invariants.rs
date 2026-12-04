//! Invariant property test (docs/07-testing.md §3.2): a random sequence of operations never
//! produces two profiles with the same `account_uuid`, never writes a capture into a profile
//! with a different UUID, and the live login is always consistent (not mixed).

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use mca_core::engine::{FaultPlan, NullObserver};
use mca_core::store::ProfileStore;
use mca_core::testutil::{Fixture, uuid};
use mca_core::vault;
use proptest::prelude::*;

#[derive(Clone, Debug)]
enum Op {
    Switch(usize),
    SwitchCrash(usize, usize),
    Add,
    ToParallel(usize),
    ToSwap(usize),
    Delete(usize),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => (0usize..8).prop_map(Op::Switch),
        3 => (0usize..8, 0usize..60).prop_map(|(i, c)| Op::SwitchCrash(i, c)),
        1 => Just(Op::Add),
        1 => (0usize..8).prop_map(Op::ToParallel),
        1 => (0usize..8).prop_map(Op::ToSwap),
        1 => (0usize..8).prop_map(Op::Delete),
    ]
}

const POINTS: &[&str] = &[
    "Snapshot:before",
    "Snapshot:intent",
    "Snapshot:done",
    "Identify:intent",
    "Capture:intent",
    "capture.after_auth",
    "capture.before_swap",
    "capture.mid_swap",
    "Capture:before_done",
    "Restore:intent",
    "restore.after_config",
    "restore.after_delete",
    "restore.after_file",
    "Restore:before_done",
    "Restore:done",
    "CliDefault:intent",
    "Launch:intent",
    "Launch:done",
];

fn check(fx: &Fixture) -> Result<(), TestCaseError> {
    // ProfileStore::load checks that UUIDs are unique.
    let store = ProfileStore::load(&fx.paths).map_err(|e| TestCaseError::fail(e.to_string()))?;
    for p in store.list() {
        let v = fx.paths.vault(p.id);
        if vault::exists(&v) {
            let meta = vault::verify(&v).map_err(|e| TestCaseError::fail(e.to_string()))?;
            prop_assert_eq!(
                &meta.account_uuid,
                &p.account_uuid,
                "vault {} belongs to another account",
                p.name
            );
        }
        prop_assert!(!v.with_file_name("vault.tmp").exists());
    }
    if fx.live_uuid().is_some() {
        prop_assert!(fx.live_consistent_for().is_some(), "live login is mixed");
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 24, max_shrink_iters: 50, .. ProptestConfig::default() })]

    #[test]
    fn random_operations_keep_invariants(ops in proptest::collection::vec(op(), 1..12)) {
        let mut fx = Fixture::new();
        let mut store = fx.store();
        fx.write_login(&uuid(1), &format!("v10-{}", uuid(1).as_str()));
        fx.engine().adopt_live(&mut store, "Satu", None).unwrap();
        fx.write_login(&uuid(2), &format!("v10-{}", uuid(2).as_str()));
        fx.engine().adopt_live(&mut store, "Dua", None).unwrap();
        let mut next_account = 3u8;

        for op in ops {
            fx.host.set(|s| s.default_running = true);
            let ids: Vec<_> = store.list().iter().map(|p| p.id).collect();
            if ids.is_empty() { break; }
            let pick = |i: usize| ids[i % ids.len()];
            match op {
                Op::Switch(i) => { let _ = fx.engine().switch_to(&mut store, pick(i), &NullObserver); }
                Op::SwitchCrash(i, c) => {
                    fx.faults = FaultPlan::crash_at(POINTS[c % POINTS.len()]);
                    let _ = fx.engine().switch_to(&mut store, pick(i), &NullObserver);
                    fx.faults = FaultPlan::default();
                    store = fx.store();
                    fx.engine().recover(&mut store, &NullObserver).map_err(|e| TestCaseError::fail(e.to_string()))?;
                }
                Op::Add => {
                    let u = uuid(next_account);
                    next_account += 1;
                    fx.host.set(|s| s.next_login = Some(u.clone()));
                    if let Ok(out) = fx.engine().add_account(&mut store, &NullObserver) {
                        let cancel = AtomicBool::new(false);
                        if let Ok(Some(new)) = fx.engine().wait_for_login(out.previous_uuid.as_ref(), Duration::from_millis(200), &cancel) {
                            let _ = fx.engine().register_login(&mut store, new, &format!("Akun {next_account}"), None);
                        }
                    }
                }
                Op::ToParallel(i) => { let _ = fx.engine().convert_to_parallel(&mut store, pick(i)); }
                Op::ToSwap(i) => {
                    let _ = fx.engine().quit_parallel(&store, pick(i));
                    let _ = fx.engine().convert_to_swap(&mut store, pick(i), true);
                }
                Op::Delete(i) => {
                    let id = pick(i);
                    let live_owner = fx.live_uuid().and_then(|u| store.find_by_uuid(&u).map(|p| p.id));
                    if live_owner != Some(id) && !store.get(id).unwrap().is_parallel() {
                        store.delete(id).unwrap();
                    }
                }
            }
            check(&fx)?;
        }
    }
}
