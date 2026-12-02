//! The form that creates, edits or completes a host, in the side panel.
use gpui::{Context, Div, Entity, FontWeight, SharedString, Window, div, prelude::*, px, rgb};

use crate::{
    icons,
    motion::{Activate, MotionFrame, Palette, Rise},
    text_field::TextField,
    theme::*,
    ui::{Panel, home_path},
    widgets::*,
    workspace::{Field, HostMethod, Workspace},
};

/// Outlines a field when the form error is about it.
pub(crate) fn mark(input: &Entity<TextField>, invalid: bool, cx: &mut Context<Workspace>) {
    input.update(cx, |field, _| field.invalid = invalid);
}

impl Workspace {
    /// A labelled text field that shows the error about it.
    pub(crate) fn text_input(
        &self,
        title: &'static str,
        optional: bool,
        input: &Entity<TextField>,
        concerns: Field,
        help: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> Div {
        let error = self.error_for(concerns);
        mark(input, error.is_some(), cx);
        field(title, optional, input.clone(), help, error)
    }

    /// Error banner and buttons at the foot of a form.
    pub(crate) fn form_footer(&self, buttons: Div) -> Div {
        div()
            .when_some(self.form_error(), |footer, error| {
                footer.child(banner(Tone::Danger, error, None))
            })
            .child(buttons.flex().items_center().justify_end().gap_2())
    }

    pub(crate) fn host_panel(
        &mut self,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Panel> {
        let editor = self.editor.as_ref()?;
        let (id, configuring) = (editor.id, editor.configuring);
        let enabled = !self.saving;
        let title = if configuring {
            "Configurar acceso"
        } else if id.is_some() {
            "Editar host"
        } else {
            "Nuevo host"
        };
        let name = editor.name.clone();
        let hostname = editor.hostname.clone();
        let port = editor.port.clone();
        let mut body = div();
        if configuring {
            let os = self
                .selected_host()
                .and_then(|host| host.os.as_deref().map(str::to_owned));
            let address = format!("{}:{}", hostname.read(cx).value(), port.read(cx).value());
            body = body
                .child(banner(
                    Tone::Warn,
                    "Elige cómo acceder",
                    Some(
                        "Este host se guardó con una versión anterior y todavía no tiene método de acceso."
                            .into(),
                    ),
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .px_3()
                        .py(px(10.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(LINE))
                        .child(host_tile(os.as_deref(), 32.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    text(name.read(cx).value().to_owned())
                                        .truncate()
                                        .font_weight(FontWeight::SEMIBOLD),
                                )
                                .child(
                                    mono(address)
                                        .truncate()
                                        .text_size(px(11.5))
                                        .text_color(rgb(INK3)),
                                ),
                        )
                        .child(
                            button("edit-details", "Editar datos", Kind::Link)
                                .small()
                                .enabled(enabled)
                                .run(motion, window, cx, |this, _, cx| {
                                    if let Some(editor) = &mut this.editor {
                                        editor.configuring = false;
                                        cx.notify();
                                    }
                                }),
                        ),
                );
        } else {
            let address = self
                .text_input("Dirección", false, &hostname, Field::Address, None, cx)
                .flex_1()
                .min_w_0();
            let port = self
                .text_input("Puerto", false, &port, Field::Port, None, cx)
                .w(px(76.));
            body = body
                .child(self.text_input(
                    "Nombre",
                    false,
                    &name,
                    Field::Name,
                    Some("Así aparecerá en la lista y en las pestañas."),
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(10.))
                        .child(address)
                        .child(port),
                )
                .child(self.render_group_choices(motion, window, cx));
        }
        body = body.child(self.render_host_access(motion, window, cx));

        let save = if self.saving {
            "Guardando…"
        } else if configuring {
            "Guardar y conectar"
        } else if id.is_some() {
            "Guardar cambios"
        } else {
            "Guardar host"
        };
        let mut save = button("save-host", save, Kind::Primary).working(self.saving);
        save = if configuring {
            save.icon(icons::TERMINAL)
        } else {
            save.shortcut("⌘S")
        };
        let footer = self.form_footer(
            div()
                .child(
                    button("cancel-editor", "Cancelar", Kind::Secondary)
                        .enabled(enabled)
                        .run(motion, window, cx, |this, _, cx| this.cancel_editor(cx)),
                )
                .child(save.run(motion, window, cx, |this, _, cx| this.save_host(cx))),
        );
        Some(Panel {
            key: format!("panel-editor-{id:?}-{configuring}"),
            title: title.into(),
            back: None,
            closable: enabled,
            body,
            footer: Some(footer),
        })
    }

    /// Agent, identity or key, and what each one asks for.
    fn render_host_access(
        &mut self,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(editor) = &self.editor else {
            return div();
        };
        let method = editor.method;
        let username = editor.username.clone();
        let identity = editor.identity;
        let key = editor.key.clone();
        let enabled = !self.saving;

        let mut methods = div()
            .flex()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(7.))
            .bg(rgb(PRESSED));
        for (id, label, choice) in [
            ("host-auth-agent", "Agente", HostMethod::Agent),
            ("host-auth-identity", "Identidad", HostMethod::Identity),
            ("host-auth-key", "Clave", HostMethod::Key),
        ] {
            let active = method == choice;
            let fill = if active { SURFACE } else { PRESSED };
            methods = methods.child(
                motion
                    .surface(
                        id,
                        Palette::new(fill, if active { SURFACE } else { 0xdfe3ea }, 0xd6dbe4),
                        enabled,
                        window,
                        cx,
                    )
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(26.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(rgb(if active { LINE } else { fill }))
                    .text_size(px(12.5))
                    .text_color(rgb(if active { INK } else { INK2 }))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .cursor_pointer()
                    .child(label)
                    .on_activate(
                        cx.listener(move |this, _, _, cx| this.set_host_method(choice, cx)),
                    ),
            );
        }

        let panel = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(section("Acceso"))
            .child(methods);
        let shown = motion.enter(("host-auth-body", method as u64), window, cx);
        let fields = div().rise(shown).flex().flex_col().gap_3();
        let fields = match method {
            HostMethod::Agent => fields.child(self.text_input(
                "Usuario",
                true,
                &username,
                Field::User,
                Some("Usa las claves cargadas en tu agente SSH (SSH_AUTH_SOCK)."),
                cx,
            )),
            HostMethod::Identity => {
                self.render_identity_choices(fields, identity, motion, window, cx)
            }
            HostMethod::Key => {
                let error = self.error_for(Field::Key);
                let invalid = error.is_some();
                let chosen = key.is_some();
                let path: SharedString = key.as_deref().map_or_else(
                    || "Ningún archivo elegido".into(),
                    |path| home_path(path).into(),
                );
                let picker = div()
                    .h(px(34.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .pl(px(10.))
                    .pr_1()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(if invalid { DANGER } else { LINE_STRONG }))
                    .bg(rgb(SURFACE))
                    .when(invalid, |picker| picker.shadow(halo(DANGER)))
                    .child(glyph(icons::FILE_KEY, 15., INK3))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .when(chosen, |name| name.font_family(MONO))
                            .text_color(rgb(if chosen { INK } else { INK3 }))
                            .child(path),
                    )
                    .child(
                        button(
                            "host-choose-key",
                            if chosen { "Cambiar…" } else { "Elegir…" },
                            Kind::Secondary,
                        )
                        .small()
                        .enabled(enabled)
                        .run(motion, window, cx, |this, _, cx| this.choose_host_key(cx)),
                    );
                fields
                    .child(self.text_input("Usuario", true, &username, Field::User, None, cx))
                    .child(field(
                        "Clave privada",
                        false,
                        picker,
                        None,
                        error,
                    ))
                    .child(hint(
                        "Si está cifrada, Keyward pedirá la frase de paso al conectar. No se guarda.",
                    ))
            }
        };
        panel.child(fields)
    }

    /// The identities as radio rows, or an invitation to create the first one.
    fn render_identity_choices(
        &mut self,
        mut fields: Div,
        selected: Option<i64>,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let enabled = !self.saving;
        let create = |label: &'static str, kind: Kind| {
            button("inline-new-identity", label, kind)
                .icon(icons::PLUS)
                .small()
                .enabled(enabled)
        };
        if self.identities.is_empty() {
            return fields.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .p_3()
                    .rounded(px(8.))
                    .border_1()
                    .border_dashed()
                    .border_color(rgb(LINE_STRONG))
                    .child(paragraph(
                        "Aún no tienes identidades. Una identidad guarda un usuario y su contraseña cifrada para usarlos en varios hosts.",
                    ))
                    .child(div().flex().child(
                        create("Crear identidad…", Kind::Secondary).run(
                            motion,
                            window,
                            cx,
                            |this, window, cx| this.open_identity_editor(None, window, cx),
                        ),
                    )),
            );
        }
        let mut rows = div().flex().flex_col().gap(px(6.));
        for (position, identity) in self.identities.clone().into_iter().enumerate() {
            let id = identity.id;
            let active = selected == Some(id);
            let fill = if active { ACCENT_TINT } else { SURFACE };
            let shown = motion.enter_nth(("host-identity-in", id as u64), position, window, cx);
            let uses = host_count(self.identity_hosts(id).count()).to_lowercase();
            let radio = div()
                .size(px(14.))
                .flex_shrink_0()
                .rounded_full()
                .bg(rgb(SURFACE))
                .map(|radio| {
                    if active {
                        radio.border_4().border_color(rgb(ACCENT))
                    } else {
                        radio.border_1().border_color(rgb(LINE_STRONG))
                    }
                });
            rows = rows.child(
                motion
                    .surface(
                        ("host-identity", id as u64),
                        Palette::new(fill, if active { fill } else { HOVER }, PRESSED),
                        enabled,
                        window,
                        cx,
                    )
                    .when(enabled, |row| row.rise(shown))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(rgb(if active { ACCENT_LINE } else { LINE }))
                    .cursor_pointer()
                    .child(radio)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                text(identity.name.clone())
                                    .truncate()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                mono(format!("{} · {uses}", identity.username))
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(rgb(INK3)),
                            ),
                    )
                    .when(!identity.password_local, |row| {
                        row.child(badge("Pendiente", Tone::Warn, None))
                    })
                    .on_activate(
                        cx.listener(move |this, _, _, cx| this.select_host_identity(id, cx)),
                    ),
            );
        }
        fields = fields.child(rows);
        if let Some(error) = self.error_for(Field::Identity) {
            fields = fields.child(field_error(error));
        }
        fields.child(
            div()
                .flex()
                .child(create("Nueva identidad…", Kind::Link).run(
                    motion,
                    window,
                    cx,
                    |this, window, cx| this.open_identity_editor(None, window, cx),
                )),
        )
    }
}
