//! Jendela, event loop, dan penyambung tray/hotkey ↔ model.
//!
//! State aplikasi hidup di `AppModel` (bukan di jendela): menutup jendela utama
//! hanya menghapus jendelanya; aplikasi tetap di tray (`QuitMode::Explicit`).

use async_channel::Receiver;
use gpui_kit::*;
use mca_core::ProfileId;

use crate::focus;
use crate::hotkeys::{self, HotkeyAction};
use crate::model::{AppModel, ToastKind, UiEvent};
use crate::tray;
use crate::ui::main_view::MainView;
use crate::ui::quick::QuickView;

pub struct AppHandle {
    pub model: Entity<AppModel>,
    main: Option<AnyWindowHandle>,
    quick: Option<AnyWindowHandle>,
}

impl Global for AppHandle {}

impl AppHandle {
    pub fn install(model: Entity<AppModel>, cx: &mut App) {
        cx.set_global(AppHandle {
            model,
            main: None,
            quick: None,
        });
    }
}

/// Jalankan event loop: semua `UiEvent` diproses di main thread.
pub fn run_event_loop(rx: Receiver<UiEvent>, cx: &mut App) {
    cx.spawn(async move |cx| {
        while let Ok(ev) = rx.recv().await {
            cx.update(|cx| dispatch(ev, cx));
        }
    })
    .detach();
}

/// Tray, hotkey, dan menu mengikuti model setiap kali model berubah.
pub fn observe_model(cx: &mut App) {
    let model = cx.global::<AppHandle>().model.clone();
    cx.observe(&model, |model, cx| {
        let (view, want) = {
            let m = model.read(cx);
            (tray::view(m), hotkeys::wanted(m))
        };
        tray::sync(view, cx);
        let failed = hotkeys::sync(want, cx);
        if !failed.is_empty() {
            let list = failed
                .iter()
                .map(|h| tray::hotkey_label(h))
                .collect::<Vec<_>>()
                .join(", ");
            model.update(cx, |m, cx| {
                m.toast(
                    ToastKind::Warning,
                    format!("Hotkey {list} sudah dipakai aplikasi lain; ubah di settings.toml."),
                    cx,
                )
            });
        }
    })
    .detach();
}

fn activate(id: ProfileId, cx: &mut App) {
    let model = cx.global::<AppHandle>().model.clone();
    model.update(cx, |m, cx| m.activate(id, None, cx));
}

pub fn dispatch(ev: UiEvent, cx: &mut App) {
    let model = cx.global::<AppHandle>().model.clone();
    match ev {
        UiEvent::ShowMain => show_main(cx),
        UiEvent::QuickSwitcher => show_quick(cx),
        UiEvent::Menu(id) => {
            tray::invalidate(cx);
            match id.as_str() {
                "show" => show_main(cx),
                "quick" => show_quick(cx),
                "add" => {
                    show_main(cx);
                    model.update(cx, |m, cx| m.add_account(cx));
                }
                "quit" => cx.quit(),
                other => {
                    if let Some(pid) = other.strip_prefix("p:").and_then(ProfileId::parse) {
                        activate(pid, cx);
                    }
                }
            }
            // Bangun ulang menu walau model tidak berubah (centang muda).
            model.update(cx, |_, cx| cx.notify());
        }
        UiEvent::Hotkey(id) => match hotkeys::action(id, cx) {
            Some(HotkeyAction::QuickSwitcher) => show_quick(cx),
            Some(HotkeyAction::Profile(pid)) => activate(pid, cx),
            None => {}
        },
        other => {
            // Butuh keputusan / input pengguna → tampilkan jendela utama. Saat menunggu
            // login (`AddWaiting`) jendela tidak dimunculkan supaya fokus tetap di jendela
            // Claude tempat pengguna login.
            let needs_window = matches!(
                other,
                UiEvent::QuitTimedOut { .. }
                    | UiEvent::LoginDetected { .. }
                    | UiEvent::LoginMissing { .. }
                    | UiEvent::Doctor(_)
            );
            model.update(cx, |m, cx| m.handle(other, cx));
            if needs_window {
                show_main(cx);
            }
        }
    }
}

fn centered(w: f32, h: f32, cx: &App) -> WindowBounds {
    WindowBounds::Windowed(Bounds::centered(None, size(px(w), px(h)), cx))
}

pub fn show_main(cx: &mut App) {
    let (model, existing) = {
        let h = cx.global::<AppHandle>();
        (h.model.clone(), h.main)
    };
    if let Some(w) = existing
        && w.update(cx, |_, window, _| focus::bring_to_front(window))
            .is_ok()
    {
        cx.activate(true);
        return;
    }
    let opts = WindowOptions {
        window_bounds: Some(centered(540., 640., cx)),
        titlebar: Some(TitlebarOptions {
            title: Some("Multi Account Claude".into()),
            ..Default::default()
        }),
        window_min_size: Some(size(px(420.), px(440.))),
        app_id: Some("multi-account-claude".into()),
        focus: true,
        show: true,
        ..Default::default()
    };
    match gpui_kit::open_window(opts, cx, |window, cx| {
        cx.new(|cx| MainView::new(model, window, cx))
    }) {
        Ok((handle, _)) => {
            cx.global_mut::<AppHandle>().main = Some(handle);
            let _ = handle.update(cx, |_, window, _| focus::bring_to_front(window));
            cx.activate(true);
        }
        Err(e) => tracing::error!("jendela utama tidak bisa dibuka: {e:#}"),
    }
}

pub fn show_quick(cx: &mut App) {
    let (model, existing) = {
        let h = cx.global::<AppHandle>();
        (h.model.clone(), h.quick)
    };
    if let Some(w) = existing
        && w.update(cx, |_, window, _| focus::bring_to_front(window))
            .is_ok()
    {
        return;
    }
    let opts = WindowOptions {
        window_bounds: Some(centered(420., 380., cx)),
        titlebar: None,
        kind: WindowKind::PopUp,
        is_resizable: false,
        is_minimizable: false,
        focus: true,
        show: true,
        ..Default::default()
    };
    match gpui_kit::open_window(opts, cx, |window, cx| {
        cx.new(|cx| QuickView::new(model, window, cx))
    }) {
        Ok((handle, _)) => {
            cx.global_mut::<AppHandle>().quick = Some(handle);
            let _ = handle.update(cx, |_, window, _| focus::bring_to_front(window));
            cx.activate(true);
        }
        Err(e) => tracing::error!("quick switcher tidak bisa dibuka: {e:#}"),
    }
}
