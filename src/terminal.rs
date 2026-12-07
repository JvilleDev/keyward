//! Native terminal surface. Alacritty owns the VT state; GPUI only paints its viewport.
use std::{
    ops::Range,
    sync::{Arc, Mutex},
    time::Duration,
};

use crate::{
    blocks::{self, Block, Blocks, Row},
    line_count::{HISTORY, LineCounter, Position, wraps},
    ssh::{Command, INITIAL_COLS, INITIAL_ROWS},
    suggest,
    terminal_theme::{Appearance, Grouping, Numbers, Theme},
    widgets::{MONO, keys},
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
    px, relative, rgb, rgba, size,
};
use tokio::sync::mpsc::Sender;

/// Space around the text, and the digits the line number margin fits. The margin
/// keeps its width so the remote program is never resized as numbers grow.
const PAD_X: f32 = 12.;
const PAD_Y: f32 = 8.;
const GUTTER_CELLS: f32 = 7.;
const GUTTER_PAD: f32 = 10.;

/// What the session bar says about a terminal.
pub(crate) struct Status {
    pub(crate) cols: usize,
    pub(crate) rows: usize,
    /// None while a full screen program such as vim owns the terminal.
    pub(crate) position: Option<Position>,
    /// Lines touched by the selection.
    pub(crate) selected: Option<usize>,
    /// None until a shell has marked a command.
    pub(crate) commands: Option<Commands>,
}

/// The commands grouped so far and how they are shown.
pub(crate) struct Commands {
    pub(crate) count: usize,
    pub(crate) failed: usize,
    pub(crate) errors_only: bool,
    pub(crate) all_folded: bool,
}

/// What a right click on a block can act on.
pub(crate) struct BlockTarget {
    pub(crate) id: u64,
    pub(crate) command: String,
    pub(crate) output: Option<String>,
    pub(crate) folded: bool,
}

/// Something clickable drawn over the text.
#[derive(Clone, Copy)]
enum Hit {
    Fold(u64),
    CopyOutput(u64),
    Reveal(u64),
}

actions!(
    keyward_terminal,
    [
        Copy,
        Paste,
        SelectAll,
        Tab,
        ReverseTab,
        Escape,
        PreviousCommand,
        NextCommand
    ]
);

pub(crate) fn bind_keys(cx: &mut App) {
    let context = Some("KeywardTerminal");
    cx.bind_keys([
        // Without a ⌘ key, plain Ctrl belongs to the remote program.
        KeyBinding::new(keys("cmd-c", "ctrl-shift-c"), Copy, context),
        KeyBinding::new(keys("cmd-a", "ctrl-shift-a"), SelectAll, context),
        KeyBinding::new(keys("cmd-v", "ctrl-shift-v"), Paste, context),
        KeyBinding::new("tab", Tab, context),
        KeyBinding::new("shift-tab", ReverseTab, context),
        KeyBinding::new("escape", Escape, context),
        KeyBinding::new(keys("cmd-up", "ctrl-shift-up"), PreviousCommand, context),
        KeyBinding::new(keys("cmd-down", "ctrl-shift-down"), NextCommand, context),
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
    lines: LineCounter,
    /// Line breaks received, to tell how fast output arrives.
    received: u64,
    blocks: Blocks,
    /// Command names on the server, offered while one is typed.
    suggestions: Vec<String>,
    suggestion_selected: usize,
    suggestions_closed: bool,
    /// The rows last drawn and what could be clicked on them.
    rows: Vec<Row>,
    hits: Vec<(Bounds<Pixels>, Hit)>,
    /// The block whose output was just copied.
    copied: Option<u64>,
}

/// Saturating movement in a list; `len` is nonzero.
fn moved_suggestion(selected: usize, len: usize, down: bool) -> usize {
    let last = len - 1;
    if down {
        (selected + 1).min(last)
    } else {
        selected.saturating_sub(1)
    }
    .min(last)
}

/// What accepting `chosen` types after `word` is already in the shell.
fn accept_remainder<'a>(chosen: &'a str, word: &str) -> &'a str {
    chosen.strip_prefix(word).unwrap_or(chosen)
}

/// Command names matching the word at a command position, and no other text.
fn matching_commands<'a>(names: &'a [String], word: Option<&str>) -> Vec<&'a str> {
    let Some(word) = word else {
        return Vec::new();
    };
    suggest::matches(names, word)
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
        let config = Config {
            scrolling_history: HISTORY,
            ..Config::default()
        };
        Self {
            focus: cx.focus_handle(),
            term: Term::new(config, &size, events.clone()),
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
            lines: LineCounter::new(HISTORY),
            received: 0,
            blocks: Blocks::default(),
            suggestions: Vec::new(),
            suggestion_selected: 0,
            suggestions_closed: false,
            rows: Vec::new(),
            hits: Vec::new(),
            copied: None,
        }
    }

    /// Whether blocks are drawn: there are some and the screen is the shell's.
    fn grouped(&self) -> bool {
        self.appearance.grouping == Grouping::On
            && !self.term.mode().contains(TermMode::ALT_SCREEN)
            && !self.blocks.list().is_empty()
    }

    /// Loads the command names offered at shell command positions.
    pub(crate) fn set_command_suggestions(
        &mut self,
        commands: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.suggestions = commands;
        self.suggestion_selected = 0;
        self.suggestions_closed = false;
        cx.notify();
    }

    /// The command name being written at the cursor, if one is.
    fn currently_typed_word(&self) -> Option<String> {
        let typed = self.blocks.currently_typed(&self.term, &self.lines)?;
        suggest::word(&typed).map(str::to_owned)
    }

    /// Matches for the command name at the cursor; no other kind of matching.
    fn suggestion_matches(&self) -> Vec<&str> {
        matching_commands(&self.suggestions, self.currently_typed_word().as_deref())
    }

    /// A marked shell at a command name, on the live screen, not in history.
    fn suggestion_marked(&self) -> bool {
        self.appearance.grouping == Grouping::On
            && !self.term.mode().contains(TermMode::ALT_SCREEN)
            && self.term.grid().display_offset() == 0
            && self.blocks.input().is_some()
            && !self.blocks.list().last().is_some_and(Block::running)
    }

    fn suggestions_visible(&self) -> bool {
        !self.suggestions_closed
            && self.suggestion_marked()
            && !self.suggestion_matches().is_empty()
    }

    fn reset_suggestions(&mut self) {
        self.suggestions_closed = false;
        self.suggestion_selected = 0;
    }

    /// Moves among the offered matches; `false` when no list is shown.
    fn move_suggestion(&mut self, down: bool, cx: &mut Context<Self>) -> bool {
        if !self.suggestions_visible() {
            return false;
        }
        let len = self.suggestion_matches().len();
        self.suggestion_selected = moved_suggestion(self.suggestion_selected, len, down);
        cx.notify();
        true
    }

    /// Types what completes the selected match; nothing is sent if none is shown.
    fn accept_suggestion(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.suggestions_visible() {
            return false;
        }
        let Some(word) = self.currently_typed_word() else {
            return false;
        };
        let found = suggest::matches(&self.suggestions, &word);
        let chosen = found.get(self.suggestion_selected).copied();
        let Some(chosen) = chosen.or_else(|| found.first().copied()) else {
            return false;
        };
        let remainder = accept_remainder(chosen, &word).as_bytes().to_vec();
        self.suggestions_closed = true;
        self.suggestion_selected = 0;
        self.input(remainder, cx);
        cx.notify();
        true
    }

    /// Hides the list without touching what the shell already has.
    fn close_suggestions(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.suggestions_visible() {
            return false;
        }
        self.suggestions_closed = true;
        self.suggestion_selected = 0;
        cx.notify();
        true
    }

    /// Whether a command in view is still running, so its time keeps changing.
    pub(crate) fn timing(&self) -> bool {
        self.grouped() && self.blocks.list().last().is_some_and(Block::running)
    }

    pub(crate) fn status(&self) -> Status {
        let full_screen = self.term.mode().contains(TermMode::ALT_SCREEN);
        Status {
            cols: self.size.cols,
            rows: self.size.rows,
            position: (!full_screen).then(|| self.lines.position(&self.term)),
            selected: (!full_screen)
                .then(|| self.lines.selected(&self.term))
                .flatten(),
            commands: self.grouped().then(|| Commands {
                count: self.blocks.list().len(),
                failed: self.blocks.failures(),
                errors_only: self.blocks.errors_only,
                all_folded: self.blocks.all_folded(),
            }),
        }
    }

    fn scroll(&mut self, delta: i32) {
        let (grouped, blocks) = (self.grouped(), &self.blocks);
        if grouped {
            blocks::scroll(&mut self.term, &self.lines, delta, |n| blocks.hidden(n));
        } else {
            self.term.scroll_display(Scroll::Delta(delta));
        }
    }

    fn reveal(&mut self, line: usize, cx: &mut Context<Self>) {
        let blocks = &self.blocks;
        blocks::reveal(&mut self.term, &self.lines, line, |n| blocks.hidden(n));
        cx.notify();
    }

    /// Moves the view to the command before or after the one at its top.
    fn jump(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(top) = self.rows.first().map(|row| row.number) else {
            return;
        };
        if !self.grouped() {
            return;
        }
        let shown = |block: &&Block| !self.blocks.hidden(block.prompt);
        let mut list = self.blocks.list().iter();
        let found = if forward {
            list.filter(shown).find(|block| block.prompt > top)
        } else {
            list.rfind(|block| block.prompt < top && shown(block))
        };
        match found.map(|block| block.prompt) {
            Some(line) => self.reveal(line, cx),
            None if forward => {
                self.term.scroll_display(Scroll::Bottom);
                cx.notify();
            }
            None => {}
        }
    }

    pub(crate) fn toggle_block(&mut self, id: u64, cx: &mut Context<Self>) {
        self.blocks.toggle(id);
        cx.notify();
    }

    pub(crate) fn toggle_all_blocks(&mut self, cx: &mut Context<Self>) {
        self.blocks.fold_all(!self.blocks.all_folded());
        self.term.scroll_display(Scroll::Bottom);
        cx.notify();
    }

    pub(crate) fn toggle_errors_only(&mut self, cx: &mut Context<Self>) {
        self.blocks.errors_only = !self.blocks.errors_only;
        self.term.scroll_display(Scroll::Bottom);
        cx.notify();
    }

    fn copy_output(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(output) = self.blocks.output(id, &self.term, &self.lines) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(output));
        self.copied = Some(id);
        cx.notify();
        cx.spawn(async move |terminal, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            let _ = terminal.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        })
        .detach();
    }

    /// The block drawn under a point of the window.
    pub(crate) fn block_at(&self, position: Point<Pixels>) -> Option<BlockTarget> {
        let bounds = self.bounds?;
        if !self.grouped() || position.y < bounds.top() {
            return None;
        }
        let row = f32::from(position.y - bounds.top()) / self.appearance.line_height();
        let block = self.blocks.at(self.rows.get(row as usize)?.number)?;
        Some(BlockTarget {
            id: block.id,
            command: block.command.clone(),
            output: self
                .blocks
                .output(block.id, &self.term, &self.lines)
                .filter(|output| !output.is_empty()),
            folded: block.folded,
        })
    }

    /// Nothing else will arrive, so a running command stops counting.
    pub(crate) fn finish(&mut self, cx: &mut Context<Self>) {
        self.blocks.interrupt(&self.term, &self.lines);
        cx.notify();
    }

    pub(crate) fn received_lines(&self) -> u64 {
        self.received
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
        self.received += data.iter().filter(|&&byte| byte == b'\n').count() as u64;
        let before = self.currently_typed_word();
        let had_input = self.blocks.input().is_some();
        self.blocks
            .feed(&mut self.parser, &mut self.term, &mut self.lines, data);
        let after = self.currently_typed_word();
        if before != after || (!had_input && self.blocks.input().is_some()) {
            self.reset_suggestions();
        }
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
        // The screen stays, so its commands move up by what is forgotten.
        let removed = self.lines.number(&self.term, Line(0)) - 1;
        self.term.grid_mut().clear_history();
        self.lines.reset();
        self.blocks.shift(removed, &self.lines);
        cx.notify();
    }

    fn pointer_cell(&self, position: Point<Pixels>) -> Option<(GridPoint, Side)> {
        let (mut point, side) = cell_at(
            position,
            self.bounds?.origin,
            size(self.cell_width, px(self.appearance.line_height())),
            self.size,
            0,
        );
        // Folded output means the rows drawn need not be consecutive.
        let row = self.rows.get(point.line.0 as usize).or(self.rows.last())?;
        point.line = row.line;
        Some((point, side))
    }

    fn start_selection(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus);
        let hit = self
            .hits
            .iter()
            .find(|(bounds, _)| bounds.contains(&event.position))
            .map(|&(_, hit)| hit);
        match hit {
            Some(Hit::Fold(id)) => return self.toggle_block(id, cx),
            Some(Hit::CopyOutput(id)) => return self.copy_output(id, cx),
            Some(Hit::Reveal(id)) => {
                if let Some(line) = self.blocks.get(id).map(|block| block.prompt) {
                    self.reveal(line, cx);
                }
                return;
            }
            None => {}
        }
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
                self.scroll(1);
            } else if event.position.y > bounds.bottom() {
                self.scroll(-1);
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
            self.reset_suggestions();
            self.input(text.into_bytes(), cx);
            cx.notify();
        }
    }

    /// Tab completes the selected command name, or passes a plain tab through.
    fn tab_key(&mut self, cx: &mut Context<Self>) {
        if !self.accept_suggestion(cx) {
            self.input(vec![b'\t'], cx);
        }
        cx.stop_propagation();
    }

    /// Escape closes only the list when it is shown.
    fn escape_key(&mut self, cx: &mut Context<Self>) {
        if !self.close_suggestions(cx) {
            self.input(vec![0x1b], cx);
        }
        cx.stop_propagation();
    }

    fn key_down(&mut self, event: &gpui::KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.modifiers.platform {
            return;
        }
        let app = self.term.mode().contains(TermMode::APP_CURSOR);
        let prefix = if app { "\x1bO" } else { "\x1b[" };
        let name = key.key.as_str();
        let plain = !key.modifiers.modified();
        if name == "up" {
            if !(plain && self.move_suggestion(false, cx)) {
                self.input(format!("{prefix}A").into_bytes(), cx);
            }
            cx.stop_propagation();
            return;
        }
        if name == "down" {
            if !(plain && self.move_suggestion(true, cx)) {
                self.input(format!("{prefix}B").into_bytes(), cx);
            }
            cx.stop_propagation();
            return;
        }
        if name == "tab" {
            if key.modifiers.shift {
                self.input(b"\x1b[Z".to_vec(), cx);
                cx.stop_propagation();
            } else if plain {
                self.tab_key(cx);
            } else {
                self.input(vec![b'\t'], cx);
                cx.stop_propagation();
            }
            return;
        }
        if name == "escape" {
            self.escape_key(cx);
            return;
        }
        if name == "backspace" {
            self.reset_suggestions();
            self.input(vec![0x7f], cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let sequence = match name {
            "enter" | "return" => Some("\r".to_owned()),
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
            // On Windows, AltGr arrives as Ctrl+Alt and types a character.
            _ if key.modifiers.control && !(cfg!(windows) && key.modifiers.alt) => {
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
        self.reset_suggestions();
        self.input(text.as_bytes().to_vec(), cx);
        cx.notify();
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
        self.reset_suggestions();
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
            .overflow_hidden()
            .bg(rgb(appearance.theme.background))
            .text_color(rgb(appearance.theme.foreground))
            .font_family(MONO)
            .text_size(px(f32::from(appearance.font_size)))
            .line_height(px(line_height))
            .key_context("KeywardTerminal")
            .track_focus(&self.focus)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::start_selection))
            .on_key_down(cx.listener(Self::key_down))
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy_selection(cx)))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| this.select_all(cx)))
            .on_action(cx.listener(|this, _: &Paste, _, cx| this.paste_clipboard(cx)))
            .on_action(cx.listener(|this, _: &Tab, _, cx| this.tab_key(cx)))
            .on_action(
                cx.listener(|this, _: &ReverseTab, _, cx| this.input(b"\x1b[Z".to_vec(), cx)),
            )
            .on_action(cx.listener(|this, _: &Escape, _, cx| this.escape_key(cx)))
            .on_action(cx.listener(|this, _: &PreviousCommand, _, cx| this.jump(false, cx)))
            .on_action(cx.listener(|this, _: &NextCommand, _, cx| this.jump(true, cx)))
            .on_scroll_wheel(
                cx.listener(move |this, event: &gpui::ScrollWheelEvent, _, cx| {
                    this.scroll_remainder +=
                        f32::from(event.delta.pixel_delta(px(line_height)).y) / line_height;
                    let lines = this.scroll_remainder.trunc() as i32;
                    this.scroll_remainder -= lines as f32;
                    this.scroll(lines);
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
    /// Where the cells are drawn, inside the padding and past the margin.
    grid: Bounds<Pixels>,
    gutter: Option<Gutter>,
    /// Top and height of the position in the history, as shares of the height.
    thumb: Option<(f32, f32)>,
    decor: Decor,
    suggestions: Option<SuggestionPopup>,
}

/// Command names offered under the cursor, at most `suggest::SHOWN`.
struct SuggestionPopup {
    rows: Vec<ShapedLine>,
    selected: usize,
    bounds: Bounds<Pixels>,
    row_height: Pixels,
    padding_x: Pixels,
    padding_y: Pixels,
}

/// What marks the blocks apart. Rows are the ones drawn, not grid lines.
#[derive(Default)]
struct Decor {
    /// Behind the text: the rows where commands are typed.
    tints: Vec<(usize, u32)>,
    /// A rule above the first row of a block.
    rules: Vec<usize>,
    /// The edge beside every row of a block, colored by how it ended.
    edges: Vec<(usize, u32)>,
    /// The command repeated on the top row once its own has scrolled away.
    pinned: Option<(ShapedLine, u32)>,
    chips: Vec<Chip>,
}

struct Chip {
    text: ShapedLine,
    bounds: Bounds<Pixels>,
    border: u32,
}

/// Where a block's chips go and what they may cover.
struct ChipRow {
    top: Pixels,
    left: Pixels,
    right: Pixels,
}

fn elapsed(took: Duration) -> String {
    let seconds = took.as_secs();
    match seconds {
        0..60 => format!("{:.1} s", took.as_secs_f32()).replace('.', ","),
        60..3600 => format!("{} min {} s", seconds / 60, seconds % 60),
        _ => format!("{} h {} min", seconds / 3600, seconds / 60 % 60),
    }
}

/// Text in a single color, for what Keyward draws itself.
fn label(
    text: String,
    color: u32,
    size: Pixels,
    base: &TextRun,
    window: &mut Window,
) -> ShapedLine {
    let run = TextRun {
        len: text.len(),
        color: rgb(color).into(),
        ..base.clone()
    };
    window
        .text_system()
        .shape_line(text.into(), size, &[run], None)
}

/// The margin with line numbers.
struct Gutter {
    width: Pixels,
    labels: Vec<GutterLabel>,
}

struct GutterLabel {
    text: ShapedLine,
    row: usize,
    /// Background of a row that holds the cursor or the selection.
    highlight: Option<u32>,
}

impl TerminalElement {
    /// The chips of a block, right to left. Those that do not fit are left out,
    /// except how the command is doing.
    fn chips(
        terminal: &Terminal,
        block: &Block,
        row: ChipRow,
        base: &TextRun,
        window: &mut Window,
        chips: &mut Vec<Chip>,
        hits: &mut Vec<(Bounds<Pixels>, Hit)>,
    ) {
        let theme = terminal.appearance.theme;
        let length = terminal
            .blocks
            .length(block, &terminal.term, &terminal.lines);
        let (red, green, blue) = (theme.ansi[1], theme.ansi[2], theme.ansi[4]);
        let status = if block.running() {
            (format!("● {}", elapsed(block.took())), blue, blue)
        } else if block.failed() {
            let code = block.exit.unwrap_or_default();
            (format!("✕ código {code}"), red, red)
        } else if block.exit.is_some() {
            ("✓".into(), green, theme.rule)
        } else {
            ("sin código".into(), theme.muted, theme.rule)
        };
        let plain = |text: String| (text, theme.muted, theme.rule);
        // Listed by importance; each keeps its place from the right.
        let mut offered = vec![(2, status, Hit::Fold(block.id))];
        if length > 0 {
            let arrow = if block.folded { "▸" } else { "▾" };
            let unit = if length == 1 { "línea" } else { "líneas" };
            offered.push((
                0,
                plain(format!("{arrow} {length} {unit}")),
                Hit::Fold(block.id),
            ));
        }
        if !block.running() {
            offered.push((1, plain(elapsed(block.took())), Hit::Fold(block.id)));
        }
        if length > 0 {
            let copy = if terminal.copied == Some(block.id) {
                "Copiado"
            } else {
                "Copiar"
            };
            offered.push((3, plain(copy.into()), Hit::CopyOutput(block.id)));
        }
        let size = px(f32::from(terminal.appearance.font_size) - 2.);
        let height = px(terminal.appearance.line_height() - 3.);
        let mut free = row.right - row.left;
        let mut fitting = Vec::new();
        for (index, (place, (text, color, border), hit)) in offered.into_iter().enumerate() {
            let text = label(text, color, size, base, window);
            let width = text.width + px(12.);
            if index > 0 && width + px(4.) > free {
                continue;
            }
            free -= width + px(4.);
            fitting.push((place, text, width, border, hit));
        }
        fitting.sort_by_key(|chip| std::cmp::Reverse(chip.0));
        let mut right = row.right;
        for (_, text, width, border, hit) in fitting {
            let bounds = Bounds::new(
                point(right - width, row.top + px(1.5)),
                gpui::size(width, height),
            );
            right -= width + px(4.);
            hits.push((bounds, hit));
            chips.push(Chip {
                text,
                bounds,
                border,
            });
        }
    }

    /// Marks out the blocks among the rows to draw.
    fn decor(
        terminal: &Terminal,
        rows: &[Row],
        bounds: Bounds<Pixels>,
        grid: Bounds<Pixels>,
        cell_width: Pixels,
        base: &TextRun,
        window: &mut Window,
    ) -> (Decor, Vec<(Bounds<Pixels>, Hit)>) {
        let mut decor = Decor::default();
        let mut hits = Vec::new();
        if !terminal.grouped() {
            return (decor, hits);
        }
        let (term, theme) = (&terminal.term, terminal.appearance.theme);
        let height = terminal.appearance.line_height();
        let right = bounds.right() - px(14.);
        for (index, row) in rows.iter().enumerate() {
            let Some(block) = terminal.blocks.at(row.number) else {
                continue;
            };
            let top = grid.origin.y + px(height * index as f32);
            let starts = row.line == term.topmost_line() || !wraps(term, row.line - 1);
            let edge = if block.failed() {
                theme.ansi[1]
            } else if block.running() {
                theme.ansi[4]
            } else {
                theme.rule
            };
            decor.edges.push((index, edge));
            if starts && row.number == block.prompt && index > 0 {
                decor.rules.push(index);
            }
            if row.number < block.output {
                let tint = if block.failed() {
                    (theme.ansi[1] << 8) | 0x2c
                } else {
                    (theme.panel << 8) | 0xff
                };
                decor.tints.push((index, tint));
            }
            let pinned = index == 0 && row.number >= block.output;
            if pinned {
                let size = px(f32::from(terminal.appearance.font_size));
                // One row only, and short enough to leave room for the chips.
                let room = ((grid.size.width / cell_width) as usize).saturating_sub(34);
                let first = block.command.lines().next().unwrap_or_default();
                let mut command: String = first.chars().take(room).collect();
                if command.len() < block.command.len() {
                    command.push('…');
                }
                let end = grid.origin.x + cell_width * (command.chars().count() + 3) as f32;
                let text = label(format!("❯ {command}"), theme.foreground, size, base, window);
                decor.pinned = Some((text, edge));
                let place = ChipRow {
                    top,
                    left: end,
                    right,
                };
                Self::chips(
                    terminal,
                    block,
                    place,
                    base,
                    window,
                    &mut decor.chips,
                    &mut hits,
                );
                // After the chips, which are found first.
                hits.push((
                    Bounds::new(
                        point(bounds.origin.x, top),
                        gpui::size(bounds.size.width, px(height)),
                    ),
                    Hit::Reveal(block.id),
                ));
            } else if starts && row.number == block.command_line {
                let used = (0..term.columns())
                    .rev()
                    .find(|&x| term.grid()[row.line][Column(x)].c != ' ')
                    .map_or(0, |x| x + 1);
                let place = ChipRow {
                    top,
                    left: grid.origin.x + cell_width * (used + 2) as f32,
                    right,
                };
                Self::chips(
                    terminal,
                    block,
                    place,
                    base,
                    window,
                    &mut decor.chips,
                    &mut hits,
                );
            }
        }
        (decor, hits)
    }

    /// The numbers beside the visible rows. Empty while a full screen program
    /// runs, so the margin does not resize it.
    fn gutter(
        terminal: &Terminal,
        rows: &[Row],
        width: Pixels,
        normal: &TextRun,
        window: &mut Window,
    ) -> Gutter {
        let term = &terminal.term;
        let theme = terminal.appearance.theme;
        let mut labels = Vec::new();
        if !term.mode().contains(TermMode::ALT_SCREEN) {
            let cursor = term.grid().cursor.point.line;
            let current = terminal.lines.number(term, cursor);
            let selected = term.selection.as_ref().and_then(|s| s.to_range(term));
            for (row, &Row { line, number }) in rows.iter().enumerate() {
                let number = terminal.lines.label(term, line, number);
                let at_cursor = line == cursor;
                let in_selection = selected
                    .is_some_and(|range| (range.start.line..=range.end.line).contains(&line));
                let label = match number {
                    Some(number) if terminal.appearance.numbers == Numbers::Relative => {
                        if number == current {
                            number.to_string()
                        } else {
                            number.abs_diff(current).to_string()
                        }
                    }
                    Some(number) => number.to_string(),
                    // A wrapped line goes on; rows below the output stay blank.
                    None if line > term.topmost_line() && wraps(term, line - 1) => "↳".into(),
                    None => continue,
                };
                let (color, highlight) = if at_cursor {
                    (theme.marker, Some(theme.rule))
                } else if in_selection {
                    (theme.foreground, Some(theme.selection))
                } else {
                    (theme.muted, None)
                };
                let run = TextRun {
                    len: label.len(),
                    color: rgb(color).into(),
                    ..normal.clone()
                };
                let size = px(f32::from(terminal.appearance.font_size) - 1.);
                labels.push(GutterLabel {
                    text: window
                        .text_system()
                        .shape_line(label.into(), size, &[run], None),
                    row,
                    highlight,
                });
            }
        }
        Gutter { width, labels }
    }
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
            .shape_line("M".into(), font_size, std::slice::from_ref(&normal), None)
            .width;
        let gutter_width = if appearance.numbers == Numbers::Hidden {
            px(0.)
        } else {
            cell_width * GUTTER_CELLS
        };
        let grid = Bounds::new(
            bounds.origin + point(gutter_width + px(PAD_X), px(PAD_Y)),
            size(
                (bounds.size.width - gutter_width - px(PAD_X * 2.)).max(px(0.)),
                (bounds.size.height - px(PAD_Y * 2.)).max(px(0.)),
            ),
        );
        let cols = ((grid.size.width / cell_width).floor() as usize).clamp(2, 1000);
        let rows = ((grid.size.height / line_height).floor() as usize).clamp(1, 500);
        self.terminal.update(cx, |terminal, cx| {
            terminal.bounds = Some(grid);
            terminal.cell_width = cell_width;
            if terminal.size.cols != cols || terminal.size.rows != rows {
                terminal.size = TerminalSize { cols, rows };
                terminal.term.resize(terminal.size);
                let _ = terminal.commands.try_send(Command::Resize {
                    cols: cols as u16,
                    rows: rows as u16,
                });
                // The session bar shows the size; it was drawn before this.
                let resized = cx.entity();
                cx.defer(move |cx| resized.update(cx, |_, cx| cx.notify()));
            }
        });
        let terminal = self.terminal.read(cx);
        let grouped = terminal.grouped();
        let shown = blocks::view(&terminal.term, &terminal.lines, |n| {
            grouped && terminal.blocks.hidden(n)
        });
        let gutter = (gutter_width > px(0.))
            .then(|| Self::gutter(terminal, &shown, gutter_width, &normal, window));
        let (decor, hits) =
            Self::decor(terminal, &shown, bounds, grid, cell_width, &normal, window);
        let history = terminal.term.grid().history_size();
        let thumb = (history > 0).then(|| {
            let total = (history + rows) as f32;
            let above = history - terminal.term.grid().display_offset();
            (above as f32 / total, rows as f32 / total)
        });
        let terminal = self.terminal.read(cx);
        let content = terminal.term.renderable_content();
        let cursor = (content.mode.contains(TermMode::SHOW_CURSOR) && content.display_offset == 0)
            .then(|| {
                let at = content.cursor.point;
                let row = shown.iter().position(|row| row.line == at.line)?;
                Some((at.column.0, row))
            })
            .flatten();
        let suggestion_cursor = shown
            .iter()
            .position(|row| row.line == content.cursor.point.line)
            .map(|row| (content.cursor.point.column.0, row));
        let suggestions = if terminal.suggestions_visible() {
            suggestion_cursor.and_then(|(column, row)| {
                let found = terminal.suggestion_matches();
                if found.is_empty() {
                    return None;
                }
                let rows: Vec<ShapedLine> = found
                    .iter()
                    .take(suggest::SHOWN)
                    .map(|name| {
                        label(
                            (*name).to_owned(),
                            theme.foreground,
                            font_size,
                            &normal,
                            window,
                        )
                    })
                    .collect();
                let padding_x = px(6.);
                let padding_y = px(4.);
                let padding_x_f = f32::from(padding_x);
                let padding_y_f = f32::from(padding_y);
                let height_f = f32::from(line_height);
                let text_width = rows
                    .iter()
                    .map(|line| f32::from(line.width))
                    .fold(0., f32::max);
                let bounds_left = f32::from(bounds.left());
                let bounds_right = f32::from(bounds.right());
                let bounds_top = f32::from(bounds.top());
                let bounds_bottom = f32::from(bounds.bottom());
                let max_width = (bounds_right - bounds_left - 4.).max(0.);
                let width = (text_width + padding_x_f * 2.).min(max_width);
                let popup_height = rows.len() as f32 * height_f + padding_y_f * 2.;
                let cursor_left = f32::from(grid.origin.x) + f32::from(cell_width) * column as f32;
                let cursor_top = f32::from(grid.origin.y) + height_f * row as f32;
                let left_min = bounds_left + 2.;
                let left_max = (bounds_right - width - 2.).max(left_min);
                let left = cursor_left.clamp(left_min, left_max);
                let top_min = bounds_top + 2.;
                let top_max = (bounds_bottom - popup_height - 2.).max(top_min);
                let top = (cursor_top + height_f).clamp(top_min, top_max);
                let selected = terminal.suggestion_selected.min(rows.len() - 1);
                Some(SuggestionPopup {
                    rows,
                    selected,
                    bounds: Bounds::new(
                        point(px(left), px(top)),
                        size(px(width), px(popup_height)),
                    ),
                    row_height: line_height,
                    padding_x,
                    padding_y,
                })
            })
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
        let cells_in_view = shown.iter().enumerate().flat_map(|(row, shown)| {
            (0..terminal.term.columns())
                .map(move |column| (row, GridPoint::new(shown.line, Column(column))))
        });
        for (row, position) in cells_in_view {
            let cell = &terminal.term.grid()[position.line][position.column];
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
            if selection.is_some_and(|selection| selection.contains(position)) {
                bg = theme.selection;
            }
            let next = (fg, bg, cell.flags);
            let column = position.column.0;
            if !text.is_empty() && (start.1 != row || next != attrs || start.0 + cells != column) {
                flush(&mut text, start, cells, attrs);
                cells = 0;
            }
            if text.is_empty() {
                start = (column, row);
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
        self.terminal.update(cx, |terminal, _| {
            terminal.rows = shown;
            terminal.hits = hits;
        });
        TerminalPaint {
            decor,
            runs,
            cursor,
            cell_width,
            appearance,
            grid,
            gutter,
            thumb,
            suggestions,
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
        let grid = state.grid;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(gutter) = &state.gutter {
                window.paint_quad(fill(
                    Bounds::new(bounds.origin, size(gutter.width, bounds.size.height)),
                    rgb(theme.panel),
                ));
                window.paint_quad(fill(
                    Bounds::new(
                        bounds.origin + point(gutter.width - px(1.), px(0.)),
                        size(px(1.), bounds.size.height),
                    ),
                    rgb(theme.rule),
                ));
                for label in &gutter.labels {
                    let top = grid.origin.y + px(height * label.row as f32);
                    if let Some(highlight) = label.highlight {
                        window.paint_quad(fill(
                            Bounds::new(
                                point(bounds.origin.x, top),
                                size(gutter.width - px(1.), px(height)),
                            ),
                            rgb(highlight),
                        ));
                    }
                    let x = bounds.origin.x + gutter.width - px(GUTTER_PAD) - label.text.width;
                    let _ = label.text.paint(point(x, top), px(height), window, cx);
                }
            }
            if let Some((top, share)) = state.thumb {
                let length = (bounds.size.height * share).max(px(24.));
                let top = (bounds.size.height * top).min(bounds.size.height - length);
                window.paint_quad(
                    fill(
                        Bounds::new(
                            point(bounds.right() - px(7.), bounds.origin.y + top),
                            size(px(4.), length),
                        ),
                        rgba((theme.muted << 8) | 0x80),
                    )
                    .corner_radii(px(2.)),
                );
            }
            let margin = state.gutter.as_ref().map_or(px(0.), |gutter| gutter.width);
            let band = |row: usize| {
                Bounds::new(
                    point(
                        bounds.origin.x + margin,
                        grid.origin.y + px(height * row as f32),
                    ),
                    size(bounds.size.width - margin, px(height)),
                )
            };
            let decor = &state.decor;
            for &(row, tint) in &decor.tints {
                window.paint_quad(fill(band(row), rgba(tint)));
            }
            for run in &state.runs {
                let origin = grid.origin
                    + point(
                        state.cell_width * run.column as f32,
                        px(height * run.row as f32),
                    );
                // The default background is already there, perhaps tinted.
                if run.background != theme.background {
                    window.paint_quad(fill(
                        Bounds::new(
                            origin,
                            size(state.cell_width * run.cells as f32, px(height)),
                        ),
                        rgb(run.background),
                    ));
                }
                let _ = run.line.paint(origin, px(height), window, cx);
            }
            for &row in &decor.rules {
                let band = band(row);
                window.paint_quad(fill(
                    Bounds::new(band.origin, size(band.size.width, px(1.))),
                    rgb(theme.rule),
                ));
            }
            if let Some((command, _)) = &decor.pinned {
                let band = band(0);
                // Covers the padding above too, so no output peeks over it.
                let cover = Bounds::new(
                    point(band.origin.x, bounds.origin.y),
                    size(band.size.width, band.bottom() - bounds.origin.y),
                );
                window.paint_quad(fill(cover, rgb(theme.panel)));
                window.paint_quad(fill(
                    Bounds::new(
                        point(cover.origin.x, cover.bottom()),
                        size(cover.size.width, px(1.)),
                    ),
                    rgb(theme.rule),
                ));
                let _ = command.paint(grid.origin, px(height), window, cx);
            }
            let edges = decor.pinned.iter().map(|&(_, edge)| (0, edge));
            for (row, edge) in decor.edges.iter().copied().chain(edges) {
                window.paint_quad(fill(
                    Bounds::new(
                        point(bounds.origin.x + margin + px(3.), band(row).origin.y),
                        size(px(3.), px(height)),
                    ),
                    rgb(edge),
                ));
            }
            for chip in &decor.chips {
                window.paint_quad(
                    fill(chip.bounds, rgb(theme.panel))
                        .corner_radii(px(4.))
                        .border_widths(px(1.))
                        .border_color(rgb(chip.border)),
                );
                let _ = chip.text.paint(
                    chip.bounds.origin + point(px(6.), px(0.)),
                    chip.bounds.size.height,
                    window,
                    cx,
                );
            }
            // The pinned command covers whatever was on the top row.
            let covered = decor.pinned.is_some() && state.cursor.is_some_and(|(_, row)| row == 0);
            if let Some((col, row)) = state.cursor.filter(|_| !covered) {
                let origin =
                    grid.origin + point(state.cell_width * col as f32, px(height * row as f32));
                window.paint_quad(fill(
                    Bounds::new(origin, size(px(2.), px(height))),
                    rgb(if focus.is_focused(window) {
                        theme.cursor
                    } else {
                        theme.cursor_idle
                    }),
                ));
            }
            if let Some(popup) = &state.suggestions {
                let bounds = popup.bounds;
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    window.paint_quad(
                        fill(bounds, rgb(theme.panel))
                            .border_widths(px(1.))
                            .border_color(rgb(theme.rule)),
                    );
                    for (index, line) in popup.rows.iter().enumerate() {
                        let top = bounds.top() + popup.padding_y + popup.row_height * index as f32;
                        if index == popup.selected {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(bounds.left() + px(1.), top),
                                    size(
                                        px((f32::from(bounds.size.width) - 2.).max(0.)),
                                        popup.row_height,
                                    ),
                                ),
                                rgb(theme.selection),
                            ));
                        }
                        let _ = line.paint(
                            point(bounds.left() + popup.padding_x, top),
                            popup.row_height,
                            window,
                            cx,
                        );
                    }
                });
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

    #[test]
    fn suggestions_match_only_command_names_and_only_the_written_word() {
        let names = suggest::parse("grep\ngrepfoo\ngit\nls\nlsblk\nsudo\n");
        for (typed, expected) in [
            ("ls", vec!["ls", "lsblk"]),
            ("ls | gr", vec!["grep", "grepfoo"]),
            ("sudo gr", vec!["grep", "grepfoo"]),
            ("git st", vec![]),
            ("g", vec![]),
        ] {
            let word = suggest::word(typed);
            assert_eq!(matching_commands(&names, word), expected, "{typed}");
        }
        assert!(suggest::word("git st").is_none());
        let only_grep = suggest::parse("grep\n");
        assert!(matching_commands(&only_grep, suggest::word("grep")).is_empty());
    }

    #[test]
    fn suggestion_selection_saturates_at_both_ends() {
        assert_eq!(moved_suggestion(0, 3, false), 0);
        assert_eq!(moved_suggestion(0, 3, true), 1);
        assert_eq!(moved_suggestion(1, 3, true), 2);
        assert_eq!(moved_suggestion(2, 3, true), 2);
        assert_eq!(moved_suggestion(1, 3, false), 0);
    }

    #[test]
    fn accepting_sends_only_the_remainder() {
        let names = suggest::parse("grep\n");
        for typed in ["ls | gr", "gr"] {
            let word = suggest::word(typed).unwrap();
            let found = matching_commands(&names, Some(word));
            let chosen = found.first().copied().unwrap();
            assert_eq!(accept_remainder(chosen, word), "ep", "{typed}");
            assert!(!accept_remainder(chosen, word).contains(['\r', '\n', ' ']));
        }
    }
}
