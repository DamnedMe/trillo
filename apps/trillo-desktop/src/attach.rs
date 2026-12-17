//! Files waiting above the composer before they are sent.
//!
//! A file comes from the paperclip, from a drag out of a folder or the
//! desktop, or from Ctrl+V (files copied in a folder, or a picture copied
//! from a browser or a screenshot). It waits above the composer with a
//! preview, the message can still be written, and everything leaves
//! together with Invio. Only here, on the computer: nothing is uploaded
//! before then.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use image::{DynamicImage, RgbaImage, imageops::FilterType};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

/// The largest file that may be sent: what the server takes, less room for
/// the encryption around it.
pub const MAX_SIZE: u64 = (trillo_protocol::api::MAX_BLOB_SIZE - 64 * 1024) as u64;
/// The side of a preview tile, in logical pixels (as in main.slint).
pub const TILE: f32 = 76.0;

pub type Pixels = SharedPixelBuffer<Rgba8Pixel>;

/// Where the bytes of a waiting file are.
pub enum Source {
    /// A file on the disk, read when it is sent.
    Path(PathBuf),
    /// A pasted picture, already made into a PNG.
    Bytes(Vec<u8>),
}

/// A file waiting above the composer of one chat.
pub struct Staged {
    /// Its number on screen, to take it away.
    pub id: i32,
    pub name: String,
    pub size: u64,
    pub source: Source,
    /// Its preview, once ready (pictures only).
    pub preview: Option<Image>,
}

/// Whether a file of this name is a picture that is shown in the chat.
pub fn is_picture(name: &str) -> bool {
    crate::media::PHOTOS.contains(&crate::engine::mime_for(name))
}

/// Why a file cannot be attached, said to the person.
pub fn refusal(path: &Path) -> Result<u64, String> {
    let name = display_name(path);
    let meta = std::fs::metadata(path).map_err(|_| format!("«{name}» non si riesce a leggere"))?;
    if meta.is_dir() {
        return Err(format!(
            "«{name}» è una cartella: allega i file che contiene"
        ));
    }
    match meta.len() {
        0 => Err(format!("«{name}» è vuoto")),
        n if n > MAX_SIZE => Err(format!("«{name}» è troppo grande: al massimo 50 MB")),
        n => Ok(n),
    }
}

/// Whether a file is refused only for being over what Trillo sends.
pub fn too_big(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > MAX_SIZE)
}

/// Where files too big for Trillo go (free, no account, up to 50 GB).
pub const SWISS_TRANSFER: &str = "https://www.swisstransfer.com/";

pub fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into())
}

/// What Ctrl+V finds on the clipboard, besides text.
pub enum Clip {
    /// Files copied in a folder (Explorer, Files).
    Files(Vec<PathBuf>),
    /// A copied picture (a browser, a screenshot).
    Picture(RgbaImage),
    /// Text, or nothing: the text field pastes it as always.
    Text,
}

/// Looks at the clipboard. Copied files come first; then text, so that
/// copying from a document that also offers a picture of it still pastes
/// the words; then a picture.
pub fn clipboard() -> Clip {
    let Ok(mut c) = arboard::Clipboard::new() else {
        return Clip::Text;
    };
    if let Ok(files) = c.get().file_list() {
        let files: Vec<PathBuf> = files
            .into_iter()
            .filter(|p| !p.as_os_str().is_empty())
            .collect();
        if !files.is_empty() {
            return Clip::Files(files);
        }
    }
    if c.get_text().is_ok_and(|t| !t.is_empty()) {
        return Clip::Text;
    }
    match c.get_image() {
        Ok(img) => RgbaImage::from_raw(img.width as u32, img.height as u32, img.bytes.into_owned())
            .map_or(Clip::Text, Clip::Picture),
        Err(_) => Clip::Text,
    }
}

/// A pasted picture as a PNG file.
pub fn png(picture: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    picture
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// The name a pasted picture is sent with.
pub fn pasted_name() -> String {
    chrono::Local::now()
        .format("immagine-%Y%m%d-%H%M%S.png")
        .to_string()
}

/// The preview of a picture: its middle square, as large as the tile is
/// drawn on a screen of this scale.
pub fn preview(picture: DynamicImage, scale: f32) -> Pixels {
    let side = ((TILE * scale).round() as u32).max(1);
    let (w, h) = (picture.width(), picture.height());
    let s = w.min(h).max(1);
    let square = picture.crop_imm((w - s.min(w)) / 2, (h - s.min(h)) / 2, s, s);
    let small = if s > side {
        square.resize_exact(side, side, FilterType::Triangle)
    } else {
        square
    };
    let rgba = small.to_rgba8();
    Pixels::clone_from_slice(rgba.as_raw(), rgba.width(), rgba.height())
}

/// The preview of a picture file on the disk (None: not a picture after all).
pub fn preview_of_file(path: &Path, scale: f32) -> Option<Pixels> {
    let bytes = std::fs::read(path).ok()?;
    crate::media::open(&bytes).ok().map(|p| preview(p, scale))
}

/// The line under a file's name: its kind and size.
pub fn detail(name: &str, size: u64) -> String {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.chars().take(4).collect::<String>().to_uppercase())
        .unwrap_or_else(|| "FILE".into());
    format!("{ext} · {}", crate::chat::human_size(size))
}

/// Where the mouse is over the window, in logical pixels. A drag from a
/// folder does not move the mouse inside the window as far as the window
/// can tell, so it is asked of the system: Windows says where the cursor
/// is, Wayland where the drag is (see `wayland_drop.rs`). Elsewhere (X11)
/// it is not known and the selected chat gets the file.
#[cfg(windows)]
pub fn pointer(window: &slint::Window) -> Option<(f32, f32)> {
    use slint::winit_030::WinitWindowAccessor;
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: GetCursorPos only writes the point it is given.
    if unsafe { GetCursorPos(&mut p) } == 0 {
        return None;
    }
    // Slint's scale, not the system's: with the zoom (Ctrl + wheel) a
    // logical pixel takes more physical ones.
    let scale = window.scale_factor();
    window
        .with_winit_window(|w| {
            let origin = w.inner_position().ok()?;
            Some((
                (p.x - origin.x) as f32 / scale,
                (p.y - origin.y) as f32 / scale,
            ))
        })
        .flatten()
}

#[cfg(target_os = "linux")]
pub fn pointer(window: &slint::Window) -> Option<(f32, f32)> {
    use slint::winit_030::WinitWindowAccessor;
    let (x, y) = crate::wayland_drop::pointer()?;
    // The surface counts in the system's logical pixels; Slint's are larger
    // or smaller by the zoom.
    let system = window.with_winit_window(|w| w.scale_factor())? as f32;
    let zoom = system / window.scale_factor();
    Some((x as f32 * zoom, y as f32 * zoom))
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn pointer(_window: &slint::Window) -> Option<(f32, f32)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_picture_previews_as_a_small_square() {
        let picture = DynamicImage::ImageRgba8(RgbaImage::new(1000, 300));
        let p = preview(picture, 2.0);
        assert_eq!((p.width(), p.height()), (152, 152));
    }

    #[test]
    fn a_tiny_picture_is_not_enlarged() {
        let picture = DynamicImage::ImageRgba8(RgbaImage::new(20, 40));
        let p = preview(picture, 2.0);
        assert_eq!((p.width(), p.height()), (20, 20));
    }

    #[test]
    fn a_pasted_picture_becomes_a_png_that_opens_again() {
        let picture = RgbaImage::from_pixel(30, 10, image::Rgba([10, 200, 30, 255]));
        let bytes = png(&picture).unwrap();
        let back = crate::media::open(&bytes).unwrap();
        assert_eq!((back.width(), back.height()), (30, 10));
        assert!(is_picture(&pasted_name()));
    }

    #[test]
    fn folders_empty_and_huge_files_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        assert!(refusal(dir.path()).unwrap_err().contains("cartella"));
        let empty = dir.path().join("vuoto.txt");
        std::fs::write(&empty, b"").unwrap();
        assert!(refusal(&empty).unwrap_err().contains("vuoto"));
        let big = dir.path().join("grande.bin");
        std::fs::File::create(&big)
            .unwrap()
            .set_len(MAX_SIZE + 1)
            .unwrap();
        assert!(refusal(&big).unwrap_err().contains("50 MB"));
        let ok = dir.path().join("nota.txt");
        std::fs::write(&ok, b"ciao").unwrap();
        assert_eq!(refusal(&ok).unwrap(), 4);
        assert_eq!(detail("nota.txt", 4), "TXT · 4 B");
    }
}
