//! The context menu shared by every screen. `menus` decides what goes in it.
use std::time::Duration;

use gpui::{
    App, Context, Div, FocusHandle, KeyBinding, MouseButton, Pixels, Point, SharedString, Size,
    Window, actions, deferred, div, point, prelude::*, px, rgb,
};

use crate::{
    icons,
    menus::Action,
    motion::MotionFrame,
    theme::*,
    widgets::{glyph, pop_shadow, text},
    workspace::Workspace,
};

actions!(
    keyward_menu,
    [Previous, Next, Expand, Collapse, Confirm, Cancel]
);

const WIDTH: f32 = 236.;
const ROW: f32 = 26.;
const SEPARATOR: f32 = 9.;
const PADDING: f32 = 5.;
const BORDER: f32 = 1.;
const MARGIN: f32 = 6.;
/// Menus should feel instant.
const MENU_TIME: Duration = Duration::from_millis(130);

pub(crate) fn bind_keys(cx: &mut App) {
    let context = Some("KeywardMenu");
    cx.bind_keys([
        KeyBinding::new("up", Previous, context),
        KeyBinding::new("down", Next, context),
        KeyBinding::new("right", Expand, context),
        KeyBinding::new("left", Collapse, context),
        KeyBinding::new("enter", Confirm, context),
        KeyBinding::new("space", Confirm, context),
        KeyBinding::new("escape", Cancel, context),
        KeyBinding::new("tab", Cancel, context),
    ]);
}

pub(crate) enum Entry {
    Separator,
    Item(Item),
}

pub(crate) struct Item {
    label: SharedString,
    target: Target,
    shortcut: &'static str,
    enabled: bool,
    danger: bool,
    checked: bool,
}

enum Target {
    Run(Action),
    Submenu(Vec<Entry>),
}

impl Entry {
    fn item(label: impl Into<SharedString>, target: Target) -> Self {
        Self::Item(Item {
            label: label.into(),
            target,
            shortcut: "",
            enabled: true,
            danger: false,
            checked: false,
        })
    }

    pub(crate) fn action(label: impl Into<SharedString>, action: Action) -> Self {
        Self::item(label, Target::Run(action))
    }

    pub(crate) fn submenu(label: impl Into<SharedString>, entries: Vec<Entry>) -> Self {
        Self::item(label, Target::Submenu(entries))
    }

    fn with(mut self, change: impl FnOnce(&mut Item)) -> Self {
        if let Self::Item(item) = &mut self {
            change(item);
        }
        self
    }

    pub(crate) fn shortcut(self, shortcut: &'static str) -> Self {
        self.with(|item| item.shortcut = shortcut)
    }

    pub(crate) fn enabled(self, enabled: bool) -> Self {
        self.with(|item| item.enabled = enabled)
    }

    pub(crate) fn danger(self) -> Self {
        self.with(|item| item.danger = true)
    }

    pub(crate) fn checked(self, checked: bool) -> Self {
        self.with(|item| item.checked = checked)
    }

    fn height(&self) -> f32 {
        match self {
            Self::Separator => SEPARATOR,
            Self::Item(_) => ROW,
        }
    }

    fn selectable(&self) -> Option<&Item> {
        match self {
            Self::Item(item) if item.enabled => Some(item),
            _ => None,
        }
    }
}

fn height(entries: &[Entry]) -> f32 {
    entries.iter().map(Entry::height).sum::<f32>() + 2. * (PADDING + BORDER)
}

/// The next selectable row from `from`, wrapping around.
fn step(entries: &[Entry], from: Option<usize>, forward: bool) -> Option<usize> {
    let count = entries.len();
    let start = from.unwrap_or(if forward { count.saturating_sub(1) } else { 0 });
    (1..=count)
        .map(|offset| {
            if forward {
                (start + offset) % count
            } else {
                (start + count - offset) % count
            }
        })
        .find(|&index| entries[index].selectable().is_some())
}

/// Opens at the pointer, flipping or sliding so the menu stays inside the window.
fn place(at: Point<Pixels>, height: f32, window: Size<Pixels>) -> Point<Pixels> {
    let (x, y) = (f32::from(at.x), f32::from(at.y));
    let x = if x + WIDTH + MARGIN > f32::from(window.width) {
        x - WIDTH
    } else {
        x
    };
    let y = y.min(f32::from(window.height) - height - MARGIN);
    point(px(x.max(MARGIN)), px(y.max(MARGIN)))
}

/// Beside its parent row, on the left when there is no room on the right.
fn place_submenu(
    menu: Point<Pixels>,
    offset: f32,
    height: f32,
    window: Size<Pixels>,
) -> Point<Pixels> {
    let right = f32::from(menu.x) + WIDTH - 4.;
    let x = if right + WIDTH + MARGIN > f32::from(window.width) {
        f32::from(menu.x) - WIDTH + 4.
    } else {
        right
    };
    let y = (f32::from(menu.y) + offset).min(f32::from(window.height) - height - MARGIN);
    point(px(x.max(MARGIN)), px(y.max(MARGIN)))
}

pub(crate) struct ContextMenu {
    at: Point<Pixels>,
    entries: Vec<Entry>,
    active: Option<usize>,
    /// Row whose submenu is showing.
    expanded: Option<usize>,
    /// Highlighted row of that submenu; the keyboard is inside it when set.
    sub_active: Option<usize>,
    focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
}

impl ContextMenu {
    fn submenu(&self) -> Option<&[Entry]> {
        match self.entries.get(self.expanded?)?.selectable()?.target {
            Target::Submenu(ref entries) => Some(entries),
            Target::Run(_) => None,
        }
    }

    fn highlight(&mut self, nested: bool, index: usize) {
        if nested {
            self.sub_active = Some(index);
            return;
        }
        self.active = Some(index);
        self.sub_active = None;
        self.expanded = matches!(
            self.entries.get(index).and_then(Entry::selectable),
            Some(Item {
                target: Target::Submenu(_),
                ..
            })
        )
        .then_some(index);
    }

    fn move_highlight(&mut self, forward: bool) {
        if self.sub_active.is_some() {
            self.sub_active = self
                .submenu()
                .and_then(|entries| step(entries, self.sub_active, forward));
        } else if let Some(index) = step(&self.entries, self.active, forward) {
            self.highlight(false, index);
            self.expanded = None;
        }
    }

    fn expand(&mut self) {
        let Some(index) = self.active else { return };
        self.highlight(false, index);
        self.sub_active = self.submenu().and_then(|entries| step(entries, None, true));
    }

    /// The action under the keyboard highlight or the clicked row.
    fn action(&self, nested: bool, index: usize) -> Option<Action> {
        let entries = if nested {
            self.submenu()?
        } else {
            &self.entries
        };
        match &entries.get(index)?.selectable()?.target {
            Target::Run(action) => Some(action.clone()),
            Target::Submenu(_) => None,
        }
    }
}

impl Workspace {
    pub(crate) fn open_menu(
        &mut self,
        at: Point<Pixels>,
        entries: Vec<Entry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        self.menu = Some(ContextMenu {
            at,
            entries,
            active: None,
            expanded: None,
            sub_active: None,
            focus: focus.clone(),
            previous_focus: None,
        });
        // The click that opened the menu still has focus changes to apply.
        cx.defer_in(window, move |this, window, cx| {
            if let Some(menu) = &mut this.menu
                && menu.focus == focus
            {
                menu.previous_focus = window.focused(cx);
                window.focus(&focus);
            }
        });
        cx.stop_propagation();
        cx.notify();
    }

    pub(crate) fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.menu.take() {
            window.focus(menu.previous_focus.as_ref().unwrap_or(&self.focus));
            cx.notify();
        }
    }

    fn activate_menu_row(
        &mut self,
        nested: bool,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = &mut self.menu else { return };
        if let Some(action) = menu.action(nested, index) {
            self.close_menu(window, cx);
            self.perform(action, window, cx);
        } else if !nested {
            menu.active = Some(index);
            menu.expand();
            cx.notify();
        }
    }

    fn update_menu(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut ContextMenu)) {
        if let Some(menu) = &mut self.menu {
            change(menu);
            cx.notify();
        }
    }

    pub(crate) fn render_menu(
        &self,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Deferred> {
        let menu = self.menu.as_ref()?;
        let viewport = window.viewport_size();
        let origin = place(menu.at, height(&menu.entries), viewport);
        // Keyed by position, so a menu opened elsewhere appears again.
        let key = format!("menu-{:?}", menu.at);
        let shown = motion.tween(
            SharedString::from(key),
            0.,
            1.,
            MENU_TIME,
            Duration::ZERO,
            window,
            cx,
        );
        let root = self
            .menu_panel(false, &menu.entries, menu.active, origin, viewport, cx)
            .opacity(shown)
            .mt(px(-4. * (1. - shown)))
            .key_context("KeywardMenu")
            .track_focus(&menu.focus)
            .on_action(cx.listener(|this, _: &Previous, _, cx| {
                this.update_menu(cx, |menu| menu.move_highlight(false))
            }))
            .on_action(cx.listener(|this, _: &Next, _, cx| {
                this.update_menu(cx, |menu| menu.move_highlight(true))
            }))
            .on_action(
                cx.listener(|this, _: &Expand, _, cx| this.update_menu(cx, ContextMenu::expand)),
            )
            .on_action(cx.listener(|this, _: &Collapse, _, cx| {
                this.update_menu(cx, |menu| {
                    menu.expanded = None;
                    menu.sub_active = None;
                })
            }))
            .on_action(cx.listener(|this, _: &Confirm, window, cx| {
                let Some(menu) = &this.menu else { return };
                match (menu.sub_active, menu.active) {
                    (Some(index), _) => this.activate_menu_row(true, index, window, cx),
                    (None, Some(index)) => this.activate_menu_row(false, index, window, cx),
                    (None, None) => {}
                }
            }))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| this.close_menu(window, cx)));
        // A full-window layer keeps clicks and hovers away from what is underneath.
        let mut layer = div()
            .absolute()
            .top_0()
            .left_0()
            .w(viewport.width)
            .h(viewport.height)
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close_menu(window, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| this.close_menu(window, cx)),
            )
            .child(root);
        if let (Some(entries), Some(parent)) = (menu.submenu(), menu.expanded) {
            let offset: f32 = menu.entries[..parent].iter().map(Entry::height).sum();
            let at = place_submenu(origin, offset, height(entries), viewport);
            let shown = motion.tween(
                ("submenu-in", parent),
                0.,
                1.,
                MENU_TIME,
                Duration::ZERO,
                window,
                cx,
            );
            let panel = self.menu_panel(true, entries, menu.sub_active, at, viewport, cx);
            layer = layer.child(panel.opacity(shown).ml(px(-4. * (1. - shown))));
        }
        Some(deferred(layer).with_priority(1))
    }

    fn menu_panel(
        &self,
        nested: bool,
        entries: &[Entry],
        active: Option<usize>,
        at: Point<Pixels>,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let mut panel = div()
            .id(if nested { "submenu" } else { "menu" })
            .absolute()
            .left(at.x)
            .top(at.y)
            .w(px(WIDTH))
            .max_h(viewport.height - px(2. * MARGIN))
            .overflow_y_scroll()
            .p(px(PADDING))
            .flex()
            .flex_col()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(LINE_STRONG))
            .bg(rgb(SURFACE))
            .shadow(pop_shadow())
            .text_size(px(12.5))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
        for (index, entry) in entries.iter().enumerate() {
            let Entry::Item(item) = entry else {
                panel = panel.child(
                    div()
                        .h(px(SEPARATOR))
                        .flex_shrink_0()
                        .py(px(4.))
                        .px_2()
                        .child(div().h(px(1.)).bg(rgb(LINE))),
                );
                continue;
            };
            let highlighted = item.enabled && active == Some(index);
            let color = match (item.enabled, item.danger) {
                (false, _) => DISABLED,
                (true, true) => DANGER,
                (true, false) => INK,
            };
            // A fixed column, so labels do not move when one is checked.
            let check = div().w(px(13.)).flex_shrink_0().when(item.checked, |slot| {
                slot.child(glyph(
                    icons::CHECK,
                    13.,
                    if item.enabled { ACCENT } else { DISABLED },
                ))
            });
            panel = panel.child(
                div()
                    .id((if nested { "submenu-row" } else { "menu-row" }, index))
                    .h(px(ROW))
                    .flex_shrink_0()
                    .pl(px(6.))
                    .pr_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded(px(5.))
                    .text_color(rgb(color))
                    .when(highlighted, |row| {
                        row.bg(rgb(if item.danger {
                            DANGER_TINT
                        } else {
                            ACCENT_TINT
                        }))
                    })
                    .child(check)
                    .child(text(item.label.clone()).flex_1().min_w_0().truncate())
                    .map(|row| {
                        if matches!(item.target, Target::Submenu(_)) {
                            row.child(glyph(icons::CHEVRON_RIGHT, 13., INK3))
                        } else {
                            row.child(
                                text(item.shortcut)
                                    .text_size(px(11.5))
                                    .text_color(rgb(INK3)),
                            )
                        }
                    })
                    .when(item.enabled, |row| {
                        row.cursor_pointer()
                            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                if *hovered {
                                    this.update_menu(cx, |menu| menu.highlight(nested, index));
                                }
                            }))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.activate_menu_row(nested, index, window, cx)
                            }))
                    }),
            );
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    fn entries() -> Vec<Entry> {
        vec![
            Entry::action("Apagado", Action::NewHost).enabled(false),
            Entry::action("Uno", Action::NewHost),
            Entry::Separator,
            Entry::action("Dos", Action::NewGroup),
        ]
    }

    #[test]
    fn keyboard_skips_separators_and_disabled_rows() {
        let entries = entries();
        assert_eq!(step(&entries, None, true), Some(1));
        assert_eq!(step(&entries, Some(1), true), Some(3));
        assert_eq!(step(&entries, Some(3), true), Some(1));
        assert_eq!(step(&entries, None, false), Some(3));
        assert_eq!(step(&entries, Some(1), false), Some(3));
        assert_eq!(step(&[Entry::Separator], None, true), None);
        assert_eq!(step(&[], None, true), None);
    }

    #[test]
    fn menus_stay_inside_the_window() {
        let window = size(px(900.), px(600.));
        let free = place(point(px(100.), px(100.)), 200., window);
        assert_eq!(free, point(px(100.), px(100.)));
        let corner = place(point(px(890.), px(590.)), 200., window);
        assert_eq!(corner, point(px(890. - WIDTH), px(600. - 200. - MARGIN)));
        let submenu = place_submenu(corner, 40., 100., window);
        assert!(submenu.x < corner.x);
        assert!(submenu.y + px(100.) <= window.height);
        assert!(place_submenu(free, 40., 100., window).x > free.x);
    }
}
