//! Native terminal surface. Alacritty owns the VT state; GPUI only paints its viewport.
use std::{
    ops::Range,
    sync::{Arc, Mutex},
};

use crate::{
    ssh::{Command, INITIAL_COLS, INITIAL_ROWS},
    terminal_theme::{Appearance, Theme},
};
use alacritty_terminal::{
    Term,
    event::{Event, EventListener},
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point as GridPoint, Side},
    selection::{Selection, SelectionType},
    term::{Config, TermMode, cell::Flags},
    vte::ansi::{Color, Processor, Rgb},
};
use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, DispatchPhase, Element, ElementInputHandler,
    Entity, EntityInputHandler, FocusHandle, Focusable, GlobalElementId, KeyBinding, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ShapedLine,
    SharedString, Style, TextRun, UTF16Selection, Window, actions, div, fill, point, prelude::*,
    px, relative, rgb, size,
};
use tokio::sync::mpsc::Sender;

actions!(
    keyward_terminal,
    [Copy, Paste, SelectAll, Tab, ReverseTab, Escape]
);

pub(crate) fn bind_keys(cx: &mut App) {
    let context = Some("KeywardTerminal");
    cx.bind_keys([
        KeyBinding::new("cmd-c", Copy, context),
        KeyBinding::new("cmd-a", SelectAll, context),
        KeyBinding::new("cmd-v", Paste, context),
        KeyBinding::new("tab", Tab, context),
        KeyBinding::new("shift-tab", ReverseTab, context),
        KeyBinding::new("escape", Escape, context),
    ]);
}

/// Answers what the remote program asks the terminal.
#[derive(Clone)]
struct TerminalEvents {
    commands: Sender<Command>,
    /// Shared with the terminal so color queries report the theme in use.
    theme: Arc<Mutex<&'static Theme>>,
}
impl TerminalEvents {
    fn new(commands: Sender<Command>, theme: &'static Theme) -> Self {
        Self {
            commands,
            theme: Arc::new(Mutex::new(theme)),
        }
    }
}
impl EventListener for TerminalEvents {
    fn send_event(&self, event: Event) {
        let text = match event {
            Event::PtyWrite(text) => text,
            // Programs such as vim ask for the background to pick readable colors.
            Event::ColorRequest(index, reply) => {
                let Ok(theme) = self.theme.lock() else {
                    return;
                };
                let [_, r, g, b] = theme.color(index).to_be_bytes();
                reply(Rgb { r, g, b })
            }
            _ => return,
        };
        let _ = self.commands.try_send(Command::Input(text.into_bytes()));
    }
}

#[derive(Clone, Copy)]
struct TerminalSize {
    cols: usize,
    rows: usize,
}
impl Dimensions for TerminalSize {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

pub(crate) struct Terminal {
    focus: FocusHandle,
    term: Term<TerminalEvents>,
    parser: Processor,
    commands: Sender<Command>,
    size: TerminalSize,
    marked: String,
    bounds: Option<Bounds<Pixels>>,
    cell_width: Pixels,
    /// A drag that started on the terminal is in progress.
    selecting: bool,
    scroll_remainder: f32,
    appearance: Appearance,
    events: TerminalEvents,
}

/// The cell under a pointer position, clamped to the viewport.
fn cell_at(
    position: Point<Pixels>,
    origin: Point<Pixels>,
    cell: gpui::Size<Pixels>,
    size: TerminalSize,
    display_offset: usize,
) -> (GridPoint, Side) {
    let x = (f32::from(position.x - origin.x) / f32::from(cell.width).max(1.)).max(0.);
    let y = (f32::from(position.y - origin.y) / f32::from(cell.height).max(1.)).max(0.);
    let column = (x as usize).min(size.cols - 1);
    let row = (y as usize).min(size.rows - 1);
    // Past the last cell counts as its right half, so a drag includes it.
    let side = if x - column as f32 >= 0.5 {
        Side::Right
    } else {
        Side::Left
    };
    let line = Line(row as i32 - display_offset as i32);
    (GridPoint::new(line, Column(column)), side)
}

fn select_everything<T>(term: &mut Term<T>) {
    let start = GridPoint::new(term.topmost_line(), Column(0));
    let end = GridPoint::new(term.bottommost_line(), term.last_column());
    let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
    selection.update(end, Side::Right);
    term.selection = Some(selection);
}

/// Trailing newlines are dropped so pasting the text into a shell does not run it.
fn selection_text<T: EventListener>(term: &Term<T>) -> Option<String> {
    let text = term.selection_to_string()?;
    let text = text.trim_end_matches('\n');
    (!text.is_empty()).then(|| text.to_owned())
}

impl Terminal {
    pub(crate) fn new(
        commands: Sender<Command>,
        appearance: Appearance,
        cx: &mut Context<Self>,
    ) -> Self {
        let size = TerminalSize {
            cols: INITIAL_COLS as usize,
            rows: INITIAL_ROWS as usize,
        };
        let events = TerminalEvents::new(commands.clone(), appearance.theme);
        Self {
            focus: cx.focus_handle(),
            term: Term::new(Config::default(), &size, events.clone()),
            parser: Processor::new(),
            commands,
            size,
            marked: String::new(),
            bounds: None,
            cell_width: px(8.),
            selecting: false,
            scroll_remainder: 0.,
            appearance,
            events,
        }
    }

    pub(crate) fn set_appearance(&mut self, appearance: Appearance, cx: &mut Context<Self>) {
        if self.appearance == appearance {
            return;
        }
        self.appearance = appearance;
        if let Ok(mut theme) = self.events.theme.lock() {
            *theme = appearance.theme;
        }
        cx.notify();
    }

    pub(crate) fn feed(&mut self, data: &[u8], cx: &mut Context<Self>) {
        self.parser.advance(&mut self.term, data);
        cx.notify();
    }

    fn input(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if bytes.is_empty() {
            return;
        }
        self.term.selection = None;
        self.term.scroll_display(Scroll::Bottom);
        let _ = self.commands.try_send(Command::Input(bytes));
        cx.notify();
    }

    pub(crate) fn selected_text(&self) -> Option<String> {
        selection_text(&self.term)
    }

    pub(crate) fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub(crate) fn select_all(&mut self, cx: &mut Context<Self>) {
        select_everything(&mut self.term);
        cx.notify();
    }

    /// Forgets the scrollback. The visible screen belongs to the remote program.
    pub(crate) fn clear_history(&mut self, cx: &mut Context<Self>) {
        self.term.selection = None;
        self.term.scroll_display(Scroll::Bottom);
        self.term.grid_mut().clear_history();
        cx.notify();
    }

    fn pointer_cell(&self, position: Point<Pixels>) -> Option<(GridPoint, Side)> {
        Some(cell_at(
            position,
            self.bounds?.origin,
            size(self.cell_width, px(self.appearance.line_height())),
            self.size,
            self.term.grid().display_offset(),
        ))
    }

    fn start_selection(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus);
        let Some((point, side)) = self.pointer_cell(event.position) else {
            return;
        };
        match &mut self.term.selection {
            Some(selection) if event.modifiers.shift => selection.update(point, side),
            selection => {
                let kind = match event.click_count {
                    2 => SelectionType::Semantic,
                    3 => SelectionType::Lines,
                    _ => SelectionType::Simple,
                };
                *selection = Some(Selection::new(kind, point, side));
            }
        }
        self.selecting = true;
        cx.notify();
    }

    fn drag_selection(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            self.finish_selection(cx);
            return;
        }
        // Dragging past an edge scrolls through the history.
        if let Some(bounds) = self.bounds {
            if event.position.y < bounds.top() {
                self.term.scroll_display(Scroll::Delta(1));
            } else if event.position.y > bounds.bottom() {
                self.term.scroll_display(Scroll::Delta(-1));
            }
        }
        if let Some((point, side)) = self.pointer_cell(event.position)
            && let Some(selection) = &mut self.term.selection
        {
            selection.update(point, side);
            cx.notify();
        }
    }

    fn finish_selection(&mut self, cx: &mut Context<Self>) {
        self.selecting = false;
        if self
            .term
            .selection
            .as_ref()
            .is_some_and(Selection::is_empty)
        {
            self.term.selection = None;
        }
        cx.notify();
    }

    pub(crate) fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let text = text.replace("\r\n", "\n").replace('\r', "\n");
            let text = if self.term.mode().contains(TermMode::BRACKETED_PASTE) {
                format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', ""))
            } else {
                text.replace('\n', "\r")
            };
            self.input(text.into_bytes(), cx);
        }
    }

    fn key_down(&mut self, event: &gpui::KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.modifiers.platform {
            return;
        }
        let app = self.term.mode().contains(TermMode::APP_CURSOR);
        let prefix = if app { "\x1bO" } else { "\x1b[" };
        let sequence = match key.key.as_str() {
            "enter" | "return" => Some("\r".to_owned()),
            "backspace" => Some("\x7f".to_owned()),
            "tab" if key.modifiers.shift => Some("\x1b[Z".to_owned()),
            "tab" => Some("\t".to_owned()),
            "escape" => Some("\x1b".to_owned()),
            "up" => Some(format!("{prefix}A")),
            "down" => Some(format!("{prefix}B")),
            "right" => Some(format!("{prefix}C")),
            "left" => Some(format!("{prefix}D")),
            "home" => Some(format!("{prefix}H")),
            "end" => Some(format!("{prefix}F")),
            "delete" => Some("\x1b[3~".to_owned()),
            "pageup" => Some("\x1b[5~".to_owned()),
            "pagedown" => Some("\x1b[6~".to_owned()),
            "f1" => Some("\x1bOP".to_owned()),
            "f2" => Some("\x1bOQ".to_owned()),
            "f3" => Some("\x1bOR".to_owned()),
            "f4" => Some("\x1bOS".to_owned()),
            _ if key.modifiers.control => {
                let byte = key.key.as_bytes();
                if byte.len() == 1 && (b'@'..=b'_').contains(&byte[0].to_ascii_uppercase()) {
                    Some(((byte[0].to_ascii_uppercase() & 0x1f) as char).to_string())
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some(sequence) = sequence {
            self.input(sequence.into_bytes(), cx);
            cx.stop_propagation();
        }
    }
}

impl Focusable for Terminal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EntityInputHandler for Terminal {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        Some(self.marked.clone())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self.marked.encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.marked.is_empty()).then(|| 0..self.marked.encode_utf16().count())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked.clear();
        self.input(text.as_bytes().to_vec(), cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = text.to_owned();
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(self.bounds.unwrap_or(bounds))
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(0)
    }
}

impl Render for Terminal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let appearance = self.appearance;
        let line_height = appearance.line_height();
        div()
            .size_full()
            .min_w_0()
            .min_h_0()
            .px_3()
            .py_2()
            .overflow_hidden()
            .bg(rgb(appearance.theme.background))
            .text_color(rgb(appearance.theme.foreground))
            .font_family("Menlo")
            .text_size(px(f32::from(appearance.font_size)))
            .line_height(px(line_height))
            .key_context("KeywardTerminal")
            .track_focus(&self.focus)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::start_selection))
            .on_key_down(cx.listener(Self::key_down))
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy_selection(cx)))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| this.select_all(cx)))
            .on_action(cx.listener(|this, _: &Paste, _, cx| this.paste_clipboard(cx)))
            .on_action(cx.listener(|this, _: &Tab, _, cx| this.input(vec![b'\t'], cx)))
            .on_action(
                cx.listener(|this, _: &ReverseTab, _, cx| this.input(b"\x1b[Z".to_vec(), cx)),
            )
            .on_action(cx.listener(|this, _: &Escape, _, cx| this.input(vec![0x1b], cx)))
            .on_scroll_wheel(
                cx.listener(move |this, event: &gpui::ScrollWheelEvent, _, cx| {
                    this.scroll_remainder +=
                        f32::from(event.delta.pixel_delta(px(line_height)).y) / line_height;
                    let lines = this.scroll_remainder.trunc() as i32;
                    this.scroll_remainder -= lines as f32;
                    this.term.scroll_display(Scroll::Delta(lines));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(TerminalElement {
                terminal: cx.entity(),
            })
    }
}

fn color(color: Color, colors: &alacritty_terminal::term::color::Colors, theme: &Theme) -> u32 {
    let index = match color {
        Color::Spec(c) => return (u32::from(c.r) << 16) | (u32::from(c.g) << 8) | u32::from(c.b),
        Color::Indexed(i) => i as usize,
        Color::Named(n) => n as usize,
    };
    if let Some(c) = colors[index] {
        return (u32::from(c.r) << 16) | (u32::from(c.g) << 8) | u32::from(c.b);
    }
    theme.color(index)
}

struct TerminalElement {
    terminal: Entity<Terminal>,
}
struct PaintedRun {
    line: ShapedLine,
    column: usize,
    row: usize,
    cells: usize,
    background: u32,
}
struct TerminalPaint {
    runs: Vec<PaintedRun>,
    cursor: Option<(usize, usize)>,
    cell_width: Pixels,
    appearance: Appearance,
}

impl IntoElement for TerminalElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = TerminalPaint;
    fn id(&self) -> Option<gpui::ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> TerminalPaint {
        let appearance = self.terminal.read(cx).appearance;
        let theme = appearance.theme;
        let font_size = px(f32::from(appearance.font_size));
        let line_height = px(appearance.line_height());
        let font = window.text_style().font();
        let normal = TextRun {
            len: 1,
            font: font.clone(),
            color: rgb(theme.foreground).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let cell_width = window
            .text_system()
            .shape_line("M".into(), font_size, &[normal], None)
            .width;
        let cols = ((bounds.size.width / cell_width).floor() as usize).clamp(2, 1000);
        let rows = ((bounds.size.height / line_height).floor() as usize).clamp(1, 500);
        self.terminal.update(cx, |terminal, _| {
            terminal.bounds = Some(bounds);
            terminal.cell_width = cell_width;
            if terminal.size.cols != cols || terminal.size.rows != rows {
                terminal.size = TerminalSize { cols, rows };
                terminal.term.resize(terminal.size);
                let _ = terminal.commands.try_send(Command::Resize {
                    cols: cols as u16,
                    rows: rows as u16,
                });
            }
        });
        let terminal = self.terminal.read(cx);
        let content = terminal.term.renderable_content();
        let cursor = if content.mode.contains(TermMode::SHOW_CURSOR) && content.display_offset == 0
        {
            Some((
                content.cursor.point.column.0,
                content.cursor.point.line.0.max(0) as usize,
            ))
        } else {
            None
        };
        let mut runs = Vec::new();
        let mut text = String::new();
        let mut start = (0, 0);
        let mut cells = 0;
        let mut attrs = (theme.foreground, theme.background, Flags::empty());
        let mut flush =
            |text: &mut String, start: (usize, usize), cells: usize, attrs: (u32, u32, Flags)| {
                if text.is_empty() {
                    return;
                }
                let mut font = font.clone();
                if attrs.2.contains(Flags::BOLD) {
                    font.weight = gpui::FontWeight::BOLD;
                }
                if attrs.2.contains(Flags::ITALIC) {
                    font.style = gpui::FontStyle::Italic;
                }
                let text: SharedString = std::mem::take(text).into();
                let run = TextRun {
                    len: text.len(),
                    font,
                    color: rgb(attrs.0).into(),
                    background_color: None,
                    underline: attrs
                        .2
                        .intersects(Flags::UNDERLINE | Flags::DOUBLE_UNDERLINE)
                        .then_some(gpui::UnderlineStyle {
                            color: Some(rgb(attrs.0).into()),
                            thickness: px(1.),
                            wavy: false,
                        }),
                    strikethrough: None,
                };
                let line = window
                    .text_system()
                    .shape_line(text, font_size, &[run], None);
                runs.push(PaintedRun {
                    line,
                    column: start.0,
                    row: start.1,
                    cells,
                    background: attrs.1,
                });
            };
        let selection = content.selection;
        for indexed in content.display_iter {
            let row = indexed.point.line.0 + content.display_offset as i32;
            if row < 0 || row >= rows as i32 {
                continue;
            }
            let cell = indexed.cell;
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let mut fg = color(cell.fg, content.colors, theme);
            let mut bg = color(cell.bg, content.colors, theme);
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if cell.flags.contains(Flags::HIDDEN) {
                fg = bg;
            }
            if selection.is_some_and(|selection| selection.contains(indexed.point)) {
                bg = theme.selection;
            }
            let next = (fg, bg, cell.flags);
            let column = indexed.point.column.0;
            if !text.is_empty()
                && (start.1 != row as usize || next != attrs || start.0 + cells != column)
            {
                flush(&mut text, start, cells, attrs);
                cells = 0;
            }
            if text.is_empty() {
                start = (column, row as usize);
                attrs = next;
            }
            text.push(cell.c);
            if let Some(extra) = cell.zerowidth() {
                text.extend(extra);
            }
            cells += if cell.flags.contains(Flags::WIDE_CHAR) {
                2
            } else {
                1
            };
        }
        flush(&mut text, start, cells, attrs);
        TerminalPaint {
            runs,
            cursor,
            cell_width,
            appearance,
        }
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        state: &mut TerminalPaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.terminal.read(cx).focus.clone();
        // Window-level listeners follow a drag that leaves the terminal.
        if self.terminal.read(cx).selecting {
            let terminal = self.terminal.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble {
                    terminal.update(cx, |terminal, cx| terminal.drag_selection(event, cx));
                }
            });
            let terminal = self.terminal.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                    terminal.update(cx, |terminal, cx| terminal.finish_selection(cx));
                }
            });
        }
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.terminal.clone()),
            cx,
        );
        let theme = state.appearance.theme;
        let height = state.appearance.line_height();
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for run in &state.runs {
                let origin = bounds.origin
                    + point(
                        state.cell_width * run.column as f32,
                        px(height * run.row as f32),
                    );
                window.paint_quad(fill(
                    Bounds::new(
                        origin,
                        size(state.cell_width * run.cells as f32, px(height)),
                    ),
                    rgb(run.background),
                ));
                let _ = run.line.paint(origin, px(height), window, cx);
            }
            if let Some((col, row)) = state.cursor {
                let origin =
                    bounds.origin + point(state.cell_width * col as f32, px(height * row as f32));
                window.paint_quad(fill(
                    Bounds::new(origin, size(px(2.), px(height))),
                    rgb(if focus.is_focused(window) {
                        theme.cursor
                    } else {
                        theme.cursor_idle
                    }),
                ));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terminal(output: &[u8]) -> Term<TerminalEvents> {
        let (commands, _) = tokio::sync::mpsc::channel(1);
        let size = TerminalSize { cols: 20, rows: 3 };
        let events = TerminalEvents::new(commands, Appearance::default().theme);
        let mut term = Term::new(Config::default(), &size, events);
        Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new()
            .advance(&mut term, output);
        term
    }

    #[test]
    fn selects_all_output_including_history_without_a_trailing_newline() {
        let mut term = terminal(b"uno\r\ndos\r\ntres\r\ncuatro\r\n");
        assert_eq!(selection_text(&term), None);
        select_everything(&mut term);
        assert_eq!(
            selection_text(&term).as_deref(),
            Some("uno\ndos\ntres\ncuatro")
        );
        term.grid_mut().clear_history();
        select_everything(&mut term);
        assert_eq!(selection_text(&term).as_deref(), Some("tres\ncuatro"));
    }

    #[test]
    fn answers_color_queries_with_the_theme() {
        let (commands, mut sent) = tokio::sync::mpsc::channel(1);
        let size = TerminalSize { cols: 20, rows: 3 };
        let events = TerminalEvents::new(commands, crate::terminal_theme::theme(Some("dia")));
        let mut term = Term::new(Config::default(), &size, events);
        Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new()
            .advance(&mut term, b"\x1b]11;?\x07");
        let Ok(Command::Input(reply)) = sent.try_recv() else {
            panic!("expected an answer");
        };
        assert_eq!(reply, b"\x1b]11;rgb:fbfb/fbfb/fcfc\x07");
    }

    #[test]
    fn maps_the_pointer_to_cells_and_selects_a_dragged_range() {
        let size = TerminalSize { cols: 20, rows: 3 };
        let origin = point(px(10.), px(10.));
        let cell = gpui::size(px(8.), px(20.));
        let at = |x: f32, y: f32, offset| cell_at(point(px(x), px(y)), origin, cell, size, offset);
        assert_eq!(
            at(0., 0., 0),
            (GridPoint::new(Line(0), Column(0)), Side::Left)
        );
        assert_eq!(
            at(900., 900., 0),
            (GridPoint::new(Line(2), Column(19)), Side::Right)
        );
        assert_eq!(at(11., 31., 2).0, GridPoint::new(Line(-1), Column(0)));

        let mut term = terminal(b"hola mundo");
        let (start, side) = at(10., 12., 0);
        let mut selection = Selection::new(SelectionType::Simple, start, side);
        let (end, side) = at(10. + 8. * 3.9, 12., 0);
        selection.update(end, side);
        term.selection = Some(selection);
        assert_eq!(selection_text(&term).as_deref(), Some("hola"));
    }
}
