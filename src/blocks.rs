//! Groups a terminal's output by the command that produced it. The shell marks
//! where each one starts and ends with OSC 133 sequences; lines are remembered
//! by logical number, which survives scrolling and resizing.
use std::time::{Duration, Instant};

use alacritty_terminal::{
    Term,
    event::EventListener,
    grid::{Dimensions, Scroll},
    index::{Column, Line},
    term::{TermMode, cell::Flags},
    vte::ansi::Processor,
};

use crate::line_count::{LineCounter, wraps};

const START: &[u8] = b"\x1b]133;";
/// Longer than any mark a shell sends.
const LIMIT: usize = 256;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Mark {
    Prompt,
    Input,
    Output,
    Done(Option<i32>),
}

impl Mark {
    fn parse(body: &[u8]) -> Option<Self> {
        let mut parts = std::str::from_utf8(body).ok()?.split(';');
        match parts.next()? {
            "A" => Some(Self::Prompt),
            "B" => Some(Self::Input),
            "C" => Some(Self::Output),
            "D" => Some(Self::Done(parts.next().and_then(|code| code.parse().ok()))),
            _ => None,
        }
    }
}

/// Finds marks in output that arrives in arbitrary pieces.
#[derive(Default)]
struct Scanner {
    matched: usize,
    body: Vec<u8>,
    escaped: bool,
}

impl Scanner {
    /// The next mark in `data` and how many bytes reach its end.
    fn find(&mut self, data: &[u8]) -> Option<(usize, Mark)> {
        for (index, &byte) in data.iter().enumerate() {
            if self.matched < START.len() {
                self.matched = if byte == START[self.matched] {
                    self.matched + 1
                } else {
                    usize::from(byte == START[0])
                };
                continue;
            }
            if byte == 0x07 || (self.escaped && byte == b'\\') {
                let mark = Mark::parse(&self.body);
                self.restart(0);
                if let Some(mark) = mark {
                    return Some((index + 1, mark));
                }
            } else if self.escaped {
                // The escape opened another sequence instead of closing this one.
                self.restart(if byte == START[1] { 2 } else { 0 });
            } else if byte == 0x1b {
                self.escaped = true;
            } else if byte < 0x20 || self.body.len() >= LIMIT {
                self.restart(0);
            } else {
                self.body.push(byte);
            }
        }
        None
    }

    fn restart(&mut self, matched: usize) {
        self.matched = matched;
        self.body.clear();
        self.escaped = false;
    }
}

/// One command and its output.
pub(crate) struct Block {
    pub(crate) id: u64,
    /// Line numbers: where the prompt starts, where the command is typed, where
    /// the output starts and, once it finished, the line after it.
    pub(crate) prompt: usize,
    pub(crate) command_line: usize,
    pub(crate) output: usize,
    pub(crate) end: Option<usize>,
    pub(crate) command: String,
    pub(crate) exit: Option<i32>,
    started: Instant,
    took: Option<Duration>,
    pub(crate) folded: bool,
}

impl Block {
    pub(crate) fn running(&self) -> bool {
        self.end.is_none()
    }

    pub(crate) fn failed(&self) -> bool {
        self.exit.is_some_and(|code| code != 0)
    }

    pub(crate) fn took(&self) -> Duration {
        self.took.unwrap_or_else(|| self.started.elapsed())
    }

    fn close(&mut self, end: usize, exit: Option<i32>) {
        self.end = Some(end.max(self.output));
        self.exit = exit;
        self.took = Some(self.started.elapsed());
    }
}

/// A row of the grid in view, with the number of its line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) line: Line,
    pub(crate) number: usize,
}

#[derive(Default)]
pub(crate) struct Blocks {
    scanner: Scanner,
    list: Vec<Block>,
    /// Marks seen for the command being typed.
    prompt: Option<usize>,
    input: Option<(usize, usize)>,
    epoch: u64,
    next_id: u64,
    /// Show only the commands that failed or are still running.
    pub(crate) errors_only: bool,
}

impl Blocks {
    /// Feeds output to the terminal, noting the marks at the cursor they reach.
    pub(crate) fn feed<T: EventListener>(
        &mut self,
        parser: &mut Processor,
        term: &mut Term<T>,
        lines: &mut LineCounter,
        mut data: &[u8],
    ) {
        while let Some((end, mark)) = self.scanner.find(data) {
            lines.advance(parser, term, &data[..end]);
            data = &data[end..];
            self.forget_stale(lines);
            // Full screen programs do not add to the history being grouped.
            if !term.mode().contains(TermMode::ALT_SCREEN) {
                self.mark(mark, term, lines);
            }
        }
        lines.advance(parser, term, data);
        self.forget_stale(lines);
    }

    fn forget_stale(&mut self, lines: &LineCounter) {
        if self.epoch != lines.epoch() {
            self.epoch = lines.epoch();
            self.clear();
        }
        let first = lines.first();
        self.list.retain(|b| b.end.is_none_or(|end| end > first));
    }

    fn clear(&mut self) {
        self.list.clear();
        self.prompt = None;
        self.input = None;
        self.errors_only = false;
    }

    /// Renumbers after the oldest `removed` lines were forgotten on purpose.
    pub(crate) fn shift(&mut self, removed: usize, lines: &LineCounter) {
        self.epoch = lines.epoch();
        self.list
            .retain(|b| b.end.is_none_or(|end| end > removed + 1));
        let moved = |line: usize| line.saturating_sub(removed).max(1);
        for block in &mut self.list {
            block.prompt = moved(block.prompt);
            block.command_line = moved(block.command_line);
            block.output = moved(block.output);
            block.end = block.end.map(moved);
        }
        self.prompt = self.prompt.map(moved);
        self.input = self.input.map(|(line, column)| (moved(line), column));
    }

    fn mark<T>(&mut self, mark: Mark, term: &Term<T>, lines: &LineCounter) {
        let cursor = lines.position(term);
        let column = cursor.column - 1;
        // The first line that holds nothing written so far.
        let next = cursor.line + usize::from(column > 0);
        match mark {
            Mark::Prompt => {
                // A prompt drawn over older blocks means they are gone.
                self.list.retain(|b| b.prompt < cursor.line);
                if let Some(open) = self.list.last_mut().filter(|b| b.running()) {
                    open.close(cursor.line, None);
                }
                self.prompt = Some(cursor.line);
                self.input = None;
            }
            Mark::Input => self.input = Some((cursor.line, column)),
            Mark::Output => {
                if self.list.last().is_some_and(Block::running) {
                    return;
                }
                let Some((line, column)) = self.input.or(self.prompt.map(|line| (line, 0))) else {
                    return;
                };
                self.next_id += 1;
                self.list.push(Block {
                    id: self.next_id,
                    prompt: self.prompt.unwrap_or(line).min(line),
                    command_line: line,
                    output: next,
                    end: None,
                    command: text(term, lines, line, column, next),
                    exit: None,
                    started: Instant::now(),
                    took: None,
                    folded: false,
                });
                self.prompt = None;
                self.input = None;
            }
            Mark::Done(code) => {
                if let Some(open) = self.list.last_mut().filter(|b| b.running()) {
                    open.close(next, code);
                }
            }
        }
    }

    /// Ends a command the session can no longer hear from.
    pub(crate) fn interrupt<T>(&mut self, term: &Term<T>, lines: &LineCounter) {
        let cursor = lines.position(term);
        if let Some(open) = self.list.last_mut().filter(|b| b.running()) {
            open.close(cursor.line + usize::from(cursor.column > 1), None);
        }
    }

    /// Whether a command is being typed at a marked shell prompt.
    pub(crate) fn input(&self) -> Option<(usize, usize)> {
        self.input
    }

    /// The text typed since `Mark::Input`, up to the cursor, across wrapped rows.
    pub(crate) fn currently_typed<T>(&self, term: &Term<T>, lines: &LineCounter) -> Option<String> {
        let (from_line, from_column) = self.input?;
        let cursor = lines.position(term);
        let to_line = cursor.line;
        let to_column = cursor.column - 1;
        if to_line < from_line {
            return None;
        }
        let mut out = String::new();
        for number in from_line..=to_line {
            let start = if number == from_line { from_column } else { 0 };
            let end = if number == to_line {
                to_column
            } else {
                usize::MAX
            };
            if number == from_line && start > end {
                return Some(out);
            }
            read_logical_line(term, lines, number, start, end, &mut out);
            if number != to_line {
                out.push('\n');
            }
        }
        Some(out)
    }

    pub(crate) fn list(&self) -> &[Block] {
        &self.list
    }

    pub(crate) fn get(&self, id: u64) -> Option<&Block> {
        self.list.iter().find(|b| b.id == id)
    }

    /// The block a line belongs to.
    pub(crate) fn at(&self, number: usize) -> Option<&Block> {
        let after = self.list.partition_point(|b| b.prompt <= number);
        let block = &self.list[after.checked_sub(1)?];
        block.end.is_none_or(|end| number < end).then_some(block)
    }

    pub(crate) fn hidden(&self, number: usize) -> bool {
        match self.at(number) {
            Some(block) => {
                (self.errors_only && !block.failed() && !block.running())
                    || (block.folded && number >= block.output)
            }
            // Outside every block only the prompt after the last one stays.
            None => {
                self.errors_only
                    && self
                        .list
                        .last()
                        .is_some_and(|b| b.end.is_none_or(|end| number < end))
            }
        }
    }

    pub(crate) fn toggle(&mut self, id: u64) {
        if let Some(block) = self.list.iter_mut().find(|b| b.id == id) {
            block.folded = !block.folded;
        }
    }

    pub(crate) fn all_folded(&self) -> bool {
        !self.list.is_empty() && self.list.iter().all(|b| b.folded)
    }

    pub(crate) fn fold_all(&mut self, folded: bool) {
        for block in &mut self.list {
            block.folded = folded;
        }
    }

    pub(crate) fn failures(&self) -> usize {
        self.list.iter().filter(|b| b.failed()).count()
    }

    /// How many lines of output a block has so far.
    pub(crate) fn length<T>(&self, block: &Block, term: &Term<T>, lines: &LineCounter) -> usize {
        let end = block.end.unwrap_or_else(|| {
            let cursor = lines.position(term);
            cursor.line + usize::from(cursor.column > 1)
        });
        end.saturating_sub(block.output.max(lines.first()))
    }

    /// The text of a block's output, as far as the history still holds it.
    pub(crate) fn output<T>(&self, id: u64, term: &Term<T>, lines: &LineCounter) -> Option<String> {
        let block = self.get(id)?;
        let end = block.output + self.length(block, term, lines);
        Some(text(term, lines, block.output.max(lines.first()), 0, end))
    }
}

/// Appends logical line `number`'s cells from `start` to `end`, skipping wide
/// spacers; `end` is exclusive in logical columns.
fn read_logical_line<T>(
    term: &Term<T>,
    lines: &LineCounter,
    number: usize,
    start: usize,
    end: usize,
    out: &mut String,
) {
    let Some(first) = lines.row_of(term, number) else {
        return;
    };
    if start >= end {
        return;
    }
    let width = term.columns();
    let mut row = first;
    let mut column_in_line = 0;
    while row <= term.bottommost_line() {
        if column_in_line >= end {
            break;
        }
        for column in 0..width {
            if column_in_line >= end {
                break;
            }
            let cell = &term.grid()[row][Column(column)];
            if column_in_line >= start
                && !cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                out.push(cell.c);
                out.extend(cell.zerowidth().into_iter().flatten());
            }
            column_in_line += 1;
        }
        if !wraps(term, row) {
            break;
        }
        row += 1;
    }
}

/// The text from a column of one line up to, not including, the line `until`.
fn text<T>(
    term: &Term<T>,
    lines: &LineCounter,
    from: usize,
    column: usize,
    until: usize,
) -> String {
    let mut out = String::new();
    let Some(first) = lines.row_of(term, from).filter(|_| from < until) else {
        return out;
    };
    let width = term.columns();
    let mut number = from.max(lines.first());
    let mut skip = column;
    for row in first.0..=term.bottommost_line().0 {
        let line = Line(row);
        if number >= until {
            break;
        }
        let mut part = String::new();
        for x in skip.min(width)..width {
            let cell = &term.grid()[line][Column(x)];
            if !cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                part.push(cell.c);
                part.extend(cell.zerowidth().into_iter().flatten());
            }
        }
        skip = skip.saturating_sub(width);
        if wraps(term, line) {
            out.push_str(&part);
        } else {
            out.push_str(part.trim_end());
            out.push('\n');
            number += 1;
        }
    }
    out.trim_end_matches('\n').to_owned()
}

/// The rows to show, from the top: those ending at the scroll position, and
/// later ones if hidden lines leave room. With nothing hidden, the viewport.
pub(crate) fn view<T>(
    term: &Term<T>,
    lines: &LineCounter,
    hidden: impl Fn(usize) -> bool,
) -> Vec<Row> {
    let rows = term.screen_lines();
    let anchor = Line(rows as i32 - 1 - term.grid().display_offset() as i32);
    let at_anchor = lines.number(term, anchor);
    let mut shown = Vec::with_capacity(rows);
    let (mut line, mut number) = (anchor, at_anchor);
    loop {
        if !hidden(number) {
            shown.push(Row { line, number });
        }
        if shown.len() == rows || line == term.topmost_line() {
            break;
        }
        line -= 1;
        if !wraps(term, line) {
            number -= 1;
        }
    }
    shown.reverse();
    let (mut line, mut number) = (anchor, at_anchor);
    while shown.len() < rows && line < term.bottommost_line() {
        if !wraps(term, line) {
            number += 1;
        }
        line += 1;
        if !hidden(number) {
            shown.push(Row { line, number });
        }
    }
    shown
}

/// Scrolls by rows that are in view, passing over hidden ones. Positive goes
/// back into the history.
pub(crate) fn scroll<T: EventListener>(
    term: &mut Term<T>,
    lines: &LineCounter,
    delta: i32,
    hidden: impl Fn(usize) -> bool,
) {
    if delta == 0 {
        return;
    }
    let offset = term.grid().display_offset() as i32;
    let mut line = Line(term.screen_lines() as i32 - 1 - offset);
    let mut number = lines.number(term, line);
    let mut left = delta.unsigned_abs();
    while left > 0 {
        if delta > 0 {
            if line == term.topmost_line() {
                break;
            }
            line -= 1;
            if !wraps(term, line) {
                number -= 1;
            }
        } else {
            if line == term.bottommost_line() {
                break;
            }
            if !wraps(term, line) {
                number += 1;
            }
            line += 1;
        }
        if !hidden(number) {
            left -= 1;
        }
    }
    show_ending_at(term, line);
}

/// Brings the line `number` to the top of the view, or as near as it gets.
pub(crate) fn reveal<T: EventListener>(
    term: &mut Term<T>,
    lines: &LineCounter,
    number: usize,
    hidden: impl Fn(usize) -> bool,
) {
    let Some(mut line) = lines.row_of(term, number) else {
        return;
    };
    let mut number = number;
    let mut left = term.screen_lines() - 1;
    while left > 0 && line < term.bottommost_line() {
        if !wraps(term, line) {
            number += 1;
        }
        line += 1;
        if !hidden(number) {
            left -= 1;
        }
    }
    show_ending_at(term, line);
}

fn show_ending_at<T: EventListener>(term: &mut Term<T>, line: Line) {
    let offset = (term.screen_lines() as i32 - 1 - line.0).clamp(0, term.history_size() as i32);
    term.scroll_display(Scroll::Bottom);
    term.scroll_display(Scroll::Delta(offset));
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::{event::VoidListener, term::Config, term::test::TermSize};

    struct Fixture {
        term: Term<VoidListener>,
        parser: Processor,
        lines: LineCounter,
        blocks: Blocks,
    }

    impl Fixture {
        fn new() -> Self {
            let config = Config {
                scrolling_history: 100,
                ..Config::default()
            };
            Self {
                term: Term::new(config, &TermSize::new(20, 4), VoidListener),
                parser: Processor::new(),
                lines: LineCounter::new(100),
                blocks: Blocks::default(),
            }
        }

        fn feed(&mut self, output: &str) {
            self.blocks.feed(
                &mut self.parser,
                &mut self.term,
                &mut self.lines,
                output.as_bytes(),
            );
        }

        /// What a marked shell sends around one command.
        fn run(&mut self, command: &str, output: &str, code: i32) {
            self.feed(&format!(
                "\x1b]133;A\x07$ \x1b]133;B\x07{command}\r\n\x1b]133;C\x07{output}\x1b]133;D;{code}\x07"
            ));
        }

        fn shown(&self) -> Vec<String> {
            view(&self.term, &self.lines, |n| self.blocks.hidden(n))
                .iter()
                .map(|row| {
                    (0..20)
                        .map(|x| self.term.grid()[row.line][Column(x)].c)
                        .collect::<String>()
                        .trim_end()
                        .to_owned()
                })
                .collect()
        }
    }

    #[test]
    fn finds_marks_split_across_pieces() {
        let mut scanner = Scanner::default();
        assert_eq!(scanner.find(b"hola\x1b]13"), None);
        assert_eq!(scanner.find(b"3;D;1"), None);
        assert_eq!(scanner.find(b"30\x07x"), Some((3, Mark::Done(Some(130)))));
        assert_eq!(
            scanner.find(b"\x1b]0;titulo\x07\x1b]133;A;k=v\x1b\\"),
            Some((24, Mark::Prompt))
        );
        assert_eq!(
            scanner.find(b"\x1b]133;Z\x07\x1b]133;C\x07"),
            Some((16, Mark::Output))
        );
    }

    #[test]
    fn groups_each_command_with_its_output() {
        let mut fixture = Fixture::new();
        fixture.feed("bienvenida\r\n");
        fixture.run("echo uno", "uno\r\n", 0);
        fixture.run("true", "", 0);
        fixture.run("un comando largo que parte", "a\r\nb", 2);
        let blocks = fixture.blocks.list();
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0].command, "echo uno");
        assert_eq!(
            (blocks[0].prompt, blocks[0].output, blocks[0].end),
            (2, 3, Some(4))
        );
        assert_eq!(blocks[2].command, "un comando largo que parte");
        assert!(blocks[2].failed() && !blocks[0].failed());
        // Output without a final line break still belongs to its command.
        let (term, lines) = (&fixture.term, &fixture.lines);
        let id = blocks[2].id;
        assert_eq!(fixture.blocks.output(id, term, lines).unwrap(), "a\nb");
        assert_eq!(fixture.blocks.length(&blocks[1], term, lines), 0);
        assert!(fixture.blocks.at(1).is_none());
        assert_eq!(fixture.blocks.at(3).unwrap().id, blocks[0].id);
    }

    #[test]
    fn folding_and_filtering_hide_lines_but_keep_the_view_full() {
        let mut fixture = Fixture::new();
        fixture.run("uno", "1\r\n2\r\n3\r\n", 0);
        fixture.run("dos", "x\r\n", 1);
        fixture.feed("\x1b]133;A\x07$ ");
        assert_eq!(fixture.shown(), ["3", "$ dos", "x", "$"]);
        let first = fixture.blocks.list()[0].id;
        fixture.blocks.toggle(first);
        assert_eq!(fixture.shown(), ["$ uno", "$ dos", "x", "$"]);
        fixture.blocks.toggle(first);
        fixture.blocks.errors_only = true;
        assert_eq!(fixture.shown(), ["$ dos", "x", "$"]);
        // A command still running does not bring back the lines before it.
        fixture.feed("\x1b]133;B\x07tres\r\n\x1b]133;C\x07");
        assert!(fixture.blocks.hidden(1) && !fixture.blocks.hidden(7));
        fixture.feed("\x1b]133;D;0\x07\x1b]133;A\x07$ ");
        fixture.blocks.errors_only = false;
        fixture.blocks.fold_all(true);
        let hidden = |n| fixture.blocks.hidden(n);
        reveal(&mut fixture.term, &fixture.lines, 1, hidden);
        assert_eq!(fixture.shown()[0], "$ uno");
    }

    #[test]
    fn scrolling_passes_over_folded_output() {
        let mut fixture = Fixture::new();
        fixture.run("antes", "a\r\nb\r\nc\r\n", 0);
        fixture.run("largo", &"y\r\n".repeat(20), 0);
        fixture.feed("$ ");
        let id = fixture.blocks.list()[1].id;
        fixture.blocks.toggle(id);
        let blocks = &fixture.blocks;
        assert_eq!(
            view(&fixture.term, &fixture.lines, |n| blocks.hidden(n)).len(),
            4
        );
        scroll(&mut fixture.term, &fixture.lines, 1, |n| blocks.hidden(n));
        assert_eq!(fixture.shown(), ["a", "b", "c", "$ largo"]);
        let blocks = &fixture.blocks;
        scroll(&mut fixture.term, &fixture.lines, -1, |n| blocks.hidden(n));
        assert_eq!(fixture.shown(), ["b", "c", "$ largo", "$"]);
    }

    #[test]
    fn reconstructs_the_text_typed_at_a_marked_prompt_across_wraps() {
        let mut fixture = Fixture::new();
        fixture.feed("\x1b]133;A\x07$ \x1b]133;B\x07ls | gr");
        assert_eq!(
            fixture
                .blocks
                .currently_typed(&fixture.term, &fixture.lines)
                .as_deref(),
            Some("ls | gr")
        );
        assert_eq!(
            fixture
                .blocks
                .currently_typed(&fixture.term, &fixture.lines)
                .and_then(|typed| crate::suggest::word(&typed).map(str::to_owned)),
            Some("gr".into())
        );

        let mut wrapped = Fixture::new();
        let command = "grep -n keyward src/terminal.rs";
        wrapped.feed(&format!("\x1b]133;A\x07$ \x1b]133;B\x07{command}"));
        let reconstructed = wrapped
            .blocks
            .currently_typed(&wrapped.term, &wrapped.lines)
            .unwrap();
        assert_eq!(reconstructed, command);
    }

    #[test]
    fn reconstructs_wide_chars_without_spacers() {
        let mut fixture = Fixture::new();
        fixture.feed("\x1b]133;A\x07$ \x1b]133;B\x07a世x");
        assert_eq!(
            fixture
                .blocks
                .currently_typed(&fixture.term, &fixture.lines)
                .as_deref(),
            Some("a世x")
        );
    }

    #[test]
    fn clearing_the_screen_starts_over() {
        let mut fixture = Fixture::new();
        fixture.run("uno", "1\r\n2\r\n3\r\n4\r\n", 0);
        fixture.run("clear", "\x1b[H\x1b[2J\x1b[3J", 0);
        assert!(fixture.blocks.list().is_empty());
        fixture.run("dos", "2\r\n", 0);
        assert_eq!(fixture.blocks.list()[0].command, "dos");
    }
}
