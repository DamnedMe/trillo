//! Profile photos: the picture someone picks is cut square and shrunk
//! before it leaves the computer; the ones that arrive are opened with
//! limits, since a colleague's photo is only what their app uploaded.

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageReader, Limits, imageops::FilterType};
use slint::{Rgba8Pixel, SharedPixelBuffer};

/// The side of the photo that is sent, in pixels: sharp at twice the
/// largest size it is drawn (the 96 px profile card).
pub const SIDE: u32 = 256;
/// The largest picture that may be picked.
const MAX_PICKED: u32 = 12_000;
/// The largest photo that may arrive.
const MAX_RECEIVED: u32 = 1024;

/// Cuts the middle square out of a picture (PNG, JPEG or WebP), shrinks it
/// to [`SIDE`] pixels and writes it as JPEG.
pub fn prepare(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let picture = open(bytes, MAX_PICKED)?;
    let (w, h) = (picture.width(), picture.height());
    let side = w.min(h);
    let square = picture.crop_imm((w - side) / 2, (h - side) / 2, side, side);
    let small = if side > SIDE {
        square.resize_exact(SIDE, SIDE, FilterType::Lanczos3)
    } else {
        square
    };
    // JPEG has no transparency: a see-through background becomes white.
    let rgba = small.to_rgba8();
    let rgb = image::RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0.map(u32::from);
        let over = |c: u32| ((c * a + 255 * (255 - a) + 127) / 255) as u8;
        image::Rgb([over(r), over(g), over(b)])
    });
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 88)
        .encode_image(&rgb)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// Opens a photo that arrived, ready for the screen.
pub fn received(bytes: &[u8]) -> Result<SharedPixelBuffer<Rgba8Pixel>, String> {
    if bytes.len() > trillo_protocol::api::MAX_PHOTO_SIZE {
        return Err("foto troppo grande".into());
    }
    let rgba = open(bytes, MAX_RECEIVED)?.to_rgba8();
    Ok(SharedPixelBuffer::clone_from_slice(
        rgba.as_raw(),
        rgba.width(),
        rgba.height(),
    ))
}

fn open(bytes: &[u8], side: u32) -> Result<DynamicImage, String> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(side);
    limits.max_image_height = Some(side);
    limits.max_alloc = Some(side as u64 * side as u64 * 4 * 2);
    reader.limits(limits);
    reader
        .decode()
        .map_err(|_| "non è un'immagine che Trillo sa aprire".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let picture = image::RgbaImage::from_fn(w, h, |x, _| {
            if x < w / 2 {
                image::Rgba([255, 0, 0, 255])
            } else {
                image::Rgba([0, 0, 255, 0])
            }
        });
        let mut out = Vec::new();
        DynamicImage::ImageRgba8(picture)
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn a_wide_picture_becomes_a_small_square() {
        let jpeg = prepare(&png(1200, 600)).unwrap();
        assert!(jpeg.len() <= trillo_protocol::api::MAX_PHOTO_SIZE);
        let back = received(&jpeg).unwrap();
        assert_eq!((back.width(), back.height()), (SIDE, SIDE));
        // The see-through half turned white, not black.
        let right = back.as_slice()[(SIDE * SIDE / 2 + SIDE - 4) as usize];
        assert!(right.r > 200 && right.g > 200 && right.b > 200, "{right:?}");
    }

    #[test]
    fn a_small_picture_is_not_enlarged() {
        let back = received(&prepare(&png(80, 120)).unwrap()).unwrap();
        assert_eq!((back.width(), back.height()), (80, 80));
    }

    #[test]
    fn what_is_not_a_picture_is_refused() {
        assert!(prepare(b"ciao").is_err());
        assert!(received(b"ciao").is_err());
    }
}
