//! Numbers terminal output by logical line, so a wrapped line counts once and a
//! number stays put after older lines fall off the history.
use alacritty_terminal::{
    Term,
    event::EventListener,
    grid::{Dimensions, Scroll},
    index::{Column, Line},
    term::{TermMode, cell::Flags},
    vte::ansi::Processor,
};

/// Rows of scrollback a terminal keeps.
pub(crate) const HISTORY: usize = 10_000;
/// Output is parsed in pieces far shorter than the history, so the rows each
/// one pushes out are known beforehand.
const PIECE: usize = 1024;

/// Where the cursor is and how much output there has been.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Position {
    pub(crate) total: usize,
    pub(crate) line: usize,
    pub(crate) column: usize,
}

pub(crate) struct LineCounter {
    history: usize,
    /// Logical lines that ended in rows the history no longer holds.
    dropped: usize,
    /// The scroll position to restore once the primary screen returns.
    parked: Option<usize>,
}

impl LineCounter {
    /// `history` must be the scrollback limit of the terminal it counts.
    pub(crate) fn new(history: usize) -> Self {
        Self {
            history,
            dropped: 0,
            parked: None,
        }
    }

    /// Starts again from one, for when the history is cleared.
    pub(crate) fn reset(&mut self) {
        self.dropped = 0;
    }

    /// Feeds output to the terminal, keeping track of what it forgets.
    pub(crate) fn advance<T: EventListener>(
        &mut self,
        parser: &mut Processor,
        term: &mut Term<T>,
        data: &[u8],
    ) {
        // A piece cannot break more lines than it has bytes.
        let length = PIECE.min(self.history.saturating_sub(1)).max(1);
        for piece in data.chunks(length) {
            self.piece(parser, term, piece);
        }
    }

    fn piece<T: EventListener>(
        &mut self,
        parser: &mut Processor,
        term: &mut Term<T>,
        piece: &[u8],
    ) {
        let history = term.grid().history_size();
        if term.mode().contains(TermMode::ALT_SCREEN) || history == 0 {
            parser.advance(term, piece);
            self.unpark(term);
            return;
        }
        // Whether each of the oldest rows ends its line, noted while they exist.
        // Clearing the screen pushes it into the history in a few bytes.
        let reach = piece.len() + term.screen_lines();
        let endings: Vec<bool> = if history + reach >= self.history {
            let top = term.topmost_line();
            (0..reach.min(history))
                .map(|row| !wraps(term, top + row))
                .collect()
        } else {
            Vec::new()
        };
        // A viewport that is scrolled back follows the text, so how far it
        // moves is how many rows scrolled into the history.
        let offset = term.grid().display_offset();
        scroll_to(term, 1);
        parser.advance(term, piece);
        if term.mode().contains(TermMode::ALT_SCREEN) {
            self.parked = Some(offset);
            return;
        }
        let moved = term.grid().display_offset();
        // Only clearing the history or resetting the terminal sends it back.
        if moved == 0 {
            self.dropped = 0;
            return;
        }
        let scrolled = moved - 1;
        let kept = term.grid().history_size();
        if kept == self.history {
            let lost = (history + scrolled).saturating_sub(kept);
            let known = endings.iter().take(lost).filter(|&&ends| ends).count();
            self.dropped += known + lost.saturating_sub(endings.len());
        }
        scroll_to(term, if offset == 0 { 0 } else { offset + scrolled });
    }

    fn unpark<T: EventListener>(&mut self, term: &mut Term<T>) {
        if !term.mode().contains(TermMode::ALT_SCREEN)
            && let Some(offset) = self.parked.take()
        {
            scroll_to(term, offset);
        }
    }

    /// The number of the logical line a grid row belongs to.
    pub(crate) fn number<T>(&self, term: &Term<T>, line: Line) -> usize {
        let top = term.topmost_line();
        let ended = (top.0..line.0)
            .filter(|&row| !wraps(term, Line(row)))
            .count();
        self.dropped + 1 + ended
    }

    /// The number to show beside each of `rows` grid rows starting at `first`:
    /// none for the continuation of a wrapped line or below the last output.
    pub(crate) fn labels<T>(&self, term: &Term<T>, first: Line, rows: usize) -> Vec<Option<usize>> {
        let top = term.topmost_line();
        let last = last_used(term);
        let mut number = self.number(term, first);
        (0..rows)
            .map(|row| {
                let line = first + row;
                let continues = line > top && wraps(term, line - 1);
                if row > 0 && !continues {
                    number += 1;
                }
                (line <= last && !continues).then_some(number)
            })
            .collect()
    }

    pub(crate) fn position<T>(&self, term: &Term<T>) -> Position {
        let cursor = term.grid().cursor.point;
        let top = term.topmost_line();
        let mut column = cursor.column.0 + 1;
        let mut line = cursor.line;
        while line > top && wraps(term, line - 1) {
            column += term.columns();
            line -= 1;
        }
        Position {
            total: self.number(term, last_used(term)),
            line: self.number(term, cursor.line),
            column,
        }
    }

    /// How many lines the selection touches.
    pub(crate) fn selected<T>(&self, term: &Term<T>) -> Option<usize> {
        let range = term.selection.as_ref()?.to_range(term)?;
        // Blank rows below the output are not lines of it.
        let end = range.end.line.min(last_used(term)).max(range.start.line);
        Some(self.number(term, end) - self.number(term, range.start.line) + 1)
    }
}

/// Whether the text of a row continues on the next one.
pub(crate) fn wraps<T>(term: &Term<T>, line: Line) -> bool {
    term.grid()[line][Column(term.columns() - 1)]
        .flags
        .contains(Flags::WRAPLINE)
}

/// The lowest row with output or the cursor.
fn last_used<T>(term: &Term<T>) -> Line {
    let cursor = term.grid().cursor.point.line;
    (cursor.0 + 1..term.screen_lines() as i32)
        .rev()
        .map(Line)
        .find(|&line| !term.grid()[line].is_clear())
        .unwrap_or(cursor)
}

fn scroll_to<T: EventListener>(term: &mut Term<T>, offset: usize) {
    term.scroll_display(Scroll::Bottom);
    if offset > 0 {
        term.scroll_display(Scroll::Delta(offset as i32));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::{event::VoidListener, term::Config, term::test::TermSize};

    struct Fixture {
        term: Term<VoidListener>,
        parser: Processor,
        counter: LineCounter,
    }

    impl Fixture {
        fn new(history: usize) -> Self {
            let config = Config {
                scrolling_history: history,
                ..Config::default()
            };
            Self {
                term: Term::new(config, &TermSize::new(10, 3), VoidListener),
                parser: Processor::new(),
                counter: LineCounter::new(history),
            }
        }

        fn feed(&mut self, output: &str) {
            self.counter
                .advance(&mut self.parser, &mut self.term, output.as_bytes());
        }

        fn position(&self) -> Position {
            self.counter.position(&self.term)
        }

        fn visible(&self) -> Vec<Option<usize>> {
            let first = Line(-(self.term.grid().display_offset() as i32));
            self.counter.labels(&self.term, first, 3)
        }
    }

    fn numbered(range: std::ops::Range<usize>) -> String {
        range.map(|n| format!("linea{n}\r\n")).collect()
    }

    #[test]
    fn counts_a_wrapped_line_once_and_skips_blank_rows() {
        let mut fixture = Fixture::new(100);
        fixture.feed("uno");
        assert_eq!(fixture.visible(), [Some(1), None, None]);
        fixture.feed("\r\nabcdefghijKL");
        assert_eq!(fixture.visible(), [Some(1), Some(2), None]);
        assert_eq!(
            fixture.position(),
            Position {
                total: 2,
                line: 2,
                column: 13
            }
        );
    }

    #[test]
    fn keeps_counting_after_the_history_is_full() {
        let mut fixture = Fixture::new(5);
        for batch in 0..10 {
            fixture.feed(&numbered(batch * 7..batch * 7 + 7));
        }
        assert_eq!(fixture.term.grid().history_size(), 5);
        // 70 lines were written and the cursor waits on the next one.
        assert_eq!(fixture.position().total, 71);
        assert_eq!(fixture.visible(), [Some(69), Some(70), Some(71)]);
    }

    #[test]
    fn dropped_wrapped_rows_do_not_shift_the_numbers() {
        let mut fixture = Fixture::new(4);
        for _ in 0..20 {
            fixture.feed("abcdefghijklmno\r\n");
        }
        assert_eq!(fixture.position().total, 21);
    }

    #[test]
    fn a_scrolled_back_view_stays_on_its_text() {
        let mut fixture = Fixture::new(50);
        fixture.feed(&numbered(0..10));
        fixture.term.scroll_display(Scroll::Delta(3));
        let before = fixture.visible();
        fixture.feed(&numbered(10..14));
        assert_eq!(fixture.visible(), before);
        fixture.term.scroll_display(Scroll::Bottom);
        fixture.feed("x");
        assert_eq!(fixture.term.grid().display_offset(), 0);
    }

    #[test]
    fn full_screen_programs_do_not_move_the_view_and_clearing_restarts() {
        let mut fixture = Fixture::new(50);
        fixture.feed(&numbered(0..10));
        fixture.feed("\x1b[?1049h");
        fixture.feed("pantalla\r\n\r\n\r\n\r\n");
        fixture.feed("\x1b[?1049l");
        assert_eq!(fixture.term.grid().display_offset(), 0);
        assert_eq!(fixture.position().total, 11);
        fixture.feed("\x1b[H\x1b[2J\x1b[3J");
        assert_eq!(fixture.position().total, 1);
    }
}
