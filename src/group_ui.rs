//! Host groups: navigation, their editor and the choices in the host form.
use gpui::{
    AppContext, Context, Div, Entity, Focusable, FontWeight, SharedString, Window, div, prelude::*,
    px, rgb,
};

use crate::{
    icons,
    motion::{Activate, MotionFrame, Palette, Rise},
    text_field::TextField,
    theme::*,
    ui::Panel,
    widgets::*,
    workspace::{Change, Field, View, Workspace},
};

pub(crate) struct GroupEditor {
    /// Name being edited; `None` for a new group.
    pub(crate) original: Option<String>,
    pub(crate) name: Entity<TextField>,
    pub(crate) confirm_delete: bool,
    /// Host waiting to move into the group being created.
    pub(crate) assign: Option<i64>,
}

impl Workspace {
    pub(crate) fn open_group(&mut self, group: Option<String>, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.group = group;
        self.dismiss_editor();
        self.toast = None;
        self.reconcile_selection(cx);
        cx.notify();
    }

    pub(crate) fn open_group_editor(
        &mut self,
        original: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving {
            return;
        }
        self.switch_view(View::Hosts, cx);
        self.dismiss_editor();
        self.toast = None;
        let name = cx.new(|cx| {
            TextField::new(
                original.clone().unwrap_or_default(),
                "p. ej. Producción",
                cx,
            )
        });
        name.read(cx).focus_handle(cx).focus(window);
        self.group_editor = Some(GroupEditor {
            original,
            name,
            confirm_delete: false,
            assign: None,
        });
        cx.notify();
    }

    pub(crate) fn save_group(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.group_editor else {
            return;
        };
        if self.saving {
            return;
        }
        let name = editor.name.read(cx).value().trim().to_owned();
        if name.is_empty() {
            self.reject(Field::GroupName, "Escribe un nombre para el grupo.", cx);
            return;
        }
        let change = Change::SaveGroup {
            original: editor.original.clone(),
            name,
            assign: editor.assign,
        };
        self.apply_change(change, cx);
    }

    pub(crate) fn confirm_group_delete(&mut self, confirm: bool, cx: &mut Context<Self>) {
        if !self.saving
            && let Some(editor) = &mut self.group_editor
        {
            editor.confirm_delete = confirm;
            self.error = None;
            cx.notify();
        }
    }

    fn delete_group(&mut self, cx: &mut Context<Self>) {
        if !self.saving
            && let Some(editor) = &self.group_editor
            && editor.confirm_delete
            && let Some(name) = editor.original.clone()
        {
            self.apply_change(Change::DeleteGroup(name), cx);
        }
    }

    /// The group chips of the host form.
    pub(crate) fn render_group_choices(
        &mut self,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(editor) = &self.editor else {
            return div();
        };
        let input = editor.group.clone();
        let current = input.read(cx).value().trim().to_owned();
        let typing = editor.new_group || !current.is_empty() && !self.groups.contains(&current);
        let enabled = !self.saving;
        let options = std::iter::once((String::new(), SharedString::from("Sin grupo"))).chain(
            self.groups
                .iter()
                .map(|name| (name.clone(), SharedString::from(name.clone()))),
        );
        let options: Vec<_> = options.collect();
        let mut chips = div().flex().flex_wrap().gap(px(6.));
        for (position, (value, label)) in options.into_iter().enumerate() {
            let selected = !typing && value == current;
            chips = chips.child(
                chip(
                    ("group-choice", position),
                    label,
                    selected,
                    selected.then_some(icons::CHECK),
                    enabled,
                    motion,
                    window,
                    cx,
                )
                .on_activate(cx.listener(move |this, _, _, cx| {
                    if let Some(editor) = &mut this.editor {
                        editor.new_group = false;
                        editor
                            .group
                            .update(cx, |field, cx| field.set_value(&value, cx));
                        cx.notify();
                    }
                })),
            );
        }
        chips = chips.child(
            chip(
                "group-new",
                "Nuevo grupo…".into(),
                typing,
                Some(if typing { icons::CHECK } else { icons::PLUS }),
                enabled,
                motion,
                window,
                cx,
            )
            .on_activate(cx.listener(|this, _, window, cx| {
                if let Some(editor) = &mut this.editor {
                    editor.new_group = true;
                    editor.group.update(cx, |field, cx| field.set_value("", cx));
                    editor.group.read(cx).focus_handle(cx).focus(window);
                    cx.notify();
                }
            })),
        );
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(label("Grupo"))
            .child(chips)
            .when(typing, |column| column.child(input))
    }

    pub(crate) fn group_panel(
        &mut self,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Panel> {
        let editor = self.group_editor.as_ref()?;
        let original = editor.original.clone();
        let (input, confirming, assign) =
            (editor.name.clone(), editor.confirm_delete, editor.assign);
        let enabled = !self.saving;
        let members: Vec<String> = original.as_ref().map_or_else(Vec::new, |name| {
            self.hosts
                .iter()
                .filter(|host| host.group.as_ref() == Some(name))
                .map(|host| host.name.clone())
                .collect()
        });
        let help = original
            .is_none()
            .then_some("Los grupos no se anidan. Un host pertenece a un solo grupo.");
        let mut body =
            div().child(self.text_input("Nombre", false, &input, Field::GroupName, help, cx));
        if let Some(host) = assign.and_then(|id| self.hosts.iter().find(|host| host.id == id)) {
            body = body.child(note(
                host_tile(host.os.as_deref(), 26.),
                format!("{} se moverá a este grupo al crearlo.", host.name),
            ));
        }
        if let Some(name) = &original {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(9.))
                    .child(section("Contenido"))
                    .child(pair("Hosts", text(members.len().to_string())))
                    .when(!members.is_empty(), |content| {
                        content.child(paragraph(members.join(", ")))
                    }),
            );
            if confirming {
                let kept = match members.as_slice() {
                    [] => "No tiene hosts.".to_owned(),
                    [one] => format!("{one} quedará sin grupo. No se elimina ningún host."),
                    many => format!(
                        "Sus {} hosts quedarán sin grupo. No se elimina ningún host.",
                        many.len()
                    ),
                };
                let shown = motion.enter("group-delete-confirmation", window, cx);
                body = body.child(
                    confirmation(
                        format!("¿Eliminar el grupo «{name}»?"),
                        kept,
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                button("keep-group", "Cancelar", Kind::Secondary)
                                    .enabled(enabled)
                                    .run(motion, window, cx, |this, _, cx| {
                                        this.confirm_group_delete(false, cx)
                                    }),
                            )
                            .child(
                                button("confirm-group-delete", "Eliminar grupo", Kind::Danger)
                                    .icon(icons::TRASH)
                                    .working(self.saving)
                                    .run(motion, window, cx, |this, _, cx| this.delete_group(cx)),
                            ),
                    )
                    .rise(shown),
                );
            } else {
                body = body.child(divider()).child(
                    div().flex().child(
                        button("delete-group", "Eliminar grupo…", Kind::DangerGhost)
                            .icon(icons::TRASH)
                            .small()
                            .enabled(enabled)
                            .run(motion, window, cx, |this, _, cx| {
                                this.confirm_group_delete(true, cx)
                            }),
                    ),
                );
            }
        }
        let save = if self.saving {
            "Guardando…"
        } else if original.is_some() {
            "Guardar cambios"
        } else {
            "Crear grupo"
        };
        let footer = (!confirming).then(|| {
            self.form_footer(
                div()
                    .child(
                        button("cancel-group", "Cancelar", Kind::Secondary)
                            .enabled(enabled)
                            .run(motion, window, cx, |this, _, cx| this.cancel_editor(cx)),
                    )
                    .child(
                        button("save-group", save, Kind::Primary)
                            .shortcut(keys("⌘S", "Ctrl+Shift+S"))
                            .working(self.saving)
                            .run(motion, window, cx, |this, _, cx| this.save_group(cx)),
                    ),
            )
        });
        Some(Panel {
            key: format!("panel-group-{original:?}"),
            title: if original.is_some() {
                "Editar grupo".into()
            } else {
                "Nuevo grupo".into()
            },
            back: None,
            closable: enabled,
            body,
            footer,
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn chip(
    id: impl Into<gpui::ElementId>,
    label: SharedString,
    selected: bool,
    icon: Option<&'static str>,
    enabled: bool,
    motion: &MotionFrame,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<Div> {
    let fill = if selected { ACCENT_TINT } else { SURFACE };
    let ink = if selected { ACCENT } else { INK };
    motion
        .surface(
            id,
            Palette::new(fill, if selected { fill } else { HOVER }, PRESSED),
            enabled,
            window,
            cx,
        )
        .max_w_full()
        .h(px(26.))
        .flex()
        .items_center()
        .gap(px(5.))
        .px(px(9.))
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(if selected { ACCENT_LINE } else { LINE_STRONG }))
        .text_size(px(12.5))
        .text_color(rgb(ink))
        .font_weight(if selected {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .cursor_pointer()
        .when_some(icon, |chip, icon| {
            chip.child(glyph(icon, 13., if selected { ACCENT } else { INK2 }))
        })
        .child(text(label).truncate())
}
