//! Global hotkeys (`global-hotkey`). Settings format: "ctrl-alt-c" (see `docs/05-ui-ux.md`).
//!
//! - Quick switcher: `settings.hotkeys.quick_switcher`.
//! - `Ctrl+Alt+1..9` to the n-th profile when `profile_slots` is enabled.
//! - Per-profile hotkeys (`Profile::hotkey`).
//!
//! Conflicts with other apps (`RegisterHotKey` fails) are reported to the UI once.

use std::collections::HashMap;
use std::str::FromStr;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use async_channel::Sender;
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use gpui_kit::{App, Global};
use mca_core::ProfileId;

use crate::model::{AppModel, UiEvent};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HotkeyAction {
    QuickSwitcher,
    Profile(ProfileId),
}

pub struct HotkeyState {
    manager: GlobalHotKeyManager,
    registered: Vec<(String, HotKey)>,
    /// The most recently requested specs (including those that failed to register).
    wanted_specs: Vec<String>,
    actions: HashMap<u32, HotkeyAction>,
    last_fire: HashMap<u32, Instant>,
    /// Hotkeys that failed to register and have already been reported.
    pub failed: Vec<String>,
}

impl Global for HotkeyState {}

/// "ctrl-alt-c" → `HotKey`. Modifiers on macOS: cmd/alt/ctrl/shift.
pub fn parse(spec: &str) -> Result<HotKey> {
    let s = spec.trim().replace('-', "+");
    if s.is_empty() {
        return Err(anyhow!("empty hotkey"));
    }
    HotKey::from_str(&s).map_err(|e| anyhow!("invalid hotkey \"{spec}\": {e}"))
}

pub fn install(tx: Sender<UiEvent>, cx: &mut App) -> Result<()> {
    let manager = GlobalHotKeyManager::new().map_err(|e| anyhow!("hotkey: {e}"))?;
    GlobalHotKeyEvent::set_event_handler(Some(move |ev: GlobalHotKeyEvent| {
        if ev.state == HotKeyState::Pressed {
            let _ = tx.send_blocking(UiEvent::Hotkey(ev.id));
        }
    }));
    cx.set_global(HotkeyState {
        manager,
        registered: vec![],
        wanted_specs: vec![],
        actions: HashMap::new(),
        last_fire: HashMap::new(),
        failed: vec![],
    });
    Ok(())
}

pub fn wanted(m: &AppModel) -> Vec<(String, HotkeyAction)> {
    let settings = m.settings();
    let mut v = vec![(
        settings.hotkeys.quick_switcher.to_lowercase(),
        HotkeyAction::QuickSwitcher,
    )];
    if settings.hotkeys.profile_slots {
        for (i, p) in m.snap.profiles.iter().take(9).enumerate() {
            v.push((format!("ctrl-alt-{}", i + 1), HotkeyAction::Profile(p.id)));
        }
    }
    for p in &m.snap.profiles {
        if let Some(h) = p.hotkey.as_ref().filter(|h| !h.trim().is_empty()) {
            let h = h.to_lowercase();
            if !v.iter().any(|(k, _)| *k == h) {
                v.push((h, HotkeyAction::Profile(p.id)));
            }
        }
    }
    v
}

/// Re-registers when the hotkey set changes. Returns the hotkeys that newly failed to register.
pub fn sync(want: Vec<(String, HotkeyAction)>, cx: &mut App) -> Vec<String> {
    let Some(state) = cx.try_global::<HotkeyState>() else {
        return vec![];
    };
    let want_specs: Vec<String> = want.iter().map(|(s, _)| s.clone()).collect();
    let same_specs = state.wanted_specs == want_specs;
    let state = cx.global_mut::<HotkeyState>();
    if same_specs {
        // Same hotkey set; only the action mapping may have changed (profile order).
        state.actions = want
            .into_iter()
            .filter_map(|(spec, action)| {
                state
                    .registered
                    .iter()
                    .find(|(s, _)| *s == spec)
                    .map(|(_, hk)| (hk.id(), action))
            })
            .collect();
        return vec![];
    }
    for (_, hk) in state.registered.drain(..) {
        let _ = state.manager.unregister(hk);
    }
    state.actions.clear();
    state.wanted_specs = want_specs;
    let mut newly_failed = vec![];
    for (spec, action) in want {
        let hk = match parse(&spec) {
            Ok(h) => h,
            Err(e) => {
                tracing::warn!("{e}");
                continue;
            }
        };
        match state.manager.register(hk) {
            Ok(()) => {
                state.actions.insert(hk.id(), action);
                state.registered.push((spec, hk));
            }
            Err(e) => {
                tracing::warn!("hotkey {spec} could not be registered: {e}");
                if !state.failed.contains(&spec) {
                    state.failed.push(spec.clone());
                    newly_failed.push(spec);
                }
            }
        }
    }
    newly_failed
}

/// The action for a hotkey id, debounced by 400 ms (key held down / double press).
pub fn action(id: u32, cx: &mut App) -> Option<HotkeyAction> {
    let state = cx.try_global::<HotkeyState>()?;
    let action = state.actions.get(&id).cloned()?;
    let state = cx.global_mut::<HotkeyState>();
    let now = Instant::now();
    if state
        .last_fire
        .get(&id)
        .is_some_and(|t| now.duration_since(*t) < Duration::from_millis(400))
    {
        return None;
    }
    state.last_fire.insert(id, now);
    Some(action)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_settings_format() {
        assert!(parse("ctrl-alt-c").is_ok());
        assert!(parse("ctrl-alt-1").is_ok());
        assert!(parse("cmd-alt-c").is_ok());
        assert!(parse("").is_err());
        assert_eq!(
            parse("ctrl-alt-c").unwrap().id(),
            parse("Ctrl+Alt+C").unwrap().id()
        );
    }
}
