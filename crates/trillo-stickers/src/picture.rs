//! Sticker pictures: opening the ones that arrive, shrinking them and
//! writing them as PNG.
//!
//! Two kinds of picture come in. The one Google draws is trusted to be a
//! picture but not to be small; the one a colleague sends is only what its
//! sender says it is, so it must be a PNG of a sticker's size or it is
//! refused before it costs any memory.

use std::io::Cursor;

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageBuffer, ImageEncoder, ImageFormat, ImageReader, Limits};
use image::{Rgba, RgbaImage, imageops, imageops::FilterType::CatmullRom};

use crate::Error;

/// A sticker's longest side, in pixels.
pub const SIZE: u32 = 512;
/// The most a sticker file may weigh to be opened (ours are a tenth of it).
pub const MAX_BYTES: usize = 2 * 1024 * 1024;
/// The most a picture drawn by Google may measure.
const MAX_DRAWN: u32 = 4096;
/// The most a sticker someone sent may measure: twice ours, for later
/// versions that may make them larger.
const MAX_RECEIVED: u32 = 2 * SIZE;

/// Opens a picture as Google sent it (PNG, JPEG or WebP).
pub fn open(bytes: &[u8]) -> Result<RgbaImage, Error> {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(unreadable)?;
    decode(reader, MAX_DRAWN)
}

/// Opens a sticker someone sent: a PNG, and no larger than a sticker gets.
pub fn received(bytes: &[u8]) -> Result<RgbaImage, Error> {
    if bytes.len() > MAX_BYTES {
        return Err(Error::Image("troppo grande per essere un adesivo".into()));
    }
    let reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    decode(reader, MAX_RECEIVED)
}

fn decode(mut reader: ImageReader<Cursor<&[u8]>>, side: u32) -> Result<RgbaImage, Error> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(side);
    limits.max_image_height = Some(side);
    // The pixels, twice over for the decoder's own buffers.
    limits.max_alloc = Some(side as u64 * side as u64 * 4 * 2);
    reader.limits(limits);
    Ok(reader.decode().map_err(unreadable)?.to_rgba8())
}

fn unreadable(e: impl std::fmt::Display) -> Error {
    Error::Image(e.to_string())
}

/// Pixels ready for the screen: red, green, blue and alpha (not
/// premultiplied), row by row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// A sticker someone sent, checked like [`received`] and shrunk to at most
/// `side` pixels: what a chat keeps in memory to show it.
pub fn thumbnail(png: &[u8], side: u32) -> Result<Pixels, Error> {
    let small = shrink(received(png)?, side);
    Ok(Pixels {
        width: small.width(),
        height: small.height(),
        rgba: small.into_raw(),
    })
}

/// Shrinks a picture so that neither side is longer than `side`, keeping
/// its shape. A smaller one is left as it is: enlarging only blurs.
pub fn shrink(picture: RgbaImage, side: u32) -> RgbaImage {
    let (w, h) = picture.dimensions();
    let longest = w.max(h);
    if longest <= side || longest == 0 {
        return picture;
    }
    let scaled =
        |v: u32| ((v as u64 * side as u64 + longest as u64 / 2) / longest as u64).max(1) as u32;
    // Shrunk with the colours weighted by how solid they are, or the
    // transparent pixels would darken the outline. In sixteen bits: the
    // weighting then loses nothing, and a plain colour stays what it was.
    let weighted: ImageBuffer<Rgba<u16>, Vec<u16>> = ImageBuffer::from_fn(w, h, |x, y| {
        let [r, g, b, a] = picture.get_pixel(x, y).0.map(u16::from);
        Rgba([r * a, g * a, b * a, a * 257])
    });
    drop(picture);
    let small = imageops::resize(&weighted, scaled(w), scaled(h), CatmullRom);
    RgbaImage::from_fn(small.width(), small.height(), |x, y| {
        let [r, g, b, a] = small.get_pixel(x, y).0.map(u32::from);
        let alpha = ((a + 128) / 257) as u8;
        if alpha == 0 {
            return Rgba([0, 0, 0, 0]);
        }
        let colour = |c: u32| ((c * 257 + a / 2) / a).min(255) as u8;
        Rgba([colour(r), colour(g), colour(b), alpha])
    })
}

/// A PNG, compressed as well as it gets: it travels in every chat it is sent to.
pub fn encode(picture: &RgbaImage) -> Result<Vec<u8>, Error> {
    let mut png = Vec::new();
    PngEncoder::new_with_quality(&mut png, CompressionType::Best, FilterType::Adaptive)
        .write_image(
            picture.as_raw(),
            picture.width(),
            picture.height(),
            ExtendedColorType::Rgba8,
        )
        .map_err(unreadable)?;
    Ok(png)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinking_keeps_the_shape_and_the_colours() {
        // White with a see-through margin: the edge must stay white.
        let wide = RgbaImage::from_fn(400, 200, |x, _| {
            Rgba([255, 255, 255, if x < 100 { 0 } else { 255 }])
        });
        let small = shrink(wide.clone(), 100);
        assert_eq!(small.dimensions(), (100, 50));
        assert_eq!(small.get_pixel(2, 25).0[3], 0);
        let edge = (0..100)
            .map(|x| small.get_pixel(x, 25).0)
            .find(|p| p[3] > 20)
            .unwrap();
        assert!(edge[0] > 240, "{edge:?}");
        assert_eq!(small.get_pixel(90, 25).0, [255, 255, 255, 255]);
        // Never enlarged.
        assert_eq!(shrink(wide.clone(), 4000), wide);

        // A plain colour comes out as it went in, however see-through.
        for colour in [[10, 20, 30, 200], [250, 128, 3, 20], [255, 255, 255, 1]] {
            let plain = shrink(RgbaImage::from_pixel(300, 300, Rgba(colour)), 64);
            assert!(plain.pixels().all(|p| p.0 == colour), "{colour:?}");
        }
        // Nothing see-through keeps a colour.
        let clear = shrink(RgbaImage::from_pixel(300, 300, Rgba([9, 9, 9, 0])), 64);
        assert!(clear.pixels().all(|p| p.0 == [0, 0, 0, 0]));
    }

    #[test]
    fn what_a_colleague_sends_must_be_a_sticker() {
        let sticker = RgbaImage::from_pixel(64, 48, Rgba([10, 20, 30, 200]));
        let png = encode(&sticker).unwrap();
        assert_eq!(received(&png).unwrap(), sticker);
        assert_eq!(open(&png).unwrap(), sticker);

        // Not a PNG, although a picture.
        let mut jpeg = Vec::new();
        image::DynamicImage::ImageRgba8(sticker.clone())
            .to_rgb8()
            .write_to(&mut Cursor::new(&mut jpeg), ImageFormat::Jpeg)
            .unwrap();
        assert!(received(&jpeg).is_err());
        assert!(open(&jpeg).is_ok());

        // A PNG far larger than a sticker: refused by its size alone,
        // before the pixels are read.
        let huge = encode(&RgbaImage::new(MAX_RECEIVED + 1, 8)).unwrap();
        assert!(matches!(received(&huge), Err(Error::Image(_))));
        assert!(open(&huge).is_ok());
        assert!(received(&vec![0; MAX_BYTES + 1]).is_err());
        assert!(received(b"rubbish").is_err());

        // For the screen: the same checks, then smaller.
        let small = thumbnail(&png, 32).unwrap();
        assert_eq!((small.width, small.height), (32, 24));
        assert_eq!(small.rgba.len(), 32 * 24 * 4);
        assert_eq!(small.rgba[..4], [10, 20, 30, 200]);
        assert!(thumbnail(&jpeg, 32).is_err());
    }
}
