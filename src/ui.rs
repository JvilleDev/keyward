//! Native, local-first workspace presentation.
use crate::{
    branding,
    hosts::HostAuth,
    icons,
    motion::{Activate, MotionFrame, Palette, Rise},
    system,
    window_chrome::WindowChrome,
    workspace::{Editor, Filter, HostMethod, View, Workspace},
};
use std::time::Duration;

use gpui::{
    Context, Div, FontWeight, MouseButton, MouseDownEvent, SharedString, Stateful, Window, div,
    prelude::*, px, rgb, svg,
};

const INK: u32 = 0x23252a;
pub(crate) const MUTED: u32 = 0x626772;
pub(crate) const LINE: u32 = 0xdce0e5;
const SIDEBAR_WIDTH: f32 = 190.;
const INSPECTOR_WIDTH: f32 = 300.;
/// How long the details panel takes to open or close.
const PANEL_TIME: Duration = Duration::from_millis(240);
pub(crate) fn text(value: impl Into<gpui::SharedString>) -> Div {
    div().child(value.into())
}
#[derive(Clone, Copy)]
pub(crate) enum Button {
    Primary,
    Secondary,
    Danger,
}

pub(crate) fn button(
    id: &'static str,
    label: &'static str,
    kind: Button,
    enabled: bool,
    motion: &MotionFrame,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Stateful<Div> {
    let (palette, edge, ink) = match kind {
        Button::Primary => (
            Palette::new(0x343b47, 0x485366, 0x252c38).raised(),
            0x303743,
            0xffffff,
        ),
        Button::Secondary => (Palette::new(0xffffff, 0xf3f5f9, 0xe5e9f0), 0xd5dae3, INK),
        Button::Danger => (
            Palette::new(0xa63136, 0xb23b44, 0x8e272e),
            0x982e36,
            0xffffff,
        ),
    };
    motion
        .surface(id, palette, enabled, window, cx)
        .flex()
        .items_center()
        .justify_center()
        .h(px(35.))
        .px_3()
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(edge))
        .text_color(rgb(ink))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .when(enabled, |style| style.cursor_pointer())
        .child(label)
}
fn square(path: &'static str, background: u32, color: u32, large: bool) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .size(px(if large { 48. } else { 35. }))
        .rounded(px(if large { 11. } else { 9. }))
        .bg(rgb(background))
        .child(glyph(path, if large { 24. } else { 18. }, color))
}
fn icon(path: &'static str, large: bool) -> Div {
    square(path, 0xe7e9ed, 0x5b626d, large)
}
/// White glyph on a solid color.
pub(crate) fn tile(path: &'static str, color: u32, large: bool) -> Div {
    square(path, color, 0xffffff, large)
}
/// The detected system of a host, or a plain server while it is unknown.
pub(crate) fn host_tile(os: Option<&str>, large: bool) -> Div {
    os.and_then(system::lookup).map_or_else(
        || icon(icons::SERVER, large),
        |system| tile(system.icon, system.color, large),
    )
}
pub(crate) fn glyph(path: &'static str, size: f32, color: u32) -> gpui::Svg {
    svg()
        .path(path)
        .size(px(size))
        .flex_shrink_0()
        .text_color(rgb(color))
}

fn empty(title: &'static str, detail: &'static str) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .p_8()
        .min_h(px(240.))
        .border_1()
        .border_color(rgb(LINE))
        .rounded_lg()
        .child(icon(icons::SERVER, true))
        .child(text(title).font_weight(FontWeight::SEMIBOLD).text_base())
        .child(text(detail).text_sm().text_color(rgb(MUTED)).text_center())
}
fn section(title: &'static str) -> Div {
    text(title)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(MUTED))
}
fn field(label: &'static str, value: impl Into<gpui::SharedString>) -> Div {
    div()
        .flex()
        .justify_between()
        .gap_3()
        .text_xs()
        .child(text(label).text_color(rgb(MUTED)))
        .child(text(value).font_weight(FontWeight::MEDIUM))
}
impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let motion = MotionFrame::new(window);
        let root = div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::action_new_host))
            .on_action(cx.listener(Self::action_find))
            .on_action(cx.listener(Self::action_save))
            .on_action(cx.listener(Self::action_escape))
            .on_action(cx.listener(Self::action_next))
            .on_action(cx.listener(Self::action_previous))
            .bg(rgb(0xfcfcfd))
            .text_color(rgb(INK))
            .font_family(branding::UI_FONT)
            .text_sm();
        let mut nav = div().flex().flex_col().gap_1();
        for (id, label, icon_path, view) in [
            ("nav-hosts", "Hosts", icons::SERVER, View::Hosts),
            ("nav-monitor", "Monitor", icons::ACTIVITY, View::Monitor),
            ("nav-sessions", "Sesiones", icons::TERMINAL, View::Sessions),
            (
                "nav-identities",
                "Identidades",
                icons::KEY,
                View::Identities,
            ),
        ] {
            let active = self.view == view;
            nav = nav.child(
                motion
                    .surface(
                        id,
                        if active {
                            Palette::new(0xdfe4ed, 0xd9e0eb, 0xcbd3e0)
                        } else {
                            Palette::new(0xedeef1, 0xe4e8ef, 0xd8dfea)
                        },
                        true,
                        window,
                        cx,
                    )
                    .h(px(40.))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(if active { 0xd3d9e5 } else { 0xedeef1 }))
                    .text_color(rgb(if active { 0x292e37 } else { 0x555b65 }))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .cursor_pointer()
                    .on_activate(cx.listener(move |this, _, window, cx| {
                        this.switch_view(view, cx);
                        if view == View::Sessions {
                            this.focus_active_session(window, cx);
                        }
                    }))
                    .child(glyph(
                        icon_path,
                        17.,
                        if active { 0x292e37 } else { 0x555b65 },
                    ))
                    .child(text(label).flex_1())
                    .when(matches!(view, View::Hosts | View::Sessions), |s| {
                        s.child(
                            text(
                                if view == View::Hosts {
                                    self.hosts.len()
                                } else {
                                    self.ssh.len()
                                }
                                .to_string(),
                            )
                            .ml_auto()
                            .text_xs()
                            .px_1()
                            .rounded_sm()
                            .bg(rgb(0xe0e1e4)),
                        )
                    }),
            );
        }
        let sidebar = div()
            .w(px(SIDEBAR_WIDTH))
            .flex_shrink_0()
            .bg(rgb(0xedeef1))
            .border_r_1()
            .border_color(rgb(LINE))
            .p_3()
            .pt_5()
            .flex()
            .flex_col()
            .child(nav);
        let layout = div().flex().flex_1().min_h_0().child(sidebar);
        if self.view == View::Sessions {
            let tabs = self.render_session_tabs(&motion, window, cx);
            let chrome = WindowChrome::render(Some((px(SIDEBAR_WIDTH), tabs)), &motion, window, cx);
            let shown = motion.enter("view-sessions", window, cx);
            let sessions = self.render_sessions(&motion, window, cx).rise(shown);
            let menu = self.render_menu(&motion, window, cx);
            motion.finish(window);
            return root
                .child(chrome)
                .child(layout.child(sessions))
                .children(menu);
        }
        if self.view == View::Monitor {
            let chrome = WindowChrome::render(None, &motion, window, cx);
            let shown = motion.enter("view-monitor", window, cx);
            let monitor = self.render_monitor(&motion, window, cx).rise(shown);
            let menu = self.render_menu(&motion, window, cx);
            motion.finish(window);
            return root
                .child(chrome)
                .child(layout.child(monitor))
                .children(menu);
        }

        let visible = self.visible_hosts(cx);
        let hosts_view = self.view == View::Hosts;
        let (title, description) = match self.view {
            View::Hosts => (
                "Hosts",
                "Administra tus servidores y sus datos de conexión.",
            ),
            View::Sessions | View::Monitor => unreachable!("these views use a separate layout"),
            View::Identities => (
                "Identidades",
                "Usuarios y contraseñas reutilizables para tus hosts.",
            ),
        };
        let view_key = if hosts_view {
            "view-hosts"
        } else {
            "view-identities"
        };
        let shown = motion.enter(view_key, window, cx);
        let mut main = div()
            .rise(shown)
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .px_7()
            .pt_8()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .gap_4()
                    .mb_6()
                    .child(
                        div()
                            .child(text(title).text_size(px(36.)).font_weight(FontWeight::BOLD))
                            .child(
                                text(description)
                                    .mt_1()
                                    .text_size(px(13.))
                                    .text_color(rgb(MUTED)),
                            ),
                    )
                    .when(hosts_view, |s| {
                        s.child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    button(
                                        "new-group",
                                        "Nuevo grupo",
                                        Button::Secondary,
                                        !self.saving,
                                        &motion,
                                        window,
                                        cx,
                                    )
                                    .when(
                                        !self.saving,
                                        |button| {
                                            button.on_activate(cx.listener(
                                                |this, _, window, cx| {
                                                    this.open_group_editor(None, window, cx)
                                                },
                                            ))
                                        },
                                    ),
                                )
                                .child(
                                    button(
                                        "new-host",
                                        "Nuevo host",
                                        Button::Primary,
                                        !self.saving,
                                        &motion,
                                        window,
                                        cx,
                                    )
                                    .child(glyph(icons::PLUS, 15., 0xffffff))
                                    .flex_row_reverse()
                                    .gap_2()
                                    .when(
                                        !self.saving,
                                        |button| {
                                            button.on_activate(cx.listener(
                                                |this, _, window, cx| this.new_host(window, cx),
                                            ))
                                        },
                                    ),
                                ),
                        )
                    })
                    .when(!hosts_view && self.identity_editor.is_none(), |s| {
                        s.child(
                            button(
                                "new-identity",
                                "Nueva identidad",
                                Button::Primary,
                                !self.saving,
                                &motion,
                                window,
                                cx,
                            )
                            .child(glyph(icons::PLUS, 15., 0xffffff))
                            .flex_row_reverse()
                            .gap_2()
                            .on_activate(cx.listener(
                                |this, _, window, cx| this.open_identity_editor(None, window, cx),
                            )),
                        )
                    }),
            );
        if hosts_view {
            let mut filters = div()
                .flex()
                .gap_1()
                .p_1()
                .rounded_lg()
                .bg(rgb(0xf1f2f5))
                .border_1()
                .border_color(rgb(0xe8e9ec));
            for (id, label, filter) in [
                ("all", "Inventario", Filter::All),
                ("managed", "Administrados", Filter::Managed),
                ("openssh", "OpenSSH", Filter::OpenSsh),
            ] {
                let selected = self.filter == filter;
                let palette = if selected {
                    Palette::new(0xffffff, 0xfafdff, 0xe7edf6)
                } else {
                    Palette::new(0xf1f2f5, 0xe4e9f1, 0xd6dfec)
                };
                filters = filters.child(
                    motion
                        .surface(id, palette, true, window, cx)
                        .px_2()
                        .py_1()
                        .rounded(px(6.))
                        .text_xs()
                        .border_1()
                        .border_color(rgb(if selected { 0xdce2ec } else { 0xf1f2f5 }))
                        .font_weight(if selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(rgb(if selected { 0x293445 } else { MUTED }))
                        .cursor_pointer()
                        .on_activate(cx.listener(move |this, _, _, cx| this.set_filter(filter, cx)))
                        .child(label),
                );
            }
            main = main.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .mb_4()
                    .child(filters)
                    .child(div().w(px(220.)).child(self.search.clone())),
            );
            if matches!(self.filter, Filter::OpenSsh) {
                let shown = motion.enter("empty-openssh", window, cx);
                main = main.child(
                    empty(
                        "OpenSSH, próximamente",
                        "La lectura de ~/.ssh/config todavía no está disponible.",
                    )
                    .rise(shown),
                );
            } else {
                // Changing filter or group brings the list in again.
                let scope = format!("scope-{}-{:?}", self.filter as u8, self.group);
                let shown = motion.enter(SharedString::from(scope), window, cx);
                let mut content = div().rise(shown).flex().flex_col().gap_2().pb_2();
                let groups = if let Some(group) = &self.group {
                    main = main.child(self.render_breadcrumb(group, &motion, window, cx));
                    Vec::new()
                } else {
                    self.visible_groups(cx)
                };
                if !groups.is_empty() {
                    content = content
                        .child(section("Grupos"))
                        .child(self.render_group_cards(groups, &motion, window, cx))
                        .child(section("Hosts").mt_3());
                }
                if visible.is_empty() {
                    let searching = !self.search.read(cx).value().trim().is_empty();
                    let shown = motion.enter("empty-hosts", window, cx);
                    let placeholder = if !searching
                        && (self.group.is_some() || self.hosts.is_empty())
                    {
                        let (title, detail) = if self.group.is_some() {
                            (
                                "Este grupo está vacío",
                                "Añade un host aquí o asigna este grupo al editar uno existente.",
                            )
                        } else {
                            (
                                "Añade tu primer host",
                                "Guarda un host para tener a mano sus datos de conexión.",
                            )
                        };
                        empty(title, detail).child(
                            button(
                                "empty-new",
                                "Añadir un host",
                                Button::Primary,
                                !self.saving,
                                &motion,
                                window,
                                cx,
                            )
                            .child(glyph(icons::PLUS, 15., 0xffffff))
                            .flex_row_reverse()
                            .gap_2()
                            .mt_2()
                            .when(!self.saving, |button| {
                                button.on_activate(
                                    cx.listener(|this, _, window, cx| this.new_host(window, cx)),
                                )
                            }),
                        )
                    } else {
                        empty(
                            "No hay coincidencias",
                            "Prueba con otro nombre, dirección o usuario.",
                        )
                    };
                    content = content.child(placeholder.rise(shown));
                } else {
                    let mut table = div()
                        .rounded_lg()
                        .overflow_hidden()
                        .border_1()
                        .border_color(rgb(LINE))
                        .bg(rgb(0xffffff))
                        .child(
                            div()
                                .h(px(37.))
                                .px_3()
                                .flex()
                                .items_center()
                                .bg(rgb(0xf4f5f8))
                                .text_size(px(11.))
                                .text_color(rgb(MUTED))
                                .child(
                                    motion
                                        .surface(
                                            "sort-name",
                                            Palette::new(0xf4f5f8, 0xe7ecf4, 0xdde5f0),
                                            true,
                                            window,
                                            cx,
                                        )
                                        .flex_1()
                                        .py_1()
                                        .px_1()
                                        .mr_2()
                                        .rounded(px(4.))
                                        .border_1()
                                        .border_color(rgb(0xf4f5f8))
                                        .cursor_pointer()
                                        .on_activate(
                                            cx.listener(|this, _, _, cx| this.toggle_sort(cx)),
                                        )
                                        .child(if self.sort_ascending {
                                            "Nombre  ↑"
                                        } else {
                                            "Nombre  ↓"
                                        }),
                                )
                                .child(text("Origen").w(px(83.)).flex_shrink_0())
                                .child(text("Conexión").w(px(107.)).flex_shrink_0()),
                        );
                    for (position, host) in visible.iter().enumerate() {
                        let id = host.id;
                        let (status, status_color) = self.ssh.status_for(id);
                        let shown = motion.enter_nth(("host-row", id as u64), position, window, cx);
                        table = table.child(
                            motion
                                .surface(
                                    ("host", id as u64),
                                    if self.selected == Some(id) {
                                        Palette::new(0xe9edf5, 0xe2e8f3, 0xd6dfed)
                                    } else {
                                        Palette::new(0xffffff, 0xf2f5fa, 0xe6ecf5)
                                    },
                                    true,
                                    window,
                                    cx,
                                )
                                .rise(shown)
                                .h(px(64.))
                                .px_3()
                                .flex()
                                .items_center()
                                .gap_3()
                                .border_t_1()
                                .border_color(rgb(0xe9eaed))
                                .cursor_pointer()
                                .on_activate(
                                    cx.listener(move |this, _, _, cx| this.select_host(id, cx)),
                                )
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                        this.open_host_menu(id, event.position, window, cx)
                                    }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .items_center()
                                        .gap_3()
                                        .child(host_tile(host.os.as_deref(), false))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .child(
                                                    text(host.name.clone())
                                                        .truncate()
                                                        .text_size(px(13.))
                                                        .font_weight(FontWeight::SEMIBOLD),
                                                )
                                                .child(
                                                    text(host.hostname.clone())
                                                        .truncate()
                                                        .text_size(px(11.))
                                                        .text_color(rgb(MUTED)),
                                                ),
                                        ),
                                )
                                .child(
                                    div().w(px(83.)).flex_shrink_0().items_start().flex().child(
                                        text("Keyward")
                                            .text_size(px(11.))
                                            .px_2()
                                            .py_1()
                                            .rounded(px(5.))
                                            .bg(rgb(0xeaecf0)),
                                    ),
                                )
                                .child(
                                    text(status)
                                        .w(px(107.))
                                        .flex_shrink_0()
                                        .text_size(px(11.))
                                        .text_color(rgb(status_color)),
                                ),
                        );
                    }
                    content = content.child(table);
                }
                main = main.child(
                    div()
                        .id("host-list")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        // Rows and cards stop the event, so this covers the empty space.
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                                this.open_inventory_menu(event.position, window, cx)
                            }),
                        )
                        .child(content),
                );
            }
        } else {
            main = main.child(self.render_identities(&motion, window, cx));
        }
        if self.editor.is_none()
            && self.identity_editor.is_none()
            && let Some(error) = &self.error
        {
            let key = SharedString::from(format!("error-{error}"));
            let shown = motion.enter(key, window, cx);
            main = main.child(
                text(error.clone())
                    .rise(shown)
                    .mt_4()
                    .text_sm()
                    .text_color(rgb(0xa63136)),
            );
        }
        if let Some(message) = &self.message {
            let key = SharedString::from(format!("message-{message}"));
            let shown = motion.enter(key, window, cx);
            main = main.child(
                text(message.clone())
                    .rise(shown)
                    .mt_4()
                    .text_sm()
                    .text_color(rgb(MUTED)),
            );
        }
        main = main.child(
            div()
                .mt_auto()
                .min_h(px(48.))
                .flex()
                .items_center()
                .justify_between()
                .text_size(px(11.))
                .text_color(rgb(MUTED))
                .child(if hosts_view {
                    match visible.len() {
                        1 => "1 host".to_owned(),
                        count => format!("{count} hosts"),
                    }
                } else {
                    "Almacenamiento local".to_string()
                })
                .child("⌘ N  Nuevo host"),
        );
        let mut layout = layout.child(main);
        // The panel also holds the editors, which can open with no host selected.
        let open = self.selected_host().is_some()
            || self.editor.is_some()
            || self.group_editor.is_some()
            || self.identity_editor.is_some();
        let width = if hosts_view {
            let target = if open { INSPECTOR_WIDTH } else { 0. };
            motion.tween(
                "inspector-width",
                0.,
                target,
                PANEL_TIME,
                Duration::ZERO,
                window,
                cx,
            )
        } else {
            0.
        };
        if open {
            self.inspected = self.selected;
        }
        if hosts_view && (open || width > 0.) {
            // While closing, keep showing the host that is on its way out.
            let shown_host = self.selected_host().or_else(|| {
                let id = self.inspected.filter(|_| !open)?;
                self.hosts.iter().find(|host| host.id == id)
            });
            let content = if self.identity_editor.is_some() {
                "inspector-identity".to_owned()
            } else if let Some(editor) = &self.group_editor {
                format!("inspector-group-{:?}", editor.original)
            } else if let Some(editor) = &self.editor {
                format!("inspector-editor-{:?}", editor.id)
            } else {
                format!("inspector-host-{:?}", shown_host.map(|host| host.id))
            };
            let appear = motion.enter(SharedString::from(content), window, cx);
            let mut inspector = div()
                .id("inspector")
                .overflow_y_scroll()
                .w(px(INSPECTOR_WIDTH))
                .min_h_0()
                .flex_shrink_0()
                .bg(rgb(0xf5f6f8))
                .border_l_1()
                .border_color(rgb(LINE))
                .flex()
                .flex_col()
                .child(
                    div()
                        .h(px(55.))
                        .flex_shrink_0()
                        .px_5()
                        .flex()
                        .items_center()
                        .justify_between()
                        .border_b_1()
                        .border_color(rgb(LINE))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(MUTED))
                        .child(if self.identity_editor.is_some() {
                            "Identidad SSH"
                        } else if self.group_editor.is_some() {
                            "Datos del grupo"
                        } else if self.editor.is_some() {
                            "Datos del host"
                        } else {
                            "Detalles del host"
                        })
                        .when(
                            self.selected.is_some()
                                && self.editor.is_none()
                                && self.identity_editor.is_none()
                                && self.group_editor.is_none()
                                && !self.confirm_delete,
                            |s| {
                                s.child(
                                    motion
                                        .surface(
                                            "edit-host",
                                            Palette::new(0xf5f6f8, 0xe8edf4, 0xdce4ef),
                                            true,
                                            window,
                                            cx,
                                        )
                                        .border_1()
                                        .border_color(rgb(0xf5f6f8))
                                        .px_2()
                                        .py_1()
                                        .rounded(px(6.))
                                        .cursor_pointer()
                                        .child("Editar")
                                        .on_activate(cx.listener(|this, _, window, cx| {
                                            this.edit_host(window, cx)
                                        })),
                                )
                            },
                        ),
                );
            if self.identity_editor.is_some() {
                let panel = self.render_identity_editor(&motion, window, cx);
                inspector = inspector.child(panel.rise(appear));
            } else if let Some(editor) = &self.group_editor {
                let panel = self.render_group_editor(editor, &motion, window, cx);
                inspector = inspector.child(panel.rise(appear));
            } else if let Some(editor) = &self.editor {
                let mut form = div().rise(appear).p_5().flex().flex_col().gap_3().child(
                    text(if editor.id.is_some() {
                        "Editar host"
                    } else {
                        "Nuevo host"
                    })
                    .text_xl()
                    .font_weight(FontWeight::SEMIBOLD),
                );
                for (label, input) in [
                    ("Nombre", &editor.name),
                    ("Dirección", &editor.hostname),
                    ("Puerto", &editor.port),
                    ("Grupo (opcional)", &editor.group),
                ] {
                    form = form.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(text(label).text_xs().font_weight(FontWeight::MEDIUM))
                            .child(input.clone()),
                    );
                }
                form = form.child(self.render_group_choices(editor, &motion, window, cx));
                form = form.child(self.render_host_auth(editor, &motion, window, cx));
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
                                "cancel-editor",
                                "Cancelar",
                                Button::Secondary,
                                !self.saving,
                                &motion,
                                window,
                                cx,
                            )
                            .when(!self.saving, |button| {
                                button.on_activate(
                                    cx.listener(|this, _, _, cx| this.cancel_editor(cx)),
                                )
                            }),
                        )
                        .child(
                            button(
                                "save-host",
                                if self.saving {
                                    "Guardando…"
                                } else {
                                    "Guardar"
                                },
                                Button::Primary,
                                !self.saving,
                                &motion,
                                window,
                                cx,
                            )
                            .when(!self.saving, |button| {
                                button.on_activate(cx.listener(|this, _, _, cx| this.save_host(cx)))
                            }),
                        ),
                );
                inspector = inspector.child(form);
            } else if let Some(host) = shown_host {
                let username = self.host_username(host);
                let destination = if let Some(username) = &username {
                    format!("{username}@{}", host.hostname)
                } else {
                    host.hostname.clone()
                };
                let auth = match &host.auth {
                    Some(HostAuth::Agent) => "Agente SSH".into(),
                    Some(HostAuth::Key(_)) => "Clave privada".into(),
                    Some(HostAuth::Identity(id)) => self.identity(*id).map_or_else(
                        || "Identidad no disponible".into(),
                        |identity| identity.name.clone(),
                    ),
                    None => "Sin configurar".into(),
                };
                let mut body = div()
                    .rise(appear)
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(host_tile(host.os.as_deref(), true))
                    .child(
                        text(host.name.clone())
                            .mt_2()
                            .text_size(px(21.))
                            .font_weight(FontWeight::BOLD),
                    )
                    .child(
                        text(destination)
                            .truncate()
                            .font_family("Menlo")
                            .text_size(px(11.))
                            .text_color(rgb(MUTED)),
                    )
                    .child(text("Keyward").text_size(px(11.)).text_color(rgb(MUTED)));
                // Near the top so it is in view when asked from the context menu.
                if self.confirm_delete {
                    let shown = motion.enter("delete-confirmation", window, cx);
                    let actions = div()
                        .flex()
                        .gap_2()
                        .child(
                            button(
                                "cancel-delete",
                                "Cancelar",
                                Button::Secondary,
                                !self.saving,
                                &motion,
                                window,
                                cx,
                            )
                            .when(!self.saving, |button| {
                                button.on_activate(
                                    cx.listener(|this, _, _, cx| this.cancel_delete(cx)),
                                )
                            }),
                        )
                        .child(
                            button(
                                "confirm-delete",
                                if self.saving {
                                    "Eliminando…"
                                } else {
                                    "Eliminar"
                                },
                                Button::Danger,
                                !self.saving,
                                &motion,
                                window,
                                cx,
                            )
                            .when(!self.saving, |button| {
                                button
                                    .on_activate(cx.listener(|this, _, _, cx| this.delete_host(cx)))
                            }),
                        );
                    body = body.child(
                        div()
                            .rise(shown)
                            .mt_3()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(text("¿Eliminar este host de Keyward?").text_sm())
                            .child(actions),
                    );
                }
                body = body
                    .child(button("connect-host", if host.auth.is_some() { "Conectar" } else { "Configurar acceso" }, Button::Primary, !self.saving, &motion, window, cx)
                        .mt_3().gap_2()
                        .child(glyph(icons::TERMINAL, 16., 0xffffff)).flex_row_reverse()
                        .when(!self.saving, |button| button.on_activate(cx.listener(|this, _, window, cx| this.open_connection(window, cx)))))
                    .child(
                        div().my_3().py_3().border_y_1().border_color(rgb(LINE)).flex().flex_col().gap_2()
                            .child(field("Dirección", host.hostname.clone()))
                            .child(field("Puerto", host.port.to_string()))
                            .child(field("Usuario", username.unwrap_or("Predeterminado").to_owned()))
                            .child(field("Autenticación", auth))
                            .child(field("Grupo", host.group.clone().unwrap_or_else(|| "Sin grupo".into())))
                            .child(field("Sistema", host.os.as_deref().and_then(system::lookup)
                                .map_or("Se detecta al conectar", |system| system.label))),
                    )
                    .child(
                        div().p_3().rounded_lg().border_1().border_color(rgb(0xe7e8eb)).bg(rgb(0xf0f1f4))
                            .child(div().flex().items_center().gap_2()
                                .child(glyph(icons::SHIELD, 16., MUTED))
                                .child(text("Verificación del servidor").text_xs().font_weight(FontWeight::SEMIBOLD)))
                            .child(text("Keyward comprueba la clave del servidor antes de enviar tus credenciales.")
                                .mt_2().text_size(px(11.)).text_color(rgb(MUTED))),
                    );
                if !self.confirm_delete {
                    body = body.child(
                        motion
                            .surface(
                                "delete-host",
                                Palette::new(0xf5f6f8, 0xf6e7e9, 0xefd6db),
                                true,
                                window,
                                cx,
                            )
                            .border_1()
                            .border_color(rgb(0xf5f6f8))
                            .px_2()
                            .py_1()
                            .rounded(px(6.))
                            .mt_2()
                            .text_xs()
                            .text_color(rgb(0xa63136))
                            .cursor_pointer()
                            .child("Eliminar host…")
                            .on_activate(cx.listener(|this, _, _, cx| this.request_delete(cx))),
                    );
                }
                inspector = inspector.child(body);
            }
            // The panel keeps its width while this clips it, so nothing reflows inside.
            layout = layout.child(
                div()
                    .w(px(width))
                    .flex_shrink_0()
                    .min_h_0()
                    .flex()
                    .overflow_hidden()
                    .child(inspector),
            );
        }
        let chrome = WindowChrome::render(None, &motion, window, cx);
        let menu = self.render_menu(&motion, window, cx);
        motion.finish(window);
        root.child(chrome).child(layout).children(menu)
    }
}

impl Workspace {
    fn render_host_auth(
        &self,
        editor: &Editor,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut methods = div().flex().gap_1().p_1().rounded(px(7.)).bg(rgb(0xe9ecf1));
        for (id, label, method) in [
            ("host-auth-agent", "Agente", HostMethod::Agent),
            ("host-auth-identity", "Identidad", HostMethod::Identity),
            ("host-auth-key", "Clave", HostMethod::Key),
        ] {
            let active = editor.method == method;
            let background = if active { 0xffffff } else { 0xe9ecf1 };
            methods = methods.child(
                motion
                    .surface(
                        id,
                        Palette::new(background, 0xdfe4ec, 0xd3dae6),
                        !self.saving,
                        window,
                        cx,
                    )
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(27.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(rgb(if active { LINE } else { background }))
                    .text_xs()
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .cursor_pointer()
                    .child(label)
                    .on_activate(
                        cx.listener(move |this, _, _, cx| this.set_host_method(method, cx)),
                    ),
            );
        }

        let mut panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                text("Autenticación")
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM),
            )
            .child(methods);
        if editor.method == HostMethod::Identity {
            for (position, identity) in self.identities.iter().enumerate() {
                let id = identity.id;
                let selected = editor.identity == Some(id);
                let shown = motion.enter_nth(("host-identity-in", id as u64), position, window, cx);
                panel = panel.child(
                    motion
                        .surface(
                            ("host-identity", id as u64),
                            Palette::new(
                                if selected { 0xe3e8f1 } else { 0xfcfcfd },
                                0xe8ebf2,
                                0xd8e0ec,
                            ),
                            !self.saving,
                            window,
                            cx,
                        )
                        .when(!self.saving, |row| row.rise(shown))
                        .flex()
                        .items_center()
                        .gap_2()
                        .p_2()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgb(if selected { 0xbdc8db } else { LINE }))
                        .text_xs()
                        .cursor_pointer()
                        .child(glyph(icons::KEY, 14., MUTED))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    text(identity.name.clone())
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .truncate(),
                                )
                                .child(
                                    text(identity.username.clone())
                                        .text_color(rgb(MUTED))
                                        .truncate(),
                                ),
                        )
                        .when(selected, |row| {
                            row.child(text("✓").text_color(rgb(0x455873)))
                        })
                        .on_activate(
                            cx.listener(move |this, _, _, cx| this.select_host_identity(id, cx)),
                        ),
                );
            }
            if self.identities.is_empty() {
                panel = panel.child(
                    text("Crea una identidad con el usuario y la contraseña del servidor.")
                        .text_xs()
                        .text_color(rgb(MUTED)),
                );
            }
            return panel.child(
                button(
                    "inline-new-identity",
                    "Nueva identidad…",
                    Button::Secondary,
                    !self.saving,
                    motion,
                    window,
                    cx,
                )
                .on_activate(
                    cx.listener(|this, _, window, cx| this.open_identity_editor(None, window, cx)),
                ),
            );
        }

        let shown = motion.enter(("host-auth-body", editor.method as u64), window, cx);
        let fields = div().rise(shown).flex().flex_col().gap_2().child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    text("Usuario (opcional)")
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM),
                )
                .child(editor.username.clone()),
        );
        let fields = match editor.method {
            HostMethod::Agent => fields.child(
                text("Usa las claves disponibles en tu agente SSH.")
                    .text_xs()
                    .text_color(rgb(MUTED)),
            ),
            HostMethod::Key => fields
                .child(
                    button(
                        "host-choose-key",
                        if editor.key.is_some() {
                            "Cambiar archivo…"
                        } else {
                            "Elegir clave privada…"
                        },
                        Button::Secondary,
                        !self.saving,
                        motion,
                        window,
                        cx,
                    )
                    .on_activate(cx.listener(|this, _, _, cx| this.choose_host_key(cx))),
                )
                .when_some(
                    editor.key.as_ref().and_then(|path| path.file_name()),
                    |fields, name| {
                        fields.child(
                            text(name.to_string_lossy().into_owned())
                                .text_xs()
                                .text_color(rgb(MUTED))
                                .truncate(),
                        )
                    },
                ),
            HostMethod::Identity => fields,
        };
        panel.child(fields)
    }
}
