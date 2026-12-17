use super::*;

const INTER: &[u8] = include_bytes!("../../../assets/fonts/Inter-Regular.ttf");
const MONO: &[u8] = include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf");

fn options(width: u16) -> Options {
    Options {
        pixels: 16,
        width,
        line_height: 22,
        max_lines: 4,
        align: Align::Start,
        overflow: Overflow::Wrap,
    }
}

#[test]
fn measures_and_rasterizes_approved_faces_in_both_locales() {
    for bytes in [INTER, MONO] {
        let mut face = Face::from_bytes(bytes).unwrap();
        let text = "B-nix \u{490}\u{491}\u{404}\u{454}\u{406}\u{456}\u{407}\u{457}";
        let narrow = face.layout(text, options(400)).unwrap();
        let wide = face
            .layout(
                text,
                Options {
                    pixels: 32,
                    line_height: 44,
                    ..options(400)
                },
            )
            .unwrap();
        assert_eq!(narrow.lines.len(), 1);
        assert_eq!(narrow.glyphs.len(), 13);
        assert!(wide.lines[0].width > narrow.lines[0].width);
        for glyph in narrow.glyphs {
            let bitmap = face.rasterize(glyph.character, 16).unwrap();
            assert!(bitmap.alpha.iter().any(|&alpha| alpha > 0));
            assert_eq!(
                bitmap.alpha.len(),
                bitmap.metrics.width * bitmap.metrics.height
            );
        }
    }
}

#[test]
fn wraps_words_and_long_tokens_and_clips_at_explicit_limits() {
    let face = Face::from_bytes(INTER).unwrap();
    let width = face.layout("hello", options(200)).unwrap().lines[0].width;
    let layout = face.layout("hello hello\nhello", options(width)).unwrap();
    assert_eq!(layout.lines.len(), 3);
    assert!(!layout.clipped);
    assert_eq!(layout.glyphs[5].baseline - layout.glyphs[0].baseline, 22);
    assert_eq!(layout.glyphs[5].character, 'h');
    assert!(
        face.layout(
            "hello hello",
            Options {
                max_lines: 1,
                ..options(width)
            }
        )
        .unwrap()
        .clipped
    );
    let clipped = face
        .layout(
            "hello hello",
            Options {
                overflow: Overflow::Clip,
                ..options(width)
            },
        )
        .unwrap();
    assert!(clipped.clipped);
    assert_eq!(clipped.glyphs.len(), 5);
    assert!(face.layout("longword", options(width)).unwrap().lines.len() > 1);
}

#[test]
fn wrapping_and_clipping_preserve_a_space_with_its_combining_mark() {
    let face = Face::from_bytes(INTER).unwrap();
    let text = "A  \u{308}B";
    let width = face.layout("A", options(200)).unwrap().lines[0].width;
    let wrapped = face.layout_with_carets(text, options(width)).unwrap();
    let layout = wrapped.layout();
    assert!(!layout.clipped);
    assert_eq!(layout.glyphs[0].character, 'A');
    assert_eq!(layout.glyphs[1].character, '\u{308}');
    assert_eq!(layout.glyphs[1].baseline - layout.glyphs[0].baseline, 22);
    // The first space is breakable, the second is part of the mark's cluster.
    assert_eq!(wrapped.caret_at(2).unwrap().top, 22);
    assert_eq!(wrapped.caret_at(3).unwrap().top, 22);
    assert!(wrapped.caret_at(3).unwrap().x > wrapped.caret_at(2).unwrap().x);

    let clipped = face
        .layout(
            "A \u{308}",
            Options {
                overflow: Overflow::Clip,
                ..options(width)
            },
        )
        .unwrap();
    assert!(clipped.clipped);
    assert_eq!(clipped.glyphs.len(), 1);
    assert_eq!(clipped.glyphs[0].character, 'A');
}

#[test]
fn alignment_and_cache_are_bounded_and_deterministic() {
    let mut face = Face::from_bytes(MONO).unwrap();
    let start = face.layout("code", options(200)).unwrap();
    let end = face
        .layout(
            "code",
            Options {
                align: Align::End,
                ..options(200)
            },
        )
        .unwrap();
    assert_eq!(
        end.glyphs[0].x - start.glyphs[0].x,
        200 - start.lines[0].width
    );
    face.rasterize('A', 16).unwrap();
    face.rasterize('A', 16).unwrap();
    assert_eq!(face.cached_glyphs(), 1);
    for size in 8..=96 {
        for letter in ['A', 'B', 'C'] {
            face.rasterize(letter, size).unwrap();
        }
    }
    assert!(face.cached_glyphs() <= CACHE_ENTRIES);
    assert!(face.pixels <= CACHE_PIXELS);
    assert!(
        !face
            .cache
            .iter()
            .any(|entry| (entry.0, entry.1) == ('A', 16))
    );
}

#[test]
fn rejects_non_text_and_out_of_budget_input() {
    let face = Face::from_bytes(INTER).unwrap();
    assert!(matches!(Face::from_bytes(b"no font"), Err(Error::Font)));
    assert_eq!(face.layout("\t", options(200)), Err(Error::Text));
    assert_eq!(face.layout("text", options(0)), Err(Error::Bounds));
    assert_eq!(
        face.layout("\u{10ffff}", options(200)),
        Err(Error::MissingGlyph('\u{10ffff}'))
    );
}

#[test]
fn caret_hits_use_the_same_glyph_origins_and_alignment_as_painting() {
    let face = Face::from_bytes(MONO).unwrap();
    let text = "A \u{457}B";
    let opts = Options {
        pixels: 20,
        line_height: 24,
        ..options(180)
    };
    let plain = face.layout(text, opts).unwrap();
    for align in [Align::Start, Align::Center, Align::End] {
        let opts = Options { align, ..opts };
        let mapped = face.layout_with_carets(text, opts).unwrap();
        assert_eq!(mapped.layout(), &face.layout(text, opts).unwrap());
        let gap = opts.width - plain.lines[0].width;
        let origin = match align {
            Align::Start => 0,
            Align::Center => gap / 2,
            Align::End => gap,
        };
        for (byte, glyph) in [0, 2, 4].into_iter().zip(&mapped.layout().glyphs) {
            let caret = Caret {
                byte_offset: byte,
                x: glyph.x,
                top: 0,
                height: 24,
            };
            assert_eq!(mapped.caret_at(byte), Some(caret));
            assert_eq!(mapped.hit_test(i32::from(glyph.x), 0), caret);
        }
        assert_eq!(mapped.caret_at(3), None);
        assert_eq!(mapped.hit_test(i32::MIN, i32::MIN).x, origin);
        assert_eq!(mapped.hit_test(i32::MAX, i32::MAX).byte_offset, text.len());
        assert_eq!(
            mapped.caret_at(text.len()).unwrap().x,
            origin + plain.lines[0].width
        );
        assert_eq!(mapped.hit_test(i32::from(origin) + 6, 0).byte_offset, 1);
    }
}

#[test]
fn caret_offsets_follow_hard_wrap_and_skipped_separators() {
    let face = Face::from_bytes(MONO).unwrap();
    let width = face.layout("A", options(200)).unwrap().lines[0].width;
    let mapped = face
        .layout_with_carets("\u{457}\u{457}\u{457}", options(width))
        .unwrap();
    assert_eq!(mapped.layout().lines.len(), 3);
    assert_eq!(mapped.caret_at(2).unwrap().top, 22);
    assert_eq!(
        mapped.hit_test(i32::MAX, 0),
        Caret {
            byte_offset: 2,
            x: width,
            top: 0,
            height: 22
        }
    );
    assert_eq!(mapped.hit_test(0, 21).byte_offset, 0);
    assert_eq!(mapped.hit_test(0, 22).byte_offset, 2);
    assert_eq!(mapped.hit_test(i32::MAX, i32::MAX).byte_offset, 6);

    let word_wrap = face.layout_with_carets("A   B", options(width)).unwrap();
    assert_eq!(word_wrap.caret_at(1).unwrap().top, 0);
    assert_eq!(word_wrap.caret_at(2), None);
    assert_eq!(word_wrap.caret_at(3), None);
    assert_eq!(word_wrap.caret_at(4).unwrap().top, 22);
}

#[test]
fn blank_rows_and_clipped_suffixes_expose_only_visible_source_stops() {
    let face = Face::from_bytes(MONO).unwrap();
    let width = face.layout("A", options(200)).unwrap().lines[0].width;
    let opts = Options {
        overflow: Overflow::Clip,
        ..options(width)
    };
    let clipped = face.layout_with_carets("A\u{457}B\nB", opts).unwrap();
    assert!(clipped.layout().clipped);
    assert_eq!(clipped.hit_test(i32::MAX, 0).byte_offset, 1);
    for hidden in 2..=4 {
        assert_eq!(clipped.caret_at(hidden), None);
    }
    assert_eq!(clipped.caret_at(5).unwrap().top, 22);
    let limited = face
        .layout_with_carets(
            "A\nB",
            Options {
                max_lines: 1,
                ..opts
            },
        )
        .unwrap();
    assert!(limited.layout().clipped);
    assert_eq!(limited.caret_at(2), None);
    assert_eq!(limited.hit_test(0, i32::MAX).byte_offset, 0);

    let blank = face.layout_with_carets("A\n\nB  ", options(40)).unwrap();
    assert_eq!(blank.hit_test(20, 22).byte_offset, 2);
    assert_eq!(blank.caret_at(3).unwrap().top, 44);
    assert_eq!(blank.caret_at(5), None);
    assert_eq!(blank.hit_test(i32::MAX, 45).byte_offset, 4);
    let empty = face
        .layout_with_carets(
            "",
            Options {
                align: Align::End,
                ..options(40)
            },
        )
        .unwrap();
    assert_eq!(
        empty.hit_test(0, 0),
        Caret {
            byte_offset: 0,
            x: 40,
            top: 0,
            height: 22
        }
    );
    let omitted = face.layout_with_carets("\u{407}", options(1)).unwrap();
    assert!(omitted.layout().clipped);
    assert_eq!(omitted.hit_test(0, 0).byte_offset, 0);
    assert_eq!(omitted.caret_at(2), None);
}

#[test]
fn selection_geometry_keeps_both_sides_of_a_hard_wrap_in_visual_order() {
    let face = Face::from_bytes(MONO).unwrap();
    let width = face.layout("A\u{457}", options(200)).unwrap().lines[0].width;
    let opts = Options {
        align: Align::End,
        ..options(width)
    };
    let text = "A\u{457}B";
    let map = face.layout_with_carets(text, opts).unwrap();
    let first = map.caret_at(1).unwrap();
    let second_width = map.layout().lines[1].width;
    assert!(map.selection_rects(1..text.len()).eq([
        SelectionRect {
            source: 1..3,
            x: first.x,
            top: 0,
            width: width - first.x,
            height: opts.line_height,
        },
        SelectionRect {
            source: 3..4,
            x: width - second_width,
            top: u32::from(opts.line_height),
            width: second_width,
            height: opts.line_height,
        },
    ]));
    assert!(map.selection_rects(2..3).next().is_none());
    assert!(
        map.selection_rects(2..4)
            .map(|rect| rect.source)
            .eq(core::iter::once(3..4))
    );
}

#[test]
fn selection_geometry_omits_hidden_source_and_empty_lines() {
    let face = Face::from_bytes(MONO).unwrap();
    let width = face.layout("A", options(200)).unwrap().lines[0].width;
    let map = face
        .layout_with_carets("A   B\n\nC  ", options(width))
        .unwrap();
    assert!(
        map.selection_rects(0..usize::MAX)
            .map(|rect| (rect.source, rect.top))
            .eq([(0..1, 0), (4..5, 22), (7..8, 66),])
    );
    assert!(map.selection_rects(1..4).next().is_none());
    assert!(map.selection_rects(5..7).next().is_none());
    assert!(map.selection_rects(4..4).next().is_none());
    assert!(
        map.selection_rects(core::ops::Range { start: 8, end: 0 })
            .next()
            .is_none()
    );
    let clipped = face
        .layout_with_carets(
            "A\u{457}B\nC",
            Options {
                overflow: Overflow::Clip,
                ..options(width)
            },
        )
        .unwrap();
    assert!(clipped.selection_rects(1..5).next().is_none());
    assert!(
        clipped
            .selection_rects(0..usize::MAX)
            .map(|rect| rect.source)
            .eq([0..1, 5..6])
    );
}
