extern crate std;

use self::std::vec::Vec;
use super::*;

fn collect(chunks: &[&[u8]]) -> Vec<Event> {
    let mut decoder = Decoder::default();
    let mut events = Vec::new();
    for chunk in chunks {
        decoder.feed(chunk, |event| events.push(event));
    }
    decoder.finish(|event| events.push(event));
    events
}

#[test]
fn decodes_fragmented_utf8_and_reports_invalid_scalars() {
    assert_eq!(
        collect(&[
            b"A\xd0",
            b"\x96\xf0\x9f",
            b"\x98\x80\xe2",
            b"X\xc2",
            b"\x85\xee"
        ]),
        [
            Event::Text('A'),
            Event::Text('\u{0416}'),
            Event::Text('\u{1f600}'),
            Event::Text(char::REPLACEMENT_CHARACTER),
            Event::Text('X'),
            Event::Text(char::REPLACEMENT_CHARACTER),
        ]
    );
    for bytes in [b"\xe0\x80\x80", b"\xed\xa0\x80", b"\xf4\x90\x80"] {
        assert_eq!(
            collect(&[bytes]),
            [Event::Text(char::REPLACEMENT_CHARACTER); 3]
        );
    }
}

#[test]
fn decodes_allowlisted_cursor_controls_and_style_in_order() {
    assert_eq!(
        collect(&[
            b"\r\n\x08\t\x1b[",
            b"A\x1b[23D\x1b[2;7H\x1b[;f\x1b[1;32;44m",
            b"\x1b[22;39;49m\x1b[m"
        ]),
        [
            Event::CarriageReturn,
            Event::Newline,
            Event::Backspace,
            Event::Tab,
            Event::Move {
                direction: Direction::Up,
                count: 1
            },
            Event::Move {
                direction: Direction::Left,
                count: 23
            },
            Event::Position { row: 2, column: 7 },
            Event::Position { row: 1, column: 1 },
            Event::Style(Style::Bold(true)),
            Event::Style(Style::Foreground(Some(2))),
            Event::Style(Style::Background(Some(4))),
            Event::Style(Style::Bold(false)),
            Event::Style(Style::Foreground(None)),
            Event::Style(Style::Background(None)),
            Event::Style(Style::Reset),
        ]
    );
}

#[test]
fn discards_control_strings_unsupported_and_excessive_sequences() {
    assert_eq!(
        collect(&[
            b"\x1b]52;c;ignored\x07\x1bPignored\x1b",
            b"\\\x1b_ignored\x07still ignored\x1b\\\x1b(B",
            b"\x1b[1000A\x1b[0;0;0;0;0;0;0;0;0m\x1b[?25h\x1b[1;38;5;31m",
            b"\x1b[12?\x1b[2C\x1b]unfinished",
        ]),
        [Event::Move {
            direction: Direction::Right,
            count: 2
        }]
    );
}

#[test]
fn maintains_constant_state_across_long_strings_and_resets_on_finish() {
    let mut decoder = Decoder::default();
    decoder.feed(b"\x1b]0;", |_| panic!("unexpected event"));
    for _ in 0..1024 {
        decoder.feed(&[b'x'; 256], |_| panic!("unexpected event"));
    }
    decoder.finish(|_| panic!("unexpected event"));
    let mut events = Vec::new();
    decoder.feed(b"ok", |event| events.push(event));
    assert_eq!(events, [Event::Text('o'), Event::Text('k')]);
}
