//! Reusable SSH identities: their list and the form in the side panel.
use gpui::{
    AppContext, Context, Div, Entity, Focusable, FontWeight, Window, div, prelude::*, px, rgb,
};

use crate::{
    hosts::{Host, HostAuth},
    icons,
    identities::{Identity, PasswordUpdate},
    motion::{Activate, MotionFrame, Palette, Rise},
    text_field::TextField,
    theme::*,
    ui::{Panel, SIDEBAR_WIDTH, column, page_header, row_palette, table, table_header},
    widgets::*,
    workspace::{Change, Field, View, Workspace, valid_username},
};

pub(crate) struct IdentityEditor {
    pub(crate) id: Option<i64>,
    name: Entity<TextField>,
    username: Entity<TextField>,
    password: Entity<TextField>,
    confirm_delete: bool,
}

/// Whether the password is ready to use.
fn password_badge(saved: bool) -> Div {
    div().flex().child(if saved {
        badge("Guardada", Tone::Ok, Some(icons::LOCK))
    } else {
        badge("Pendiente", Tone::Warn, Some(icons::ALERT))
    })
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
        let password_hint = if identity.as_ref().is_some_and(|saved| saved.password_local) {
            "Sin cambios"
        } else if identity.is_some() {
            "O escribe una contraseña nueva"
        } else {
            "Contraseña SSH"
        };
        let name = identity
            .as_ref()
            .map_or_else(String::new, |identity| identity.name.clone());
        let username = identity.map_or_else(String::new, |identity| identity.username);
        let editor = IdentityEditor {
            id,
            name: cx.new(|cx| TextField::new(name, "p. ej. Deploy", cx)),
            username: cx.new(|cx| {
                let mut field = TextField::new(username, "p. ej. deploy", cx);
                field.monospaced = true;
                field
            }),
            password: cx.new(|cx| TextField::secret(password_hint, cx)),
            confirm_delete: false,
        };
        editor.name.read(cx).focus_handle(cx).focus(window);
        self.identity_editor = Some(editor);
        self.error = None;
        self.toast = None;
        self.alert = None;
        cx.notify();
    }

    pub(crate) fn save_identity(&mut self, cx: &mut Context<Self>) {
        self.save_identity_from(false, cx);
    }

    fn confirm_identity_delete(&mut self, confirm: bool, cx: &mut Context<Self>) {
        if !self.saving
            && let Some(editor) = &mut self.identity_editor
        {
            editor.confirm_delete = confirm;
            self.error = None;
            cx.notify();
        }
    }

    fn delete_identity(&mut self, cx: &mut Context<Self>) {
        if !self.saving
            && let Some(editor) = &self.identity_editor
            && editor.confirm_delete
            && let Some(id) = editor.id
        {
            self.apply_change(Change::DeleteIdentity(id), cx);
        }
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
            Some((Field::IdentityName, "Escribe un nombre para la identidad."))
        } else if !valid_username(&username) {
            Some((Field::IdentityUser, "Escribe un usuario de SSH válido."))
        } else if !import_keychain && !has_password && !self.has_local_password(editor) {
            Some((Field::Password, "Escribe la contraseña SSH."))
        } else {
            None
        };
        if let Some((field, message)) = problem {
            self.reject(field, message, cx);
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
                        let name = identity.name.clone();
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
                            this.announce(format!("Identidad «{name}» guardada"), cx);
                        }
                    }
                    Err(error) => this.error = Some(error.into()),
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

    /// The hosts that log in with this identity.
    pub(crate) fn identity_hosts(&self, id: i64) -> impl Iterator<Item = &Host> {
        self.hosts.iter().filter(
            move |host| matches!(host.auth, Some(HostAuth::Identity(identity)) if identity == id),
        )
    }

    pub(crate) fn render_identities(
        &mut self,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let enabled = !self.saving;
        let panel = if self.identity_editor.is_some() {
            320.
        } else {
            0.
        };
        let available = f32::from(window.viewport_size().width) - SIDEBAR_WIDTH - panel - 48.;
        let main = div().flex_1().min_w_0().min_h_0().flex().flex_col();
        let create = |id: &'static str, label: &'static str| {
            button(id, label, Kind::Primary)
                .icon(icons::PLUS)
                .enabled(enabled)
        };
        if self.identities.is_empty() {
            let shown = motion.enter("identities-empty", window, cx);
            let action = create("empty-new-identity", "Crear identidad").run(
                motion,
                window,
                cx,
                |this, window, cx| this.open_identity_editor(None, window, cx),
            );
            return main
                .child(page_header("Identidades", None, None, None, div()))
                .child(
                    empty(
                        icons::KEY,
                        "Sin identidades",
                        "Una identidad guarda un usuario de SSH y su contraseña, cifrada en este Mac. Asígnala a tantos hosts como quieras.",
                        action,
                    )
                    .rise(shown),
                );
        }
        let action = div().child(create("new-identity", "Nueva identidad").run(
            motion,
            window,
            cx,
            |this, window, cx| this.open_identity_editor(None, window, cx),
        ));
        let show_hosts = available >= 420.;
        let mut list = table().child(
            table_header()
                .child(div().flex_1().child("Identidad"))
                .when(show_hosts, |row| row.child(column(96.).child("Hosts")))
                .child(column(104.).child("Contraseña")),
        );
        for (position, identity) in self.identities.clone().into_iter().enumerate() {
            if position > 0 {
                list = list.child(divider());
            }
            list = list.child(
                self.render_identity_row(&identity, position, show_hosts, motion, window, cx),
            );
        }
        main.child(page_header(
            "Identidades",
            Some(self.identities.len()),
            Some("Usuarios de SSH con su contraseña, cifrada en este Mac."),
            None,
            action,
        ))
        .child(
            div()
                .id("identities-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .px_6()
                .pb_5()
                .child(list),
        )
    }

    fn render_identity_row(
        &self,
        identity: &Identity,
        position: usize,
        show_hosts: bool,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = identity.id;
        let selected = self
            .identity_editor
            .as_ref()
            .is_some_and(|editor| editor.id == Some(id));
        let (palette, fill) = row_palette(selected);
        let shown = motion.enter_nth(("identity-in", id as u64), position, window, cx);
        let uses = self.identity_hosts(id).count();
        motion
            .surface(("identity-row", id as u64), palette, true, window, cx)
            .rise(shown)
            .h(px(48.))
            .px_3()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_3()
            .border_1()
            .border_color(rgb(fill))
            .cursor_pointer()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(tile(icons::KEY, IDENTITY, 28.))
                    .child(
                        div()
                            .min_w_0()
                            .child(
                                text(identity.name.clone())
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                mono(identity.username.clone())
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(rgb(if selected { INK2 } else { INK3 })),
                            ),
                    ),
            )
            .when(show_hosts, |row| {
                row.child(
                    column(96.).child(
                        text(match uses {
                            0 => "Ninguno".to_owned(),
                            count => host_count(count),
                        })
                        .text_size(px(12.5))
                        .text_color(rgb(if uses == 0 {
                            INK3
                        } else {
                            INK2
                        })),
                    ),
                )
            })
            .child(column(104.).child(password_badge(identity.password_local)))
            .on_activate(cx.listener(move |this, _, window, cx| {
                this.open_identity_editor(Some(id), window, cx)
            }))
    }

    /// The hosts that use an identity, each a way to get to it.
    fn render_identity_usage(
        &self,
        id: i64,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let hosts: Vec<Host> = self.identity_hosts(id).cloned().collect();
        let title = if hosts.is_empty() {
            "Se usa en".to_owned()
        } else {
            format!("Se usa en · {}", hosts.len())
        };
        let mut usage = div().flex().flex_col().gap_1().child(section(title));
        if hosts.is_empty() {
            return usage.child(paragraph("Ningún host la usa todavía."));
        }
        for host in hosts {
            let host_id = host.id;
            usage = usage.child(
                motion
                    .surface(
                        ("identity-host", host_id as u64),
                        Palette::new(SURFACE, HOVER, PRESSED),
                        !self.saving,
                        window,
                        cx,
                    )
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px_2()
                    .py(px(6.))
                    .mx(px(-8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(SURFACE))
                    .cursor_pointer()
                    .child(host_tile(host.os.as_deref(), 24.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                text(host.name.clone())
                                    .truncate()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                mono(host.hostname.clone())
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(rgb(INK3)),
                            ),
                    )
                    .child(text("Ver host").text_size(px(12.)).text_color(rgb(ACCENT)))
                    .child(glyph(icons::CHEVRON_RIGHT, 13., ACCENT))
                    .on_activate(cx.listener(move |this, _, _, cx| {
                        if !this.saving {
                            this.identity_editor = None;
                            this.reveal_host(host_id, cx);
                        }
                    })),
            );
        }
        usage
    }

    /// The identity form, opened from Identities or from the host editor.
    pub(crate) fn identity_panel(
        &mut self,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Panel> {
        let editor = self.identity_editor.as_ref()?;
        let (id, confirming) = (editor.id, editor.confirm_delete);
        let (name, username, password) = (
            editor.name.clone(),
            editor.username.clone(),
            editor.password.clone(),
        );
        let local = self.has_local_password(editor);
        let saved = id.and_then(|id| self.identity(id)).cloned();
        let legacy = saved.is_some() && !local;
        let enabled = !self.saving;
        // Set while the form sits on top of a host being edited.
        let host = self.editor.as_ref().map(|editor| {
            let typed = editor.name.read(cx).value().trim().to_owned();
            let os = editor
                .id
                .and_then(|id| self.hosts.iter().find(|host| host.id == id))
                .and_then(|host| host.os.clone());
            (editor.id.is_some(), typed, os)
        });
        let mut body = div();
        if let Some((_, host_name, os)) = &host {
            let target = if host_name.is_empty() {
                "este host"
            } else {
                host_name
            };
            body = body.child(note(
                host_tile(os.as_deref(), 26.),
                format!("Al crearla quedará asignada a {target}. Los demás cambios del host se conservan."),
            ));
        }
        if legacy {
            let import = button(
                "import-keychain-identity",
                "Importar del Llavero…",
                Kind::Secondary,
            )
            .icon(icons::IMPORT)
            .small()
            .enabled(enabled)
            .run(motion, window, cx, |this, _, cx| {
                this.save_identity_from(true, cx)
            });
            body = body.child(banner_with(
                Tone::Warn,
                "Contraseña pendiente",
                Some(
                    "Viene de una versión anterior y su contraseña sigue en el Llavero de macOS. Impórtala una vez o escribe una nueva."
                        .into(),
                ),
                Some(div().child(import).child(hint("macOS puede pedirte permiso."))),
            ));
        }
        body = body
            .child(
                self.text_input(
                    "Nombre",
                    false,
                    &name,
                    Field::IdentityName,
                    saved
                        .is_none()
                        .then_some("Así la reconocerás al asignarla."),
                    cx,
                ),
            )
            .child(self.text_input(
                "Usuario de SSH",
                false,
                &username,
                Field::IdentityUser,
                None,
                cx,
            ))
            .child(self.text_input(
                "Contraseña",
                false,
                &password,
                Field::Password,
                if local {
                    Some("Déjala vacía para conservar la guardada.")
                } else if legacy {
                    None
                } else {
                    Some("Se cifra antes de guardarse.")
                },
                cx,
            ));
        if let Some(identity) = &saved {
            let usage = self.render_identity_usage(identity.id, motion, window, cx);
            body = body.child(usage);
            let uses = self.identity_hosts(identity.id).count();
            if confirming {
                let (question, consequence) = if identity.password_local {
                    (
                        format!("¿Eliminar «{}» y su contraseña?", identity.name),
                        "La contraseña se borra de la bóveda local. No se puede deshacer.",
                    )
                } else {
                    (
                        format!("¿Eliminar «{}»?", identity.name),
                        "No se puede deshacer.",
                    )
                };
                let shown = motion.enter("identity-delete-confirmation", window, cx);
                body = body.child(
                    confirmation(
                        question,
                        consequence,
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                button("keep-identity", "Conservar", Kind::Secondary)
                                    .enabled(enabled)
                                    .run(motion, window, cx, |this, _, cx| {
                                        this.confirm_identity_delete(false, cx)
                                    }),
                            )
                            .child(
                                button(
                                    "confirm-identity-delete",
                                    "Eliminar identidad",
                                    Kind::Danger,
                                )
                                .icon(icons::TRASH)
                                .working(self.saving)
                                .run(
                                    motion,
                                    window,
                                    cx,
                                    |this, _, cx| this.delete_identity(cx),
                                ),
                            ),
                    )
                    .rise(shown),
                );
                if let Some(error) = self.form_error() {
                    body = body.child(banner(Tone::Danger, error, None));
                }
            } else {
                let delete = button("delete-identity", "Eliminar identidad…", Kind::DangerGhost)
                    .icon(icons::TRASH)
                    .small()
                    .enabled(enabled && uses == 0)
                    .run(motion, window, cx, |this, _, cx| {
                        this.confirm_identity_delete(true, cx)
                    });
                body = body.child(divider()).child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(div().flex().child(delete))
                        .when(uses > 0, |column| {
                            column.child(paragraph(format!(
                                "No se puede eliminar mientras la usen {}. Cambia antes su acceso.",
                                host_count(uses)
                            )))
                        }),
                );
            }
        } else {
            body = body.child(
                div()
                    .flex()
                    .gap_2()
                    .child(glyph(icons::LOCK, 14., INK3))
                    .child(
                        paragraph(
                            "Keyward cifra la contraseña en su bóveda local. No sale de este Mac.",
                        )
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.)),
                    ),
            );
        }

        let save = if self.saving {
            "Guardando…"
        } else if saved.is_some() {
            "Guardar cambios"
        } else if host.is_some() {
            "Crear y asignar"
        } else {
            "Crear identidad"
        };
        let footer = (!confirming).then(|| {
            self.form_footer(
                div()
                    .child(
                        button(
                            "cancel-identity",
                            if host.is_some() { "Volver" } else { "Cancelar" },
                            Kind::Secondary,
                        )
                        .enabled(enabled)
                        .run(motion, window, cx, |this, _, cx| this.cancel_editor(cx)),
                    )
                    .child(
                        button("save-identity", save, Kind::Primary)
                            .shortcut("⌘S")
                            .working(self.saving)
                            .run(motion, window, cx, |this, _, cx| this.save_identity(cx)),
                    ),
            )
        });
        Some(Panel {
            key: format!("panel-identity-{id:?}"),
            title: if saved.is_some() {
                "Editar identidad".into()
            } else {
                "Nueva identidad".into()
            },
            back: host.map(|(existing, name, _)| {
                if existing {
                    format!("Editar {name}").into()
                } else {
                    "Nuevo host".into()
                }
            }),
            closable: enabled,
            body,
            footer,
        })
    }
}
