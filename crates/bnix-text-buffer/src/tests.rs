use super::*;

#[test]
fn grapheme_motion_keeps_combining_marks_emoji_and_crlf_together() {
    let combined = "\u{456}\u{308}";
    let emoji = "\u{1f469}\u{200d}\u{1f4bb}";
    let input = "\u{456}\u{308}\u{1f469}\u{200d}\u{1f4bb}\r\nZ";
    let mut buffer = TextBuffer::<64>::from_utf8(input.as_bytes()).unwrap();
    buffer.move_grapheme(Direction::Later, false);
    assert_eq!(buffer.selection().cursor, combined.len());
    buffer.move_grapheme(Direction::Later, true);
    assert_eq!(
        buffer.selection().range(),
        combined.len()..combined.len() + emoji.len()
    );
    buffer.move_grapheme(Direction::Later, false);
    assert!(buffer.delete_grapheme(Direction::Later));
    assert_eq!(buffer.text(), "\u{456}\u{308}\u{1f469}\u{200d}\u{1f4bb}Z");
    assert!(buffer.delete_grapheme(Direction::Earlier));
    assert_eq!(buffer.text(), "\u{456}\u{308}Z");
}

#[test]
fn grapheme_deletion_expands_scalar_selections_in_both_directions() {
    let mut buffer = TextBuffer::<32>::from_utf8("x\u{456}\u{308}y".as_bytes()).unwrap();
    buffer
        .set_grapheme_selection(Selection {
            anchor: 3,
            cursor: 1,
        })
        .unwrap();
    assert_eq!(
        buffer.selection(),
        Selection {
            anchor: 5,
            cursor: 1
        }
    );
    assert!(buffer.delete_grapheme(Direction::Earlier));
    assert_eq!(buffer.text(), "xy");

    for direction in [Direction::Earlier, Direction::Later] {
        let mut buffer = TextBuffer::<32>::from_utf8("x\u{456}\u{308}y".as_bytes()).unwrap();
        buffer
            .set_selection(Selection {
                anchor: 3,
                cursor: 3,
            })
            .unwrap();
        assert!(buffer.delete_grapheme(direction));
        assert_eq!(buffer.text(), "xy");
        assert_eq!(buffer.selection().cursor, 1);
    }
}

#[test]
fn deleting_between_regional_indicators_keeps_the_caret_on_a_new_boundary() {
    let mut buffer = TextBuffer::<32>::from_utf8("\u{1f1fa}x\u{1f1e6}".as_bytes()).unwrap();
    buffer.move_grapheme(Direction::Later, false);
    assert!(buffer.delete_grapheme(Direction::Later));
    assert_eq!(buffer.text(), "\u{1f1fa}\u{1f1e6}");
    assert_eq!(buffer.selection(), Selection::default());
    buffer.move_grapheme(Direction::Later, false);
    assert_eq!(buffer.selection().cursor, buffer.text().len());
}

#[test]
fn grapheme_paste_preserves_chunk_order_and_moves_out_of_a_joined_suffix() {
    let mut buffer = TextBuffer::<32>::from_utf8("\u{1f1e6}".as_bytes()).unwrap();
    buffer.paste_graphemes("\u{1f1fa}!".as_bytes()).unwrap();
    assert_eq!(buffer.text(), "\u{1f1fa}!\u{1f1e6}");
    assert_eq!(buffer.selection().cursor, 5);

    let mut buffer = TextBuffer::<32>::from_utf8("\u{1f1e6}".as_bytes()).unwrap();
    buffer.paste_graphemes("\u{1f1fa}".as_bytes()).unwrap();
    assert_eq!(buffer.selection().cursor, 8);
    buffer.paste_graphemes(b"!").unwrap();
    assert_eq!(buffer.text(), "\u{1f1fa}\u{1f1e6}!");
}

#[test]
fn word_motion_preserves_utf8_offsets_and_skips_punctuation() {
    let text = "one_two: \u{43a}\u{456}\u{442} \u{1f342} 20";
    let mut buffer = TextBuffer::<48>::from_utf8(text.as_bytes()).unwrap();
    let second = text.find('\u{43a}').unwrap();
    let third = text.find("20").unwrap();

    buffer.move_word(Direction::Later, false);
    assert_eq!(
        buffer.selection(),
        Selection {
            anchor: second,
            cursor: second
        }
    );
    buffer.move_word(Direction::Later, true);
    assert_eq!(
        buffer.selection(),
        Selection {
            anchor: second,
            cursor: third
        }
    );
    buffer.move_word(Direction::Earlier, false);
    assert_eq!(buffer.selection().cursor, second);
    buffer.move_word(Direction::Earlier, false);
    assert_eq!(buffer.selection().cursor, 0);

    buffer
        .set_selection(Selection {
            anchor: text.len(),
            cursor: text.len(),
        })
        .unwrap();
    buffer.move_word(Direction::Earlier, false);
    assert_eq!(buffer.selection().cursor, third);
    buffer.move_word(Direction::Later, false);
    assert_eq!(buffer.selection().cursor, text.len());
    assert_eq!(buffer.text(), text);
}

#[test]
fn moves_and_extends_in_scalar_units_and_collapses_to_nearest_edge() {
    let mut buffer = TextBuffer::<24>::from_utf8("A\u{0416}\u{1f642}Z".as_bytes()).unwrap();
    buffer.move_cursor(Direction::Later, false);
    assert_eq!(
        buffer.selection(),
        Selection {
            anchor: 1,
            cursor: 1
        }
    );
    buffer.move_cursor(Direction::Later, true);
    buffer.move_cursor(Direction::Later, true);
    assert_eq!(
        buffer.selection(),
        Selection {
            anchor: 1,
            cursor: 7
        }
    );
    buffer.move_cursor(Direction::Earlier, false);
    assert_eq!(
        buffer.selection(),
        Selection {
            anchor: 1,
            cursor: 1
        }
    );
    buffer.move_cursor(Direction::Later, false);
    buffer.move_cursor(Direction::Earlier, true);
    assert_eq!(
        buffer.selection(),
        Selection {
            anchor: 3,
            cursor: 1
        }
    );
    buffer.move_cursor(Direction::Later, false);
    assert_eq!(
        buffer.selection(),
        Selection {
            anchor: 3,
            cursor: 3
        }
    );
}

#[test]
fn paste_and_removal_preserve_multibyte_suffix_and_track_cursor() {
    let mut buffer = TextBuffer::<15>::from_utf8("a\u{00e9}\u{1f642}".as_bytes()).unwrap();
    buffer
        .set_selection(Selection {
            anchor: 3,
            cursor: 1,
        })
        .unwrap();
    buffer.paste("\u{0416}\u{1f680}".as_bytes()).unwrap();
    assert_eq!(buffer.text(), "a\u{0416}\u{1f680}\u{1f642}");
    assert_eq!(
        buffer.selection(),
        Selection {
            anchor: 7,
            cursor: 7
        }
    );
    buffer.replace(1..7, "").unwrap();
    assert_eq!(buffer.text(), "a\u{1f642}");
    assert_eq!(
        buffer.selection(),
        Selection {
            anchor: 1,
            cursor: 1
        }
    );
}

#[test]
fn invalid_utf8_boundaries_ranges_and_capacity_leave_state_intact() {
    let mut buffer = TextBuffer::<7>::from_utf8("a\u{00e9}b".as_bytes()).unwrap();
    let selection = Selection {
        anchor: 4,
        cursor: 3,
    };
    buffer.set_selection(selection).unwrap();
    assert_eq!(
        buffer.set_selection(Selection {
            anchor: 2,
            cursor: 4
        }),
        Err(Error::NonScalarBoundary)
    );
    assert_eq!(
        buffer.replace(0..2, "invalid"),
        Err(Error::NonScalarBoundary)
    );
    let reversed = Range { start: 4, end: 3 };
    assert_eq!(buffer.replace(reversed, ""), Err(Error::InvalidRange));
    assert_eq!(buffer.replace(0..usize::MAX, ""), Err(Error::InvalidRange));
    assert_eq!(buffer.paste(&[0xf0, 0x80]), Err(Error::InvalidUtf8));
    assert_eq!(buffer.paste(b"large"), Err(Error::Capacity));
    assert_eq!(buffer.text(), "a\u{00e9}b");
    assert_eq!(buffer.selection(), selection);
}

#[test]
fn supports_empty_buffers_and_exact_capacity() {
    assert!(matches!(
        TextBuffer::<4>::from_utf8(&[0xff]),
        Err(Error::InvalidUtf8)
    ));
    assert!(matches!(
        TextBuffer::<0>::from_utf8(b"a"),
        Err(Error::Capacity)
    ));
    let mut empty = TextBuffer::<0>::default();
    empty.move_cursor(Direction::Earlier, true);
    empty.move_cursor(Direction::Later, false);
    empty.paste(b"").unwrap();
    assert_eq!(empty.selection(), Selection::default());
    let mut buffer = TextBuffer::<4>::default();
    buffer.paste("\u{1f642}".as_bytes()).unwrap();
    assert_eq!(buffer.text(), "\u{1f642}");
    assert_eq!(buffer.selection().cursor, 4);
}

#[test]
fn line_edges_respect_lf_crlf_final_lines_and_multibyte_content() {
    let text = "a\u{0416}\r\n\u{1f642}z\n\nlast\r";
    let mut buffer = TextBuffer::<32>::from_utf8(text.as_bytes()).unwrap();
    buffer.move_to_line_edge(Direction::Later, false);
    assert_eq!(buffer.selection().cursor, 3);
    buffer
        .set_selection(Selection {
            anchor: 4,
            cursor: 4,
        })
        .unwrap();
    buffer.move_to_line_edge(Direction::Later, false);
    assert_eq!(buffer.selection().cursor, 3);
    buffer
        .set_selection(Selection {
            anchor: 9,
            cursor: 9,
        })
        .unwrap();
    buffer.move_to_line_edge(Direction::Earlier, true);
    assert_eq!(
        buffer.selection(),
        Selection {
            anchor: 9,
            cursor: 5
        }
    );
    buffer.move_to_line_edge(Direction::Later, true);
    assert_eq!(
        buffer.selection(),
        Selection {
            anchor: 9,
            cursor: 10
        }
    );
    buffer
        .set_selection(Selection {
            anchor: 11,
            cursor: 11,
        })
        .unwrap();
    buffer.move_to_line_edge(Direction::Later, false);
    assert_eq!(buffer.selection().cursor, 11);
    buffer
        .set_selection(Selection {
            anchor: 12,
            cursor: 12,
        })
        .unwrap();
    buffer.move_to_line_edge(Direction::Later, false);
    assert_eq!(buffer.selection().cursor, text.len());
    assert_eq!(buffer.text(), text);
}

#[test]
fn deletes_whole_multibyte_selection_or_adjacent_scalar() {
    let mut buffer = TextBuffer::<16>::from_utf8("a\u{0416}\u{1f642}z".as_bytes()).unwrap();
    assert!(!buffer.delete(Direction::Earlier));
    buffer
        .set_selection(Selection {
            anchor: 7,
            cursor: 3,
        })
        .unwrap();
    assert!(buffer.delete(Direction::Earlier));
    assert_eq!(buffer.text(), "a\u{0416}z");
    assert_eq!(
        buffer.selection(),
        Selection {
            anchor: 3,
            cursor: 3
        }
    );
    assert!(buffer.delete(Direction::Earlier));
    assert_eq!(buffer.text(), "az");
    assert_eq!(
        buffer.selection(),
        Selection {
            anchor: 1,
            cursor: 1
        }
    );
    assert!(buffer.delete(Direction::Later));
    assert_eq!(buffer.text(), "a");
    assert!(!buffer.delete(Direction::Later));
    assert_eq!(
        buffer.selection(),
        Selection {
            anchor: 1,
            cursor: 1
        }
    );
}
