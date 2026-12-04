//! Tampilan GPUI: jendela utama dan pemilih cepat (lihat `docs/05-ui-ux.md`).

pub mod main_view;
pub mod quick;

use gpui_kit::component::ActiveTheme;
use gpui_kit::prelude::*;
use gpui_kit::*;
use mca_core::ProfileColor;

pub fn color(c: ProfileColor) -> Hsla {
    rgb(c.rgb()).into()
}

/// Titik warna (pemilih warna).
pub fn dot(c: ProfileColor, size: f32) -> Div {
    div().flex_none().size(px(size)).rounded_full().bg(color(c))
}

/// Huruf pertama nama akun, untuk monogram.
pub fn initial(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "?".into())
}

/// Kotak berwarna akun berisi huruf pertama namanya: penanda utama tiap akun di daftar,
/// pemilih cepat, dan ikon tray.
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

/// Teks keterangan.
pub fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

/// Teks keterangan kecil (baris kedua, penjelasan di bawah kontrol).
pub fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}
