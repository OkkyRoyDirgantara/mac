//! Pemilih cepat: popup kecil (hotkey global / tray). Ketik untuk menyaring,
//! panah atas/bawah memilih, Enter membuka, Esc atau klik di luar menutup.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::{ActiveTheme, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use mca_core::{ProfileColor, ProfileId};

use super::{monogram, muted, note};
use crate::model::{AppModel, UiEvent};

pub struct QuickView {
    model: Entity<AppModel>,
    input: Entity<InputState>,
    ix: usize,
    was_active: bool,
    _subs: Vec<Subscription>,
}

struct Item {
    id: ProfileId,
    name: String,
    color: ProfileColor,
    sub: String,
}

impl QuickView {
    pub fn new(model: Entity<AppModel>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Cari akun"));
        let subs = vec![
            cx.subscribe_in(
                &input,
                window,
                |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Change => {
                        this.ix = 0;
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => this.confirm(window, cx),
                    _ => {}
                },
            ),
            cx.observe(&model, |_, _, cx| cx.notify()),
            cx.observe_window_activation(window, |this, window, _| {
                if window.is_window_active() {
                    this.was_active = true;
                } else if this.was_active {
                    window.remove_window();
                }
            }),
        ];
        input.update(cx, |s, cx| s.focus(window, cx));
        let ix = {
            let m = model.read(cx);
            // Mulai dari profil berikutnya setelah yang aktif: hotkey + Enter = berpindah cepat.
            let swap: Vec<_> = m.snap.profiles.iter().collect();
            swap.iter()
                .position(|p| m.is_active(p.id))
                .map(|i| (i + 1) % swap.len().max(1))
                .unwrap_or(0)
        };
        QuickView {
            model,
            input,
            ix,
            was_active: false,
            _subs: subs,
        }
    }

    fn items(&self, cx: &App) -> Vec<Item> {
        let m = self.model.read(cx);
        let q = self.input.read(cx).value().trim().to_lowercase();
        m.snap
            .profiles
            .iter()
            .enumerate()
            .filter(|(i, p)| {
                q.is_empty()
                    || p.name.to_lowercase().contains(&q)
                    || p.email_hint
                        .as_deref()
                        .is_some_and(|e| e.to_lowercase().contains(&q))
                    || (i + 1).to_string() == q
            })
            .map(|(_, p)| Item {
                id: p.id,
                name: p.name.clone(),
                color: p.color,
                sub: m.profile_sub(p),
            })
            .collect()
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.items(cx);
        if let Some(it) = items.get(self.ix.min(items.len().saturating_sub(1))) {
            let tx = self.model.read(cx).tx.clone();
            let _ = tx.send_blocking(UiEvent::Switch(it.id));
        }
        window.remove_window();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.items(cx).len();
        match ev.keystroke.key.as_str() {
            "down" if n > 0 => {
                self.ix = (self.ix + 1) % n;
                cx.stop_propagation();
                cx.notify();
            }
            "up" if n > 0 => {
                self.ix = (self.ix + n - 1) % n;
                cx.stop_propagation();
                cx.notify();
            }
            "escape" => {
                cx.stop_propagation();
                window.remove_window();
            }
            _ => {}
        }
    }
}

impl Render for QuickView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let items = self.items(cx);
        if !items.is_empty() && self.ix >= items.len() {
            self.ix = items.len() - 1;
        }
        let busy = self.model.read(cx).busy.as_ref().map(|b| b.title.clone());
        let theme = cx.theme().clone();
        let mut list = v_flex();
        for (i, it) in items.iter().enumerate() {
            let id = it.id;
            let sel = i == self.ix;
            list = list.child(
                h_flex()
                    .id(("quick", i))
                    .gap_3()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .items_center()
                    .cursor_pointer()
                    .when(sel, |d| d.bg(theme.list_active))
                    .hover(|s| s.bg(theme.list_hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let tx = this.model.read(cx).tx.clone();
                        let _ = tx.send_blocking(UiEvent::Switch(id));
                        window.remove_window();
                    }))
                    .child(monogram(&it.name, it.color, 24.))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().truncate().child(it.name.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .truncate()
                                    .child(it.sub.clone()),
                            ),
                    )
                    .when(i < 9, |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(format!("{}", i + 1)),
                        )
                    }),
            );
        }
        if items.is_empty() {
            list = list.child(div().p_3().child(muted("Tidak ada akun yang cocok.", cx)));
        }
        v_flex()
            .size_full()
            .p_2()
            .gap_2()
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .border_1()
            .border_color(theme.border)
            .capture_key_down(cx.listener(Self::on_key))
            .child(Input::new(&self.input))
            .when_some(busy, |d, b| d.child(note(format!("{b}…"), cx).px_1()))
            .child(
                div()
                    .id("quick-list")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(list),
            )
            .child(
                h_flex()
                    .px_1()
                    .gap_1()
                    .items_center()
                    .child(Kbd::label("Enter"))
                    .child(note("buka", cx))
                    .child(div().w(px(8.)))
                    .child(Kbd::label("Esc"))
                    .child(note("tutup", cx)),
            )
    }
}
