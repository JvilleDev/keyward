//! The form that creates, edits or completes a host, in the side panel.
use gpui::{Context, Div, Entity, FontWeight, Window, div, prelude::*, px, rgb};

use crate::{
    icons,
    motion::{Activate, MotionFrame, Palette, Rise},
    terminal_theme::THEMES,
    text_field::TextField,
    theme::*,
    ui::Panel,
    widgets::*,
    workspace::{Field, Workspace},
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
                        "Este host todavía no tiene identidad. Elige con qué usuario y credencial conectarte."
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
        body = body.child(self.render_identity_choices(motion, window, cx));
        if !configuring {
            body = body.child(self.render_terminal_choices(motion, window, cx));
        }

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
            save.shortcut(keys("⌘S", "Ctrl+Shift+S"))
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

    /// The theme of this host's terminals and whether they get Keyward's prompt.
    fn render_terminal_choices(
        &mut self,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(editor) = &self.editor else {
            return div();
        };
        let (selected, prompt) = (editor.theme, editor.unified_prompt);
        let enabled = !self.saving;
        let default = self.appearance.theme;
        let mut themes = div().flex().flex_wrap().gap(px(6.));
        for (position, theme) in std::iter::once(None)
            .chain(THEMES.iter().map(Some))
            .enumerate()
        {
            let id = theme.map(|theme| theme.id);
            let active = selected == id;
            let fill = if active { ACCENT_TINT } else { SURFACE };
            let shown = theme.unwrap_or(default);
            themes = themes.child(
                motion
                    .surface(
                        ("host-theme", position as u64),
                        Palette::new(fill, if active { fill } else { HOVER }, PRESSED),
                        enabled,
                        window,
                        cx,
                    )
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(if active { ACCENT_LINE } else { LINE }))
                    .cursor_pointer()
                    // A swatch of the theme: its background with a line of its text.
                    .child(
                        div()
                            .size(px(14.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.))
                            .border_1()
                            .border_color(rgb(LINE_STRONG))
                            .bg(rgb(shown.background))
                            .child(div().w(px(7.)).h(px(2.)).bg(rgb(shown.foreground))),
                    )
                    .child(
                        text(theme.map_or("Predeterminado", |theme| theme.label))
                            .text_size(px(12.)),
                    )
                    .on_activate(cx.listener(move |this, _, _, cx| {
                        if let Some(editor) = this.editor.as_mut().filter(|_| !this.saving) {
                            editor.theme = id;
                            cx.notify();
                        }
                    })),
            );
        }
        let check = div()
            .size(px(14.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.))
            .border_1()
            .map(|check| {
                if prompt {
                    check.border_color(rgb(ACCENT)).bg(rgb(ACCENT)).child(glyph(
                        icons::CHECK,
                        11.,
                        SURFACE,
                    ))
                } else {
                    check.border_color(rgb(LINE_STRONG)).bg(rgb(SURFACE))
                }
            });
        let toggle = motion
            .surface(
                "host-prompt",
                Palette::new(SURFACE, HOVER, PRESSED),
                enabled,
                window,
                cx,
            )
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(10.))
            .py(px(7.))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(LINE))
            .cursor_pointer()
            .child(check)
            .child(
                text("Prompt unificado")
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .on_activate(cx.listener(|this, _, _, cx| {
                if let Some(editor) = this.editor.as_mut().filter(|_| !this.saving) {
                    editor.unified_prompt = !editor.unified_prompt;
                    cx.notify();
                }
            }));
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(section("Terminal"))
            .child(themes)
            .child(toggle)
            .child(hint(
                "Muestra usuario@equipo:carpeta$ al conectar, en bash o zsh, sin cambiar archivos del servidor. Se omite la línea «Last login».",
            ))
    }

    /// The identities as radio rows, or an invitation to create the first one.
    fn render_identity_choices(
        &mut self,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(editor) = &self.editor else {
            return div();
        };
        let selected = editor.identity;
        let enabled = !self.saving;
        let mut column = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(section("Identidad"));
        let create = |label: &'static str, kind: Kind| {
            button("inline-new-identity", label, kind)
                .icon(icons::PLUS)
                .small()
                .enabled(enabled)
        };
        if self.identities.is_empty() {
            column = column.child(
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
                        "Aún no tienes identidades. Una identidad guarda un usuario y su contraseña o clave privada, cifradas, para usarlos en varios hosts.",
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
            return column.when_some(self.error_for(Field::Identity), |column, error| {
                column.child(field_error(error))
            });
        }
        let mut rows = div().flex().flex_col().gap(px(6.));
        for (position, identity) in self.identities.clone().into_iter().enumerate() {
            let id = identity.id;
            let active = selected == Some(id);
            let fill = if active { ACCENT_TINT } else { SURFACE };
            let shown = motion.enter_nth(("host-identity-in", id as u64), position, window, cx);
            let kind = if identity.key.is_some() {
                "clave"
            } else {
                "contraseña"
            };
            // The badge of a pending identity takes the room of the host count.
            let uses = if identity.saved {
                format!(
                    " · {}",
                    host_count(self.identity_hosts(id).count()).to_lowercase()
                )
            } else {
                String::new()
            };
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
                                mono(format!("{} · {kind}{uses}", identity.username))
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(rgb(INK3)),
                            ),
                    )
                    .when(!identity.saved, |row| {
                        row.child(badge("Pendiente", Tone::Warn, None))
                    })
                    .on_activate(
                        cx.listener(move |this, _, _, cx| this.select_host_identity(id, cx)),
                    ),
            );
        }
        column = column.child(rows);
        if let Some(error) = self.error_for(Field::Identity) {
            column = column.child(field_error(error));
        }
        column.child(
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
