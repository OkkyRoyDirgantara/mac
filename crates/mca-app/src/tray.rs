//! Tray icon + menu (`tray-icon`/`muda`), created on the main thread inside the `run` callback.
//! Tray/menu events are sent to the GPUI event loop over a channel (see ADR-0003).

use std::sync::Arc;

use anyhow::{Result, anyhow};
use async_channel::Sender;
use gpui_kit::{App, Global};
use mca_core::ProfileStatus;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::model::{AppModel, UiEvent};

const ICON_SIZE: u32 = 32;
const IDLE_RGB: u32 = 0x8B8D98;

pub struct TrayState {
    icon: TrayIcon,
    menu_key: String,
    icon_rgb: u32,
}

impl Global for TrayState {}

/// A colored circle with a white dot in the middle (simple anti-aliasing).
pub fn icon_rgba(rgb: u32, size: u32) -> Vec<u8> {
    let (r, g, b) = (
        ((rgb >> 16) & 0xff) as f32,
        ((rgb >> 8) & 0xff) as f32,
        (rgb & 0xff) as f32,
    );
    let c = (size as f32 - 1.0) / 2.0;
    let outer = size as f32 / 2.0 - 0.5;
    let inner = outer * 0.36;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let d = ((x as f32 - c).powi(2) + (y as f32 - c).powi(2)).sqrt();
            let a = (outer - d + 0.5).clamp(0.0, 1.0);
            let w = (inner - d + 0.5).clamp(0.0, 1.0);
            let mix = |ch: f32| (ch * (1.0 - w) + 255.0 * w).round() as u8;
            out.extend_from_slice(&[mix(r), mix(g), mix(b), (a * 255.0).round() as u8]);
        }
    }
    out
}

fn icon(rgb: u32) -> Result<Icon> {
    Icon::from_rgba(icon_rgba(rgb, ICON_SIZE), ICON_SIZE, ICON_SIZE).map_err(|e| anyhow!("{e}"))
}

/// Hotkey text for display: "ctrl-alt-c" → "Ctrl+Alt+C".
pub fn hotkey_label(s: &str) -> String {
    s.split(['-', '+'])
        .filter(|t| !t.is_empty())
        .map(|t| match t.to_lowercase().as_str() {
            "ctrl" | "control" => "Ctrl".to_string(),
            "alt" | "option" => {
                if cfg!(target_os = "macos") {
                    "⌥".into()
                } else {
                    "Alt".into()
                }
            }
            "cmd" | "command" | "super" | "meta" => {
                if cfg!(target_os = "macos") {
                    "⌘".into()
                } else {
                    "Win".into()
                }
            }
            "shift" => "Shift".into(),
            k => k.to_uppercase(),
        })
        .collect::<Vec<_>>()
        .join("+")
}

pub fn install(tx: Sender<UiEvent>, cx: &mut App) -> Result<()> {
    let t = tx.clone();
    TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
        let show = match ev {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } => !cfg!(target_os = "macos"), // macOS: left click opens the menu
            TrayIconEvent::DoubleClick { .. } => true,
            _ => false,
        };
        if show {
            let _ = t.send_blocking(UiEvent::ShowMain);
        }
    }));
    MenuEvent::set_event_handler(Some(Arc::new(move |ev: MenuEvent| {
        let _ = tx.send_blocking(UiEvent::Menu(ev.id.0));
    })));

    let icon = TrayIconBuilder::new()
        .with_tooltip("Multi Account Claude")
        .with_icon(icon(IDLE_RGB)?)
        .with_menu(Box::new(Menu::new()))
        .with_menu_on_left_click(cfg!(target_os = "macos"))
        .build()
        .map_err(|e| anyhow!("tray: {e}"))?;
    cx.set_global(TrayState {
        icon,
        menu_key: String::new(),
        icon_rgb: IDLE_RGB,
    });
    Ok(())
}

struct Entry {
    id: String,
    text: String,
    enabled: bool,
    checked: Option<bool>,
}

fn entries(m: &AppModel) -> Vec<Option<Entry>> {
    let busy = m.busy.is_some();
    let settings = m.settings();
    let mut v = vec![];
    let head = match &m.busy {
        Some(b) => format!("{}…", b.title),
        None => format!("Terbuka: {}", m.active_label()),
    };
    v.push(Some(Entry {
        id: "head".into(),
        text: head,
        enabled: false,
        checked: None,
    }));
    if !m.snap.profiles.is_empty() {
        v.push(None);
    }
    for (i, p) in m.snap.profiles.iter().enumerate() {
        let mut text = p.name.clone();
        if p.status != ProfileStatus::Ready {
            text.push_str(&format!(" ({})", p.status.label()));
        }
        if i < 9 && settings.hotkeys.profile_slots {
            text.push_str(&format!(
                "\t{}",
                hotkey_label(&format!("ctrl-alt-{}", i + 1))
            ));
        }
        v.push(Some(Entry {
            id: format!("p:{}", p.id),
            text,
            enabled: !busy,
            checked: Some(m.is_active(p.id)),
        }));
    }
    v.push(None);
    let quick = settings.hotkeys.quick_switcher;
    v.push(Some(Entry {
        id: "quick".into(),
        text: format!("Pindah cepat…\t{}", hotkey_label(&quick)),
        enabled: true,
        checked: None,
    }));
    v.push(Some(Entry {
        id: "add".into(),
        text: "Tambah akun…".into(),
        enabled: !busy,
        checked: None,
    }));
    v.push(Some(Entry {
        id: "show".into(),
        text: "Buka Multi Account Claude".into(),
        enabled: true,
        checked: None,
    }));
    v.push(None);
    v.push(Some(Entry {
        id: "quit".into(),
        text: "Keluar".into(),
        enabled: true,
        checked: None,
    }));
    v
}

fn key(entries: &[Option<Entry>]) -> String {
    entries
        .iter()
        .map(|e| match e {
            None => "-".to_string(),
            Some(e) => format!("{}|{}|{}|{:?}", e.id, e.text, e.enabled, e.checked),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn build(entries: &[Option<Entry>]) -> Result<Menu> {
    let menu = Menu::new();
    for e in entries {
        match e {
            None => menu.append(&PredefinedMenuItem::separator())?,
            Some(e) => match e.checked {
                Some(c) => menu.append(&CheckMenuItem::with_id(
                    e.id.as_str(),
                    &e.text,
                    e.enabled,
                    c,
                    None,
                ))?,
                None => menu.append(&MenuItem::with_id(e.id.as_str(), &e.text, e.enabled, None))?,
            },
        }
    }
    Ok(menu)
}

/// Tray contents derived from the model (computed up front so the model isn't borrowed
/// while `App` is mutated).
pub struct TrayView {
    items: Vec<Option<Entry>>,
    rgb: u32,
    tooltip: String,
}

pub fn view(m: &AppModel) -> TrayView {
    TrayView {
        items: entries(m),
        rgb: m.current().map(|p| p.color.rgb()).unwrap_or(IDLE_RGB),
        tooltip: format!("Multi Account Claude: {}", m.active_label()),
    }
}

/// Forces the menu to be rebuilt (muda toggles the check mark itself when an item is clicked).
pub fn invalidate(cx: &mut App) {
    if cx.try_global::<TrayState>().is_some() {
        cx.global_mut::<TrayState>().menu_key.clear();
    }
}

/// Syncs the menu, tooltip, and icon color with the model state. Cheap when nothing changed.
pub fn sync(v: TrayView, cx: &mut App) {
    let Some(state) = cx.try_global::<TrayState>() else {
        return;
    };
    let TrayView {
        items,
        rgb,
        tooltip,
    } = v;
    let k = key(&items);
    let (menu_changed, icon_changed) = (state.menu_key != k, state.icon_rgb != rgb);
    if !menu_changed && !icon_changed {
        return;
    }
    let state = cx.global_mut::<TrayState>();
    if menu_changed {
        match build(&items) {
            Ok(menu) => state.icon.set_menu(Some(Box::new(menu))),
            Err(e) => tracing::warn!("tray menu: {e}"),
        }
        let _ = state.icon.set_tooltip(Some(tooltip));
        state.menu_key = k;
    }
    if icon_changed {
        match icon(rgb) {
            Ok(i) => {
                let _ = state.icon.set_icon(Some(i));
            }
            Err(e) => tracing::warn!("tray icon: {e}"),
        }
        state.icon_rgb = rgb;
    }
}
