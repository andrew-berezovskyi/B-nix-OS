//! Bounded left-to-right text layout for curated desktop fonts.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::{collections::VecDeque, vec::Vec};
use fontdue::{Font, FontSettings, Metrics};

const SUBPIXELS: u32 = 64;
const CACHE_ENTRIES: usize = 128;
const CACHE_PIXELS: usize = 512 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Font,
    Bounds,
    Text,
    MissingGlyph(char),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Align {
    Start,
    Center,
    End,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Overflow {
    Wrap,
    Clip,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Options {
    pub pixels: u16,
    pub width: u16,
    pub line_height: u16,
    pub max_lines: u16,
    pub align: Align,
    pub overflow: Overflow,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Glyph {
    pub character: char,
    pub x: u16,
    pub baseline: u32,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Line {
    pub glyphs: core::ops::Range<usize>,
    pub width: u16,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Layout {
    pub glyphs: Vec<Glyph>,
    pub lines: Vec<Line>,
    pub clipped: bool,
}

pub struct Bitmap {
    pub metrics: Metrics,
    pub alpha: Vec<u8>,
}

/// One curated font resource and a bounded FIFO glyph cache.
pub struct Face {
    font: Font,
    cache: VecDeque<(char, u16, Bitmap)>,
    pixels: usize,
}

impl Face {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.is_empty() || bytes.len() > 2 * 1024 * 1024 {
            return Err(Error::Font);
        }
        let font = Font::from_bytes(bytes, FontSettings::default()).map_err(|_| Error::Font)?;
        Ok(Self {
            font,
            cache: VecDeque::new(),
            pixels: 0,
        })
    }

    pub fn rasterize(&mut self, character: char, pixels: u16) -> Result<&Bitmap, Error> {
        check_size(pixels)?;
        self.require(character)?;
        if let Some(index) = self
            .cache
            .iter()
            .position(|entry| (entry.0, entry.1) == (character, pixels))
        {
            return Ok(&self.cache[index].2);
        }
        let metrics = self.font.metrics(character, f32::from(pixels));
        let count = metrics
            .width
            .checked_mul(metrics.height)
            .filter(|&count| count <= CACHE_PIXELS)
            .ok_or(Error::Bounds)?;
        let (metrics, alpha) = self.font.rasterize(character, f32::from(pixels));
        while self.cache.len() >= CACHE_ENTRIES || self.pixels + count > CACHE_PIXELS {
            let removed = self
                .cache
                .pop_front()
                .expect("cache accounting requires an entry");
            self.pixels -= removed.2.alpha.len();
        }
        self.pixels += alpha.len();
        self.cache
            .push_back((character, pixels, Bitmap { metrics, alpha }));
        Ok(&self.cache.back().expect("inserted bitmap").2)
    }

    pub fn cached_glyphs(&self) -> usize {
        self.cache.len()
    }

    pub fn supports(&self, character: char) -> bool {
        self.font.has_glyph(character)
    }

    /// Position simple English and Ukrainian labels and paragraphs.
    /// LF and ASCII space delimit lines and words without splitting UTF-8.
    pub fn layout(&self, text: &str, options: Options) -> Result<Layout, Error> {
        check_size(options.pixels)?;
        if options.width == 0
            || options.line_height < options.pixels
            || !(1..=256).contains(&options.max_lines)
        {
            return Err(Error::Bounds);
        }
        if text.len() > 16 * 1024 || text.chars().any(|c| c.is_control() && c != '\n') {
            return Err(Error::Text);
        }
        let ascent = self
            .font
            .horizontal_line_metrics(f32::from(options.pixels))
            .ok_or(Error::Font)?
            .ascent;
        let ascent = (ascent.max(0.0) + 0.9999) as u32;
        let mut output = Layout {
            glyphs: Vec::new(),
            lines: Vec::new(),
            clipped: false,
        };
        for paragraph in text.split('\n') {
            let mut remaining = paragraph;
            loop {
                if output.lines.len() == usize::from(options.max_lines) {
                    output.clipped = true;
                    return Ok(output);
                }
                let (row, next, clipped) = self.fit(remaining, options)?;
                self.append(&mut output, row, options, ascent)?;
                output.clipped |= clipped;
                match next {
                    Some(tail) => remaining = tail,
                    None => break,
                }
            }
        }
        Ok(output)
    }

    fn fit<'a>(
        &self,
        text: &'a str,
        options: Options,
    ) -> Result<(&'a str, Option<&'a str>, bool), Error> {
        let limit = u32::from(options.width) * SUBPIXELS;
        let mut pen = 0;
        let mut previous = None;
        let mut space = None;
        for (index, character) in text.char_indices() {
            let (_, next) = self.advance(pen, previous, character, options.pixels)?;
            if character == ' ' && index != 0 {
                space = Some(index);
            }
            if next > limit {
                if options.overflow == Overflow::Clip {
                    return Ok((&text[..index], None, true));
                }
                if let Some(split) = space {
                    return Ok((&text[..split], keep_tail(&text[split + 1..]), false));
                }
                if index == 0 {
                    return Ok(("", keep_tail(&text[character.len_utf8()..]), true));
                }
                return Ok((&text[..index], Some(&text[index..]), false));
            }
            pen = next;
            previous = Some(character);
        }
        Ok((text, None, false))
    }

    fn append(
        &self,
        output: &mut Layout,
        row: &str,
        options: Options,
        ascent: u32,
    ) -> Result<(), Error> {
        let baseline = ascent + u32::from(options.line_height) * output.lines.len() as u32;
        let first = output.glyphs.len();
        let mut pen = 0;
        let mut previous = None;
        for character in row.trim_end_matches(' ').chars() {
            let (origin, next) = self.advance(pen, previous, character, options.pixels)?;
            if character != ' ' {
                output.glyphs.push(Glyph {
                    character,
                    x: (origin / SUBPIXELS) as u16,
                    baseline,
                });
            }
            pen = next;
            previous = Some(character);
        }
        let width = pen.div_ceil(SUBPIXELS) as u16;
        let gap = options.width - width;
        let offset = match options.align {
            Align::Start => 0,
            Align::Center => gap / 2,
            Align::End => gap,
        };
        for glyph in &mut output.glyphs[first..] {
            glyph.x += offset;
        }
        output.lines.push(Line {
            glyphs: first..output.glyphs.len(),
            width,
        });
        Ok(())
    }

    fn require(&self, character: char) -> Result<(), Error> {
        self.supports(character)
            .then_some(())
            .ok_or(Error::MissingGlyph(character))
    }

    fn advance(
        &self,
        pen: u32,
        prior: Option<char>,
        character: char,
        pixels: u16,
    ) -> Result<(u32, u32), Error> {
        self.require(character)?;
        let px = f32::from(pixels);
        let kern = prior
            .and_then(|prior| self.font.horizontal_kern(prior, character, px))
            .unwrap_or(0.0);
        let origin = pen.saturating_add_signed((kern * SUBPIXELS as f32) as i32);
        let advance = self.font.metrics(character, px).advance_width;
        Ok((
            origin,
            origin.saturating_add((advance * SUBPIXELS as f32 + 0.5) as u32),
        ))
    }
}

fn check_size(pixels: u16) -> Result<(), Error> {
    if !(1..=96).contains(&pixels) {
        return Err(Error::Bounds);
    }
    Ok(())
}

fn keep_tail(tail: &str) -> Option<&str> {
    let rest = tail.trim_start_matches(' ');
    (!rest.is_empty()).then_some(rest)
}

#[cfg(test)]
mod tests;
