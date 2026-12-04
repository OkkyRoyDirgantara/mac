//! Jendela utama: satu daftar akun. "Buka" membuka Claude dengan akun itu, "Ubah"
//! membuka nama, warna, dan pengaturan akun tepat di bawah barisnya.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::radio::RadioGroup;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    ActiveTheme, Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::*;
use mca_core::engine::QuitDecision;
use mca_core::settings::{AccountMode, RelaunchPolicy, Settings};
use mca_core::{CliLink, McpPolicy, Profile, ProfileColor, ProfileId, ProfileStatus};

use super::{color, dot, monogram, muted, note};
use crate::model::{AddFlow, AppEvent, AppModel, ToastKind};
use crate::tray::hotkey_label;

/// Jarak tepi kiri/kanan setiap baris.
const EDGE: f32 = 20.;
/// Ukuran monogram di daftar.
const MONO: f32 = 32.;
/// Jarak monogram ke nama.
const GAP: f32 = 12.;

#[derive(Clone, PartialEq)]
enum View {
    List,
    Settings,
    Doctor(SharedString),
}

pub struct MainView {
    model: Entity<AppModel>,
    view: View,
    /// Akun yang editornya terbuka di bawah barisnya.
    editing: Option<ProfileId>,
    advanced: bool,
    exporting: bool,
    importing: bool,
    mcp_open: bool,
    confirm_delete: bool,
    include_vault: bool,
    import_replace: bool,
    name_in: Entity<InputState>,
    email_in: Entity<InputState>,
    new_name_in: Entity<InputState>,
    pass_in: Entity<InputState>,
    mcp_in: Entity<TextareaState>,
    _subs: Vec<Subscription>,
}

impl MainView {
    pub fn new(model: Entity<AppModel>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name_in = cx.new(|cx| InputState::new(window, cx).placeholder("Nama"));
        let email_in = cx.new(|cx| InputState::new(window, cx).placeholder("Email (opsional)"));
        let new_name_in = cx.new(|cx| InputState::new(window, cx).placeholder("Nama akun"));
        let pass_in = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Frasa sandi, minimal 12 karakter")
        });
        let mcp_in = cx.new(|cx| TextareaState::new(window, cx).rows(12));
        let subs = vec![
            cx.observe(&model, |this, model, cx| {
                if let Some(id) = this.editing
                    && model.read(cx).profile(id).is_none()
                {
                    this.editing = None;
                }
                cx.notify();
            }),
            cx.subscribe_in(
                &model,
                window,
                |this, _, ev: &AppEvent, window, cx| match ev {
                    AppEvent::Toast(kind, text) => {
                        let n = match kind {
                            ToastKind::Info => Notification::info(text.clone()),
                            ToastKind::Success => Notification::success(text.clone()),
                            ToastKind::Warning => Notification::warning(text.clone()),
                            ToastKind::Error => Notification::error(text.clone()),
                        };
                        window.push_notification(n, cx);
                    }
                    AppEvent::Select(id) => {
                        // Akun baru / hasil impor: tutup editor akun lain supaya barisnya
                        // langsung terlihat di daftar.
                        this.view = View::List;
                        if this.editing.is_some_and(|e| e != *id) {
                            this.editing = None;
                        }
                        cx.notify();
                    }
                    AppEvent::Doctor(text) => {
                        this.view = View::Doctor(text.clone().into());
                        cx.notify();
                    }
                },
            ),
        ];
        MainView {
            model,
            view: View::List,
            editing: None,
            advanced: false,
            exporting: false,
            importing: false,
            mcp_open: false,
            confirm_delete: false,
            include_vault: true,
            import_replace: false,
            name_in,
            email_in,
            new_name_in,
            pass_in,
            mcp_in,
            _subs: subs,
        }
    }

    fn toggle_edit(&mut self, id: ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        self.advanced = false;
        self.exporting = false;
        self.mcp_open = false;
        self.confirm_delete = false;
        if self.editing == Some(id) {
            self.editing = None;
            cx.notify();
            return;
        }
        let Some((name, email)) = self
            .model
            .read(cx)
            .profile(id)
            .map(|p| (p.name.clone(), p.email_hint.clone().unwrap_or_default()))
        else {
            return;
        };
        self.name_in
            .update(cx, |s, cx| s.set_value(name, window, cx));
        self.email_in
            .update(cx, |s, cx| s.set_value(email, window, cx));
        self.editing = Some(id);
        cx.notify();
    }

    fn open_mcp(&mut self, id: ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.model.read(cx).mcp_text(id);
        self.mcp_in
            .update(cx, |s, cx| s.set_value(text, window, cx));
        self.mcp_open = true;
        cx.notify();
    }

    fn take_new_name(&mut self, window: &mut Window, cx: &mut Context<Self>) -> String {
        let v = self.new_name_in.read(cx).value().to_string();
        self.new_name_in
            .update(cx, |s, cx| s.set_value("", window, cx));
        v
    }

    fn take_pass(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<String> {
        let pass = self.pass_in.read(cx).value().to_string();
        if pass.chars().count() < 12 {
            self.model.update(cx, |m, cx| {
                m.toast(ToastKind::Warning, "Frasa sandi minimal 12 karakter.", cx)
            });
            return None;
        }
        self.pass_in.update(cx, |s, cx| s.set_value("", window, cx));
        Some(pass)
    }

    fn pick_export(
        &mut self,
        id: ProfileId,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pass) = self.take_pass(window, cx) else {
            return;
        };
        let include = self.include_vault;
        let dir = mca_platform::paths::home();
        let file = format!(
            "{}.{}",
            mca_core::cli::slugify(&name),
            mca_core::export::EXTENSION
        );
        let rx = cx.prompt_for_new_path(&dir, Some(&file));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                let _ = this.update(cx, |this, cx| {
                    this.exporting = false;
                    this.model
                        .update(cx, |m, cx| m.export(id, path, pass, include, cx));
                });
            }
        })
        .detach();
    }

    fn pick_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pass) = self.take_pass(window, cx) else {
            return;
        };
        let replace = self.import_replace;
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Impor".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| {
                    this.importing = false;
                    this.view = View::List;
                    this.model
                        .update(cx, |m, cx| m.import(path, pass, replace, cx));
                });
            }
        })
        .detach();
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        self.view = View::List;
        self.importing = false;
        cx.notify();
    }

    // ------------------------------------------------------------------ kerangka

    fn toolbar(&self, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let bar = h_flex()
            .flex_none()
            .px(px(EDGE))
            .py_3()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(theme.border);
        let title = |t: &'static str| {
            div()
                .flex_1()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .child(t)
        };
        let back = Button::new("tb-back")
            .label("Kembali")
            .ghost()
            .small()
            .on_click(cx.listener(|this, _, _, cx| this.back(cx)));
        match &self.view {
            View::List => {
                let m = self.model.read(cx);
                let disabled = m.busy.is_some() || (m.loaded && m.snap.status.install.is_none());
                bar.child(title("Akun"))
                    .child(
                        Button::new("tb-add")
                            .label("Tambah akun")
                            .small()
                            .disabled(disabled)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.model.update(cx, |m, cx| m.add_account(cx));
                            })),
                    )
                    .into_any_element()
            }
            View::Settings => bar
                .child(back)
                .child(title("Pengaturan"))
                .into_any_element(),
            View::Doctor(text) => {
                let copy = text.clone();
                bar.child(back)
                    .child(title("Diagnostik"))
                    .child(Button::new("tb-copy").label("Salin").small().on_click(
                        move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.to_string()))
                        },
                    ))
                    .into_any_element()
            }
        }
    }

    fn footer(&self, cx: &Context<Self>) -> AnyElement {
        let m = self.model.read(cx);
        let quick = hotkey_label(&m.settings().hotkeys.quick_switcher);
        let theme = cx.theme();
        h_flex()
            .flex_none()
            .px(px(EDGE))
            .py_2()
            .gap_2()
            .items_center()
            .border_t_1()
            .border_color(theme.border)
            .child(Kbd::label(quick))
            .child(note("pindah akun dari mana saja", cx).flex_1())
            .child(
                Button::new("ft-settings")
                    .label("Pengaturan")
                    .ghost()
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.view = View::Settings;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// Pemberitahuan selebar jendela, tepat di bawah toolbar. Bukan kartu: satu baris
    /// berlatar tipis yang hilang begitu urusannya selesai.
    fn strip(kind: ToastKind, cx: &App) -> Div {
        let t = cx.theme();
        let bg = match kind {
            ToastKind::Error => t.danger.opacity(0.10),
            ToastKind::Warning => t.warning.opacity(0.12),
            ToastKind::Success => t.success.opacity(0.10),
            ToastKind::Info => t.muted,
        };
        h_flex()
            .flex_none()
            .px(px(EDGE))
            .py_2()
            .gap_2()
            .items_center()
            .text_sm()
            .bg(bg)
            .border_b_1()
            .border_color(t.border)
    }

    fn text(s: impl Into<SharedString>) -> Div {
        div().flex_1().min_w_0().child(s.into())
    }

    fn notices(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut out: Vec<AnyElement> = vec![];
        let m = self.model.read(cx);
        let s = &m.snap.status;
        let has_profiles = !m.snap.profiles.is_empty();

        if let Some(e) = &m.snap.load_error {
            out.push(
                Self::strip(ToastKind::Error, cx)
                    .child(Self::text(format!("Daftar akun tidak terbaca: {e}")))
                    .into_any_element(),
            );
        }
        if m.loaded && s.install.is_none() && has_profiles {
            out.push(
                Self::strip(ToastKind::Error, cx)
                    .child(Self::text(
                        "Claude Desktop tidak ditemukan. Pasang lagi, lalu buka aplikasi ini.",
                    ))
                    .into_any_element(),
            );
        }

        // Claude tidak mau menutup: keputusan pengguna dibutuhkan sekarang.
        if m.quit_prompt.is_some() {
            out.push(
                Self::strip(ToastKind::Warning, cx)
                    .child(Self::text(
                        "Claude belum tertutup. Mungkin ada pekerjaan yang belum disimpan di sana.",
                    ))
                    .child(
                        Button::new("qt-wait")
                            .label("Tunggu")
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.model
                                    .update(cx, |m, cx| m.answer_quit(QuitDecision::Wait, cx))
                            })),
                    )
                    .child(
                        Button::new("qt-kill")
                            .label("Tutup paksa")
                            .danger()
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.model
                                    .update(cx, |m, cx| m.answer_quit(QuitDecision::ForceKill, cx))
                            })),
                    )
                    .child(
                        Button::new("qt-cancel")
                            .label("Batal")
                            .ghost()
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.model
                                    .update(cx, |m, cx| m.answer_quit(QuitDecision::Cancel, cx))
                            })),
                    )
                    .into_any_element(),
            );
        }

        // Operasi yang tidak terikat ke satu baris akun (ekspor, impor, pemulihan, …).
        if let Some(b) = &m.busy
            && b.target.is_none()
            && !b.waiting_login
        {
            let step = if b.cancel_requested {
                "membatalkan".to_string()
            } else {
                b.steps
                    .last()
                    .map(|s| s.label().to_string())
                    .unwrap_or_default()
            };
            let mut el = Self::strip(ToastKind::Info, cx).child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!("{}…", b.title)),
                    )
                    .child(muted(step, cx)),
            );
            if b.can_cancel() && !b.cancel_requested {
                el = el.child(
                    Button::new("op-cancel")
                        .label("Batal")
                        .ghost()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.model.update(cx, |m, cx| m.cancel_op(cx))
                        })),
                );
            }
            out.push(el.into_any_element());
        }

        if let Some(el) = self.add_flow(cx) {
            out.push(el);
        }

        if s.pending_recovery && m.busy.is_none() {
            out.push(
                Self::strip(ToastKind::Warning, cx)
                    .child(Self::text(
                        "Pindah akun sebelumnya terputus di tengah jalan. Pulihkan dulu sebelum pindah lagi.",
                    ))
                    .child(
                        Button::new("nt-recover")
                            .label("Pulihkan")
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.model.update(cx, |m, cx| m.recover(cx))
                            })),
                    )
                    .into_any_element(),
            );
        }

        if !m.relaunch_suggest.is_empty() {
            let ids = m.relaunch_suggest.clone();
            let names: Vec<String> = ids
                .iter()
                .filter_map(|id| m.profile(*id).map(|p| p.name.clone()))
                .collect();
            out.push(
                Self::strip(ToastKind::Info, cx)
                    .child(Self::text(format!(
                        "Update Claude menutup jendela {}.",
                        join_names(&names)
                    )))
                    .child(
                        Button::new("nt-relaunch")
                            .label("Buka lagi")
                            .small()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let ids = ids.clone();
                                this.model.update(cx, |m, cx| m.relaunch(ids, cx));
                            })),
                    )
                    .child(
                        Button::new("nt-relaunch-no")
                            .label("Abaikan")
                            .ghost()
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.model.update(cx, |m, cx| {
                                    m.relaunch_suggest.clear();
                                    cx.notify();
                                })
                            })),
                    )
                    .into_any_element(),
            );
        }

        // Swap hanya relevan bila ada lebih dari satu akun di folder utama.
        let swap_used = m.settings().new_account_mode == AccountMode::Swap
            || m.snap.profiles.iter().filter(|p| !p.is_parallel()).count() > 1;
        if let Some(g) = &s.guard_error
            && s.install.is_some()
            && swap_used
        {
            out.push(
                Self::strip(ToastKind::Warning, cx)
                    .child(Self::text(format!(
                        "Tukar login di folder utama dimatikan untuk versi Claude ini. {g}"
                    )))
                    .into_any_element(),
            );
        }

        // Claude utama login dengan akun yang belum ada di daftar.
        if let Some(u) = &s.live_uuid
            && m.add.is_none()
            && m.busy.is_none()
            && has_profiles
            && !m
                .snap
                .profiles
                .iter()
                .any(|p| p.account_uuid.as_ref() == Some(u))
        {
            out.push(
                Self::strip(ToastKind::Info, cx)
                    .child(
                        div()
                            .flex_none()
                            .child(format!("Akun {} belum ada di daftar.", u.short())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(120.))
                            .child(Input::new(&self.new_name_in).small()),
                    )
                    .child(
                        Button::new("nt-adopt")
                            .label("Simpan")
                            .small()
                            .on_click(cx.listener(|this, _, window, cx| {
                                let name = this.take_new_name(window, cx);
                                this.model.update(cx, |m, cx| m.adopt_live(name, None, cx));
                            })),
                    )
                    .into_any_element(),
            );
        }
        out
    }

    fn add_flow(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let m = self.model.read(cx);
        let flow = m.add.as_ref()?;
        let el = match flow {
            AddFlow::Waiting { launcher } => {
                let can_cancel = m
                    .busy
                    .as_ref()
                    .is_some_and(|b| b.can_cancel() && !b.cancel_requested);
                Self::strip(ToastKind::Info, cx)
                    .child(Self::text(if *launcher {
                        "Login dengan akun baru di jendela Claude yang baru terbuka. Pakai email dan kode: login lewat Google bisa nyasar ke Claude utama."
                    } else {
                        "Claude dibuka tanpa login. Login dengan akun berikutnya; login sebelumnya sudah disimpan."
                    }))
                    .when(can_cancel, |d| {
                        d.child(
                            Button::new("add-cancel")
                                .label("Batal")
                                .ghost()
                                .small()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.model.update(cx, |m, cx| m.cancel_op(cx))
                                })),
                        )
                    })
            }
            AddFlow::Detected { .. } => Self::strip(ToastKind::Success, cx)
                .child(div().flex_none().child("Login berhasil. Beri nama:"))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(120.))
                        .child(Input::new(&self.new_name_in).small()),
                )
                .child(
                    Button::new("add-save")
                        .label("Simpan")
                        .primary()
                        .small()
                        .on_click(cx.listener(|this, _, window, cx| {
                            let name = this.take_new_name(window, cx);
                            this.model
                                .update(cx, |m, cx| m.register_login(name, None, cx));
                        })),
                ),
            AddFlow::Missing {
                pending: Some(pid), ..
            } => {
                let pid = *pid;
                let name = m.profile(pid).map(|p| p.name.clone()).unwrap_or_default();
                Self::strip(ToastKind::Warning, cx)
                    .child(Self::text(format!(
                        "Belum ada login di jendela \"{name}\"."
                    )))
                    .child(
                        Button::new("add-reopen")
                            .label("Buka lagi")
                            .small()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.model.update(cx, |m, cx| {
                                    m.dismiss_add(cx);
                                    m.activate(pid, None, cx);
                                })
                            })),
                    )
                    .child(
                        Button::new("add-discard")
                            .label("Hapus")
                            .ghost()
                            .small()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.model.update(cx, |m, cx| m.discard_pending(pid, cx))
                            })),
                    )
                    .child(
                        Button::new("add-close")
                            .label("Nanti saja")
                            .ghost()
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.model.update(cx, |m, cx| m.dismiss_add(cx))
                            })),
                    )
            }
            AddFlow::Missing { previous, .. } => {
                let prev = previous.and_then(|id| m.profile(id).map(|p| (id, p.name.clone())));
                let mut el = Self::strip(ToastKind::Warning, cx).child(Self::text(
                    "Belum ada login baru. Claude dibiarkan tanpa login.",
                ));
                if let Some((id, name)) = prev {
                    el = el.child(
                        Button::new("add-back")
                            .label(format!("Kembali ke {name}"))
                            .small()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.model.update(cx, |m, cx| {
                                    m.dismiss_add(cx);
                                    m.activate(id, None, cx);
                                })
                            })),
                    );
                }
                el.child(
                    Button::new("add-close")
                        .label("Tutup")
                        .ghost()
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.model.update(cx, |m, cx| m.dismiss_add(cx))
                        })),
                )
            }
        };
        Some(el.into_any_element())
    }

    // ------------------------------------------------------------------ daftar akun

    fn list(&self, cx: &Context<Self>) -> AnyElement {
        let profiles = self.model.read(cx).snap.profiles.clone();
        if profiles.is_empty() {
            return self.onboarding(cx);
        }
        let mut col = v_flex();
        for (ix, p) in profiles.iter().enumerate() {
            col = col.child(self.row(p, ix, profiles.len(), cx));
        }
        col.into_any_element()
    }

    fn row(&self, p: &Profile, ix: usize, count: usize, cx: &Context<Self>) -> AnyElement {
        let m = self.model.read(cx);
        let theme = cx.theme();
        let id = p.id;
        let st = &m.snap.status;
        let open = m.is_open(id);
        let editing = self.editing == Some(id);
        let busy_here = m.busy.as_ref().filter(|b| b.target == Some(id));
        let busy = m.busy.is_some();

        // Baris kedua: status bila perlu perhatian, selain itu email / id akun.
        let sub = m.profile_sub(p);
        let sub_color = match &p.status {
            ProfileStatus::Ready if open => theme.foreground,
            ProfileStatus::Ready => theme.muted_foreground,
            ProfileStatus::Broken { .. } => theme.danger,
            _ => theme.warning,
        };

        let right: AnyElement = if let Some(b) = busy_here {
            let label = if b.cancel_requested {
                "Membatalkan…".to_string()
            } else {
                format!(
                    "{}…",
                    b.steps.last().map(|s| s.label()).unwrap_or("Menyiapkan")
                )
            };
            let can_cancel = b.can_cancel() && !b.cancel_requested;
            h_flex()
                .gap_2()
                .items_center()
                .child(note(label, cx))
                .when(can_cancel, |d| {
                    d.child(
                        Button::new(("row-cancel", ix))
                            .label("Batal")
                            .ghost()
                            .xsmall()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.model.update(cx, |m, cx| m.cancel_op(cx))
                            })),
                    )
                })
                .into_any_element()
        } else if open {
            Button::new(("row-show", ix))
                .label("Tampilkan")
                .ghost()
                .small()
                .tooltip("Bawa jendela Claude akun ini ke depan")
                .disabled(busy)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.model.update(cx, |m, cx| m.activate(id, None, cx))
                }))
                .into_any_element()
        } else {
            // Akun folder utama yang bukan login aktif butuh tukar login (Swap).
            let guard = (!p.is_parallel() && st.active_profile != Some(id))
                .then(|| st.guard_error.clone())
                .flatten();
            let mut b = Button::new(("row-open", ix))
                .label(if p.status == ProfileStatus::NeedsLogin {
                    "Login"
                } else {
                    "Buka"
                })
                .small()
                .disabled(busy || guard.is_some())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.model.update(cx, |m, cx| m.activate(id, None, cx))
                }));
            if let Some(g) = guard {
                b = b.tooltip(SharedString::from(g));
            }
            b.into_any_element()
        };

        let tint = color(p.color).opacity(0.08);
        let head = h_flex()
            .px(px(EDGE))
            .py_3()
            .gap(px(GAP))
            .items_center()
            .child(monogram(&p.name, p.color, MONO))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(p.name.clone()),
                    )
                    .child(div().text_xs().text_color(sub_color).truncate().child(sub)),
            )
            .child(right)
            .child(
                Button::new(("row-edit", ix))
                    .label(if editing { "Selesai" } else { "Ubah" })
                    .ghost()
                    .small()
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.toggle_edit(id, window, cx)),
                    ),
            );

        let mut row = v_flex()
            .when(open, |d| d.bg(tint))
            .when(ix + 1 < count || editing, |d| {
                d.border_b_1().border_color(theme.border)
            })
            .child(head);
        if editing {
            row = row.child(self.editor(p, ix, count, cx));
        }
        row.into_any_element()
    }

    fn color_picker(&self, id: ProfileId, current: ProfileColor, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let mut row = h_flex().gap_1();
        for (i, c) in ProfileColor::ALL.into_iter().enumerate() {
            let chosen = current == c;
            row = row.child(
                div()
                    .id(("color", i))
                    .size(px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .border_2()
                    .border_color(if chosen {
                        theme.foreground
                    } else {
                        transparent_black()
                    })
                    .child(dot(c, 14.))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.model.update(cx, |m, cx| m.set_color(id, c, cx));
                    })),
            );
        }
        row
    }

    fn editor(&self, p: &Profile, ix: usize, count: usize, cx: &Context<Self>) -> AnyElement {
        let m = self.model.read(cx);
        let id = p.id;
        let busy = m.busy.is_some();
        let live_here = m.snap.status.active_profile == Some(id);
        let running_par = m.snap.is_running_parallel(id);

        let fields = h_flex()
            .gap_2()
            .child(div().flex_1().child(Input::new(&self.name_in).small()))
            .child(div().flex_1().child(Input::new(&self.email_in).small()));

        let actions = h_flex()
            .gap_1()
            .items_center()
            .child(
                Button::new("ed-save")
                    .label("Simpan")
                    .primary()
                    .small()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let name = this.name_in.read(cx).value().to_string();
                        let email = this.email_in.read(cx).value().to_string();
                        this.model.update(cx, |m, cx| m.rename(id, name, email, cx));
                    })),
            )
            .child(div().w(px(8.)))
            .child(
                Button::new("ed-up")
                    .label("↑")
                    .ghost()
                    .small()
                    .tooltip("Naikkan di daftar")
                    .disabled(ix == 0)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.model.update(cx, |m, cx| m.move_profile(id, -1, cx))
                    })),
            )
            .child(
                Button::new("ed-down")
                    .label("↓")
                    .ghost()
                    .small()
                    .tooltip("Turunkan di daftar")
                    .disabled(ix + 1 >= count)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.model.update(cx, |m, cx| m.move_profile(id, 1, cx))
                    })),
            )
            .child(div().flex_1())
            .child(
                Button::new("ed-advanced")
                    .label(if self.advanced {
                        "Sembunyikan lanjutan"
                    } else {
                        "Lanjutan"
                    })
                    .ghost()
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.advanced = !this.advanced;
                        cx.notify();
                    })),
            );

        let mut col = v_flex()
            .pl(px(EDGE + MONO + GAP))
            .pr(px(EDGE))
            .pb_4()
            .gap_3()
            .child(fields)
            .child(self.color_picker(id, p.color, cx))
            .child(actions);

        if running_par {
            col = col.child(
                h_flex().child(
                    Button::new("ed-quit")
                        .label("Tutup Claude akun ini")
                        .small()
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.model.update(cx, |m, cx| m.quit_parallel(id, cx))
                        })),
                ),
            );
        }
        if self.advanced {
            col = col.child(self.advanced_section(p, cx));
        }

        // Hapus dari daftar, dengan konfirmasi di tempat.
        let blocked = if live_here {
            Some("Akun ini sedang login di Claude utama. Buka akun lain dulu.")
        } else if running_par {
            Some("Tutup Claude akun ini dulu.")
        } else {
            None
        };
        if self.confirm_delete {
            col = col.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(Self::text(format!(
                        "Hapus \"{}\" dari daftar? Login yang tersimpan ikut dihapus; akunnya tidak di-Sign out.",
                        p.name
                    )).text_sm())
                    .child(
                        Button::new("ed-del-yes")
                            .label("Hapus")
                            .danger()
                            .small()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.confirm_delete = false;
                                this.model.update(cx, |m, cx| m.delete(id, cx));
                            })),
                    )
                    .child(
                        Button::new("ed-del-no")
                            .label("Batal")
                            .ghost()
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.confirm_delete = false;
                                cx.notify();
                            })),
                    ),
            );
        } else {
            let mut del = Button::new("ed-del")
                .label("Hapus dari daftar…")
                .ghost()
                .small()
                .disabled(busy || blocked.is_some())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm_delete = true;
                    cx.notify();
                }));
            if let Some(why) = blocked {
                del = del.tooltip(why);
            }
            col = col.child(h_flex().child(del));
        }
        col.into_any_element()
    }

    /// Satu pengaturan di bagian lanjutan: judul, penjelasan, lalu kontrolnya.
    fn item(title: &'static str, desc: impl Into<SharedString>, cx: &App) -> Div {
        v_flex()
            .gap_1()
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
            .child(note(desc, cx))
    }

    fn advanced_section(&self, p: &Profile, cx: &Context<Self>) -> AnyElement {
        let m = self.model.read(cx);
        let id = p.id;
        let busy = m.busy.is_some();
        let live_here = m.snap.status.active_profile == Some(id);
        let running_par = m.snap.is_running_parallel(id);
        let follows = m.settings().cli_follows_active_profile;
        let theme = cx.theme();

        // Server MCP
        let per_profile = p.mcp == McpPolicy::PerProfile;
        let mut mcp = Self::item(
            "Server MCP",
            if per_profile {
                "Akun ini punya daftar server sendiri. Hanya bagian mcpServers di claude_desktop_config.json yang ikut berganti."
            } else {
                "Memakai daftar server MCP yang sama dengan akun lain."
            },
            cx,
        )
        .child(
            Switch::new("adv-mcp")
                .checked(per_profile)
                .label("Daftar server sendiri")
                .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                    let policy = if *checked {
                        McpPolicy::PerProfile
                    } else {
                        McpPolicy::Shared
                    };
                    this.model
                        .update(cx, |m, cx| m.set_mcp_policy(id, policy, cx));
                })),
        );
        if per_profile && self.mcp_open {
            mcp = mcp.child(Textarea::new(&self.mcp_in).h(px(220.))).child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("adv-mcp-save")
                            .label("Simpan server")
                            .small()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let text = this.mcp_in.read(cx).value().to_string();
                                this.model.update(cx, |m, cx| m.save_mcp(id, text, cx));
                            })),
                    )
                    .child(
                        Button::new("adv-mcp-close")
                            .label("Tutup")
                            .ghost()
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mcp_open = false;
                                cx.notify();
                            })),
                    ),
            );
        } else if per_profile {
            mcp = mcp.child(
                h_flex().child(
                    Button::new("adv-mcp-edit")
                        .label("Ubah daftar server")
                        .small()
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.open_mcp(id, window, cx)),
                        ),
                ),
            );
        }

        // Claude Code di terminal
        let cli_desc = match &p.cli {
            CliLink::None => "Memakai login Claude Code bawaan (~/.claude).".to_string(),
            CliLink::ConfigDir { .. } => format!(
                "Punya folder Claude Code sendiri. Jalankan dengan: mca exec \"{}\" -- claude{}",
                p.name,
                if follows {
                    ". Terminal baru otomatis memakai akun yang terbuka."
                } else {
                    ""
                }
            ),
            CliLink::GlobalSwap => {
                "~/.claude ditukar saat pindah akun, asal tidak ada sesi Claude Code yang berjalan."
                    .to_string()
            }
        };
        let mut cli_btns = h_flex().gap_2().flex_wrap();
        cli_btns = cli_btns.child(
            Button::new("adv-cli-setup")
                .label(if matches!(p.cli, CliLink::ConfigDir { .. }) {
                    "Perbaiki folder"
                } else {
                    "Pakai folder sendiri"
                })
                .small()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.model.update(cx, |m, cx| m.cli_setup(id, cx))
                })),
        );
        if !matches!(p.cli, CliLink::None) {
            cli_btns = cli_btns.child(
                Button::new("adv-cli-unlink")
                    .label("Kembali ke ~/.claude")
                    .small()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.model.update(cx, |m, cx| m.cli_unlink(id, cx))
                    })),
            );
        }
        if !matches!(p.cli, CliLink::GlobalSwap) {
            cli_btns = cli_btns.child(
                Button::new("adv-cli-global")
                    .label("Tukar ~/.claude saat pindah")
                    .small()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.model.update(cx, |m, cx| m.cli_global_swap(id, cx))
                    })),
            );
        }
        let cli = Self::item("Claude Code di terminal", cli_desc, cx).child(cli_btns);

        // Folder data Claude
        let folder = if p.is_parallel() {
            Self::item(
                "Folder data",
                "Folder sendiri: Claude dibuka dengan folder akun ini, jadi login tidak pernah ditukar.",
                cx,
            )
            .child(
                h_flex().child(
                    Button::new("adv-to-swap")
                        .label("Pindahkan ke folder utama")
                        .small()
                        .disabled(busy || running_par)
                        .tooltip(if running_par {
                            "Tutup Claude akun ini dulu"
                        } else {
                            "Login dipindah ke penyimpanan tukar login"
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.model.update(cx, |m, cx| m.make_swap(id, cx))
                        })),
                ),
            )
        } else {
            Self::item(
                "Folder data",
                "Folder utama Claude, yang dibuka dari Start menu atau Dock. Bila ada beberapa akun di sini, login ditukar saat pindah.",
                cx,
            )
            .child(
                h_flex().child(
                    Button::new("adv-to-own")
                        .label("Pindahkan ke folder sendiri")
                        .small()
                        .disabled(busy || live_here)
                        .tooltip(if live_here {
                            "Akun ini sedang login di Claude utama. Buka akun lain dulu."
                        } else {
                            "Login dipindah ke folder Claude sendiri"
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.model.update(cx, |m, cx| m.make_parallel(id, cx))
                        })),
                ),
            )
        };

        // Ekspor
        let name = p.name.clone();
        let mut export = Self::item(
            "Ekspor ke file",
            "File .mcaprofile terenkripsi. Login di dalamnya hanya berlaku untuk pengguna yang sama di komputer ini.",
            cx,
        );
        if self.exporting {
            export = export
                .child(Input::new(&self.pass_in).small())
                .child(
                    Switch::new("adv-ex-vault")
                        .checked(self.include_vault)
                        .label("Sertakan login")
                        .on_click(cx.listener(|this, c: &bool, _, cx| {
                            this.include_vault = *c;
                            cx.notify();
                        })),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("adv-ex-go")
                                .label("Pilih lokasi dan simpan")
                                .small()
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.pick_export(id, name.clone(), window, cx)
                                })),
                        )
                        .child(
                            Button::new("adv-ex-cancel")
                                .label("Batal")
                                .ghost()
                                .small()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.exporting = false;
                                    cx.notify();
                                })),
                        ),
                );
        } else {
            export = export.child(
                h_flex().child(Button::new("adv-ex").label("Ekspor…").small().on_click(
                    cx.listener(|this, _, _, cx| {
                        this.exporting = true;
                        cx.notify();
                    }),
                )),
            );
        }

        v_flex()
            .gap_4()
            .pt_3()
            .border_t_1()
            .border_color(theme.border)
            .child(mcp)
            .child(cli)
            .child(folder)
            .child(export)
            .into_any_element()
    }

    fn onboarding(&self, cx: &Context<Self>) -> AnyElement {
        let m = self.model.read(cx);
        let s = &m.snap.status;
        let col = v_flex().px(px(EDGE)).py_6().gap_3().max_w(px(460.));
        let heading = |t: &'static str| div().text_lg().font_weight(FontWeight::SEMIBOLD).child(t);
        if !m.loaded {
            return col
                .child(muted("Mencari Claude Desktop…", cx))
                .into_any_element();
        }
        if s.install.is_none() {
            return col
                .child(heading("Claude Desktop belum terpasang"))
                .child(muted(
                    "Pasang Claude Desktop, login sekali, lalu buka aplikasi ini lagi.",
                    cx,
                ))
                .into_any_element();
        }
        match &s.live_uuid {
            Some(u) => col
                .child(heading("Simpan akun yang sedang login"))
                .child(muted(
                    format!(
                        "Claude Desktop sekarang login dengan akun {}. Beri nama supaya mudah dikenali. Akun ini tetap di folder Claude bawaan dan tidak diubah.",
                        u.short()
                    ),
                    cx,
                ))
                .child(
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().child(Input::new(&self.new_name_in)))
                        .child(
                            Button::new("onb-save")
                                .label("Simpan")
                                .primary()
                                .disabled(m.busy.is_some())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let name = this.take_new_name(window, cx);
                                    this.model
                                        .update(cx, |m, cx| m.adopt_live(name, None, cx));
                                })),
                        ),
                )
                .child(note(
                    "Setelah itu, Tambah akun membuka jendela Claude baru untuk akun berikutnya.",
                    cx,
                ))
                .into_any_element(),
            None => col
                .child(heading("Login dulu di Claude Desktop"))
                .child(muted(
                    "Buka Claude Desktop dan login dengan akun pertama. Akun itu muncul di sini dalam beberapa detik.",
                    cx,
                ))
                .into_any_element(),
        }
    }

    // ------------------------------------------------------------------ pengaturan

    fn group(title: &'static str) -> Div {
        v_flex().gap_2().child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
    }

    fn settings_view(&self, cx: &Context<Self>) -> AnyElement {
        let m = self.model.read(cx);
        let s = m.settings();
        let svc = m.svc();
        let busy = m.busy.is_some();
        let toggle =
            |id: &'static str, checked: bool, label: SharedString, f: fn(&mut Settings, bool)| {
                Switch::new(id)
                    .checked(checked)
                    .label(label)
                    .on_click(cx.listener(move |this, c: &bool, _, cx| {
                        let c = *c;
                        this.model
                            .update(cx, |m, cx| m.save_settings(|s| f(s, c), cx));
                    }))
            };

        let mode_ix = match s.new_account_mode {
            AccountMode::Launcher => 0,
            AccountMode::Swap => 1,
        };
        let relaunch_ix = match s.parallel.relaunch_after_update {
            RelaunchPolicy::Ask => 0,
            RelaunchPolicy::Auto => 1,
            RelaunchPolicy::Never => 2,
        };
        let claude = match &m.snap.status.install {
            Some(i) => format!(
                "Claude Desktop {}",
                i.version
                    .clone()
                    .unwrap_or_else(|| "(versi tidak diketahui)".into())
            ),
            None => "Claude Desktop tidak ditemukan".into(),
        };
        let root = svc.paths.root.clone();
        let root_text = root.display().to_string();
        let logs = svc.paths.logs_dir();
        let quick = hotkey_label(&s.hotkeys.quick_switcher);
        let slot = hotkey_label("ctrl-alt-1");

        let mut data = Self::group("Data")
            .child(muted(claude, cx))
            .child(note(format!("Data aplikasi ini: {root_text}"), cx))
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new("st-open")
                            .label("Buka folder")
                            .small()
                            .on_click(move |_, _, cx| cx.reveal_path(&root)),
                    )
                    .child(
                        Button::new("st-logs")
                            .label("Buka log")
                            .ghost()
                            .small()
                            .on_click(move |_, _, cx| cx.reveal_path(&logs)),
                    )
                    .child(
                        Button::new("st-doctor")
                            .label("Diagnostik")
                            .ghost()
                            .small()
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.model.update(cx, |m, cx| m.doctor(cx))
                            })),
                    )
                    .child(
                        Button::new("st-recover")
                            .label("Pulihkan pindah akun yang terputus")
                            .ghost()
                            .small()
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.model.update(cx, |m, cx| m.recover(cx))
                            })),
                    )
                    .child(
                        Button::new("st-import")
                            .label("Impor dari file…")
                            .ghost()
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.importing = !this.importing;
                                cx.notify();
                            })),
                    ),
            );
        if self.importing {
            data = data.child(
                v_flex()
                    .gap_2()
                    .pt_1()
                    .child(note(
                        "Impor tidak menyentuh data Claude yang sedang dipakai.",
                        cx,
                    ))
                    .child(Input::new(&self.pass_in).small())
                    .child(
                        Switch::new("st-im-replace")
                            .checked(self.import_replace)
                            .label("Ganti akun yang sama bila sudah ada")
                            .on_click(cx.listener(|this, c: &bool, _, cx| {
                                this.import_replace = *c;
                                cx.notify();
                            })),
                    )
                    .child(
                        h_flex().child(
                            Button::new("st-im-go")
                                .label("Pilih file dan impor")
                                .small()
                                .disabled(busy)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.pick_import(window, cx)),
                                ),
                        ),
                    ),
            );
        }
        data = data.child(note(
            "Aplikasi tidak resmi, tidak berafiliasi dengan Anthropic. Hanya mengelola file lokal milik Anda dan tidak terhubung ke jaringan.",
            cx,
        ));

        v_flex()
            .px(px(EDGE))
            .py_4()
            .gap_6()
            .child(
                Self::group("Membuka akun")
                    .child(toggle(
                        "st-one",
                        s.parallel.one_at_a_time,
                        "Tutup Claude akun lain saat membuka akun".into(),
                        |s, v| s.parallel.one_at_a_time = v,
                    ))
                    .child(note(
                        "Matikan untuk menjalankan beberapa akun bersamaan. Cowork hanya bisa di satu Claude.",
                        cx,
                    )),
            )
            .child(
                Self::group("Akun baru disimpan di")
                    .child(
                        RadioGroup::vertical("st-mode")
                            .child("Folder sendiri (disarankan)")
                            .child("Folder utama Claude, login ditukar saat pindah")
                            .selected_index(Some(mode_ix))
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                let v = if *ix == 0 {
                                    AccountMode::Launcher
                                } else {
                                    AccountMode::Swap
                                };
                                this.model
                                    .update(cx, |m, cx| m.save_settings(|s| s.new_account_mode = v, cx));
                            })),
                    )
                    .child(note(
                        "Folder sendiri tidak bergantung pada format login Claude, jadi tetap jalan setelah Claude ter-update.",
                        cx,
                    )),
            )
            .child(
                Self::group("Setelah Claude ter-update")
                    .child(note(
                        "Update menutup semua jendela Claude dan hanya membuka yang utama.",
                        cx,
                    ))
                    .child(
                        RadioGroup::vertical("st-relaunch")
                            .child("Tanya dulu")
                            .child("Buka lagi akun yang tadi terbuka")
                            .child("Biarkan tertutup")
                            .selected_index(Some(relaunch_ix))
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                let v = match *ix {
                                    0 => RelaunchPolicy::Ask,
                                    1 => RelaunchPolicy::Auto,
                                    _ => RelaunchPolicy::Never,
                                };
                                this.model.update(cx, |m, cx| {
                                    m.save_settings(|s| s.parallel.relaunch_after_update = v, cx)
                                });
                            })),
                    ),
            )
            .child(
                Self::group("Pintasan")
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(Kbd::label(quick))
                            .child(muted("membuka pemilih cepat", cx)),
                    )
                    .child(toggle(
                        "st-slots",
                        s.hotkeys.profile_slots,
                        format!("{slot} sampai 9 langsung membuka akun sesuai urutan").into(),
                        |s, v| s.hotkeys.profile_slots = v,
                    ))
                    .child(toggle(
                        "st-autostart",
                        s.autostart,
                        "Jalankan di tray saat masuk ke komputer".into(),
                        |s, v| s.autostart = v,
                    )),
            )
            .child(
                Self::group("Claude Code").child(toggle(
                    "st-cli",
                    s.cli_follows_active_profile,
                    "Terminal baru memakai Claude Code akun yang terbuka".into(),
                    |s, v| s.cli_follows_active_profile = v,
                )),
            )
            .child(
                Self::group("Tukar login di folder utama")
                    .child(note(
                        "Hanya dipakai bila ada lebih dari satu akun di folder utama.",
                        cx,
                    ))
                    .child(toggle(
                        "st-launch",
                        s.launch_after_switch,
                        "Buka Claude setelah menukar login".into(),
                        |s, v| s.launch_after_switch = v,
                    ))
                    .child(toggle(
                        "st-untested",
                        s.allow_untested_version,
                        "Izinkan di versi Claude yang belum diuji (berisiko)".into(),
                        |s, v| s.allow_untested_version = v,
                    )),
            )
            .child(data)
            .into_any_element()
    }

    fn doctor_view(&self, text: SharedString, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        v_flex()
            .px(px(EDGE))
            .py_4()
            .gap_3()
            .child(note(
                "Aman dibagikan saat melapor masalah: tidak berisi token, cookie, atau email.",
                cx,
            ))
            .child(
                div()
                    .p_3()
                    .rounded(px(6.))
                    .bg(theme.muted)
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .whitespace_normal()
                    .children(
                        text.lines()
                            .map(|l| div().child(SharedString::from(l.to_string()))),
                    ),
            )
            .into_any_element()
    }
}

/// `"A"`, `"A" dan "B"`, `"A", "B", dan "C"`.
fn join_names(names: &[String]) -> String {
    let q: Vec<String> = names.iter().map(|n| format!("\"{n}\"")).collect();
    match q.as_slice() {
        [] => "akun lain".into(),
        [a] => a.clone(),
        [a, b] => format!("{a} dan {b}"),
        [rest @ .., last] => format!("{}, dan {last}", rest.join(", ")),
    }
}

impl Render for MainView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let toolbar = self.toolbar(cx);
        let view = self.view.clone();
        let notices = if view == View::List {
            self.notices(cx)
        } else {
            vec![]
        };
        let body = match view {
            View::List => self.list(cx),
            View::Settings => self.settings_view(cx),
            View::Doctor(t) => self.doctor_view(t, cx),
        };
        let footer = (self.view == View::List).then(|| self.footer(cx));
        let theme = cx.theme();
        v_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(toolbar)
            .children(notices)
            .child(
                div()
                    .id("body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .children(footer)
    }
}
