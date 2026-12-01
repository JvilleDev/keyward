use gpui::{
    AppContext, Context, Div, Entity, Focusable, FontWeight, SharedString, Window, div, prelude::*,
    px, rgb, svg,
};

use crate::{
    icons,
    identities::PasswordUpdate,
    motion::{Activate, MotionFrame, Palette, Rise},
    text_field::TextField,
    ui::{Button, button},
    workspace::{View, Workspace, valid_username},
};

const LINE: u32 = 0xdce0e5;
const MUTED: u32 = 0x626772;

pub(crate) struct IdentityEditor {
    id: Option<i64>,
    name: Entity<TextField>,
    username: Entity<TextField>,
    password: Entity<TextField>,
}

impl Workspace {
    pub(crate) fn open_identity_editor(
        &mut self,
        id: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving || (self.view != View::Identities && self.editor.is_none()) {
            return;
        }
        let identity = id.and_then(|id| self.identity(id)).cloned();
        if id.is_some() && identity.is_none() {
            return;
        }
        let name = identity
            .as_ref()
            .map_or_else(String::new, |identity| identity.name.clone());
        let username = identity.map_or_else(String::new, |identity| identity.username);
        let editor = IdentityEditor {
            id,
            name: cx.new(|cx| TextField::new(name, "p. ej. Debian", cx)),
            username: cx.new(|cx| TextField::new(username, "p. ej. debian", cx)),
            password: cx.new(|cx| TextField::secret("Contraseña SSH", cx)),
        };
        editor.name.read(cx).focus_handle(cx).focus(window);
        self.identity_editor = Some(editor);
        self.error = None;
        self.message = None;
        cx.notify();
    }

    pub(crate) fn save_identity(&mut self, cx: &mut Context<Self>) {
        self.save_identity_from(false, cx);
    }

    fn save_identity_from(&mut self, import_keychain: bool, cx: &mut Context<Self>) {
        let Some(editor) = &self.identity_editor else {
            return;
        };
        if self.saving {
            return;
        }
        let name = editor.name.read(cx).value().trim().to_owned();
        let username = editor.username.read(cx).value().trim().to_owned();
        let has_password = !editor.password.read(cx).value().is_empty();
        let problem = if name.is_empty() {
            Some("Escribe un nombre para la identidad.")
        } else if !valid_username(&username) {
            Some("Escribe un usuario de SSH válido.")
        } else if !import_keychain && !has_password && !self.has_local_password(editor) {
            Some("Escribe la contraseña SSH.")
        } else {
            None
        };
        if let Some(problem) = problem {
            self.error = Some(problem.into());
            cx.notify();
            return;
        }
        let password = (!import_keychain && has_password)
            .then(|| editor.password.update(cx, TextField::take_secret));
        let id = editor.id;
        self.saving = true;
        self.error = None;
        cx.notify();
        let store = self.store.clone();
        let task = cx.background_executor().spawn(async move {
            let update = match password.as_ref() {
                Some(value) => PasswordUpdate::Entered(value.as_str()),
                None if import_keychain => PasswordUpdate::ImportKeychain,
                None => PasswordUpdate::Keep,
            };
            store
                .lock()
                .map_err(|_| "No se pudo acceder a la base local.".to_string())?
                .save_identity(id, name, username, update)
        });
        cx.spawn(async move |workspace, cx| {
            let result = task.await;
            let _ = workspace.update(cx, |this, cx| {
                this.saving = false;
                match result {
                    Ok(identity) => {
                        let id = identity.id;
                        this.identity_editor = None;
                        this.identities.retain(|item| item.id != id);
                        this.identities.push(identity);
                        this.identities.sort_by(|a, b| {
                            a.name
                                .to_ascii_lowercase()
                                .cmp(&b.name.to_ascii_lowercase())
                        });
                        if let Some(editor) = &mut this.editor {
                            editor.identity = Some(id);
                        } else {
                            this.message = Some("Identidad guardada".into());
                        }
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn has_local_password(&self, editor: &IdentityEditor) -> bool {
        editor
            .id
            .and_then(|id| self.identity(id))
            .is_some_and(|identity| identity.password_local)
    }

    pub(crate) fn render_identities(
        &self,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        if let Some(editor) = &self.identity_editor {
            let key = format!("identity-form-{:?}", editor.id);
            let shown = motion.enter(SharedString::from(key), window, cx);
            return div().flex_1().min_h_0().child(
                div()
                    .id("identity-form-scroll")
                    .h_full()
                    .overflow_y_scroll()
                    .child(
                        self.render_identity_editor(motion, window, cx)
                            .rise(shown)
                            .max_w(px(420.)),
                    ),
            );
        }

        let mut list = div().flex().flex_col().gap_2();
        for (position, identity) in self.identities.iter().enumerate() {
            let id = identity.id;
            let shown = motion.enter_nth(("identity-in", id as u64), position, window, cx);
            list = list.child(
                motion
                    .surface(
                        ("identity-row", id as u64),
                        Palette::new(0xf5f6f8, 0xe9ecf1, 0xdfe4ec),
                        true,
                        window,
                        cx,
                    )
                    .rise(shown)
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(LINE))
                    .cursor_pointer()
                    .child(svg().path(icons::KEY).size(px(18.)).text_color(rgb(MUTED)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(identity.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(MUTED))
                                    .truncate()
                                    .child(identity.username.clone()),
                            ),
                    )
                    .child(div().text_xs().text_color(rgb(MUTED)).child(
                        if identity.password_local {
                            "Editar"
                        } else {
                            "Contraseña pendiente"
                        },
                    ))
                    .on_activate(cx.listener(move |this, _, window, cx| {
                        this.open_identity_editor(Some(id), window, cx)
                    })),
            );
        }
        if self.identities.is_empty() {
            let shown = motion.enter("identities-empty", window, cx);
            list =
                list.child(
                    div()
                        .rise(shown)
                        .p_6()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(LINE))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Aún no hay identidades"),
                        )
                        .child(div().mt_1().text_color(rgb(MUTED)).child(
                            "Guarda un usuario y una contraseña para usarlos en varios hosts.",
                        )),
                );
        }
        div().flex_1().min_h_0().child(
            div()
                .id("identities-list")
                .h_full()
                .overflow_y_scroll()
                .child(list),
        )
    }

    pub(crate) fn render_identity_editor(
        &self,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(editor) = &self.identity_editor else {
            return div();
        };
        let local = self.has_local_password(editor);
        let legacy = editor.id.is_some() && !local;
        let mut panel = div().flex().flex_col().gap_3().p_5().child(
            div()
                .text_xl()
                .font_weight(FontWeight::SEMIBOLD)
                .child(if editor.id.is_some() {
                    "Editar identidad"
                } else {
                    "Nueva identidad"
                }),
        );
        for (label, input) in [
            ("Nombre", &editor.name),
            ("Usuario de SSH", &editor.username),
            ("Contraseña", &editor.password),
        ] {
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(label))
                    .child(input.clone()),
            );
        }
        panel
            .child(div().text_xs().text_color(rgb(MUTED)).child(if local {
                "Deja la contraseña en blanco para conservar la guardada."
            } else if legacy {
                "Escribe la contraseña o impórtala del Llavero."
            } else {
                "Keyward cifra la contraseña y la guarda en su bóveda local."
            }))
            .when(legacy, |panel| {
                panel.child(
                    button(
                        "import-keychain-identity",
                        "Importar del Llavero…",
                        Button::Secondary,
                        !self.saving,
                        motion,
                        window,
                        cx,
                    )
                    .on_activate(cx.listener(|this, _, _, cx| this.save_identity_from(true, cx))),
                )
            })
            .when_some(self.error.clone(), |panel, error| {
                panel.child(div().text_xs().text_color(rgb(0xa63136)).child(error))
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        button(
                            "cancel-identity",
                            "Cancelar",
                            Button::Secondary,
                            !self.saving,
                            motion,
                            window,
                            cx,
                        )
                        .on_activate(cx.listener(|this, _, _, cx| this.cancel_editor(cx))),
                    )
                    .child(
                        button(
                            "save-identity",
                            if self.saving {
                                "Guardando…"
                            } else {
                                "Guardar"
                            },
                            Button::Primary,
                            !self.saving,
                            motion,
                            window,
                            cx,
                        )
                        .on_activate(cx.listener(|this, _, _, cx| this.save_identity(cx))),
                    ),
            )
    }
}
