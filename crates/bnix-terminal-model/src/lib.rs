#![no_std]
#![forbid(unsafe_code)]

//! Native Terminal stream decoding and local session models.

pub mod history;
pub mod scrollback;
pub mod selection;
pub mod viewport;

const ESC: u8 = 0x1b;
const MAX_PARAMETERS: usize = 8;
const MAX_PARAMETER: u16 = 999;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Up,
    Down,
    Right,
    Left,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Style {
    Reset,
    Bold(bool),
    /// None restores the default. Values 0 through 7 select ANSI colors.
    Foreground(Option<u8>),
    Background(Option<u8>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    Text(char),
    Newline,
    CarriageReturn,
    Backspace,
    Tab,
    Move {
        direction: Direction,
        count: u16,
    },
    /// A one-based position. The screen owner clamps it to its viewport.
    Position {
        row: u16,
        column: u16,
    },
    Style(Style),
}

#[derive(Clone, Copy, Default)]
enum State {
    #[default]
    Text,
    Escape,
    EscapeIntermediate,
    Csi,
    CsiDiscard,
    String {
        osc: bool,
        escape: bool,
    },
}

/// Keeps only bounded parsing state across stream reads. It never exposes
/// control strings or forwards raw escape bytes to the display adapter.
#[derive(Default)]
pub struct Decoder {
    state: State,
    utf8: [u8; 4],
    utf8_len: usize,
    utf8_end: usize,
    params: [u16; MAX_PARAMETERS],
    param: usize,
    digits: u8,
}

impl Decoder {
    pub fn feed(&mut self, bytes: &[u8], mut emit: impl FnMut(Event)) {
        for &byte in bytes {
            match self.state {
                State::Text => self.text(byte, &mut emit),
                State::String { osc, escape } => {
                    // OSC additionally accepts BEL. Other strings require ST.
                    self.state = if (osc && byte == 7) || (escape && byte == b'\\') {
                        State::Text
                    } else {
                        State::String {
                            osc,
                            escape: byte == ESC,
                        }
                    };
                }
                _ if byte == ESC => self.state = State::Escape,
                State::Escape => {
                    self.state = match byte {
                        b'[' => {
                            self.params = [0; MAX_PARAMETERS];
                            self.param = 0;
                            self.digits = 0;
                            State::Csi
                        }
                        b']' | b'P' | b'X' | b'^' | b'_' => State::String {
                            osc: byte == b']',
                            escape: false,
                        },
                        0x20..=0x2f => State::EscapeIntermediate,
                        _ => State::Text,
                    };
                }
                State::EscapeIntermediate => {
                    if !(0x20..=0x2f).contains(&byte) {
                        self.state = State::Text;
                    }
                }
                State::Csi => self.csi(byte, &mut emit),
                State::CsiDiscard => {
                    if (0x40..=0x7e).contains(&byte) {
                        self.state = State::Text;
                    }
                }
            }
        }
    }

    /// Finish a stream and clear parser state for reuse.
    pub fn finish(&mut self, mut emit: impl FnMut(Event)) {
        if self.utf8_len != 0 {
            emit(Event::Text(char::REPLACEMENT_CHARACTER));
        }
        *self = Self::default();
    }

    fn text(&mut self, byte: u8, emit: &mut impl FnMut(Event)) {
        if self.utf8_len != 0 {
            let valid = self.is_continuation(byte);
            if valid {
                self.utf8[self.utf8_len] = byte;
                self.utf8_len += 1;
                if self.utf8_len < self.utf8_end {
                    return;
                }
                let scalar = core::str::from_utf8(&self.utf8[..self.utf8_end])
                    .expect("checked UTF-8 sequence")
                    .chars()
                    .next()
                    .expect("one completed scalar");
                if !scalar.is_control() {
                    emit(Event::Text(scalar));
                }
            } else {
                emit(Event::Text(char::REPLACEMENT_CHARACTER));
            }
            self.utf8_len = 0;
            if valid {
                return;
            }
        }

        let event = match byte {
            ESC => {
                self.state = State::Escape;
                return;
            }
            b'\n' => Event::Newline,
            b'\r' => Event::CarriageReturn,
            8 => Event::Backspace,
            b'\t' => Event::Tab,
            0x20..=0x7e => Event::Text(char::from(byte)),
            0x00..=0x1f | 0x7f => return,
            0xc2..=0xf4 => {
                self.utf8[0] = byte;
                self.utf8_len = 1;
                self.utf8_end = if byte < 0xe0 {
                    2
                } else if byte < 0xf0 {
                    3
                } else {
                    4
                };
                return;
            }
            _ => Event::Text(char::REPLACEMENT_CHARACTER),
        };
        emit(event);
    }

    fn is_continuation(&self, byte: u8) -> bool {
        let range = match (self.utf8_len, self.utf8[0]) {
            (1, 0xe0) => 0xa0..=0xbf,
            (1, 0xed) => 0x80..=0x9f,
            (1, 0xf0) => 0x90..=0xbf,
            (1, 0xf4) => 0x80..=0x8f,
            _ => 0x80..=0xbf,
        };
        range.contains(&byte)
    }

    fn csi(&mut self, byte: u8, emit: &mut impl FnMut(Event)) {
        match byte {
            b'0'..=b'9' if self.digits < 3 => {
                let value = self.params[self.param] * 10 + u16::from(byte - b'0');
                debug_assert!(value <= MAX_PARAMETER);
                self.params[self.param] = value;
                self.digits += 1;
            }
            b';' if self.param + 1 < MAX_PARAMETERS => {
                self.param += 1;
                self.digits = 0;
            }
            0x40..=0x7e => {
                let params = &self.params[..=self.param];
                Self::emit_csi(byte, params, emit);
                self.state = State::Text;
            }
            _ => self.state = State::CsiDiscard,
        }
    }

    fn emit_csi(byte: u8, params: &[u16], emit: &mut impl FnMut(Event)) {
        let direction = match byte {
            b'A' => Some(Direction::Up),
            b'B' => Some(Direction::Down),
            b'C' => Some(Direction::Right),
            b'D' => Some(Direction::Left),
            _ => None,
        };
        if let (Some(direction), [count]) = (direction, params) {
            emit(Event::Move {
                direction,
                count: (*count).max(1),
            });
        }
        if matches!(byte, b'H' | b'f') && params.len() <= 2 {
            emit(Event::Position {
                row: params[0].max(1),
                column: params.get(1).copied().unwrap_or(1).max(1),
            });
        }
        if byte == b'm' && params.iter().all(|&param| style(param).is_some()) {
            for &param in params {
                emit(Event::Style(style(param).expect("prevalidated SGR")));
            }
        }
    }
}

fn style(param: u16) -> Option<Style> {
    match param {
        0 => Some(Style::Reset),
        1 => Some(Style::Bold(true)),
        22 => Some(Style::Bold(false)),
        30..=37 => Some(Style::Foreground(Some((param - 30) as u8))),
        39 => Some(Style::Foreground(None)),
        40..=47 => Some(Style::Background(Some((param - 40) as u8))),
        49 => Some(Style::Background(None)),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
