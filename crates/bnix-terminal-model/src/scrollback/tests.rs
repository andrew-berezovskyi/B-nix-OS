use super::*;
use crate::Decoder;

fn output<const R: usize, const C: usize, const H: usize>(
    screen: &mut Scrollback<R, C, H>,
    text: &str,
) {
    Decoder::default().feed(text.as_bytes(), |event| screen.apply(event));
}

fn first_cells<const H: usize>(screen: &Scrollback<2, 2, H>) -> [Option<char>; 2] {
    [
        screen.row(0).unwrap()[0].scalar,
        screen.row(1).unwrap()[0].scalar,
    ]
}

#[test]
fn output_follows_live_or_preserves_an_older_view_until_eviction() {
    let mut screen = Scrollback::<2, 2, 2>::new().unwrap();
    output(&mut screen, "A\r\nB\r\nC\r\nD");
    assert_eq!(first_cells(&screen), [Some('C'), Some('D')]);
    assert!(screen.browse(Browse::Earlier));
    assert_eq!(first_cells(&screen), [Some('A'), Some('B')]);
    output(&mut screen, "\r\nE");
    assert_eq!(first_cells(&screen), [Some('B'), Some('C')]);
    assert_eq!(screen.offset(), 2);
    assert!(!screen.browse(Browse::Earlier));
    assert!(screen.browse(Browse::Later));
    assert_eq!(first_cells(&screen), [Some('D'), Some('E')]);
    assert!(screen.is_live());

    let mut screen = Scrollback::<2, 2, 4>::new().unwrap();
    output(&mut screen, "A\r\nB\r\nC\r\nD");
    screen.browse(Browse::Earlier);
    output(&mut screen, "\r\nE");
    assert_eq!(first_cells(&screen), [Some('A'), Some('B')]);
    assert_eq!(screen.offset(), 3);
    screen.browse(Browse::Later);
    assert_eq!(first_cells(&screen), [Some('C'), Some('D')]);
    screen.browse(Browse::Live);
    assert_eq!(first_cells(&screen), [Some('D'), Some('E')]);
}

#[test]
fn implicit_wrap_retains_unmodified_unicode_cells_and_style() {
    let mut screen = Scrollback::<1, 2, 2>::new().unwrap();
    output(&mut screen, "\x1b[1;32m\u{457}\u{1f680}\x1b[0mZ");
    assert_eq!(screen.retained_rows(), 1);
    assert_eq!(screen.row(0).unwrap()[0].scalar, Some('Z'));
    assert!(screen.browse(Browse::Earlier));
    let row = screen.row(0).unwrap();
    assert_eq!(
        row.map(|cell| cell.scalar),
        [Some('\u{457}'), Some('\u{1f680}')]
    );
    assert_eq!(row[0].rendition.foreground, Some(2));
    assert!(row[1].rendition.bold);
    assert!(screen.row(1).is_none());
}

#[test]
fn disabled_history_keeps_the_live_view() {
    let mut screen = Scrollback::<2, 2, 0>::new().unwrap();
    output(&mut screen, "A\r\nB\r\nC");
    assert_eq!(screen.retained_rows(), 0);
    assert!(!screen.browse(Browse::Earlier));
    assert_eq!(first_cells(&screen), [Some('B'), Some('C')]);
}
