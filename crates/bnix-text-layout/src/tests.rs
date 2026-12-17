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
