//! Background threads: the IPC server (single instance + commands from `mca`) and the
//! polling watcher.
//!
//! The watcher polls (processes + files, every ~2.5 seconds) instead of using `notify`:
//! the "active" status depends on Claude processes, which produce no file events, and
//! polling one small folder is cheap.

use std::time::Duration;

use async_channel::Sender;
use mca_core::ipc::{Request, Response};
use mca_core::parallel::{UpdateWatchdog, WatchdogEvent};
use mca_platform::ipc::IpcServer;

use crate::model::{SvcCell, UiEvent};
use crate::services::Snapshot;

pub const POLL: Duration = Duration::from_millis(2500);

pub fn spawn_ipc(server: IpcServer, cell: SvcCell, tx: Sender<UiEvent>) {
    let spawned = std::thread::Builder::new()
        .name("mca-ipc".into())
        .spawn(move || {
            server.serve(|req, send| match req {
                Request::Show => {
                    let _ = tx.send_blocking(UiEvent::ShowMain);
                    send(Response::Ok);
                }
                Request::QuickSwitcher => {
                    let _ = tx.send_blocking(UiEvent::QuickSwitcher);
                    send(Response::Ok);
                }
                Request::Reload => {
                    let _ = tx.send_blocking(UiEvent::Reload);
                    send(Response::Ok);
                }
                Request::Status => {
                    let svc = cell.get();
                    let busy = svc.op.try_lock().is_err();
                    let s = Snapshot::compute(&svc);
                    send(Response::Status {
                        active: s.status.active_profile,
                        running: s.status.running,
                        busy,
                    });
                }
                Request::Switch { profile_id } => {
                    let (reply, rx) = async_channel::unbounded();
                    if tx
                        .send_blocking(UiEvent::SwitchFromIpc {
                            profile: profile_id,
                            reply,
                        })
                        .is_err()
                    {
                        send(Response::Error {
                            message: "aplikasi sedang menutup".into(),
                        });
                        return;
                    }
                    while let Ok(r) = rx.recv_blocking() {
                        let last = matches!(r, Response::Done { .. } | Response::Error { .. });
                        send(r);
                        if last {
                            break;
                        }
                    }
                }
            });
        });
    if let Err(e) = spawned {
        tracing::error!("IPC thread: {e}");
    }
}

pub fn spawn_watcher(cell: SvcCell, tx: Sender<UiEvent>) {
    let spawned = std::thread::Builder::new()
        .name("mca-watch".into())
        .spawn(move || {
            let mut last: Option<Snapshot> = None;
            let mut watchdog = UpdateWatchdog::default();
            loop {
                let svc = cell.get();
                // While an engine operation is running, the interim status is useless (and
                // slows the engine down): skip it.
                let idle = match svc.op.try_lock() {
                    Ok(_guard) => {
                        // Login / logout done in a Launcher profile's Claude window.
                        if let Ok(mut store) = svc.store()
                            && let Err(e) = svc.engine().sync_launcher_identities(&mut store)
                        {
                            tracing::debug!("profile account sync: {e}");
                        }
                        true
                    }
                    Err(_) => false,
                };
                if idle {
                    let snap = Snapshot::compute(&svc);
                    let ev = watchdog.tick(
                        &snap.status.parallel_running,
                        snap.status.running,
                        snap.status
                            .install
                            .as_ref()
                            .and_then(|i| i.version.as_deref()),
                        snap.status.install.as_ref().map(|i| i.kind),
                    );
                    if let Some(WatchdogEvent::RelaunchSuggested(ids)) = ev
                        && tx.send_blocking(UiEvent::WatchdogRelaunch(ids)).is_err()
                    {
                        return;
                    }
                    let changed = last.as_ref().is_none_or(|l| !l.same_as(&snap));
                    if changed {
                        last = Some(snap.clone());
                        if tx.send_blocking(UiEvent::Snapshot(Box::new(snap))).is_err() {
                            return;
                        }
                    }
                }
                std::thread::sleep(POLL);
            }
        });
    if let Err(e) = spawned {
        tracing::error!("watcher thread: {e}");
    }
}
