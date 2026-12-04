//! App state (`AppModel`) and engine operations.
//!
//! Every operation that touches Claude runs on a separate thread. That thread
//! reports to the UI via `UiEvent` (async-channel), and the event loop on the main
//! thread forwards it to `AppModel::handle`.

use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use async_channel::Sender;
use gpui_kit::*;
use mca_core::cli as cc;
use mca_core::engine::{CancelFlag, Observer, QuitDecision, RecoveryOutcome, Step, VerifyOutcome};
use mca_core::export::{self, ConflictPolicy};
use mca_core::ipc::Response;
use mca_core::launcher::{LOGIN_TIMEOUT, LauncherLogin};
use mca_core::settings::{AccountMode, RelaunchPolicy, Settings};
use mca_core::{
    AccountUuid, CliLink, McpPolicy, Profile, ProfileColor, ProfileId, ProfileStatus, mcp,
};

use crate::services::{Services, Snapshot};

/// A `Services` holder that can be replaced (settings changed) and read from other threads.
#[derive(Clone)]
pub struct SvcCell(Arc<RwLock<Arc<Services>>>);

impl SvcCell {
    pub fn new(svc: Arc<Services>) -> Self {
        SvcCell(Arc::new(RwLock::new(svc)))
    }
    pub fn get(&self) -> Arc<Services> {
        self.0.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
    fn set(&self, svc: Arc<Services>) {
        *self.0.write().unwrap_or_else(|e| e.into_inner()) = svc;
    }
}

/// Messages to the main thread (from the tray, hotkeys, IPC, the watcher, and operation threads).
pub enum UiEvent {
    ShowMain,
    QuickSwitcher,
    Switch(ProfileId),
    SwitchFromIpc {
        profile: ProfileId,
        reply: Sender<Response>,
    },
    Reload,
    Menu(String),
    Hotkey(u32),
    Snapshot(Box<Snapshot>),
    Progress {
        op: u64,
        step: Step,
    },
    Warning {
        op: u64,
        message: String,
    },
    QuitTimedOut {
        op: u64,
        reply: Sender<QuitDecision>,
    },
    OpFinished {
        op: u64,
        outcome: OpOutcome,
    },
    AddWaiting {
        launcher: bool,
    },
    LoginDetected {
        uuid: AccountUuid,
        /// The Launcher profile already created for this login (Swap mode: `None`).
        profile: Option<ProfileId>,
    },
    LoginMissing {
        previous: Option<ProfileId>,
        /// The Launcher profile that remains with the needs login status.
        pending: Option<ProfileId>,
    },
    /// The add account flow finished with no further action needed.
    AddEnded,
    Doctor(String),
    Select(ProfileId),
    WatchdogRelaunch(Vec<ProfileId>),
}

#[derive(Clone, Debug)]
pub enum OpOutcome {
    Ok(String),
    Warn(String),
    Err(String),
    /// Finished without a message (e.g. a flow that continues in the UI).
    Silent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

/// Events for the view (notifications, profile selection, diagnostic report).
pub enum AppEvent {
    Toast(ToastKind, String),
    Select(ProfileId),
    Doctor(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpKind {
    Switch,
    Add,
    Other,
}

pub struct BusyOp {
    pub id: u64,
    pub kind: OpKind,
    pub title: String,
    pub steps: Vec<Step>,
    pub warnings: Vec<String>,
    pub cancel: CancelFlag,
    pub cancel_requested: bool,
    /// Add account: Claude has been opened without a login, waiting for the user to log in.
    pub waiting_login: bool,
    /// The account being worked on (progress is shown in its row).
    pub target: Option<ProfileId>,
    ipc: Option<Sender<Response>>,
}

impl BusyOp {
    /// Cancel is only meaningful before Claude's files are modified (and while waiting for login).
    pub fn can_cancel(&self) -> bool {
        match self.kind {
            OpKind::Switch | OpKind::Add => {
                self.waiting_login || !self.steps.iter().any(|s| s.modifies_claude())
            }
            OpKind::Other => false,
        }
    }
}

pub enum AddFlow {
    /// Claude was opened without a login; waiting for the user to log in.
    Waiting { launcher: bool },
    /// A new login was detected; ask for the profile name.
    Detected {
        uuid: AccountUuid,
        profile: Option<ProfileId>,
    },
    /// No new login (cancelled / timed out).
    Missing {
        previous: Option<ProfileId>,
        pending: Option<ProfileId>,
    },
}

pub struct AppModel {
    pub cell: SvcCell,
    pub tx: Sender<UiEvent>,
    pub snap: Snapshot,
    pub loaded: bool,
    pub busy: Option<BusyOp>,
    pub add: Option<AddFlow>,
    pub quit_prompt: Option<Sender<QuitDecision>>,
    pub relaunch_suggest: Vec<ProfileId>,
    /// The last message (also sent as a notification when the window is open).
    pub last_message: Option<(ToastKind, String)>,
    next_op: u64,
}

impl EventEmitter<AppEvent> for AppModel {}

/// Engine observer that forwards progress to the main thread.
pub struct UiObserver {
    op: u64,
    tx: Sender<UiEvent>,
    cancel: CancelFlag,
}

impl UiObserver {
    fn send(&self, ev: UiEvent) {
        let _ = self.tx.send_blocking(ev);
    }
}

impl Observer for UiObserver {
    fn step(&self, step: Step, _detail: &str) {
        self.send(UiEvent::Progress { op: self.op, step });
    }
    fn warn(&self, msg: &str) {
        self.send(UiEvent::Warning {
            op: self.op,
            message: msg.to_string(),
        });
    }
    fn quit_timed_out(&self) -> QuitDecision {
        let (reply, rx) = async_channel::bounded(1);
        self.send(UiEvent::QuitTimedOut { op: self.op, reply });
        rx.recv_blocking().unwrap_or(QuitDecision::Cancel)
    }
    fn cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }
}

pub fn verify_text(v: &VerifyOutcome) -> &'static str {
    match v {
        VerifyOutcome::Verified => "terverifikasi",
        VerifyOutcome::Unverified => {
            "belum terverifikasi (Claude belum menulis bukti dalam batas waktu)"
        }
        VerifyOutcome::Mismatch(_) => "gagal: Claude memuat akun lain",
        VerifyOutcome::LoggedOut => "Claude meminta login ulang",
        VerifyOutcome::Skipped => "Claude tidak dibuka",
    }
}

fn err(e: impl std::fmt::Display) -> OpOutcome {
    OpOutcome::Err(e.to_string())
}

impl AppModel {
    pub fn new(cell: SvcCell, tx: Sender<UiEvent>) -> Self {
        AppModel {
            cell,
            tx,
            snap: Snapshot::default(),
            loaded: false,
            busy: None,
            add: None,
            quit_prompt: None,
            relaunch_suggest: vec![],
            last_message: None,
            next_op: 1,
        }
    }

    pub fn svc(&self) -> Arc<Services> {
        self.cell.get()
    }

    pub fn settings(&self) -> Settings {
        self.svc().settings.clone()
    }

    pub fn toast(&mut self, kind: ToastKind, text: impl Into<String>, cx: &mut Context<Self>) {
        let text = text.into();
        match kind {
            ToastKind::Error => tracing::warn!("{text}"),
            _ => tracing::info!("{text}"),
        }
        self.last_message = Some((kind, text.clone()));
        cx.emit(AppEvent::Toast(kind, text));
        cx.notify();
    }

    /// Recomputes the snapshot on a background thread.
    pub fn refresh(&self) {
        let svc = self.svc();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let s = Snapshot::compute(&svc);
            let _ = tx.send_blocking(UiEvent::Snapshot(Box::new(s)));
        });
    }

    // ------------------------------------------------------------------ runner

    fn start_op(
        &mut self,
        kind: OpKind,
        title: impl Into<String>,
        ipc: Option<Sender<Response>>,
        cx: &mut Context<Self>,
        work: impl FnOnce(&Services, &UiObserver) -> OpOutcome + Send + 'static,
    ) -> bool {
        if let Some(b) = &self.busy {
            let msg = format!("Tunggu \"{}\" selesai dulu.", b.title);
            if let Some(ipc) = ipc {
                let _ = ipc.send_blocking(Response::Error {
                    message: msg.clone(),
                });
            }
            self.toast(ToastKind::Warning, msg, cx);
            return false;
        }
        let id = self.next_op;
        self.next_op += 1;
        let cancel = CancelFlag::default();
        self.busy = Some(BusyOp {
            id,
            kind,
            title: title.into(),
            steps: vec![],
            warnings: vec![],
            cancel: cancel.clone(),
            cancel_requested: false,
            waiting_login: false,
            target: None,
            ipc,
        });
        let obs = UiObserver {
            op: id,
            tx: self.tx.clone(),
            cancel,
        };
        let svc = self.svc();
        let tx = self.tx.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("mca-op-{id}"))
            .spawn(move || {
                let outcome = {
                    let _guard = svc.op.lock().unwrap_or_else(|e| e.into_inner());
                    std::panic::catch_unwind(AssertUnwindSafe(|| work(&svc, &obs))).unwrap_or_else(
                        |_| {
                            OpOutcome::Err(
                                "operasi berhenti karena galat internal; lihat log".into(),
                            )
                        },
                    )
                };
                let _ = tx.send_blocking(UiEvent::OpFinished { op: id, outcome });
            });
        if let Err(e) = spawned {
            self.busy = None;
            self.toast(
                ToastKind::Error,
                format!("tidak bisa memulai operasi: {e}"),
                cx,
            );
            return false;
        }
        cx.notify();
        true
    }

    /// Small store edits (name, color, …) directly on the main thread.
    /// Rejected while an engine operation is running so they don't overwrite each other.
    fn edit_store(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&Services, &mut mca_core::store::ProfileStore) -> Result<Option<String>, String>,
    ) {
        let svc = self.svc();
        let Ok(_guard) = svc.op.try_lock() else {
            self.toast(
                ToastKind::Warning,
                "Tunggu operasi yang sedang berjalan selesai.",
                cx,
            );
            return;
        };
        let result = svc
            .store()
            .map_err(|e| e.to_string())
            .and_then(|mut store| {
                let r = f(&svc, &mut store);
                self.snap.profiles = store.list().to_vec();
                r
            });
        match result {
            Ok(Some(msg)) => self.toast(ToastKind::Success, msg, cx),
            Ok(None) => {}
            Err(e) => self.toast(ToastKind::Error, e, cx),
        }
        self.refresh();
        cx.notify();
    }

    // ------------------------------------------------------------------ event

    pub fn handle(&mut self, ev: UiEvent, cx: &mut Context<Self>) {
        match ev {
            UiEvent::Snapshot(s) => {
                let first = !self.loaded;
                self.loaded = true;
                if !s.same_as(&self.snap) || first {
                    self.snap = *s;
                    cx.notify();
                }
            }
            UiEvent::Progress { op, step } => {
                if let Some(b) = self.busy.as_mut().filter(|b| b.id == op) {
                    if b.steps.last() != Some(&step) {
                        b.steps.push(step);
                    }
                    if let Some(ipc) = &b.ipc {
                        let _ = ipc.send_blocking(Response::Progress {
                            step: step.label().to_string(),
                        });
                    }
                    cx.notify();
                }
            }
            UiEvent::Warning { op, message } => {
                if let Some(b) = self.busy.as_mut().filter(|b| b.id == op) {
                    if let Some(ipc) = &b.ipc {
                        let _ = ipc.send_blocking(Response::Warning {
                            message: message.clone(),
                        });
                    }
                    b.warnings.push(message.clone());
                }
                self.toast(ToastKind::Warning, message, cx);
            }
            UiEvent::QuitTimedOut { op, reply } => {
                if self.busy.as_ref().is_some_and(|b| b.id == op) {
                    self.quit_prompt = Some(reply);
                    cx.notify();
                } else {
                    let _ = reply.send_blocking(QuitDecision::Cancel);
                }
            }
            UiEvent::OpFinished { op, outcome } => {
                let Some(b) = self.busy.take_if(|b| b.id == op) else {
                    return;
                };
                self.quit_prompt = None;
                if let Some(ipc) = &b.ipc {
                    let _ = ipc.send_blocking(match &outcome {
                        OpOutcome::Ok(m) | OpOutcome::Warn(m) => {
                            Response::Done { message: m.clone() }
                        }
                        OpOutcome::Silent => Response::Done {
                            message: "selesai".into(),
                        },
                        OpOutcome::Err(m) => Response::Error { message: m.clone() },
                    });
                }
                match outcome {
                    OpOutcome::Ok(m) => self.toast(ToastKind::Success, m, cx),
                    OpOutcome::Warn(m) => self.toast(ToastKind::Warning, m, cx),
                    OpOutcome::Err(m) => self.toast(ToastKind::Error, m, cx),
                    OpOutcome::Silent => {}
                }
                self.refresh();
                cx.notify();
            }
            UiEvent::AddWaiting { launcher } => {
                if let Some(b) = self.busy.as_mut() {
                    b.waiting_login = true;
                }
                self.add = Some(AddFlow::Waiting { launcher });
                cx.notify();
            }
            UiEvent::LoginDetected { uuid, profile } => {
                self.add = Some(AddFlow::Detected { uuid, profile });
                cx.notify();
            }
            UiEvent::LoginMissing { previous, pending } => {
                self.add = Some(AddFlow::Missing { previous, pending });
                cx.notify();
            }
            UiEvent::AddEnded => {
                self.add = None;
                cx.notify();
            }
            UiEvent::Doctor(text) => cx.emit(AppEvent::Doctor(text)),
            UiEvent::Select(id) => cx.emit(AppEvent::Select(id)),
            UiEvent::WatchdogRelaunch(ids) => self.on_watchdog(ids, cx),
            UiEvent::Switch(id) => self.activate(id, None, cx),
            UiEvent::SwitchFromIpc { profile, reply } => self.activate(profile, Some(reply), cx),
            UiEvent::Reload => {
                // Settings can be changed by the CLI / a text editor.
                let svc = self.svc();
                if let Ok(settings) = Settings::load(&svc.paths.settings())
                    && settings != svc.settings
                    && let Ok(new) =
                        Services::with_settings(svc.paths.clone(), settings, svc.op.clone())
                {
                    self.cell.set(new);
                }
                self.refresh();
            }
            // Handled in `app::dispatch` (needs window / app access).
            UiEvent::ShowMain | UiEvent::QuickSwitcher | UiEvent::Menu(_) | UiEvent::Hotkey(_) => {}
        }
    }

    fn on_watchdog(&mut self, ids: Vec<ProfileId>, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        match self.settings().parallel.relaunch_after_update {
            RelaunchPolicy::Never => {}
            RelaunchPolicy::Auto => {
                self.toast(
                    ToastKind::Info,
                    "Claude ter-update; akun yang tadi terbuka dibuka lagi.",
                    cx,
                );
                self.relaunch(ids, cx);
            }
            RelaunchPolicy::Ask => {
                self.relaunch_suggest = ids;
                cx.notify();
            }
        }
    }

    pub fn relaunch(&mut self, ids: Vec<ProfileId>, cx: &mut Context<Self>) {
        self.relaunch_suggest.clear();
        self.start_op(
            OpKind::Other,
            "Membuka lagi akun yang tertutup",
            None,
            cx,
            move |svc, _| {
                let mut store = match svc.store() {
                    Ok(s) => s,
                    Err(e) => return err(e),
                };
                let engine = svc.engine();
                let mut failed = vec![];
                for id in ids {
                    if let Err(e) = engine.launch_parallel(&mut store, id) {
                        failed.push(e.to_string());
                    }
                }
                if failed.is_empty() {
                    OpOutcome::Ok("Akun dibuka lagi.".into())
                } else {
                    OpOutcome::Warn(failed.join("; "))
                }
            },
        );
    }

    // ------------------------------------------------------------------ main actions

    /// Profile click in the tray / quick switcher / IPC: Launcher profile → open its folder,
    /// Swap profile → switch in the main folder.
    pub fn activate(
        &mut self,
        id: ProfileId,
        ipc: Option<Sender<Response>>,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.snap.get(id).cloned() else {
            if let Some(ipc) = ipc {
                let _ = ipc.send_blocking(Response::Error {
                    message: "akun tidak ditemukan (muat ulang?)".into(),
                });
            }
            self.refresh();
            return;
        };
        let name = p.name.clone();
        if p.is_parallel() {
            let needs_login = p.status == ProfileStatus::NeedsLogin;
            let started = self.start_op(
                OpKind::Switch,
                format!("Membuka \"{name}\""),
                ipc,
                cx,
                move |svc, obs| {
                    let mut store = match svc.store() {
                        Ok(s) => s,
                        Err(e) => return err(e),
                    };
                    match svc.engine().open_profile(&mut store, id, obs) {
                        Ok(out) => {
                            let mut text = if out.already_running {
                                format!("\"{name}\" dibawa ke depan.")
                            } else {
                                format!("\"{name}\" dibuka.")
                            };
                            if out.closed > 0 {
                                text.push_str(&format!(" {} Claude lain ditutup.", out.closed));
                            }
                            if needs_login {
                                text.push_str(
                                    " Login di jendela itu (disarankan kode email); akunnya terbaca otomatis.",
                                );
                            }
                            if out.warnings.is_empty() {
                                OpOutcome::Ok(text)
                            } else {
                                OpOutcome::Warn(format!("{text} ({})", out.warnings.join("; ")))
                            }
                        }
                        Err(e) => err(e),
                    }
                },
            );
            if started {
                self.tag_busy(id);
            }
            return;
        }
        let started = self.start_op(
            OpKind::Switch,
            format!("Pindah ke \"{name}\""),
            ipc,
            cx,
            move |svc, obs| {
                let mut store = match svc.store() {
                    Ok(s) => s,
                    Err(e) => return err(e),
                };
                let engine = svc.engine();
                let closed = match engine.close_launchers_for_swap(&store, obs) {
                    Ok(n) => n,
                    Err(e) => return err(e),
                };
                let closed_text = if closed > 0 {
                    format!(" {closed} Claude lain ditutup.")
                } else {
                    String::new()
                };
                match engine.switch_to(&mut store, id, obs) {
                    Ok(out) => {
                        let warn = if out.warnings.is_empty() {
                            String::new()
                        } else {
                            format!(" ({})", out.warnings.join("; "))
                        };
                        if out.noop {
                            OpOutcome::Ok(format!("\"{name}\" aktif.{closed_text}{warn}"))
                        } else {
                            let text = format!(
                                "Sekarang aktif: {name} ({}).{closed_text}{warn}",
                                verify_text(&out.verify)
                            );
                            match out.verify {
                                VerifyOutcome::Verified | VerifyOutcome::Skipped => {
                                    OpOutcome::Ok(text)
                                }
                                VerifyOutcome::Mismatch(_) => OpOutcome::Err(text),
                                _ => OpOutcome::Warn(text),
                            }
                        }
                    }
                    Err(e) => err(e),
                }
            },
        );
        if started {
            self.tag_busy(id);
        }
    }

    fn tag_busy(&mut self, id: ProfileId) {
        if let Some(b) = self.busy.as_mut() {
            b.target = Some(id);
        }
    }

    pub fn cancel_op(&mut self, cx: &mut Context<Self>) {
        if let Some(b) = self.busy.as_mut() {
            b.cancel.cancel();
            b.cancel_requested = true;
        }
        if let Some(reply) = self.quit_prompt.take() {
            let _ = reply.send_blocking(QuitDecision::Cancel);
        }
        cx.notify();
    }

    pub fn answer_quit(&mut self, d: QuitDecision, cx: &mut Context<Self>) {
        if let Some(reply) = self.quit_prompt.take() {
            let _ = reply.send_blocking(d);
        }
        cx.notify();
    }

    pub fn add_account(&mut self, cx: &mut Context<Self>) {
        if matches!(self.add, Some(AddFlow::Detected { .. })) {
            // The new login hasn't been named yet: finish that first.
            cx.notify();
            return;
        }
        self.add = None;
        match self.settings().new_account_mode {
            AccountMode::Launcher => self.add_launcher_account(cx),
            AccountMode::Swap => self.add_swap_account(cx),
        }
    }

    /// Add account in Launcher mode: a new Claude folder, log in in that window.
    fn add_launcher_account(&mut self, cx: &mut Context<Self>) {
        self.start_op(OpKind::Add, "Menambah akun", None, cx, |svc, obs| {
            let mut store = match svc.store() {
                Ok(s) => s,
                Err(e) => return err(e),
            };
            let engine = svc.engine();
            let id = match engine.add_launcher_account(&mut store, obs) {
                Ok(id) => id,
                Err(e) => return err(e),
            };
            obs.send(UiEvent::Select(id));
            let Some(dir) = store.get(id).and_then(|p| p.parallel_dir().cloned()) else {
                return err("folder profil baru tidak tercatat");
            };
            obs.send(UiEvent::AddWaiting { launcher: true });
            let found = engine.wait_for_login_at(&dir, None, LOGIN_TIMEOUT, &obs.cancel.0);
            match found {
                Ok(Some(_)) => match engine.finish_launcher_login(&mut store, id, obs) {
                    Ok(LauncherLogin::Saved(uuid)) => {
                        obs.send(UiEvent::LoginDetected {
                            uuid,
                            profile: Some(id),
                        });
                        OpOutcome::Silent
                    }
                    Ok(LauncherLogin::Duplicate { existing }) => {
                        obs.send(UiEvent::AddEnded);
                        OpOutcome::Warn(format!(
                            "Akun itu sudah tersimpan sebagai \"{existing}\"; folder baru dihapus."
                        ))
                    }
                    Err(e) => {
                        obs.send(UiEvent::AddEnded);
                        err(e)
                    }
                },
                Ok(None) if obs.cancelled() => {
                    obs.send(UiEvent::AddEnded);
                    match engine.discard_launcher_profile(&mut store, id, obs) {
                        Ok(()) => OpOutcome::Ok("Tambah akun dibatalkan.".into()),
                        Err(e) => err(format!(
                            "dibatalkan, tetapi folder baru tidak terhapus: {e}"
                        )),
                    }
                }
                Ok(None) => {
                    obs.send(UiEvent::LoginMissing {
                        previous: None,
                        pending: Some(id),
                    });
                    OpOutcome::Warn("Belum ada login di jendela Claude baru.".into())
                }
                Err(e) => {
                    obs.send(UiEvent::LoginMissing {
                        previous: None,
                        pending: Some(id),
                    });
                    err(e)
                }
            }
        });
    }

    /// Deletes a Launcher profile that has never logged in (abandoned add account flow).
    pub fn discard_pending(&mut self, id: ProfileId, cx: &mut Context<Self>) {
        self.add = None;
        self.start_op(
            OpKind::Other,
            "Menghapus akun baru",
            None,
            cx,
            move |svc, obs| {
                let mut store = match svc.store() {
                    Ok(s) => s,
                    Err(e) => return err(e),
                };
                match svc.engine().discard_launcher_profile(&mut store, id, obs) {
                    Ok(()) => OpOutcome::Ok("Akun baru dihapus.".into()),
                    Err(e) => err(e),
                }
            },
        );
    }

    /// Add account in Swap mode: the active login is saved, the main folder is cleared.
    fn add_swap_account(&mut self, cx: &mut Context<Self>) {
        self.start_op(OpKind::Add, "Menambah akun", None, cx, |svc, obs| {
            let mut store = match svc.store() {
                Ok(s) => s,
                Err(e) => return err(e),
            };
            let engine = svc.engine();
            let out = match engine.add_account(&mut store, obs) {
                Ok(o) => o,
                Err(e) => return err(e),
            };
            for w in &out.warnings {
                obs.warn(w);
            }
            obs.send(UiEvent::AddWaiting { launcher: false });
            match engine.wait_for_login(
                out.previous_uuid.as_ref(),
                Duration::from_secs(15 * 60),
                &obs.cancel.0,
            ) {
                Ok(Some(uuid)) => {
                    obs.send(UiEvent::LoginDetected {
                        uuid,
                        profile: None,
                    });
                    OpOutcome::Silent
                }
                Ok(None) => {
                    obs.send(UiEvent::LoginMissing {
                        previous: out.previous,
                        pending: None,
                    });
                    OpOutcome::Warn("Belum ada login baru di Claude.".into())
                }
                Err(e) => {
                    obs.send(UiEvent::LoginMissing {
                        previous: out.previous,
                        pending: None,
                    });
                    err(e)
                }
            }
        });
    }

    pub fn register_login(
        &mut self,
        name: String,
        color: Option<ProfileColor>,
        cx: &mut Context<Self>,
    ) {
        let Some(AddFlow::Detected { uuid, profile }) = &self.add else {
            return;
        };
        let (uuid, profile) = (uuid.clone(), *profile);
        let name = name.trim().to_string();
        self.add = None;
        if let Some(id) = profile {
            // Launcher mode: the profile already exists; just set the name and color.
            self.edit_store(cx, move |_, store| {
                store
                    .update(id, |p| {
                        if !name.is_empty() {
                            p.name = name.clone();
                        }
                        if let Some(c) = color {
                            p.color = c;
                        }
                    })
                    .map_err(|e| e.to_string())?;
                let p = store.require(id).map_err(|e| e.to_string())?;
                Ok(Some(format!("\"{}\" ditambahkan.", p.name)))
            });
            cx.emit(AppEvent::Select(id));
            return;
        }
        let name = if name.is_empty() {
            format!("Akun {}", &uuid.as_str()[..4])
        } else {
            name
        };
        self.start_op(
            OpKind::Other,
            "Menyimpan akun baru",
            None,
            cx,
            move |svc, obs| {
                let mut store = match svc.store() {
                    Ok(s) => s,
                    Err(e) => return err(e),
                };
                match svc.engine().register_login(&mut store, uuid, &name, color) {
                    Ok(id) => {
                        obs.send(UiEvent::Select(id));
                        OpOutcome::Ok(format!("\"{name}\" ditambahkan."))
                    }
                    Err(e) => err(e),
                }
            },
        );
    }

    pub fn dismiss_add(&mut self, cx: &mut Context<Self>) {
        self.add = None;
        cx.notify();
    }

    /// Onboarding: saves the currently logged-in account.
    pub fn adopt_live(
        &mut self,
        name: String,
        color: Option<ProfileColor>,
        cx: &mut Context<Self>,
    ) {
        let name = name.trim().to_string();
        if name.is_empty() {
            self.toast(ToastKind::Warning, "Isi nama akun dulu.", cx);
            return;
        }
        self.start_op(OpKind::Other, "Menyimpan akun aktif", None, cx, move |svc, obs| {
            let mut store = match svc.store() {
                Ok(s) => s,
                Err(e) => return err(e),
            };
            match svc.engine().adopt_live(&mut store, &name, color) {
                Ok(id) => {
                    obs.send(UiEvent::Select(id));
                    if store.has_vault(id) {
                        OpOutcome::Ok(format!("Akun aktif disimpan sebagai \"{name}\"."))
                    } else {
                        OpOutcome::Ok(format!(
                            "\"{name}\" disimpan; login-nya ikut tersimpan saat switch berikutnya."
                        ))
                    }
                }
                Err(e) => err(e),
            }
        });
    }

    pub fn recover(&mut self, cx: &mut Context<Self>) {
        self.start_op(
            OpKind::Other,
            "Memulihkan switch yang terputus",
            None,
            cx,
            |svc, obs| {
                let mut store = match svc.store() {
                    Ok(s) => s,
                    Err(e) => return err(e),
                };
                match svc.engine().recover(&mut store, obs) {
                    Ok(RecoveryOutcome::Nothing) => {
                        OpOutcome::Ok("Tidak ada switch yang terputus.".into())
                    }
                    Ok(RecoveryOutcome::Discarded) => OpOutcome::Ok(
                        "Switch terputus sebelum file Claude diubah; dibersihkan.".into(),
                    ),
                    Ok(RecoveryOutcome::RolledBack) => {
                        OpOutcome::Ok("File Claude dikembalikan ke kondisi sebelum switch.".into())
                    }
                    Ok(RecoveryOutcome::Completed(v)) => OpOutcome::Ok(format!(
                        "Pindah akun yang terputus sudah diselesaikan ({}).",
                        verify_text(&v)
                    )),
                    Err(e) => err(e),
                }
            },
        );
    }

    pub fn doctor(&mut self, cx: &mut Context<Self>) {
        self.start_op(OpKind::Other, "Diagnostik", None, cx, |svc, obs| {
            let store = match svc.store() {
                Ok(s) => s,
                Err(e) => return err(e),
            };
            let home = svc.sys.cli.home();
            let report = mca_core::doctor::run(&svc.engine(), &store, Some(&home));
            obs.send(UiEvent::Doctor(report.to_string()));
            OpOutcome::Silent
        });
    }

    // ------------------------------------------------------------------ own folder (Launcher)

    pub fn quit_parallel(&mut self, id: ProfileId, cx: &mut Context<Self>) {
        let name = self
            .snap
            .get(id)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        let started = self.start_op(
            OpKind::Other,
            format!("Menutup Claude \"{name}\""),
            None,
            cx,
            move |svc, _| {
                let mut store = match svc.store() {
                    Ok(s) => s,
                    Err(e) => return err(e),
                };
                let engine = svc.engine();
                if let Err(e) = engine.quit_parallel(&store, id) {
                    return err(e);
                }
                if let Err(e) = engine.refresh_parallel_identity(&mut store, id) {
                    return OpOutcome::Warn(format!(
                        "Claude ditutup, tetapi akunnya tidak terbaca: {e}"
                    ));
                }
                OpOutcome::Ok(format!("Claude \"{name}\" ditutup."))
            },
        );
        if started {
            self.tag_busy(id);
        }
    }

    pub fn make_parallel(&mut self, id: ProfileId, cx: &mut Context<Self>) {
        let name = self
            .snap
            .get(id)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        self.start_op(OpKind::Other, format!("Memindahkan \"{name}\" ke folder sendiri"), None, cx, move |svc, _| {
            let mut store = match svc.store() {
                Ok(s) => s,
                Err(e) => return err(e),
            };
            match svc.engine().convert_to_parallel(&mut store, id) {
                Ok(()) => OpOutcome::Ok(format!(
                    "\"{name}\" sekarang memakai folder Claude sendiri dan dibuka oleh aplikasi ini."
                )),
                Err(e) => err(e),
            }
        });
    }

    pub fn make_swap(&mut self, id: ProfileId, cx: &mut Context<Self>) {
        let name = self
            .snap
            .get(id)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        self.start_op(
            OpKind::Other,
            format!("Memindahkan \"{name}\" ke folder utama"),
            None,
            cx,
            move |svc, _| {
                let mut store = match svc.store() {
                    Ok(s) => s,
                    Err(e) => return err(e),
                };
                match svc.engine().convert_to_swap(&mut store, id, false) {
                    Ok(()) => OpOutcome::Ok(format!(
                        "\"{name}\" kembali ke folder utama (login ditukar saat pindah)."
                    )),
                    Err(e) => err(e),
                }
            },
        );
    }

    // ------------------------------------------------------------------ export / import

    pub fn export(
        &mut self,
        id: ProfileId,
        out: PathBuf,
        pass: String,
        include_vault: bool,
        cx: &mut Context<Self>,
    ) {
        let snap = self.snap.clone();
        self.start_op(OpKind::Other, "Mengekspor akun", None, cx, move |svc, _| {
            let Some(p) = snap.get(id).cloned() else {
                return err("akun tidak ditemukan");
            };
            let mut out = out;
            if out.extension().is_none() {
                out.set_extension(export::EXTENSION);
            }
            match export::export_profile(
                &svc.paths,
                &p,
                &pass,
                include_vault,
                snap.status.install.as_ref().and_then(|i| i.version.clone()),
                snap.status.fingerprint.clone(),
                &out,
            ) {
                Ok(()) => OpOutcome::Ok(format!(
                    "Diekspor ke {}. Login di dalamnya hanya berlaku untuk user ini di komputer ini.",
                    out.display()
                )),
                Err(e) => err(e),
            }
        });
    }

    pub fn import(&mut self, file: PathBuf, pass: String, replace: bool, cx: &mut Context<Self>) {
        self.start_op(
            OpKind::Other,
            "Mengimpor akun",
            None,
            cx,
            move |svc, obs| {
                let mut store = match svc.store() {
                    Ok(s) => s,
                    Err(e) => return err(e),
                };
                let bundle = match export::read_bundle(&file, &pass) {
                    Ok(b) => b,
                    Err(e) => return err(e),
                };
                let s = svc.engine().status(&store);
                let policy = if replace {
                    ConflictPolicy::Replace
                } else {
                    ConflictPolicy::Skip
                };
                match export::import_bundle(
                    &mut store,
                    bundle,
                    s.fingerprint.as_ref(),
                    s.live_uuid.as_ref(),
                    policy,
                ) {
                    Ok(rep) => {
                        if let Some(id) = rep.profile_id {
                            obs.send(UiEvent::Select(id));
                        }
                        let mut text = format!(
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
                            text.push_str(&format!(". {n}"));
                        }
                        OpOutcome::Ok(text)
                    }
                    Err(e) => err(e),
                }
            },
        );
    }

    // ------------------------------------------------------------------ profile edits

    pub fn rename(&mut self, id: ProfileId, name: String, email: String, cx: &mut Context<Self>) {
        let name = name.trim().to_string();
        if name.is_empty() {
            self.toast(ToastKind::Warning, "Nama tidak boleh kosong.", cx);
            return;
        }
        let email = email.trim().to_string();
        self.edit_store(cx, move |_, store| {
            store
                .update(id, |x| {
                    x.name = name.clone();
                    x.email_hint = (!email.is_empty()).then(|| email.clone());
                    if x.status == ProfileStatus::Unsaved {
                        x.status = ProfileStatus::Ready;
                    }
                })
                .map_err(|e| e.to_string())?;
            Ok(Some(format!("\"{name}\" disimpan.")))
        });
    }

    pub fn set_color(&mut self, id: ProfileId, color: ProfileColor, cx: &mut Context<Self>) {
        self.edit_store(cx, move |_, store| {
            store
                .update(id, |x| x.color = color)
                .map_err(|e| e.to_string())?;
            Ok(None)
        });
    }

    pub fn move_profile(&mut self, id: ProfileId, delta: isize, cx: &mut Context<Self>) {
        self.edit_store(cx, move |_, store| {
            let Some(pos) = store.list().iter().position(|p| p.id == id) else {
                return Ok(None);
            };
            let to = (pos as isize + delta).clamp(0, store.list().len() as isize - 1) as usize;
            store.move_to(id, to).map_err(|e| e.to_string())?;
            Ok(None)
        });
    }

    pub fn delete(&mut self, id: ProfileId, cx: &mut Context<Self>) {
        if self.snap.status.active_profile == Some(id) {
            self.toast(
                ToastKind::Warning,
                "Akun ini sedang login di Claude utama. Buka akun lain dulu.",
                cx,
            );
            return;
        }
        if self.snap.is_running_parallel(id) {
            self.toast(
                ToastKind::Warning,
                "Claude akun ini masih terbuka. Tutup dulu.",
                cx,
            );
            return;
        }
        self.edit_store(cx, move |_, store| {
            let p = store.require(id).map_err(|e| e.to_string())?.clone();
            if let Some(dir) = p.parallel_dir() {
                mca_core::fsutil::remove_dir_if_exists(dir).map_err(|e| e.to_string())?;
            }
            store.delete(id).map_err(|e| e.to_string())?;
            Ok(Some(format!(
                "\"{}\" dihapus dari daftar. Akunnya tidak di-Sign out.",
                p.name
            )))
        });
    }

    pub fn set_mcp_policy(&mut self, id: ProfileId, policy: McpPolicy, cx: &mut Context<Self>) {
        self.edit_store(cx, move |svc, store| {
            store
                .update(id, |x| x.mcp = policy)
                .map_err(|e| e.to_string())?;
            // Per-profile for the first time: start from the servers Claude is currently using.
            if policy == McpPolicy::PerProfile {
                let path = svc.paths.profile_mcp(id);
                if !path.exists() {
                    let s = svc.engine().status(store);
                    let current = s
                        .data_dir
                        .as_deref()
                        .and_then(|d| mcp::read_live(d).ok().flatten())
                        .unwrap_or_default();
                    mcp::write_store(&path, &current).map_err(|e| e.to_string())?;
                }
            }
            Ok(Some(match policy {
                McpPolicy::Shared => "MCP: memakai konfigurasi bersama.".into(),
                McpPolicy::PerProfile => {
                    "Akun ini sekarang memakai daftar server MCP sendiri.".into()
                }
            }))
        });
    }

    pub fn mcp_text(&self, id: ProfileId) -> String {
        let svc = self.svc();
        let Some(p) = self.snap.get(id) else {
            return "{}".into();
        };
        let servers = mcp::read_store(&mcp::store_path(&svc.paths, p))
            .ok()
            .flatten()
            .unwrap_or_default();
        serde_json::to_string_pretty(&serde_json::Value::Object(servers))
            .unwrap_or_else(|_| "{}".into())
    }

    pub fn save_mcp(&mut self, id: ProfileId, text: String, cx: &mut Context<Self>) {
        let servers = match mcp::parse_editor_text(&text) {
            Ok(s) => s,
            Err(errs) => {
                self.toast(
                    ToastKind::Error,
                    format!("JSON MCP tidak valid: {}", errs.join("; ")),
                    cx,
                );
                return;
            }
        };
        let active = self.snap.status.active_profile == Some(id);
        let data_dir = self.snap.status.data_dir.clone();
        self.edit_store(cx, move |svc, store| {
            let p = store.require(id).map_err(|e| e.to_string())?.clone();
            if p.mcp == McpPolicy::Shared {
                store
                    .update(id, |x| x.mcp = McpPolicy::PerProfile)
                    .map_err(|e| e.to_string())?;
            }
            mcp::write_store(&svc.paths.profile_mcp(id), &servers).map_err(|e| e.to_string())?;
            if let Some(dir) = p.parallel_dir() {
                mcp::write_live(dir, &servers).map_err(|e| e.to_string())?;
                return Ok(Some(
                    "Server MCP disimpan. Buka ulang Claude akun ini agar berlaku.".into(),
                ));
            }
            if active && let Some(d) = data_dir {
                mcp::write_live(&d, &servers).map_err(|e| e.to_string())?;
                return Ok(Some(
                    "MCP disimpan ke Claude aktif. Buka ulang Claude agar berlaku.".into(),
                ));
            }
            Ok(Some(format!(
                "MCP disimpan; berlaku saat switch ke \"{}\".",
                p.name
            )))
        });
    }

    pub fn cli_setup(&mut self, id: ProfileId, cx: &mut Context<Self>) {
        let active = self.snap.status.active_profile == Some(id);
        self.edit_store(cx, move |svc, store| {
            let p = store.require(id).map_err(|e| e.to_string())?.clone();
            let home = svc.sys.cli.home();
            let dir = match &p.cli {
                CliLink::ConfigDir { dir } => dir.clone(),
                _ => cc::suggested_dir(&svc.settings, &home, &p),
            };
            cc::setup_config_dir(&svc.settings, &*svc.sys.cli, &dir)?;
            store
                .update(id, |x| x.cli = CliLink::ConfigDir { dir: dir.clone() })
                .map_err(|e| e.to_string())?;
            if svc.settings.cli_follows_active_profile && active {
                svc.sys
                    .cli
                    .set_default_config_dir(Some(&dir))
                    .map_err(|e| e.to_string())?;
            }
            Ok(Some(format!(
                "Folder Claude Code: {}. Login sekali: mca exec \"{}\" -- claude, lalu /login.",
                dir.display(),
                p.name
            )))
        });
    }

    pub fn cli_unlink(&mut self, id: ProfileId, cx: &mut Context<Self>) {
        let active = self.snap.status.active_profile == Some(id);
        self.edit_store(cx, move |svc, store| {
            store
                .update(id, |x| x.cli = CliLink::None)
                .map_err(|e| e.to_string())?;
            if active {
                svc.sys
                    .cli
                    .set_default_config_dir(None)
                    .map_err(|e| e.to_string())?;
            }
            Ok(Some(
                "Claude Code kembali memakai ~/.claude. Folder lama tidak dihapus.".into(),
            ))
        });
    }

    pub fn cli_global_swap(&mut self, id: ProfileId, cx: &mut Context<Self>) {
        self.edit_store(cx, move |_, store| {
            store.update(id, |x| x.cli = CliLink::GlobalSwap).map_err(|e| e.to_string())?;
            Ok(Some(
                "Swap kredensial Claude Code global aktif. Swap hanya dijalankan bila tidak ada sesi Claude Code.".into(),
            ))
        });
    }

    // ------------------------------------------------------------------ settings

    pub fn save_settings(&mut self, f: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        let svc = self.svc();
        let mut settings = svc.settings.clone();
        f(&mut settings);
        if settings == svc.settings {
            return;
        }
        if let Err(e) = settings.save(&svc.paths.settings()) {
            self.toast(
                ToastKind::Error,
                format!("settings tidak tersimpan: {e}"),
                cx,
            );
            return;
        }
        if settings.autostart != svc.settings.autostart
            && let Err(e) = crate::autostart::apply(settings.autostart)
        {
            self.toast(ToastKind::Error, format!("autostart: {e}"), cx);
        }
        match Services::with_settings(svc.paths.clone(), settings, svc.op.clone()) {
            Ok(new) => self.cell.set(new),
            Err(e) => self.toast(ToastKind::Error, e.to_string(), cx),
        }
        cx.notify();
    }

    // ------------------------------------------------------------------ display helpers

    pub fn profile(&self, id: ProfileId) -> Option<&Profile> {
        self.snap.get(id)
    }

    /// This profile's Claude is running. If no Claude is running, the account in the
    /// main folder is considered active (that's what opens from the Start menu / Dock).
    pub fn is_active(&self, id: ProfileId) -> bool {
        let st = &self.snap.status;
        if self.snap.is_running_parallel(id) {
            return true;
        }
        st.active_profile == Some(id) && (st.running || !self.any_running())
    }

    /// The "front" profile: the active one used most recently.
    pub fn current(&self) -> Option<&Profile> {
        self.snap
            .profiles
            .iter()
            .filter(|p| self.is_active(p.id))
            .max_by_key(|p| p.last_used_at)
    }

    /// Some Claude is running (main folder or a profile folder).
    pub fn any_running(&self) -> bool {
        self.snap.status.running || !self.snap.status.parallel_running.is_empty()
    }

    /// This account's Claude is running (own folder, or the main folder with this
    /// account's login).
    pub fn is_open(&self, id: ProfileId) -> bool {
        let st = &self.snap.status;
        self.snap.is_running_parallel(id) || (st.running && st.active_profile == Some(id))
    }

    /// An account's second line in the list and the quick switcher: the status when it needs
    /// attention, "Sedang terbuka", or the email / account id.
    pub fn profile_sub(&self, p: &Profile) -> String {
        match &p.status {
            ProfileStatus::NeedsLogin => return "Perlu login".into(),
            ProfileStatus::Unsaved => return "Login belum disimpan".into(),
            ProfileStatus::Broken { reason } => return format!("Bermasalah: {reason}"),
            ProfileStatus::Ready => {}
        }
        if self.is_open(p.id) {
            return "Sedang terbuka".into();
        }
        p.email_hint.clone().unwrap_or_else(|| {
            p.account_uuid
                .as_ref()
                .map(|u| format!("Akun {}", u.short()))
                .unwrap_or_else(|| "Akun belum tercatat".into())
        })
    }

    /// The active account's name for the tray / title.
    pub fn active_label(&self) -> String {
        match (self.current(), &self.snap.status.live_uuid) {
            (Some(p), _) => p.name.clone(),
            (None, Some(u)) if self.snap.status.running || !self.any_running() => {
                format!("akun belum disimpan ({})", u.short())
            }
            (None, _) if self.any_running() => "Claude berjalan".into(),
            (None, _) => "belum login".into(),
        }
    }
}
