//! Bounded visible Terminal cells driven by typed decoder events.
//!
//! Each Unicode scalar occupies one cell in this model. Font shaping,
//! grapheme widths and rendering belong to other components.

use crate::{Direction, Event, Style};

const TAB_WIDTH: usize = 8;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Rendition {
    pub bold: bool,
    pub foreground: Option<u8>,
    pub background: Option<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Cell {
    pub scalar: Option<char>,
    pub rendition: Rendition,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Cursor {
    pub row: usize,
    pub column: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EmptyViewport;

pub struct Viewport<const ROWS: usize, const COLS: usize> {
    rows: [[Cell; COLS]; ROWS],
    top: usize,
    cursor: Cursor,
    rendition: Rendition,
    wrap_pending: bool,
}

impl<const ROWS: usize, const COLS: usize> Viewport<ROWS, COLS> {
    pub fn new() -> Result<Self, EmptyViewport> {
        if ROWS == 0 || COLS == 0 {
            return Err(EmptyViewport);
        }
        let rendition = Rendition::default();
        let blank = Cell {
            scalar: None,
            rendition,
        };
        Ok(Self {
            rows: [[blank; COLS]; ROWS],
            top: 0,
            cursor: Cursor::default(),
            rendition,
            wrap_pending: false,
        })
    }

    /// Return a visible row in display order.
    pub fn row(&self, index: usize) -> Option<&[Cell; COLS]> {
        (index < ROWS).then(|| &self.rows[self.index(index)])
    }

    pub const fn cursor(&self) -> Cursor {
        self.cursor
    }

    pub fn apply(&mut self, event: Event) {
        self.apply_with_eviction(event, |_| {});
    }

    pub(super) fn apply_with_eviction(
        &mut self,
        event: Event,
        mut evicted: impl FnMut(&[Cell; COLS]),
    ) {
        self.wrap_pending &= matches!(event, Event::Style(_) | Event::Text(_));
        match event {
            Event::Style(style) => self.apply_style(style),
            Event::Text(scalar) => self.write(scalar, &mut evicted),
            Event::Newline => self.line_feed(&mut evicted),
            Event::CarriageReturn => self.cursor.column = 0,
            Event::Backspace => self.cursor.column = self.cursor.column.saturating_sub(1),
            Event::Tab => {
                let step = TAB_WIDTH - self.cursor.column % TAB_WIDTH;
                self.cursor.column = self.cursor.column.saturating_add(step).min(COLS - 1);
            }
            Event::Move { direction, count } => self.move_by(direction, usize::from(count)),
            Event::Position { row, column } => {
                self.cursor.row = usize::from(row.saturating_sub(1)).min(ROWS - 1);
                self.cursor.column = usize::from(column.saturating_sub(1)).min(COLS - 1);
            }
        }
    }

    fn write(&mut self, scalar: char, evicted: &mut impl FnMut(&[Cell; COLS])) {
        if scalar.is_control() {
            return;
        }
        if self.wrap_pending {
            self.cursor.column = 0;
            self.line_feed(evicted);
        }
        let index = self.index(self.cursor.row);
        self.rows[index][self.cursor.column] = Cell {
            scalar: Some(scalar),
            rendition: self.rendition,
        };
        self.wrap_pending = self.cursor.column == COLS - 1;
        if !self.wrap_pending {
            self.cursor.column += 1;
        }
    }

    fn line_feed(&mut self, evicted: &mut impl FnMut(&[Cell; COLS])) {
        if self.cursor.row == ROWS - 1 {
            evicted(&self.rows[self.top]);
            self.rows[self.top].fill(Cell {
                scalar: None,
                rendition: self.rendition,
            });
            self.top = self.index(1);
        } else {
            self.cursor.row += 1;
        }
    }

    fn index(&self, row: usize) -> usize {
        let until_wrap = ROWS - self.top;
        if row < until_wrap {
            self.top + row
        } else {
            row - until_wrap
        }
    }

    fn move_by(&mut self, direction: Direction, count: usize) {
        match direction {
            Direction::Up => self.cursor.row = self.cursor.row.saturating_sub(count),
            Direction::Down => {
                self.cursor.row = self.cursor.row.saturating_add(count).min(ROWS - 1)
            }
            Direction::Left => self.cursor.column = self.cursor.column.saturating_sub(count),
            Direction::Right => {
                self.cursor.column = self.cursor.column.saturating_add(count).min(COLS - 1)
            }
        }
    }

    fn apply_style(&mut self, style: Style) {
        match style {
            Style::Reset => self.rendition = Rendition::default(),
            Style::Bold(bold) => self.rendition.bold = bold,
            Style::Foreground(color) if color.is_none_or(|value| value < 8) => {
                self.rendition.foreground = color;
            }
            Style::Background(color) if color.is_none_or(|value| value < 8) => {
                self.rendition.background = color;
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Decoder;

    fn input<const ROWS: usize, const COLS: usize>(
        screen: &mut Viewport<ROWS, COLS>,
        bytes: &[u8],
    ) {
        Decoder::default().feed(bytes, |event| screen.apply(event));
    }

    fn scalars<const ROWS: usize, const COLS: usize>(
        screen: &Viewport<ROWS, COLS>,
        row: usize,
    ) -> [Option<char>; COLS] {
        screen.row(row).unwrap().map(|cell| cell.scalar)
    }

    #[test]
    fn applies_decoded_styles_and_delays_wrap_until_next_print() {
        let mut screen = Viewport::<2, 3>::new().unwrap();
        input(&mut screen, b"\x1b[1;32mABC\x1b[0m");
        assert_eq!(screen.cursor(), Cursor { row: 0, column: 2 });
        assert_eq!(scalars(&screen, 0), [Some('A'), Some('B'), Some('C')]);
        assert_eq!(scalars(&screen, 1), [None; 3]);
        assert!(screen.row(0).unwrap().iter().all(|cell| {
            cell.rendition
                == Rendition {
                    bold: true,
                    foreground: Some(2),
                    background: None,
                }
        }));
        input(&mut screen, b"D");
        assert_eq!(scalars(&screen, 1), [Some('D'), None, None]);
        assert_eq!(screen.row(1).unwrap()[0].rendition, Rendition::default());
    }

    #[test]
    fn line_feeds_scroll_and_recycle_only_the_oldest_visible_row() {
        let mut screen = Viewport::<2, 2>::new().unwrap();
        input(&mut screen, b"1\r\n2\r\n3\r\n4");
        assert_eq!(scalars(&screen, 0), [Some('3'), None]);
        assert_eq!(scalars(&screen, 1), [Some('4'), None]);
        assert_eq!(screen.cursor(), Cursor { row: 1, column: 1 });
        assert!(screen.row(2).is_none());
        input(&mut screen, b"5\r\n");
        assert_eq!(scalars(&screen, 0), [Some('4'), Some('5')]);
        assert_eq!(scalars(&screen, 1), [None; 2]);
    }

    #[test]
    fn cursor_controls_clamp_without_scrolling_and_preserve_line_feed_column() {
        let mut screen = Viewport::<2, 12>::new().unwrap();
        input(&mut screen, b"\t\x08\n");
        assert_eq!(screen.cursor(), Cursor { row: 1, column: 7 });
        input(&mut screen, b"\x1b[999C\x1b[999B");
        assert_eq!(screen.cursor(), Cursor { row: 1, column: 11 });
        input(&mut screen, b"\x1b[999D\x1b[999A");
        assert_eq!(screen.cursor(), Cursor::default());
        input(&mut screen, b"\x1b[999;999HX\rY");
        assert_eq!(screen.row(1).unwrap()[11].scalar, Some('X'));
        assert_eq!(screen.row(1).unwrap()[0].scalar, Some('Y'));
    }

    #[test]
    fn accepts_single_cell_and_validated_scalar_events() {
        assert!(matches!(Viewport::<0, 1>::new(), Err(EmptyViewport)));
        assert!(matches!(Viewport::<1, 0>::new(), Err(EmptyViewport)));
        let mut screen = Viewport::<1, 1>::new().unwrap();
        screen.apply(Event::Style(Style::Foreground(Some(255))));
        screen.apply(Event::Text('\u{0085}'));
        assert_eq!(scalars(&screen, 0), [None]);
        input(&mut screen, "\u{1f642}B".as_bytes());
        assert_eq!(scalars(&screen, 0), [Some('B')]);
        assert_eq!(screen.row(0).unwrap()[0].rendition.foreground, None);
    }
}
