//! From a picture on a flat background to a sticker: the background becomes
//! transparent, the empty margin is trimmed and the result is shrunk to a
//! PNG of at most [`SIZE`] pixels a side.
//!
//! The image models cannot draw transparency, so the sticker is asked on a
//! flat green ([`crate::prompt`]) and cut out here:
//!
//! 1. the background colour is read from the frame of the picture (whatever
//!    green the model really used);
//! 2. everything of that colour, or mostly of it, that touches the frame
//!    goes, and so do the closed areas of the very same colour (the hole of
//!    a ring) and the small pockets that are mostly background (the nook
//!    between an arm and the body, the inside of a small letter);
//! 3. along the outline the pixels are a blend of subject and background.
//!    Going from the inside out, each one is split back into the two: it
//!    keeps the subject's colour and becomes as transparent as the share of
//!    background it had. That is what leaves no green rim around a sticker.
//!
//! A picture whose frame is not one colour (the model drew a scene) is left
//! whole: a square sticker is better than a ruined one.

use image::{Rgba, RgbaImage, imageops};

use crate::Error;
use crate::picture::{self, SIZE};

/// How far from the background colour a pixel may be and still be
/// background, when it touches the frame (distance in RGB, 0 to 441).
const NEAR: i32 = 64;
/// The same for closed areas, which must be the background's own colour.
const SAME: i32 = 48;
/// Closed areas smaller than this stay: a highlight, not a hole.
const MIN_HOLE: usize = 40;
/// A pixel with more than this share of the background's cast is "mostly
/// background": the soft edge of the background, or a nook.
const MOSTLY: f32 = 0.7;
/// A subject colour this close to the background cannot be told from a
/// blend with it, so it is never split.
const TOO_ALIKE: f32 = 80.0;
/// How well a pixel must fit "subject colour blended with background" to be
/// taken for a blend (distance in RGB between the pixel and that blend).
const FIT: f32 = 30.0;

/// The sticker for a picture as Google sent it (PNG, JPEG or WebP).
pub fn sticker_png(drawn: &[u8]) -> Result<Vec<u8>, Error> {
    let drawn = picture::open(drawn)?;
    picture::encode(&fit(cut_out(drawn), SIZE))
}

/// Makes the flat background transparent.
pub fn cut_out(mut picture: RgbaImage) -> RgbaImage {
    let (w, h) = (picture.width() as usize, picture.height() as usize);
    if w < 16 || h < 16 {
        return picture;
    }
    let Some(background) = background_of(&picture) else {
        return picture;
    };
    let drawn = picture.clone();
    let colour = |i: usize| {
        let p = drawn.get_pixel((i % w) as u32, (i / w) as u32).0;
        [p[0], p[1], p[2]]
    };
    // The background's colour, or mostly it: the first goes, the second is
    // keyed (the soft edge of the background, a nook too narrow for the
    // model to paint it flat).
    let flat = |i: usize| distance(colour(i), background) < NEAR;
    let mostly = |i: usize| keyed(colour(i), background).1 < 1.0 - MOSTLY;
    let alike = |i: usize| flat(i) || mostly(i);

    // What is reached from the frame.
    let mut out = vec![false; w * h];
    let mut todo: Vec<usize> = vec![];
    let frame = (0..w)
        .flat_map(|x| [x, (h - 1) * w + x])
        .chain((0..h).flat_map(|y| [y * w, y * w + w - 1]));
    for i in frame {
        if !out[i] && alike(i) {
            out[i] = true;
            todo.push(i);
        }
    }
    while let Some(i) = todo.pop() {
        for n in beside(i, w, h) {
            if !out[n] && alike(n) {
                out[n] = true;
                todo.push(n);
            }
        }
    }
    if !out.iter().any(|o| *o) {
        return picture;
    }

    // Closed areas: a real hole has the background's very colour in it (the
    // hole of a ring); a small pocket counts anyway (the inside of a small
    // letter). A large area that is only alike is part of the subject.
    let pocket = w * h / 600;
    let mut seen = out.clone();
    for start in 0..w * h {
        if seen[start] || !alike(start) {
            continue;
        }
        seen[start] = true;
        let mut area = vec![start];
        let mut next = 0;
        while next < area.len() {
            for n in beside(area[next], w, h) {
                if !seen[n] && alike(n) {
                    seen[n] = true;
                    area.push(n);
                }
            }
            next += 1;
        }
        let same = area
            .iter()
            .filter(|i| distance(colour(**i), background) < SAME)
            .count();
        if same >= MIN_HOLE || area.len() < pocket {
            area.into_iter().for_each(|i| out[i] = true);
        }
    }

    // The outline, in rings: ring 1 touches the background, ring 2 touches
    // ring 1, and so on for as wide as a blended edge can be.
    let rings = (w.max(h) / 170).clamp(3, 12);
    const INSIDE: u8 = u8::MAX;
    let mut ring = vec![INSIDE; w * h];
    let mut members: Vec<Vec<usize>> = vec![vec![]; rings + 1];
    members[0] = (0..w * h).filter(|i| out[*i]).collect();
    for i in &members[0] {
        ring[*i] = 0;
    }
    for k in 1..=rings {
        let mut found = vec![];
        for &i in &members[k - 1] {
            for n in around(i, w, h) {
                if ring[n] == INSIDE {
                    ring[n] = k as u8;
                    found.push(n);
                }
            }
        }
        members[k] = found;
    }

    let mut put = |i: usize, rgb: [u8; 3], share: f32| {
        let alpha = (share * 255.0).round() as u8;
        let rgb = if alpha == 0 { [0, 0, 0] } else { rgb };
        picture.put_pixel(
            (i % w) as u32,
            (i / w) as u32,
            Rgba([rgb[0], rgb[1], rgb[2], alpha]),
        );
    };
    for &i in &members[0] {
        if flat(i) {
            put(i, [0, 0, 0], 0.0);
        } else {
            let (rgb, share) = keyed(colour(i), background);
            put(i, rgb, share);
        }
    }
    // From the inside out, so that each ring knows the true colour of the
    // one inside it.
    let mut solved: Vec<[u8; 3]> = vec![[0, 0, 0]; w * h];
    for k in (1..=rings).rev() {
        for &i in &members[k] {
            let own = colour(i);
            let mut best: Option<([u8; 3], f32, f32)> = None;
            // Two pixels around: on a slanted edge the next ring is not
            // always the very next pixel.
            for n in within(i, 2, w, h).filter(|n| ring[*n] as usize > k) {
                let subject = if ring[n] == INSIDE {
                    colour(n)
                } else {
                    solved[n]
                };
                if let Some((share, miss)) = split(own, subject, background)
                    && best.is_none_or(|(_, _, m)| miss < m)
                {
                    best = Some((subject, share, miss));
                }
            }
            let (rgb, share) = match best {
                Some((subject, share, miss)) if miss < FIT && share < 0.97 => (subject, share),
                // The colour of the subject itself.
                Some((_, _, miss)) if miss < FIT => (own, 1.0),
                // Nothing inside explains it: too thin to have an inside (a
                // whisker, a sparkle) or an outline thinner than the blend.
                _ => keyed(own, background),
            };
            solved[i] = rgb;
            put(i, rgb, share);
        }
    }
    picture
}

/// Reads `pixel` as `subject` blended with `background`: the share of
/// subject in it (0 to 1) and how badly that reading fits (0: perfectly).
/// `None` when the subject is too close to the background to tell.
fn split(pixel: [u8; 3], subject: [u8; 3], background: [u8; 3]) -> Option<(f32, f32)> {
    let v = |a: [u8; 3], b: [u8; 3]| [0, 1, 2].map(|c| a[c] as f32 - b[c] as f32);
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let line = v(subject, background);
    let length = dot(line, line);
    if length < TOO_ALIKE * TOO_ALIKE {
        return None;
    }
    let seen = v(pixel, background);
    let share = (dot(seen, line) / length).clamp(0.0, 1.0);
    let off = [0, 1, 2].map(|c| seen[c] - share * line[c]);
    Some((share, dot(off, off).sqrt()))
}

/// The colour of the frame, if the frame is one colour.
fn background_of(picture: &RgbaImage) -> Option<[u8; 3]> {
    let (w, h) = picture.dimensions();
    let inset = 2.min(w / 8).min(h / 8);
    let mut samples: Vec<[u8; 3]> = vec![];
    let step = (w.max(h) / 128).max(1) as usize;
    for x in (inset..w - inset).step_by(step) {
        for y in [inset, h - 1 - inset] {
            let p = picture.get_pixel(x, y).0;
            samples.push([p[0], p[1], p[2]]);
        }
    }
    for y in (inset..h - inset).step_by(step) {
        for x in [inset, w - 1 - inset] {
            let p = picture.get_pixel(x, y).0;
            samples.push([p[0], p[1], p[2]]);
        }
    }
    let median = |channel: usize| {
        let mut values: Vec<u8> = samples.iter().map(|s| s[channel]).collect();
        values.sort_unstable();
        values[values.len() / 2]
    };
    let colour = [median(0), median(1), median(2)];
    let alike = samples
        .iter()
        .filter(|s| distance(**s, colour) < NEAR)
        .count();
    // The subject may touch the frame here and there.
    (alike * 10 >= samples.len() * 7).then_some(colour)
}

fn distance(a: [u8; 3], b: [u8; 3]) -> i32 {
    let d = |i: usize| (a[i] as i32 - b[i] as i32).pow(2);
    ((d(0) + d(1) + d(2)) as f32).sqrt() as i32
}

/// The pixels next to `i`, sides only.
fn beside(i: usize, w: usize, h: usize) -> impl Iterator<Item = usize> {
    let (x, y) = (i % w, i / w);
    [
        (x > 0).then(|| i - 1),
        (x + 1 < w).then(|| i + 1),
        (y > 0).then(|| i - w),
        (y + 1 < h).then(|| i + w),
    ]
    .into_iter()
    .flatten()
}

/// The pixels next to `i`, corners included.
fn around(i: usize, w: usize, h: usize) -> impl Iterator<Item = usize> {
    within(i, 1, w, h)
}

/// The pixels up to `reach` away from `i`, in a square.
fn within(i: usize, reach: usize, w: usize, h: usize) -> impl Iterator<Item = usize> {
    let (x, y) = (i % w, i / w);
    (y.saturating_sub(reach)..=(y + reach).min(h - 1))
        .flat_map(move |ny| {
            (x.saturating_sub(reach)..=(x + reach).min(w - 1)).map(move |nx| ny * w + nx)
        })
        .filter(move |n| *n != i)
}

/// For a pixel no inner colour explains, the way a green screen is keyed:
/// how much of the background's cast it carries says how much background is
/// in it. Exact for white, grey and black subjects, which is what outlines
/// are; a background without a cast (white, grey) keys nothing.
fn keyed(pixel: [u8; 3], background: [u8; 3]) -> ([u8; 3], f32) {
    let strongest = (0..3).max_by_key(|c| background[*c]).unwrap_or(1);
    let cast = |colour: [u8; 3]| {
        let others = (0..3).filter(|c| *c != strongest).map(|c| colour[c]).max();
        colour[strongest] as f32 - others.unwrap_or(0) as f32
    };
    let full = cast(background);
    if full < 60.0 {
        return (pixel, 1.0);
    }
    let of_background = (cast(pixel) / full).clamp(0.0, 1.0);
    let share = 1.0 - of_background;
    if share < 0.04 {
        return ([0, 0, 0], 0.0);
    }
    let rgb = [0, 1, 2].map(|c| {
        ((pixel[c] as f32 - of_background * background[c] as f32) / share).clamp(0.0, 255.0) as u8
    });
    (rgb, share)
}

/// Trims the empty margin, centres on a square and shrinks to `size`.
pub fn fit(picture: RgbaImage, size: u32) -> RgbaImage {
    let (w, h) = picture.dimensions();
    let solid = |x: u32, y: u32| picture.get_pixel(x, y).0[3] > 8;
    let columns: Vec<u32> = (0..w).filter(|x| (0..h).any(|y| solid(*x, y))).collect();
    let rows: Vec<u32> = (0..h).filter(|y| (0..w).any(|x| solid(x, *y))).collect();
    let (Some(&left), Some(&right), Some(&top), Some(&bottom)) =
        (columns.first(), columns.last(), rows.first(), rows.last())
    else {
        // Nothing left: not a sticker, but not a crash either.
        return RgbaImage::new(1, 1);
    };
    let (cw, ch) = (right - left + 1, bottom - top + 1);
    // A little air around the subject.
    let side = cw.max(ch) + 2 * (cw.max(ch) / 32).max(2);
    let mut square = RgbaImage::new(side, side);
    let cropped = imageops::crop_imm(&picture, left, top, cw, ch).to_image();
    imageops::replace(
        &mut square,
        &cropped,
        ((side - cw) / 2) as i64,
        ((side - ch) / 2) as i64,
    );
    picture::shrink(square, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GREEN: [u8; 3] = [18, 240, 30];

    const RED: [u8; 3] = [220, 30, 40];
    const WHITE: [u8; 3] = [255, 255, 255];
    /// A green of the subject: a frog, a leaf.
    const LEAF: [u8; 3] = [76, 175, 80];

    /// A sticker as the model draws it: green all around (not quite even),
    /// a white disc and a red one on it, with a green hole and a leaf
    /// green patch; another leaf green patch sits on the background alone.
    fn drawn(size: u32) -> RgbaImage {
        let c = size as f32 / 2.0;
        RgbaImage::from_fn(size, size, |x, y| {
            let far = |cx: f32, cy: f32| ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
            let d = far(c, c);
            let noise = ((x * 7 + y * 13) % 9) as u8;
            let rgb = if far(c, c * 0.7) < size as f32 * 0.06 {
                GREEN // the hole of the ring
            } else if far(c * 1.3, c * 1.2) < size as f32 * 0.05
                || far(c * 0.08, c) < size as f32 * 0.03
            {
                LEAF
            } else if d < size as f32 * 0.30 {
                RED
            } else if d < size as f32 * 0.38 {
                WHITE
            } else {
                [GREEN[0] + noise, GREEN[1] - noise, GREEN[2] + noise]
            };
            Rgba([rgb[0], rgb[1], rgb[2], 255])
        })
    }

    #[test]
    fn the_green_goes_and_the_subject_stays() {
        let size = 256;
        let cut = cut_out(drawn(size));
        let at = |fx: f32, fy: f32| {
            cut.get_pixel((size as f32 * fx) as u32, (size as f32 * fy) as u32)
                .0
        };
        assert_eq!(at(0.02, 0.02)[3], 0, "corner");
        assert_eq!(at(0.5, 0.05)[3], 0, "top margin");
        assert_eq!(at(0.5, 0.35)[3], 0, "the hole");
        assert_eq!(at(0.5, 0.55), [220, 30, 40, 255], "red");
        assert_eq!(at(0.5, 0.16), [255, 255, 255, 255], "white outline");
        assert_eq!(
            at(0.65, 0.6),
            [76, 175, 80, 255],
            "a green of the subject, inside"
        );
        assert_eq!(at(0.04, 0.5), [76, 175, 80, 255], "and on the background");
        // Nothing of the background is left, on the outline either.
        for p in cut.pixels().filter(|p| p.0[3] > 0) {
            let known = [RED, WHITE, LEAF]
                .iter()
                .any(|c| distance([p.0[0], p.0[1], p.0[2]], *c) < 12);
            assert!(known, "background left: {:?}", p.0);
        }
    }

    #[test]
    fn a_scene_is_left_whole() {
        let scene = RgbaImage::from_fn(128, 128, |x, y| {
            Rgba([(x * 2) as u8, (y * 2) as u8, 90, 255])
        });
        assert_eq!(cut_out(scene.clone()), scene);
    }

    #[test]
    fn a_sticker_is_trimmed_shrunk_and_transparent() {
        let big = picture::encode(&drawn(1024)).unwrap();
        let png = sticker_png(&big).unwrap();
        assert!(png.len() < 60_000, "{} bytes", png.len());
        let sticker = picture::received(&png).unwrap();
        assert_eq!(sticker.dimensions(), (SIZE, SIZE));
        assert_eq!(sticker.get_pixel(3, 3).0[3], 0);
        assert_eq!(
            sticker.get_pixel(SIZE / 2, SIZE * 6 / 10).0,
            [220, 30, 40, 255]
        );
        // Trimmed to the subject, which now includes the patch on the left.
        assert!(sticker.get_pixel(SIZE / 20, SIZE / 2).0[3] > 200);
        // The edge of the outline is white, not darkened by the shrinking.
        let edge = (0..SIZE / 2)
            .map(|y| sticker.get_pixel(SIZE / 2, y).0)
            .find(|p| p[3] > 100)
            .unwrap();
        assert!(edge[0] > 230 && edge[1] > 230 && edge[2] > 230, "{edge:?}");
    }

    #[test]
    fn small_pictures_and_rubbish() {
        // Smaller than a sticker: trimmed, not blown up.
        let small = fit(cut_out(drawn(200)), SIZE);
        assert!(small.width() < 200 && small.width() == small.height());
        assert!(matches!(sticker_png(b"not an image"), Err(Error::Image(_))));
        // All background: nothing is left, and nothing breaks.
        let empty = RgbaImage::from_pixel(64, 64, Rgba([0, 255, 0, 255]));
        assert_eq!(fit(cut_out(empty), SIZE).dimensions(), (1, 1));
    }
}
