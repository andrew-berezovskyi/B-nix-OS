use super::*;
use crate::Decoder;

fn point(row: usize, column: usize) -> Endpoint {
    Endpoint { row, column }
}

fn input<const ROWS: usize, const COLS: usize>(screen: &mut Viewport<ROWS, COLS>, bytes: &[u8]) {
    Decoder::default().feed(bytes, |event| screen.apply(event));
}

#[test]
fn reverse_selection_extracts_multiline_utf8_and_blank_cells() {
    let mut screen = Viewport::<2, 5>::new().unwrap();
    input(&mut screen, "A\u{0416}\u{1f642}\r\nZ".as_bytes());
    let selection = Selection::new(&screen, point(1, 3), point(0, 1)).unwrap();
    assert_eq!(selection.anchor(), point(1, 3));
    assert_eq!(selection.head(), point(0, 1));
    let expected = "\u{0416}\u{1f642}  \nZ  ";
    let mut output = [0xa5; 16];
    assert_eq!(selection.encoded_length(&screen), Ok(expected.len()));
    assert_eq!(selection.extract(&screen, &mut output), Ok(expected));
    assert_eq!(&output[expected.len()..], &[0xa5; 4]);
}

#[test]
fn tightly_sized_output_succeeds_and_short_buffer_remains_intact() {
    let mut screen = Viewport::<1, 2>::new().unwrap();
    input(&mut screen, "\u{1f642}Y".as_bytes());
    let selection = Selection::new(&screen, point(0, 0), point(0, 2)).unwrap();
    let mut short = [0xaa; 4];
    assert_eq!(
        selection.extract(&screen, &mut short),
        Err(Error::BufferTooSmall { required: 5 })
    );
    assert_eq!(short, [0xaa; 4]);
    let mut exact = [0; 5];
    assert_eq!(selection.extract(&screen, &mut exact), Ok("\u{1f642}Y"));
}

#[test]
fn validates_endpoints_and_preserves_existing_head_after_invalid_extension() {
    let screen = Viewport::<2, 3>::new().unwrap();
    assert_eq!(
        Selection::new(&screen, point(0, 0), point(2, 0)),
        Err(Error::Endpoint)
    );
    assert_eq!(
        Selection::new(&screen, point(0, 4), point(1, 0)),
        Err(Error::Endpoint)
    );
    let mut selection = Selection::new(&screen, point(0, 0), point(0, 1)).unwrap();
    selection.extend(&screen, point(1, 3)).unwrap();
    assert_eq!(
        selection.extend(&screen, point(1, usize::MAX)),
        Err(Error::Endpoint)
    );
    assert_eq!(selection.head(), point(1, 3));
    let smaller = Viewport::<1, 3>::new().unwrap();
    let mut output = [0xa5; 16];
    assert_eq!(
        selection.extract(&smaller, &mut output),
        Err(Error::Endpoint)
    );
    assert_eq!(output, [0xa5; 16]);
}

#[test]
fn reads_scrolled_rows_in_display_order_and_handles_empty_intervals() {
    let mut screen = Viewport::<2, 2>::new().unwrap();
    input(&mut screen, b"X\r\nAB\r\nCD");
    let mut output = [0; 5];
    let all = Selection::new(&screen, point(0, 0), point(1, 2)).unwrap();
    assert_eq!(all.extract(&screen, &mut output), Ok("AB\nCD"));
    let separator = Selection::new(&screen, point(0, 2), point(1, 0)).unwrap();
    assert_eq!(separator.extract(&screen, &mut output), Ok("\n"));
    let empty = Selection::new(&screen, point(0, 1), point(0, 1)).unwrap();
    assert_eq!(empty.extract(&screen, &mut []), Ok(""));
}
