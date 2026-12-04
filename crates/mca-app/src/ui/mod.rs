//! GPUI views: the main window and the quick switcher (see `docs/05-ui-ux.md`).

pub mod main_view;
pub mod quick;

use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme, Theme};
use gpui_kit::prelude::*;
use gpui_kit::*;
use mca_core::ProfileColor;

/// Height of every button and single-line field, so a field and its button line up when they
/// share a row. The stock sizes (24 px for `small`, 32 px for the default) were too tight.
pub const CONTROL_H: f32 = 34.;

/// Stronger edges than the stock light theme: its button and field border (neutral-200)
/// almost disappears on white. Called once at startup; the app always runs in light mode.
pub fn tune_theme(cx: &mut App) {
    Theme::update(cx, |t| {
        t.colors.input = rgb(0xB9B9C1).into();
        t.colors.border = rgb(0xDEDEE3).into();
    });
}

/// Button sizing used across the app. Every button keeps a visible edge: the default variant
/// is bordered, `primary`/`danger` are filled, and ghost buttons are not used.
pub trait ControlExt: Sized {
    /// Control height with room for the label.
    fn control(self) -> Self;
    /// Square, for a single symbol such as ↑ / ↓.
    fn symbol(self) -> Self;
}

impl ControlExt for Button {
    fn control(self) -> Self {
        self.h(px(CONTROL_H)).px(px(14.))
    }

    fn symbol(self) -> Self {
        self.h(px(CONTROL_H)).w(px(CONTROL_H)).px_0()
    }
}

/// Single-line text field at control height. `Input::h` only sizes multi-line inputs, hence
/// the explicit `Styled::h`.
pub fn field(state: &Entity<InputState>) -> Input {
    Styled::h(Input::new(state), px(CONTROL_H)).py(px(6.))
}

pub fn color(c: ProfileColor) -> Hsla {
    rgb(c.rgb()).into()
}

/// Color dot (color picker).
pub fn dot(c: ProfileColor, size: f32) -> Div {
    div().flex_none().size(px(size)).rounded_full().bg(color(c))
}

/// The first letter of the account name, for the monogram.
pub fn initial(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "?".into())
}

/// The account's colored square containing the first letter of its name: the main marker of
/// each account in the list, the quick switcher, and the tray icon.
pub fn monogram(name: &str, c: ProfileColor, size: f32) -> Div {
    div()
        .flex_none()
        .size(px(size))
        .rounded(px((size * 0.26).round()))
        .bg(color(c))
        .flex()
        .items_center()
        .justify_center()
        .text_color(white())
        .text_size(px((size * 0.46).round()))
        .font_weight(FontWeight::SEMIBOLD)
        .child(initial(name))
}

/// Caption text.
pub fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

/// Small caption text (second line, explanation below a control).
pub fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}
