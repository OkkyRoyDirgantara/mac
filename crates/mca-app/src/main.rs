//! `mca-app` — the Multi Account Claude GUI app (GPUI + tray + global hotkeys).
//!
//! Arguments:
//! - `--hidden`  start in the tray without opening a window (used by autostart)
//! - `--quick`   open the quick switcher (a second instance forwards it to the first one)

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod autostart;
mod background;
mod focus;
mod hotkeys;
mod model;
mod services;
mod tray;
mod ui;

use gpui_kit::*;
use mca_core::ipc::Request;
use mca_core::paths::AppPaths;

use crate::model::{AppModel, SvcCell, ToastKind, UiEvent};
use crate::services::Services;

fn init_logging(paths: &AppPaths) -> Option<tracing_appender::non_blocking::WorkerGuard> {
    use tracing_subscriber::prelude::*;
    let filter =
        tracing_subscriber::EnvFilter::try_from_env("MCA_LOG").unwrap_or_else(|_| "warn".into());
    let file = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("mca-app")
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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let hidden = args.iter().any(|a| a == "--hidden");
    let quick = args.iter().any(|a| a == "--quick");

    let svc = match Services::load() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Multi Account Claude tidak bisa dimulai: {e:#}");
            std::process::exit(1);
        }
    };
    let _log = init_logging(&svc.paths);

    // Single instance: if another GUI is already running, ask it to show itself and exit.
    let alive = if hidden {
        mca_platform::ipc::send(Request::Status, |_| {})
    } else {
        focus::allow_other_process_foreground();
        mca_platform::ipc::send(
            if quick {
                Request::QuickSwitcher
            } else {
                Request::Show
            },
            |_| {},
        )
    };
    if let Ok(Some(())) = alive {
        return;
    }
    let server = match mca_platform::ipc::IpcServer::bind(true) {
        Ok(Some(s)) => Some(s),
        Ok(None) => {
            tracing::info!("another instance has just started; exiting");
            return;
        }
        Err(e) => {
            tracing::warn!("IPC unavailable ({e}); `mca switch` will run directly");
            None
        }
    };

    let (tx, rx) = async_channel::unbounded::<UiEvent>();
    let cell = SvcCell::new(svc.clone());
    if let Some(server) = server {
        background::spawn_ipc(server, cell.clone(), tx.clone());
    }

    gpui_kit::application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            ui::tune_theme(cx);
            #[cfg(target_os = "macos")]
            if !svc.settings.show_in_dock {
                cx.set_activation_policy(ActivationPolicy::Accessory);
            }

            let model = cx.new(|_| AppModel::new(cell.clone(), tx.clone()));
            app::AppHandle::install(model.clone(), cx);
            app::run_event_loop(rx, cx);

            let mut problems = vec![];
            if let Err(e) = tray::install(tx.clone(), cx) {
                problems.push(format!("Ikon tray tidak tersedia: {e:#}"));
            }
            if let Err(e) = hotkeys::install(tx.clone(), cx) {
                problems.push(format!("Hotkey global tidak tersedia: {e:#}"));
            }
            app::observe_model(cx);
            background::spawn_watcher(cell.clone(), tx.clone());
            model.update(cx, |m, cx| {
                m.refresh();
                for p in problems {
                    m.toast(ToastKind::Warning, p, cx);
                }
                cx.notify();
            });

            if quick {
                app::show_quick(cx);
            } else if !hidden {
                app::show_main(cx);
            }
        });
}
