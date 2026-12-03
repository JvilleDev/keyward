//! Native, local-first workspace presentation: the window, its sidebar, the side
//! panel and the host inventory.
use std::{path::Path, time::Duration};

use gpui::{
    BoxShadow, ClickEvent, Context, Div, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent,
    SharedString, Window, div, point, prelude::*, px, rgb,
};

use crate::{
    branding,
    host_trust::Pin,
    hosts::Host,
    icons,
    menus::Action,
    motion::{ActivateControl, MotionFrame, Palette, Rise},
    system,
    theme::*,
    widgets::*,
    window_chrome::WindowChrome,
    workspace::{View, Workspace},
};

pub(crate) const SIDEBAR_WIDTH: f32 = 200.;
const PANEL_WIDTH: f32 = 320.;
/// How long the side panel takes to open or close.
const PANEL_TIME: Duration = Duration::from_millis(240);
const PAGE_PADDING: f32 = 24.;

/// What the side panel shows.
pub(crate) struct Panel {
    /// Changes whenever the content is a different one, so it animates in.
    pub(crate) key: String,
    pub(crate) title: SharedString,
    /// Where the back link leads, for a form opened from another one.
    pub(crate) back: Option<SharedString>,
    pub(crate) closable: bool,
    pub(crate) body: Div,
    pub(crate) footer: Option<Div>,
}

/// A path as people write it, with the home folder as `~`.
pub(crate) fn home_path(path: &Path) -> String {
    dirs::home_dir()
        .and_then(|home| path.strip_prefix(home).ok())
        .map_or_else(
            || path.display().to_string(),
            |rest| format!("~/{}", rest.display()),
        )
}

/// `user@address`, with the port only when it is not the usual one.
pub(crate) fn destination(host: &Host, username: Option<&str>) -> String {
    let user = username.map(|name| format!("{name}@")).unwrap_or_default();
    let port = if host.port == 22 {
        String::new()
    } else {
        format!(":{}", host.port)
    };
    format!("{user}{}{port}", host.hostname)
}

/// Title row of a page, with its actions on the right.
pub(crate) fn page_header(
    title: impl Into<SharedString>,
    count: Option<usize>,
    detail: Option<&'static str>,
    crumbs: Option<Div>,
    actions: Div,
) -> Div {
    div()
        .flex()
        .items_end()
        .justify_between()
        .gap_4()
        .px(px(PAGE_PADDING))
        .pt(px(18.))
        .pb(px(14.))
        .child(
            div()
                .min_w_0()
                .when_some(crumbs, |column, crumbs| column.child(crumbs))
                .child(
                    div()
                        .flex()
                        .items_end()
                        .gap_2()
                        .child(
                            text(title)
                                .min_w_0()
                                .truncate()
                                .text_size(px(20.))
                                .line_height(px(26.))
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .when_some(count, |row, count| {
                            row.child(
                                text(count.to_string())
                                    .line_height(px(22.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(INK3)),
                            )
                        }),
                )
                .when_some(detail, |column, detail| {
                    column.child(paragraph(detail).mt(px(2.)))
                }),
        )
        .child(actions.flex().flex_shrink_0().items_center().gap_2())
}

/// The frame of a list: a white box with a header row.
pub(crate) fn table() -> Div {
    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .rounded(px(8.))
        .overflow_hidden()
        .border_1()
        .border_color(rgb(LINE))
        .bg(rgb(SURFACE))
}

pub(crate) fn table_header() -> Div {
    div()
        .h(px(32.))
        .px(px(13.))
        .flex()
        .items_center()
        .gap_3()
        .bg(rgb(SUNKEN))
        .border_b_1()
        .border_color(rgb(LINE))
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(INK2))
}

pub(crate) fn column(width: f32) -> Div {
    div()
        .w(px(width))
        .flex_shrink_0()
        .min_w_0()
        .flex()
        .items_center()
}

pub(crate) fn row_palette(selected: bool) -> (Palette, u32) {
    if selected {
        (
            Palette::new(ACCENT_TINT, ACCENT_TINT, 0xdce5fa),
            ACCENT_TINT,
        )
    } else {
        (Palette::new(SURFACE, HOVER, PRESSED), SURFACE)
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(id) = self.pending_connect.take() {
            cx.defer_in(window, move |this, window, cx| {
                this.perform(Action::ConnectHost(id), window, cx)
            });
        }
        let motion = MotionFrame::new(window);
        let root = div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::action_new_host))
            .on_action(cx.listener(Self::action_find))
            .on_action(cx.listener(Self::action_save))
            .on_action(cx.listener(Self::action_escape))
            .on_action(cx.listener(Self::action_next))
            .on_action(cx.listener(Self::action_previous))
            // Return connects to the selected host while nothing else has the keyboard.
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "enter"
                    && this.view == View::Hosts
                    && this.focus.is_focused(window)
                    && this.editor.is_none()
                    && this.group_editor.is_none()
                    && !this.confirm_delete
                {
                    this.open_connection(window, cx);
                }
            }))
            .bg(rgb(GROUND))
            .text_color(rgb(INK))
            .font_family(branding::UI_FONT)
            .text_size(px(13.));
        let sidebar = self.render_sidebar(&motion, window, cx);
        let layout = div().flex().flex_1().min_h_0().child(sidebar);

        let mut panel_width = 0.;
        let (chrome, layout) = match self.view {
            View::Sessions => {
                let tabs = self.render_session_tabs(&motion, window, cx);
                let chrome =
                    WindowChrome::render(Some((px(SIDEBAR_WIDTH), tabs)), &motion, window, cx);
                let shown = motion.enter("view-sessions", window, cx);
                let sessions = self.render_sessions(&motion, window, cx).rise(shown);
                (chrome, layout.child(sessions))
            }
            View::Monitor => {
                let chrome = WindowChrome::render(None, &motion, window, cx);
                let shown = motion.enter("view-monitor", window, cx);
                let monitor = self.render_monitor(&motion, window, cx).rise(shown);
                (chrome, layout.child(monitor))
            }
            View::Updates => {
                let chrome = WindowChrome::render(None, &motion, window, cx);
                let shown = motion.enter("view-updates", window, cx);
                let updates = self.render_updates(&motion, window, cx).rise(shown);
                (chrome, layout.child(updates))
            }
            View::Hosts | View::Identities => {
                let chrome = WindowChrome::render(None, &motion, window, cx);
                let hosts_view = self.view == View::Hosts;
                // Identities only use the panel for their own form.
                let open = self.identity_editor.is_some()
                    || hosts_view
                        && (self.selected_host().is_some()
                            || self.editor.is_some()
                            || self.group_editor.is_some());
                // Each view opens and closes its panel on its own.
                let key = if hosts_view {
                    "inspector-width"
                } else {
                    "identity-panel-width"
                };
                let target = if open { PANEL_WIDTH } else { 0. };
                let width = motion.tween(key, 0., target, PANEL_TIME, Duration::ZERO, window, cx);
                panel_width = target;
                if hosts_view && open {
                    self.inspected = self.selected;
                }
                let view_key = if hosts_view {
                    "view-hosts"
                } else {
                    "view-identities"
                };
                let shown = motion.enter(view_key, window, cx);
                let main = if hosts_view {
                    self.render_hosts(open, &motion, window, cx)
                } else {
                    self.render_identities(&motion, window, cx)
                };
                let mut layout = layout.child(main.rise(shown));
                if (open || width > 0.)
                    && let Some(panel) = self.side_panel(open, &motion, window, cx)
                {
                    let panel = self.render_panel(panel, &motion, window, cx);
                    // The panel keeps its width while this clips it, so nothing reflows inside.
                    layout = layout.child(
                        div()
                            .w(px(width))
                            .flex_shrink_0()
                            .min_h_0()
                            .flex()
                            .overflow_hidden()
                            .child(panel),
                    );
                }
                (chrome, layout)
            }
        };
        let toasts = self.render_toasts(SIDEBAR_WIDTH, panel_width, &motion, window, cx);
        let menu = self.render_menu(&motion, window, cx);
        motion.finish(window);
        root.child(chrome)
            .child(layout)
            .child(toasts)
            .children(menu)
    }
}

impl Workspace {
    fn render_sidebar(
        &mut self,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut nav = div().flex().flex_col().gap(px(2.));
        for (id, label, icon, view) in [
            ("nav-hosts", "Hosts", icons::SERVER, View::Hosts),
            ("nav-sessions", "Sesiones", icons::TERMINAL, View::Sessions),
            ("nav-monitor", "Monitor", icons::ACTIVITY, View::Monitor),
            (
                "nav-identities",
                "Identidades",
                icons::KEY,
                View::Identities,
            ),
        ] {
            let in_group = view == View::Hosts && self.group.is_some();
            let current = self.view == view;
            let active = current && !in_group;
            let count = match view {
                View::Hosts => Some(self.hosts.len()),
                View::Sessions => Some(self.ssh.len()),
                View::Identities => Some(self.identities.len()),
                View::Monitor | View::Updates => None,
            };
            let attention = view == View::Sessions && self.ssh.needs_attention();
            nav = nav.child(
                sidebar_item(id, icon, label, active, 30., motion, window, cx)
                    .when(current, |item| item.font_weight(FontWeight::SEMIBOLD))
                    .when(attention, |item| item.child(dot(Tone::Warn)))
                    .when_some(count, |item, count| item.child(counter(count)))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.show_view(view, window, cx)),
                    )
                    .on_action(cx.listener(move |this, _: &ActivateControl, window, cx| {
                        this.show_view(view, window, cx)
                    })),
            );
        }

        let mut groups = div()
            .id("sidebar-groups")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(1.));
        if self.groups.is_empty() {
            groups = groups.child(
                paragraph("Aún no hay grupos.")
                    .px(px(10.))
                    .text_size(px(12.)),
            );
        }
        for (position, name) in self.groups.clone().into_iter().enumerate() {
            let active = self.view == View::Hosts && self.group.as_ref() == Some(&name);
            let count = self
                .hosts
                .iter()
                .filter(|host| host.group.as_ref() == Some(&name))
                .count();
            let (open, key_open, menu) = (name.clone(), name.clone(), name.clone());
            groups = groups.child(
                sidebar_item(
                    ("group", position),
                    icons::GROUP,
                    name,
                    active,
                    28.,
                    motion,
                    window,
                    cx,
                )
                .flex_shrink_0()
                .text_size(px(12.5))
                .child(counter(count))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.open_group_menu(menu.clone(), event.position, window, cx)
                    }),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.show_group(open.clone(), cx)))
                .on_action(cx.listener(move |this, _: &ActivateControl, _, cx| {
                    this.show_group(key_open.clone(), cx)
                })),
            );
        }

        let current = self.view == View::Updates;
        let updates = sidebar_item(
            "nav-updates",
            icons::IMPORT,
            "Actualizaciones",
            current,
            30.,
            motion,
            window,
            cx,
        )
        .flex_shrink_0()
        .mt_1()
        .when(current, |item| item.font_weight(FontWeight::SEMIBOLD))
        .when(self.updates.pending(), |item| item.child(dot(Tone::Info)))
        .on_click(cx.listener(|this, _, window, cx| this.show_view(View::Updates, window, cx)))
        .on_action(cx.listener(|this, _: &ActivateControl, window, cx| {
            this.show_view(View::Updates, window, cx)
        }));

        div()
            .w(px(SIDEBAR_WIDTH))
            .flex_shrink_0()
            .min_h_0()
            .bg(rgb(CHROME))
            .border_r_1()
            .border_color(rgb(LINE))
            .px_2()
            .pt_3()
            .pb(px(10.))
            .flex()
            .flex_col()
            .child(nav)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mt(px(18.))
                    .mb_1()
                    .pl_2()
                    .pr(px(2.))
                    .child(section("Grupos").text_size(px(11.5)))
                    .child(
                        icon_button(
                            "new-group",
                            icons::PLUS,
                            "Nuevo grupo",
                            22.,
                            CHROME,
                            motion,
                            window,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_group_editor(None, window, cx)
                        })),
                    ),
            )
            .child(groups)
            .child(
                div()
                    .id("openssh-pending")
                    .h(px(30.))
                    .flex_shrink_0()
                    .mt_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .rounded(px(6.))
                    .border_1()
                    .border_dashed()
                    .border_color(rgb(LINE_STRONG))
                    .text_color(rgb(INK2))
                    .child(glyph(icons::FILE_KEY, 15., INK2))
                    .child(mono("~/.ssh/config").flex_1().text_size(px(11.5)))
                    .child(badge("Pronto", Tone::Neutral, None))
                    .tooltip(tip("Leer ~/.ssh/config aún no está disponible", None)),
            )
            .child(updates)
    }

    /// Switches screens from the sidebar; "Hosts" also leaves the open group.
    fn show_view(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        if view == View::Hosts && self.view == View::Hosts && self.group.is_some() {
            self.open_group(None, cx);
            return;
        }
        if view == View::Hosts && !self.saving {
            self.group = None;
        }
        self.switch_view(view, cx);
        if view == View::Sessions {
            self.focus_active_session(window, cx);
        }
    }

    fn show_group(&mut self, name: String, cx: &mut Context<Self>) {
        self.switch_view(View::Hosts, cx);
        self.open_group(Some(name), cx);
    }

    fn search_box(&self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> Div {
        use gpui::Focusable;
        let focused = self.search.read(cx).focus_handle(cx).is_focused(window);
        let empty = self.search.read(cx).value().is_empty();
        div()
            .w(px(width))
            .h(px(30.))
            .flex()
            .items_center()
            .gap_2()
            .pl(px(10.))
            .pr(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(if focused { ACCENT } else { LINE_STRONG }))
            .bg(rgb(SURFACE))
            .when(focused, |search| search.shadow(halo(ACCENT)))
            .child(glyph(icons::SEARCH, 15., INK3))
            .child(div().flex_1().min_w_0().child(self.search.clone()))
            .map(|search| {
                if empty {
                    search.child(kbd(keys("⌘K", "Ctrl+Shift+K"), false))
                } else {
                    search.child(
                        div()
                            .id("clear-search")
                            .size(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.))
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(PRESSED)))
                            .child(glyph(icons::WINDOW_CLOSE, 12., INK3))
                            .on_click(cx.listener(|this, _, _, cx| this.clear_search(cx))),
                    )
                }
            })
    }

    fn clear_search(&mut self, cx: &mut Context<Self>) {
        self.search
            .update(cx, |search, cx| search.set_value("", cx));
        self.reconcile_selection(cx);
        cx.notify();
    }

    fn render_hosts(
        &mut self,
        panel_open: bool,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let visible = self.visible_hosts(cx);
        let query = self.search.read(cx).value().trim().to_owned();
        let panel = if panel_open { PANEL_WIDTH } else { 0. };
        let available =
            f32::from(window.viewport_size().width) - SIDEBAR_WIDTH - panel - 2. * PAGE_PADDING;
        let enabled = !self.saving;
        let main = div().flex_1().min_w_0().min_h_0().flex().flex_col();

        let search = self.search_box(if available < 560. { 150. } else { 210. }, window, cx);
        let main = match self.group.clone() {
            Some(group) => {
                let total = self
                    .hosts
                    .iter()
                    .filter(|host| host.group.as_ref() == Some(&group))
                    .count();
                let (rename, create) = (group.clone(), group.clone());
                let crumbs = div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .mb(px(3.))
                    .text_size(px(12.))
                    .child(
                        div()
                            .id("all-hosts")
                            .cursor_pointer()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(ACCENT))
                            .child("Hosts")
                            .on_click(cx.listener(|this, _, _, cx| this.open_group(None, cx))),
                    )
                    .child(glyph(icons::CHEVRON_RIGHT, 12., INK3))
                    .child(text("Grupo").text_color(rgb(INK2)));
                let mut actions = div();
                // The group's own actions give way to an open panel.
                if !panel_open {
                    actions = actions.child(search);
                }
                actions = actions
                    .child(
                        button("edit-group", "Editar grupo", Kind::Secondary)
                            .icon(icons::PENCIL)
                            .enabled(enabled)
                            .run(motion, window, cx, move |this, window, cx| {
                                this.open_group_editor(Some(rename.clone()), window, cx)
                            }),
                    )
                    .when(!panel_open, |actions| {
                        actions.child(
                            button("new-host", "Nuevo host aquí", Kind::Primary)
                                .icon(icons::PLUS)
                                .enabled(enabled)
                                .run(motion, window, cx, move |this, window, cx| {
                                    this.perform(Action::NewHostInGroup(create.clone()), window, cx)
                                }),
                        )
                    });
                main.child(page_header(group, Some(total), None, Some(crumbs), actions))
            }
            None => {
                let mut actions = div();
                if !self.hosts.is_empty() {
                    actions = actions.child(search).child(
                        button("new-host", "Nuevo host", Kind::Primary)
                            .icon(icons::PLUS)
                            .shortcut(keys("⌘N", "Ctrl+Shift+N"))
                            .enabled(enabled)
                            .run(motion, window, cx, |this, window, cx| {
                                this.new_host(window, cx)
                            }),
                    );
                }
                let count = (!self.hosts.is_empty()).then_some(self.hosts.len());
                main.child(page_header("Hosts", count, None, None, actions))
            }
        };

        // Changing group brings the list in again.
        let scope = format!("scope-{:?}", self.group);
        let shown = motion.enter(SharedString::from(scope), window, cx);
        let body = if visible.is_empty() {
            let placeholder = if !query.is_empty() {
                empty(
                    icons::SEARCH,
                    format!("Ningún host coincide con «{query}»"),
                    "La búsqueda mira el nombre, la dirección, el usuario, el grupo y el puerto.",
                    button("clear-matches", "Limpiar búsqueda", Kind::Secondary).run(
                        motion,
                        window,
                        cx,
                        |this, _, cx| this.clear_search(cx),
                    ),
                )
            } else if let Some(group) = self.group.clone() {
                let create = group.clone();
                empty(
                    icons::GROUP,
                    format!("{group} no tiene hosts"),
                    "Crea uno aquí o mueve un host existente desde su menú contextual, en Asignar grupo.",
                    button("empty-new", "Nuevo host aquí", Kind::Primary)
                        .icon(icons::PLUS)
                        .enabled(enabled)
                        .run(motion, window, cx, move |this, window, cx| {
                            this.perform(Action::NewHostInGroup(create.clone()), window, cx)
                        }),
                )
            } else {
                let actions = div()
                    .flex()
                    .gap_2()
                    .child(
                        button("empty-new", "Nuevo host", Kind::Primary)
                            .icon(icons::PLUS)
                            .shortcut(keys("⌘N", "Ctrl+Shift+N"))
                            .enabled(enabled)
                            .run(motion, window, cx, |this, window, cx| {
                                this.new_host(window, cx)
                            }),
                    )
                    .child(
                        button("empty-identity", "Crear una identidad", Kind::Secondary)
                            .icon(icons::KEY)
                            .enabled(enabled)
                            .run(motion, window, cx, |this, window, cx| {
                                this.switch_view(View::Identities, cx);
                                this.open_identity_editor(None, window, cx);
                            }),
                    );
                empty(
                    icons::SERVER,
                    "Añade tu primer host",
                    "Guarda la dirección de un servidor y cómo acceder a él. Después te conectas con un clic, desde Hosts o desde su menú contextual.",
                    actions,
                )
            };
            placeholder.rise(shown).into_any_element()
        } else {
            let show_group = self.group.is_none() && available >= 640.;
            let show_access = available >= 450.;
            let show_connect = !panel_open && available >= 640.;
            let sort = div()
                .id("sort-name")
                .flex_1()
                .flex()
                .items_center()
                .gap_1()
                .cursor_pointer()
                .child("Nombre")
                .child(glyph(
                    if self.sort_ascending {
                        icons::CHEVRON_UP
                    } else {
                        icons::CHEVRON_DOWN
                    },
                    12.,
                    INK2,
                ))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_sort(cx)));
            let mut list = table().child(
                table_header()
                    .child(sort)
                    .when(show_group, |row| row.child(column(130.).child("Grupo")))
                    .when(show_access, |row| row.child(column(150.).child("Acceso")))
                    .child(column(128.).child("Sesión"))
                    .when(show_connect, |row| row.child(column(92.))),
            );
            for (position, host) in visible.iter().enumerate() {
                let id = host.id;
                let selected = self.selected == Some(id);
                let (palette, fill) = row_palette(selected);
                let shown = motion.enter_nth(("host-row", id as u64), position, window, cx);
                let username = self.host_username(host).map(str::to_owned);
                let group_name = SharedString::from(format!("host-{id}"));
                let connect = show_connect.then(|| {
                    column(92.).justify_end().child(
                        div()
                            .invisible()
                            .group_hover(group_name.clone(), |style| style.visible())
                            .child(
                                button(("row-connect", id as u64), "Conectar", Kind::Secondary)
                                    .icon(icons::TERMINAL)
                                    .small()
                                    .enabled(enabled && host.identity.is_some())
                                    .run(motion, window, cx, move |this, window, cx| {
                                        cx.stop_propagation();
                                        this.perform(Action::ConnectHost(id), window, cx)
                                    }),
                            ),
                    )
                });
                let session = self.ssh.status_for(id);
                let pulse = motion.cycle_if(session.is_some_and(|(_, tone)| tone == Tone::Info));
                if position > 0 {
                    list = list.child(divider());
                }
                list = list.child(
                    motion
                        .surface(("host", id as u64), palette, true, window, cx)
                        .rise(shown)
                        .group(group_name)
                        .h(px(48.))
                        .px_3()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_3()
                        .border_1()
                        .border_color(rgb(fill))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.select_host(id, cx)))
                        .on_action(cx.listener(move |this, _: &ActivateControl, window, cx| {
                            if this.selected == Some(id) {
                                this.open_connection(window, cx);
                            } else {
                                this.select_host(id, cx);
                            }
                        }))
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
                                .gap(px(10.))
                                .child(host_tile(host.os.as_deref(), 28.))
                                .child(
                                    div()
                                        .min_w_0()
                                        .child(
                                            text(host.name.clone())
                                                .truncate()
                                                .font_weight(FontWeight::SEMIBOLD),
                                        )
                                        .child(
                                            mono(destination(host, username.as_deref()))
                                                .truncate()
                                                .text_size(px(11.5))
                                                .text_color(rgb(if selected {
                                                    INK2
                                                } else {
                                                    INK3
                                                })),
                                        ),
                                ),
                        )
                        .when(show_group, |row| {
                            row.child(
                                column(130.).child(match &host.group {
                                    Some(group) => text(group.clone())
                                        .truncate()
                                        .text_size(px(12.5))
                                        .text_color(rgb(INK2)),
                                    None => dash(),
                                }),
                            )
                        })
                        .when(show_access, |row| {
                            let (icon, label, warn) = self.access_summary(host);
                            let color = if warn { WARN } else { INK2 };
                            row.child(
                                column(150.)
                                    .gap(px(6.))
                                    .child(glyph(icon, 14., if warn { WARN } else { INK3 }))
                                    .child(
                                        text(label)
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(12.5))
                                            .text_color(rgb(color)),
                                    ),
                            )
                        })
                        .child(column(128.).child(match session {
                            Some((label, tone)) => status(label, tone, pulse).text_size(px(12.5)),
                            None => dash(),
                        }))
                        .children(connect),
                );
            }
            div()
                .id("host-list")
                .rise(shown)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .px(px(PAGE_PADDING))
                .pb(px(20.))
                .child(list)
                .into_any_element()
        };
        // Rows stop the event, so this covers the empty space.
        main.child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, event: &MouseDownEvent, window, cx| {
                        this.open_inventory_menu(event.position, window, cx)
                    }),
                )
                .child(body),
        )
    }

    /// Icon and words for how a host logs in, and whether that needs attention.
    fn access_summary(&self, host: &Host) -> (&'static str, String, bool) {
        let Some(id) = host.identity else {
            return (icons::ALERT, "Sin configurar".into(), true);
        };
        self.identity(id).map_or_else(
            || (icons::ALERT, "Identidad no disponible".into(), true),
            |identity| {
                let icon = if identity.key.is_some() {
                    icons::KEY
                } else {
                    icons::USER
                };
                (icon, identity.name.clone(), false)
            },
        )
    }

    /// The form or details the side panel holds right now.
    fn side_panel(
        &mut self,
        open: bool,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Panel> {
        if self.identity_editor.is_some() {
            return self.identity_panel(motion, window, cx);
        }
        if self.view != View::Hosts {
            return None;
        }
        if self.group_editor.is_some() {
            return self.group_panel(motion, window, cx);
        }
        if self.editor.is_some() {
            return self.host_panel(motion, window, cx);
        }
        // While closing, keep showing the host that is on its way out.
        let host = self
            .selected_host()
            .or_else(|| {
                let id = self.inspected.filter(|_| !open)?;
                self.hosts.iter().find(|host| host.id == id)
            })?
            .clone();
        Some(self.details_panel(host, motion, window, cx))
    }

    fn render_panel(
        &mut self,
        panel: Panel,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let appear = motion.enter(SharedString::from(panel.key.clone()), window, cx);
        let back = panel.back.map(|label| {
            div()
                .id("panel-back")
                .flex()
                .items_center()
                .gap(px(3.))
                .cursor_pointer()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(ACCENT))
                .child(glyph(icons::CHEVRON_LEFT, 13., ACCENT))
                .child(text(label).truncate())
                .on_click(cx.listener(|this, _, _, cx| this.cancel_editor(cx)))
        });
        let tall = back.is_some();
        let header = div()
            .h(px(if tall { 56. } else { 48. }))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .pl_5()
            .pr_3()
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                div().min_w_0().children(back).child(
                    text(panel.title)
                        .truncate()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD),
                ),
            )
            .when(panel.closable, |header| {
                header.child(
                    icon_button(
                        "close-panel",
                        icons::WINDOW_CLOSE,
                        "Cerrar panel (Esc)",
                        26.,
                        SURFACE,
                        motion,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.close_panel(cx))),
                )
            });
        div()
            .w(px(PANEL_WIDTH))
            .flex_shrink_0()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(rgb(SURFACE))
            .border_l_1()
            .border_color(rgb(LINE))
            .child(header)
            .child(
                div()
                    .id("panel-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        panel
                            .body
                            .rise(appear)
                            .px_5()
                            .py(px(18.))
                            .flex()
                            .flex_col()
                            .gap_4(),
                    ),
            )
            .when_some(panel.footer, |column, footer| {
                column.child(
                    footer
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .px_4()
                        .py_3()
                        .border_t_1()
                        .border_color(rgb(LINE))
                        .bg(rgb(GROUND)),
                )
            })
    }

    fn close_panel(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        if self.editor.is_none() && self.group_editor.is_none() && self.identity_editor.is_none() {
            self.selected = None;
            self.confirm_delete = false;
            cx.notify();
        } else {
            self.cancel_editor(cx);
        }
    }

    fn details_panel(
        &mut self,
        host: Host,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Panel {
        let id = host.id;
        let enabled = !self.saving;
        let username = self.host_username(&host).map(str::to_owned);
        let identity = host
            .identity
            .and_then(|id| self.identity(id))
            .map(|identity| identity.name.clone());
        let access = match (&identity, host.identity) {
            (Some(name), _) => format!("Identidad · {name}"),
            (None, Some(_)) => "Identidad no disponible".to_owned(),
            (None, None) => "Sin configurar".to_owned(),
        };
        let pin = self.pin_for(&host.hostname, host.port);
        let (pin_label, pin_tone) = match pin {
            Ok(Pin::Keyward) => ("Guardada en Keyward", Tone::Ok),
            Ok(Pin::KnownHosts) => ("Conocida en known_hosts", Tone::Ok),
            Ok(Pin::Missing) => ("Sin verificar todavía", Tone::Neutral),
            Err(_) => ("No se pudo comprobar", Tone::Warn),
        };

        let heading = div()
            .flex()
            .items_center()
            .gap_3()
            .child(host_tile(host.os.as_deref(), 40.))
            .child(
                div()
                    .min_w_0()
                    .child(
                        text(host.name.clone())
                            .truncate()
                            .text_size(px(17.))
                            .line_height(px(22.))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        mono(destination(&host, username.as_deref()))
                            .truncate()
                            .text_color(rgb(INK2)),
                    ),
            );

        let actions = if self.confirm_delete {
            let kept = identity.as_ref().map_or_else(
                || "La huella guardada se conserva.".to_owned(),
                |name| format!("La identidad «{name}» y la huella guardada se conservan."),
            );
            let shown = motion.enter("delete-confirmation", window, cx);
            confirmation(
                format!("¿Eliminar {}?", host.name),
                format!("Se borra de Keyward con su configuración. {kept} No se puede deshacer."),
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        button("cancel-delete", "Cancelar", Kind::Secondary)
                            .shortcut("Esc")
                            .enabled(enabled)
                            .run(motion, window, cx, |this, _, cx| this.cancel_delete(cx)),
                    )
                    .child(
                        button(
                            "confirm-delete",
                            if self.saving {
                                "Eliminando…"
                            } else {
                                "Eliminar host"
                            },
                            Kind::Danger,
                        )
                        .icon(icons::TRASH)
                        .working(self.saving)
                        .run(motion, window, cx, |this, _, cx| this.delete_host(cx)),
                    ),
            )
            .rise(shown)
        } else if host.identity.is_none() {
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(banner(
                    Tone::Warn,
                    "Falta la identidad",
                    Some(
                        format!("Elige una identidad para poder conectar a {}.", host.name).into(),
                    ),
                ))
                .child(
                    button("configure-host", "Configurar acceso", Kind::Primary)
                        .icon(icons::KEY)
                        .enabled(enabled)
                        .run(motion, window, cx, |this, window, cx| {
                            this.edit_host(window, cx)
                        }),
                )
        } else {
            div()
                .flex()
                .gap_2()
                .child(
                    button("connect-host", "Conectar", Kind::Primary)
                        .icon(icons::TERMINAL)
                        .shortcut("↩")
                        .enabled(enabled)
                        .run(motion, window, cx, |this, window, cx| {
                            this.open_connection(window, cx)
                        })
                        .flex_1(),
                )
                .child(
                    button("edit-host", "Editar", Kind::Secondary)
                        .icon(icons::PENCIL)
                        .enabled(enabled)
                        .run(motion, window, cx, |this, window, cx| {
                            this.edit_host(window, cx)
                        }),
                )
                .child(
                    icon_button(
                        "host-more",
                        icons::MORE,
                        "Más acciones del host",
                        32.,
                        SURFACE,
                        motion,
                        window,
                        cx,
                    )
                    .border_color(rgb(LINE_STRONG))
                    .on_click(cx.listener(
                        move |this, event: &ClickEvent, window, cx| {
                            this.open_host_menu(id, event.position(), window, cx)
                        },
                    )),
                )
        };

        let block = |title: &'static str| div().flex().flex_col().gap(px(9.)).child(section(title));
        let user = username.map_or_else(
            || "Lo decide la identidad".to_owned(),
            |name| format!("{name} · de la identidad"),
        );
        let mut body = div()
            .child(heading)
            .child(actions)
            .child(
                block("Conexión")
                    .child(pair("Dirección", mono(host.hostname.clone())))
                    .child(pair("Puerto", mono(host.port.to_string())))
                    .child(pair("Usuario", text(user)))
                    .child(pair("Acceso", text(access).truncate())),
            )
            .child(
                block("Organización")
                    .child(pair(
                        "Grupo",
                        text(host.group.clone().unwrap_or_else(|| "Sin grupo".into())),
                    ))
                    .child(pair(
                        "Sistema",
                        text(
                            host.os
                                .as_deref()
                                .and_then(system::lookup)
                                .map_or("Se detecta al conectar", |system| system.label),
                        ),
                    )),
            )
            .child(block("Seguridad").child(pair(
                "Huella",
                status(pin_label, pin_tone, 1.).text_size(px(12.5)),
            )));
        if !self.confirm_delete {
            body = body.child(divider()).child(
                div().flex().child(
                    button("delete-host", "Eliminar host…", Kind::DangerGhost)
                        .icon(icons::TRASH)
                        .small()
                        .enabled(enabled)
                        .run(motion, window, cx, |this, _, cx| this.request_delete(cx)),
                ),
            );
        }
        Panel {
            key: format!("panel-host-{id}"),
            title: "Detalles del host".into(),
            back: None,
            closable: true,
            body,
            footer: None,
        }
    }
}

fn dash() -> Div {
    text("—").text_color(rgb(INK3))
}

fn counter(count: usize) -> Div {
    text(count.to_string())
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(INK2))
}

#[allow(clippy::too_many_arguments)]
fn sidebar_item(
    id: impl Into<gpui::ElementId>,
    icon: &'static str,
    label: impl Into<SharedString>,
    active: bool,
    height: f32,
    motion: &MotionFrame,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<Div> {
    let fill = if active { SURFACE } else { CHROME };
    let palette = if active {
        Palette::new(SURFACE, SURFACE, PRESSED)
    } else {
        Palette::new(CHROME, 0xe2e6ec, 0xd8dde5)
    };
    motion
        .surface(id, palette, true, window, cx)
        .h(px(height))
        .flex()
        .items_center()
        .gap(px(9.))
        .px_2()
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(if active { LINE } else { fill }))
        .cursor_pointer()
        .text_color(rgb(if active { INK } else { INK2 }))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .when(active, |item| {
            item.shadow(vec![BoxShadow {
                color: gpui::Rgba {
                    a: 0.05,
                    ..rgb(0x101828)
                }
                .into(),
                offset: point(px(0.), px(1.)),
                blur_radius: px(1.),
                spread_radius: px(0.),
            }])
        })
        .child(glyph(icon, 16., if active { ACCENT } else { INK2 }))
        .child(text(label).flex_1().min_w_0().truncate())
}
