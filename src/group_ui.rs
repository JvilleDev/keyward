//! Host groups: cards, navigation and their editor.
use gpui::{
    AppContext, Context, Div, Entity, Focusable, FontWeight, MouseButton, MouseDownEvent,
    SharedString, Window, div, prelude::*, px, rgb,
};

use crate::{
    icons,
    motion::{Activate, MotionFrame, Palette, Rise},
    text_field::TextField,
    ui::{Button, LINE, MUTED, button, text, tile},
    workspace::{Change, Editor, Workspace},
};

const GROUP_COLOR: u32 = 0x2f5d8c;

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
        self.message = None;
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
        self.dismiss_editor();
        self.message = None;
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
            self.error = Some("Escribe un nombre para el grupo.".into());
            cx.notify();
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

    /// Groups shown at the top of the inventory, narrowed by the search.
    pub(crate) fn visible_groups(&self, cx: &gpui::App) -> Vec<(String, usize)> {
        let query = self.search.read(cx).value().trim().to_lowercase();
        self.groups
            .iter()
            .filter(|name| name.to_lowercase().contains(&query))
            .map(|name| {
                let count = self
                    .hosts
                    .iter()
                    .filter(|host| host.group.as_ref() == Some(name))
                    .count();
                (name.clone(), count)
            })
            .collect()
    }

    pub(crate) fn render_group_cards(
        &self,
        groups: Vec<(String, usize)>,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut cards = div().flex().flex_wrap().gap_2();
        for (position, (name, count)) in groups.into_iter().enumerate() {
            let target = name.clone();
            let menu_target = name.clone();
            let key = SharedString::from(format!("group-in-{name}"));
            let shown = motion.enter_nth(key, position, window, cx);
            cards = cards.child(
                motion
                    .surface(
                        ("group", position),
                        Palette::new(0xffffff, 0xf2f5fa, 0xe6ecf5),
                        true,
                        window,
                        cx,
                    )
                    .rise(shown)
                    // Two fit beside the inspector at the minimum window width.
                    .w(px(164.))
                    .h(px(58.))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(LINE))
                    .cursor_pointer()
                    .child(tile(icons::GROUP, GROUP_COLOR, false))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                text(name)
                                    .truncate()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                text(match count {
                                    1 => "1 host".to_owned(),
                                    count => format!("{count} hosts"),
                                })
                                .text_size(px(11.))
                                .text_color(rgb(MUTED)),
                            ),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.open_group_menu(menu_target.clone(), event.position, window, cx)
                        }),
                    )
                    .on_activate(
                        cx.listener(move |this, _, _, cx| {
                            this.open_group(Some(target.clone()), cx)
                        }),
                    ),
            );
        }
        cards
    }

    pub(crate) fn render_breadcrumb(
        &self,
        group: &str,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let name = group.to_owned();
        let link =
            |id: &'static str, label: &'static str, window: &mut Window, cx: &mut Context<Self>| {
                motion
                    .surface(
                        id,
                        Palette::new(0xfcfcfd, 0xe8edf4, 0xdce4ef),
                        true,
                        window,
                        cx,
                    )
                    .px_2()
                    .py_1()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(0xfcfcfd))
                    .cursor_pointer()
                    .child(label)
            };
        div()
            .flex()
            .items_center()
            .gap_1()
            .mb_3()
            .text_xs()
            .child(
                link("all-hosts", "Todos los hosts", window, cx)
                    .text_color(rgb(0x2f5d8c))
                    .on_activate(cx.listener(|this, _, _, cx| this.open_group(None, cx))),
            )
            .child(text("›").text_color(rgb(MUTED)))
            .child(
                text(name.clone())
                    .px_2()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                link("edit-group", "Editar grupo", window, cx)
                    .ml_auto()
                    .flex_shrink_0()
                    .on_activate(cx.listener(move |this, _, window, cx| {
                        this.open_group_editor(Some(name.clone()), window, cx)
                    })),
            )
    }

    /// Existing groups offered under the host editor's group field.
    pub(crate) fn render_group_choices(
        &self,
        editor: &Editor,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let current = editor.group.read(cx).value().trim().to_owned();
        let mut choices = div().flex().flex_wrap().gap_1();
        if self.groups.is_empty() {
            return choices;
        }
        let options = std::iter::once((String::new(), "Sin grupo".to_owned()))
            .chain(self.groups.iter().map(|name| (name.clone(), name.clone())));
        for (position, (value, label)) in options.enumerate() {
            let selected = value == current;
            let field = editor.group.clone();
            choices = choices.child(
                motion
                    .surface(
                        ("group-choice", position),
                        Palette::new(
                            if selected { 0xdfe6f2 } else { 0xfcfcfd },
                            0xe8ebf2,
                            0xd8e0ec,
                        ),
                        !self.saving,
                        window,
                        cx,
                    )
                    .max_w_full()
                    .px_2()
                    .py_1()
                    .rounded(px(5.))
                    .border_1()
                    .border_color(rgb(if selected { 0xbdc8db } else { LINE }))
                    .text_xs()
                    .cursor_pointer()
                    .child(text(label).truncate())
                    .on_activate(cx.listener(move |_, _, _, cx| {
                        field.update(cx, |field, cx| field.set_value(&value, cx));
                        cx.notify();
                    })),
            );
        }
        choices
    }

    pub(crate) fn render_group_editor(
        &self,
        editor: &GroupEditor,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let enabled = !self.saving;
        let mut form = div()
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                text(if editor.original.is_some() {
                    "Editar grupo"
                } else {
                    "Nuevo grupo"
                })
                .text_xl()
                .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(text("Nombre").text_xs().font_weight(FontWeight::MEDIUM))
                    .child(editor.name.clone()),
            );
        if let Some(error) = &self.error {
            form = form.child(text(error.clone()).text_xs().text_color(rgb(0xa63136)));
        }
        form = form.child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .mt_2()
                .child(
                    button(
                        "cancel-group",
                        "Cancelar",
                        Button::Secondary,
                        enabled,
                        motion,
                        window,
                        cx,
                    )
                    .when(enabled, |button| {
                        button.on_activate(cx.listener(|this, _, _, cx| this.cancel_editor(cx)))
                    }),
                )
                .child(
                    button(
                        "save-group",
                        if self.saving {
                            "Guardando…"
                        } else {
                            "Guardar"
                        },
                        Button::Primary,
                        enabled,
                        motion,
                        window,
                        cx,
                    )
                    .when(enabled, |button| {
                        button.on_activate(cx.listener(|this, _, _, cx| this.save_group(cx)))
                    }),
                ),
        );
        if editor.original.is_none() {
            return form;
        }
        if !editor.confirm_delete {
            return form.child(
                motion
                    .surface(
                        "delete-group",
                        Palette::new(0xf5f6f8, 0xf6e7e9, 0xefd6db),
                        enabled,
                        window,
                        cx,
                    )
                    .border_1()
                    .border_color(rgb(0xf5f6f8))
                    .mt_3()
                    .px_2()
                    .py_1()
                    .rounded(px(6.))
                    .text_xs()
                    .text_color(rgb(0xa63136))
                    .cursor_pointer()
                    .child("Eliminar grupo…")
                    .on_activate(cx.listener(|this, _, _, cx| this.confirm_group_delete(true, cx))),
            );
        }
        let shown = motion.enter("group-delete-confirmation", window, cx);
        let actions = div()
            .flex()
            .gap_2()
            .child(
                button(
                    "keep-group",
                    "Cancelar",
                    Button::Secondary,
                    enabled,
                    motion,
                    window,
                    cx,
                )
                .when(enabled, |button| {
                    button.on_activate(
                        cx.listener(|this, _, _, cx| this.confirm_group_delete(false, cx)),
                    )
                }),
            )
            .child(
                button(
                    "confirm-group-delete",
                    if self.saving {
                        "Eliminando…"
                    } else {
                        "Eliminar"
                    },
                    Button::Danger,
                    enabled,
                    motion,
                    window,
                    cx,
                )
                .when(enabled, |button| {
                    button.on_activate(cx.listener(|this, _, _, cx| this.delete_group(cx)))
                }),
            );
        form.child(
            div()
                .rise(shown)
                .mt_3()
                .flex()
                .flex_col()
                .gap_3()
                .child(text("¿Eliminar este grupo? Sus hosts se conservan sin grupo.").text_sm())
                .child(actions),
        )
    }
}
