//! The text on a PDF page, where it sits, so it can be selected and copied.
//!
//! Pages are shown as pictures; to select text on them, the page is read a
//! second time without drawing, collecting every character with its box.
//! Characters are put in reading order (lines from the top, each from the
//! left) and the selection is a range in that order, as in any PDF reader:
//! press on one character, drag to another, everything between is taken.
//! Invisible text counts too: it is what scanned PDFs with recognised text
//! carry over the picture of the page.
//!
//! Every position is a share of the page (0 to 1 from the top-left
//! corner), so the same answers serve any zoom on the PC and the phone.

use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::hayro_syntax::object::Dict;
use hayro::hayro_interpret::hayro_syntax::page::Page;
use hayro::hayro_interpret::kurbo::{Affine, BezPath, Point, Rect};
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, SoftMask, TransformExt, interpret_page,
};

/// At most this many characters are kept for one page.
pub const MAX_CHARACTERS: usize = 60_000;

/// What comes between a character and the one before it, when copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gap {
    None,
    Space,
    Line,
}

/// One character (or ligature) on the page, in reading order.
#[derive(Debug, Clone, PartialEq)]
pub struct Character {
    pub text: String,
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    /// What goes before it when copied.
    pub gap: Gap,
    /// Its line, counted from the top.
    pub line: u32,
}

/// A highlighted strip: one per line of a selection.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Strip {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// The characters of one page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Words {
    pub characters: Vec<Character>,
}

impl Words {
    pub fn is_empty(&self) -> bool {
        self.characters.is_empty()
    }

    /// The character under a point, or the nearest one in reading order:
    /// on the line at that height (or the nearest line), the character
    /// across from it. Above all text is 0, below all text is the last.
    pub fn at(&self, x: f32, y: f32) -> Option<usize> {
        let chars = &self.characters;
        if chars.is_empty() {
            return None;
        }
        // Lines: first index of each, with their vertical extent.
        let mut best: Option<(f32, usize, usize)> = None;
        let mut start = 0;
        while start < chars.len() {
            let line = chars[start].line;
            let mut end = start;
            let (mut top, mut bottom) = (f32::MAX, f32::MIN);
            while end < chars.len() && chars[end].line == line {
                top = top.min(chars[end].top);
                bottom = bottom.max(chars[end].bottom);
                end += 1;
            }
            let distance = if y < top {
                top - y
            } else if y > bottom {
                y - bottom
            } else {
                0.0
            };
            if best.is_none_or(|(d, _, _)| distance < d) {
                best = Some((distance, start, end));
            }
            start = end;
        }
        let (_, start, end) = best?;
        let line = &chars[start..end];
        let index = line
            .iter()
            .position(|c| x < (c.left + c.right) / 2.0)
            .unwrap_or(line.len() - 1);
        Some(start + index)
    }

    /// The text from character `a` to character `b` (either order, both
    /// included), with spaces and line breaks where they belong.
    pub fn copy(&self, a: usize, b: usize) -> String {
        let (a, b) = (a.min(b), a.max(b));
        let mut out = String::new();
        for (i, c) in self.characters.iter().enumerate().take(b + 1).skip(a) {
            if i > a {
                match c.gap {
                    Gap::None => {}
                    Gap::Space => out.push(' '),
                    Gap::Line => {
                        out.truncate(out.trim_end_matches(' ').len());
                        out.push('\n');
                    }
                }
            }
            out.push_str(&c.text);
        }
        out.truncate(out.trim_end_matches(' ').len());
        out
    }

    /// The whole page's text.
    pub fn all(&self) -> String {
        match self.characters.len() {
            0 => String::new(),
            n => self.copy(0, n - 1),
        }
    }

    /// The strips that show a selection from `a` to `b`, one per line.
    pub fn strips(&self, a: usize, b: usize) -> Vec<Strip> {
        let (a, b) = (a.min(b), a.max(b));
        let mut strips: Vec<(u32, Strip)> = vec![];
        for c in self.characters.iter().take(b + 1).skip(a) {
            match strips.last_mut() {
                Some((line, s)) if *line == c.line => {
                    s.left = s.left.min(c.left);
                    s.right = s.right.max(c.right);
                    s.top = s.top.min(c.top);
                    s.bottom = s.bottom.max(c.bottom);
                }
                _ => strips.push((
                    c.line,
                    Strip {
                        left: c.left,
                        top: c.top,
                        right: c.right,
                        bottom: c.bottom,
                    },
                )),
            }
        }
        strips.into_iter().map(|(_, s)| s).collect()
    }

    /// The word around character `i`: from the gap before to the gap after.
    pub fn word(&self, i: usize) -> Option<(usize, usize)> {
        let chars = &self.characters;
        chars.get(i)?;
        let blank = |c: &Character| c.text.trim().is_empty();
        if blank(&chars[i]) {
            return Some((i, i));
        }
        let mut a = i;
        while a > 0 && chars[a].gap == Gap::None && !blank(&chars[a - 1]) {
            a -= 1;
        }
        let mut b = i;
        while b + 1 < chars.len() && chars[b + 1].gap == Gap::None && !blank(&chars[b + 1]) {
            b += 1;
        }
        Some((a, b))
    }

    /// The line around character `i`.
    pub fn line(&self, i: usize) -> Option<(usize, usize)> {
        let line = self.characters.get(i)?.line;
        let a = self.characters.iter().position(|c| c.line == line)?;
        let b = self.characters.iter().rposition(|c| c.line == line)?;
        Some((a, b))
    }
}

/// Reads the characters of `page`.
pub(crate) fn read(page: &Page<'_>, settings: &InterpreterSettings) -> Words {
    let (w, h) = page.render_dimensions();
    let (w, h) = (w.max(1.0) as f64, h.max(1.0) as f64);
    let transform: Affine = page.initial_transform(true).to_kurbo();
    let cache = InterpreterCache::new();
    let mut context = Context::new(
        transform,
        Rect::new(0.0, 0.0, w, h),
        &cache,
        page.xref(),
        settings.clone(),
    );
    let mut sink = Sink { found: vec![] };
    interpret_page(page, &mut context, &mut sink);
    order(sink.found, w as f32, h as f32)
}

/// A character as found, in points from the page's top-left corner.
struct Found {
    text: String,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

struct Sink {
    found: Vec<Found>,
}

impl Sink {
    fn glyphs(&mut self, run: &GlyphRun<'_, '_>, props: &DrawProps<'_>) {
        for glyph in run.glyphs() {
            if self.found.len() >= MAX_CHARACTERS {
                return;
            }
            let Some(text) = glyph.as_unicode().map(|t| match t {
                BfString::Char(c) => c.to_string(),
                BfString::String(s) => s,
            }) else {
                continue;
            };
            // Control characters and the "no character" mark are not text.
            let text: String = text
                .chars()
                .filter(|c| !c.is_control() && *c != '\u{FFFD}')
                .collect();
            if text.is_empty() {
                continue;
            }
            let advance = match &**glyph {
                Glyph::Outline(g) => g.advance_width(),
                Glyph::Type3(g) => g.advance_width(),
            }
            .filter(|a| a.is_finite() && *a > 0.0)
            .unwrap_or(500.0) as f64;
            // Glyph space is 1000 units to the em; the box runs from the
            // descender to the top of the capitals.
            let full = props.transform * glyph.transform();
            let corners = [
                Point::new(0.0, -200.0),
                Point::new(advance, -200.0),
                Point::new(0.0, 800.0),
                Point::new(advance, 800.0),
            ]
            .map(|p| full * p);
            let left = corners.iter().map(|p| p.x).fold(f64::MAX, f64::min);
            let right = corners.iter().map(|p| p.x).fold(f64::MIN, f64::max);
            let top = corners.iter().map(|p| p.y).fold(f64::MAX, f64::min);
            let bottom = corners.iter().map(|p| p.y).fold(f64::MIN, f64::max);
            if ![left, right, top, bottom].iter().all(|v| v.is_finite()) || bottom - top < 0.5 {
                continue;
            }
            self.found.push(Found {
                text,
                left: left as f32,
                top: top as f32,
                right: right as f32,
                bottom: bottom as f32,
            });
        }
    }
}

impl<'a> Device<'a> for Sink {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        self.glyphs(run, &props);
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
    fn begin_marked_content(&mut self, _: &[u8], _: Option<&Dict<'_>>) {}
}

/// Puts characters in reading order and decides the gaps between them.
fn order(mut found: Vec<Found>, w: f32, h: f32) -> Words {
    // Drop characters off the page, and the same character drawn twice at
    // the same place (fake bold, shadows).
    found.retain(|f| f.right > 0.0 && f.left < w && f.bottom > 0.0 && f.top < h);
    let mut kept: Vec<Found> = Vec::with_capacity(found.len());
    for f in found {
        let size = f.bottom - f.top;
        let twin = kept.iter().rev().take(4).any(|k| {
            k.text == f.text
                && (k.left - f.left).abs() < size * 0.1
                && (k.top - f.top).abs() < size * 0.1
        });
        if !twin {
            kept.push(f);
        }
    }
    // Lines: characters whose middles sit within half a character of the
    // line's middle, taken from the top.
    let mut by_middle: Vec<usize> = (0..kept.len()).collect();
    let middle = |f: &Found| (f.top + f.bottom) / 2.0;
    by_middle.sort_by(|&a, &b| middle(&kept[a]).total_cmp(&middle(&kept[b])));
    let mut lines: Vec<(f32, f32, Vec<usize>)> = vec![];
    for i in by_middle {
        let f = &kept[i];
        let (m, size) = (middle(f), f.bottom - f.top);
        match lines.last_mut() {
            Some((lm, ls, members)) if (m - *lm).abs() < ls.min(size) * 0.5 => {
                members.push(i);
                // The line's middle follows its characters.
                *lm += (m - *lm) / members.len() as f32;
                *ls = ls.max(size);
            }
            _ => lines.push((m, size, vec![i])),
        }
    }
    let mut characters = Vec::with_capacity(kept.len());
    for (n, (_, _, mut members)) in lines.into_iter().enumerate() {
        members.sort_by(|&a, &b| kept[a].left.total_cmp(&kept[b].left));
        let mut previous: Option<&Found> = None;
        for i in members {
            let f = &kept[i];
            let gap = match previous {
                None if n == 0 => Gap::None,
                None => Gap::Line,
                Some(p) => {
                    let size = (f.bottom - f.top).max(p.bottom - p.top);
                    let spaced = p.text.ends_with(' ') || f.text.starts_with(' ');
                    if !spaced && f.left - p.right > size * 0.18 {
                        Gap::Space
                    } else {
                        Gap::None
                    }
                }
            };
            characters.push(Character {
                text: f.text.clone(),
                left: f.left / w,
                top: f.top / h,
                right: f.right / w,
                bottom: f.bottom / h,
                gap,
                line: n as u32,
            });
            previous = Some(f);
        }
    }
    Words { characters }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str, left: f32, top: f32) -> Found {
        Found {
            text: text.into(),
            left,
            top,
            right: left + 6.0,
            bottom: top + 10.0,
        }
    }

    fn two_lines() -> Words {
        // Out of order on purpose; "ab cd" on the first line, "ef" below.
        let found = vec![
            at("e", 10.0, 40.0),
            at("c", 30.0, 10.5),
            at("a", 10.0, 10.0),
            at("b", 16.0, 10.0),
            at("d", 36.0, 10.0),
            at("f", 16.0, 40.0),
            at("a", 10.3, 10.0),
        ];
        order(found, 100.0, 100.0)
    }

    #[test]
    fn characters_come_in_reading_order_with_their_gaps() {
        let words = two_lines();
        assert_eq!(words.all(), "ab cd\nef");
        assert_eq!(words.characters[2].gap, Gap::Space);
        assert_eq!(words.characters[4].line, 1);
        assert!((words.characters[0].left - 0.1).abs() < 1e-6);
    }

    #[test]
    fn a_point_finds_its_character() {
        let words = two_lines();
        assert_eq!(words.at(0.17, 0.15), Some(1));
        assert_eq!(words.at(0.31, 0.12), Some(2));
        // Past the end of the line: its last character.
        assert_eq!(words.at(0.9, 0.15), Some(3));
        // Between the lines, nearer the second.
        assert_eq!(words.at(0.12, 0.36), Some(4));
        // Above everything and below everything.
        assert_eq!(words.at(0.5, 0.0), Some(3));
        assert_eq!(words.at(0.0, 0.99), Some(4));
        assert_eq!(Words::default().at(0.5, 0.5), None);
    }

    #[test]
    fn selections_copy_and_highlight() {
        let words = two_lines();
        assert_eq!(words.copy(4, 1), "b cd\ne");
        let strips = words.strips(1, 4);
        assert_eq!(strips.len(), 2);
        assert!((strips[0].left - 0.16).abs() < 1e-6 && (strips[0].right - 0.42).abs() < 1e-6);
        assert_eq!(words.word(1), Some((0, 1)));
        assert_eq!(words.word(3), Some((2, 3)));
        assert_eq!(words.line(5), Some((4, 5)));
    }
}
