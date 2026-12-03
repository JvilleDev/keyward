//! Building blocks shared by every screen.
use gpui::{
    AnyView, App, AppContext, BoxShadow, Context, Div, ElementId, FontWeight, Hsla, Rgba,
    SharedString, Stateful, Transformation, Window, div, percentage, point, prelude::*, px,
    relative, rgb, svg,
};

use std::time::Duration;

use crate::{
    icons,
    motion::{Activate, MotionFrame, Palette},
    system,
    theme::*,
    workspace::Workspace,
};

pub(crate) const MONO: &str = if cfg!(windows) { "Consolas" } else { "Menlo" };

/// A keystroke or its label, which differ between macOS and the rest.
pub(crate) const fn keys(mac: &'static str, other: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        mac
    } else {
        other
    }
}

pub(crate) fn text(value: impl Into<SharedString>) -> Div {
    div().child(value.into())
}

pub(crate) fn mono(value: impl Into<SharedString>) -> Div {
    text(value).font_family(MONO).text_size(px(12.))
}

pub(crate) fn glyph(path: &'static str, size: f32, color: u32) -> gpui::Svg {
    svg()
        .path(path)
        .size(px(size))
        .flex_shrink_0()
        .text_color(rgb(color))
}

/// A turning loader for work in progress.
pub(crate) fn spinner(size: f32, color: u32, motion: &MotionFrame) -> gpui::Svg {
    let turn = motion.cycle(Duration::from_millis(900));
    glyph(icons::LOADER, size, color).with_transformation(Transformation::rotate(percentage(turn)))
}

fn shade(alpha: f32) -> Hsla {
    Rgba {
        a: alpha,
        ..rgb(0x111827)
    }
    .into()
}

fn drop_shadow(y: f32, blur: f32, color: Hsla) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
    }
}

/// Menus and notices float above the window.
pub(crate) fn pop_shadow() -> Vec<BoxShadow> {
    vec![
        drop_shadow(12., 32., shade(0.16)),
        drop_shadow(2., 6., shade(0.08)),
    ]
}

/// The soft halo around a focused or invalid field.
pub(crate) fn halo(color: u32) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: Rgba {
            a: 0.16,
            ..rgb(color)
        }
        .into(),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(3.),
    }]
}

fn square(size: f32, background: u32) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .size(px(size))
        .rounded(px(if size < 36. { 7. } else { 9. }))
        .bg(rgb(background))
}

fn glyph_size(size: f32) -> f32 {
    (size * 0.56).round()
}

/// White glyph on a solid color.
pub(crate) fn tile(path: &'static str, color: u32, size: f32) -> Div {
    square(size, color).child(glyph(path, glyph_size(size), 0xffffff))
}

/// Tinted glyph, for states that need attention.
pub(crate) fn tinted_tile(path: &'static str, tone: Tone, size: f32) -> Div {
    square(size, tone.tint()).child(glyph(path, glyph_size(size), tone.ink()))
}

/// The detected system of a host, or a plain server while it is unknown.
pub(crate) fn host_tile(os: Option<&str>, size: f32) -> Div {
    os.and_then(system::lookup).map_or_else(
        || square(size, 0xe4e7ec).child(glyph(icons::SERVER, glyph_size(size), INK2)),
        |system| tile(system.icon, system.color, size),
    )
}

pub(crate) fn kbd(label: &'static str, dark: bool) -> Div {
    let (fill, line, ink) = if dark {
        (0x3a4252, 0x4b5467, 0xe6e9ef)
    } else {
        (SURFACE, LINE_STRONG, INK2)
    };
    text(label)
        .px(px(5.))
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(line))
        .bg(rgb(fill))
        .text_color(rgb(ink))
        .text_size(px(11.))
        .line_height(px(16.))
        .font_weight(FontWeight::MEDIUM)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Primary,
    Secondary,
    Danger,
    Ghost,
    DangerGhost,
    Link,
}

/// A button being described; `run` turns it into an element.
pub(crate) struct Button {
    id: ElementId,
    label: SharedString,
    kind: Kind,
    icon: Option<&'static str>,
    shortcut: Option<&'static str>,
    small: bool,
    enabled: bool,
    working: bool,
    /// Background of the surface behind a ghost button.
    on: u32,
}

pub(crate) fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: Kind,
) -> Button {
    Button {
        id: id.into(),
        label: label.into(),
        kind,
        icon: None,
        shortcut: None,
        small: false,
        enabled: true,
        working: false,
        on: SURFACE,
    }
}

impl Button {
    pub(crate) fn icon(mut self, path: &'static str) -> Self {
        self.icon = Some(path);
        self
    }

    pub(crate) fn shortcut(mut self, shortcut: &'static str) -> Self {
        self.shortcut = Some(shortcut);
        self
    }

    pub(crate) fn small(mut self) -> Self {
        self.small = true;
        self
    }

    pub(crate) fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Shows a loader and takes no clicks.
    pub(crate) fn working(mut self, working: bool) -> Self {
        self.working = working;
        self
    }

    pub(crate) fn on(mut self, surface: u32) -> Self {
        self.on = surface;
        self
    }

    pub(crate) fn run(
        self,
        motion: &MotionFrame,
        window: &mut Window,
        cx: &mut Context<Workspace>,
        action: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
    ) -> Stateful<Div> {
        let enabled = self.enabled && !self.working;
        self.element(motion, window, cx).when(enabled, |button| {
            button
                .on_activate(cx.listener(move |this, _: &(), window, cx| action(this, window, cx)))
        })
    }

    fn element(self, motion: &MotionFrame, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        let on = self.on;
        let (palette, edge, ink) = match self.kind {
            Kind::Primary => (
                Palette::new(PRIMARY, 0x2c3545, 0x121722).raised(),
                PRIMARY,
                0xffffff,
            ),
            Kind::Secondary => (Palette::new(SURFACE, 0xf3f5f8, PRESSED), LINE_STRONG, INK),
            Kind::Danger => (Palette::new(DANGER, 0x9e1d24, 0x86181e), DANGER, 0xffffff),
            Kind::Ghost => (Palette::new(on, 0xe9ecf1, 0xdde1e8), on, INK2),
            Kind::DangerGhost => (Palette::new(on, 0xfbe3e4, 0xf6d3d5), on, DANGER),
            Kind::Link => (Palette::new(on, ACCENT_TINT, 0xdce5fa), on, ACCENT),
        };
        let size = if self.small { 13. } else { 15. };
        let dark = matches!(self.kind, Kind::Primary | Kind::Danger);
        let working = self.working;
        motion
            .surface(self.id, palette, self.enabled || working, window, cx)
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .gap(px(7.))
            .h(px(if self.small { 26. } else { 32. }))
            .px(px(if self.small { 9. } else { 12. }))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(edge))
            .text_color(rgb(ink))
            .text_size(px(if self.small { 12. } else { 13. }))
            .font_weight(
                if matches!(self.kind, Kind::Ghost | Kind::DangerGhost | Kind::Link) {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::SEMIBOLD
                },
            )
            .whitespace_nowrap()
            .when(self.enabled && !working, |button| button.cursor_pointer())
            .when(working, |button| button.child(spinner(size, ink, motion)))
            .when_some(self.icon.filter(|_| !working), |button, icon| {
                button.child(glyph(icon, size, ink))
            })
            .child(self.label)
            .when_some(self.shortcut.filter(|_| !working), |button, shortcut| {
                button.child(kbd(shortcut, dark))
            })
    }
}

/// A square button with only an icon. Say what it does in the tooltip.
#[allow(clippy::too_many_arguments)]
pub(crate) fn icon_button(
    id: impl Into<ElementId>,
    icon: &'static str,
    label: &'static str,
    size: f32,
    on: u32,
    motion: &MotionFrame,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    motion
        .surface(id, Palette::new(on, 0xe2e6ec, 0xd6dbe4), true, window, cx)
        .size(px(size))
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(on))
        .cursor_pointer()
        .child(glyph(icon, (size * 0.55).round(), INK2))
        .tooltip(tip(label, None))
}

struct Tip(&'static str, Option<&'static str>);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .gap_2()
            .px_2()
            .py(px(5.))
            .rounded(px(6.))
            .bg(rgb(0x252a33))
            .text_color(rgb(0xffffff))
            .font_family(crate::branding::UI_FONT)
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .child(self.0)
            .when_some(self.1, |tip, shortcut| {
                tip.child(div().text_color(rgb(0xaeb6c4)).child(shortcut))
            })
    }
}

pub(crate) fn tip(
    label: &'static str,
    shortcut: Option<&'static str>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_, cx| cx.new(|_| Tip(label, shortcut)).into()
}

pub(crate) fn badge(label: impl Into<SharedString>, tone: Tone, icon: Option<&'static str>) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap_1()
        .h(px(20.))
        .px(px(7.))
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(tone.line()))
        .bg(rgb(tone.tint()))
        .text_color(rgb(tone.ink()))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .when_some(icon, |badge, icon| {
            badge.child(glyph(icon, 12., tone.ink()))
        })
        .child(label.into())
}

pub(crate) fn dot(tone: Tone) -> Div {
    div()
        .size(px(7.))
        .flex_shrink_0()
        .rounded_full()
        .bg(rgb(tone.dot()))
}

/// A dot and the state in words; the dot breathes while waiting.
pub(crate) fn status(label: &'static str, tone: Tone, opacity: f32) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_color(rgb(if tone == Tone::Neutral {
            INK2
        } else {
            tone.ink()
        }))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(dot(tone).opacity(opacity))
        .child(label)
}

/// A tinted explanation.
pub(crate) fn banner(
    tone: Tone,
    title: impl Into<SharedString>,
    detail: Option<SharedString>,
) -> Div {
    banner_with(tone, title, detail, None)
}

/// A tinted explanation with actions under the text.
pub(crate) fn banner_with(
    tone: Tone,
    title: impl Into<SharedString>,
    detail: Option<SharedString>,
    actions: Option<Div>,
) -> Div {
    let icon = match tone {
        Tone::Ok => icons::CHECK,
        Tone::Warn | Tone::Danger => icons::ALERT,
        Tone::Neutral | Tone::Info => icons::INFO,
    };
    div()
        .flex()
        .items_start()
        .gap(px(10.))
        .px_3()
        .py(px(10.))
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(tone.line()))
        .bg(rgb(tone.tint()))
        .child(div().pt(px(1.)).child(glyph(icon, 16., tone.ink())))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    text(title)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(tone.ink())),
                )
                .when_some(detail, |body, detail| body.child(paragraph(detail)))
                .when_some(actions, |body, actions| {
                    body.child(actions.flex().flex_wrap().items_center().gap_2().mt_2())
                }),
        )
}

/// A confirmation of something destructive: it names the object and what is kept.
pub(crate) fn confirmation(
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    actions: impl IntoElement,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .px(px(14.))
        .py_3()
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(DANGER_LINE))
        .bg(rgb(DANGER_TINT))
        .child(
            div()
                .flex()
                .gap(px(9.))
                .child(glyph(icons::ALERT, 16., DANGER))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(
                            text(title)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(DANGER)),
                        )
                        .child(paragraph(detail)),
                ),
        )
        .child(actions)
}

/// Secondary running text.
pub(crate) fn paragraph(value: impl Into<SharedString>) -> Div {
    text(value)
        .text_size(px(12.5))
        .line_height(relative(1.45))
        .text_color(rgb(INK2))
}

pub(crate) fn hint(value: impl Into<SharedString>) -> Div {
    paragraph(value).text_size(px(12.)).text_color(rgb(INK3))
}

/// A boxed side note about the object being edited.
pub(crate) fn note(leading: impl IntoElement, message: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .px_3()
        .py(px(10.))
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(LINE))
        .bg(rgb(SUNKEN))
        .child(leading)
        .child(paragraph(message).flex_1().min_w_0())
}

pub(crate) fn label(value: impl Into<SharedString>) -> Div {
    text(value)
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
}

/// A labelled control with its hint, or the error that concerns it.
pub(crate) fn field(
    title: &'static str,
    optional: bool,
    control: impl IntoElement,
    help: Option<&'static str>,
    error: Option<SharedString>,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .flex()
                .gap_1()
                .child(label(title))
                .when(optional, |row| {
                    row.child(text("· opcional").text_size(px(12.5)).text_color(rgb(INK3)))
                }),
        )
        .child(control)
        .map(|field| match error {
            Some(error) => field.child(field_error(error)),
            None => field.when_some(help, |field, help| field.child(hint(help))),
        })
}

pub(crate) fn field_error(message: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(glyph(icons::ALERT, 13., DANGER))
        .child(
            text(message)
                .flex_1()
                .min_w_0()
                .text_size(px(12.))
                .text_color(rgb(DANGER)),
        )
}

pub(crate) fn section(title: impl Into<SharedString>) -> Div {
    text(title)
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(INK2))
}

/// One labelled value of a details list.
pub(crate) fn pair(name: &'static str, value: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .child(
            text(name)
                .w(px(92.))
                .flex_shrink_0()
                .text_size(px(12.5))
                .text_color(rgb(INK2)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .child(value),
        )
}

pub(crate) fn divider() -> Div {
    div().h(px(1.)).flex_shrink_0().bg(rgb(LINE))
}

/// A centered explanation of an empty screen, with what to do next.
pub(crate) fn empty(
    icon: &'static str,
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    actions: impl IntoElement,
) -> Div {
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(10.))
        .px_6()
        .pt_6()
        .pb(px(80.))
        .text_center()
        .child(
            div()
                .size(px(44.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(10.))
                .border_1()
                .border_color(rgb(LINE))
                .bg(rgb(SURFACE))
                .child(glyph(icon, 22., INK2)),
        )
        .child(
            text(title)
                .mt_1()
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            text(detail)
                .max_w(px(390.))
                .line_height(relative(1.5))
                .text_color(rgb(INK2)),
        )
        .child(div().flex().gap_2().mt_2().child(actions))
}

pub(crate) fn host_count(count: usize) -> String {
    match count {
        0 => "Sin hosts".into(),
        1 => "1 host".into(),
        count => format!("{count} hosts"),
    }
}
