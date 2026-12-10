//! Colour emoji, the same on Windows and on Linux.
//!
//! Slint draws text with the first font that has each character: Inter
//! first, then the fonts named in `SLINT_FONT_PATH`, then whatever the
//! system offers (on Linux often a pixel font, on Windows a black and white
//! one). So the app carries Noto Color Emoji, writes it once next to its
//! data and points `SLINT_FONT_PATH` at it before the first window exists.
//! Every text and every input then shows emoji in colour, inline.

use std::path::PathBuf;

static FONT: &[u8] = include_bytes!("../assets/NotoColorEmoji.ttf");
/// Changes with the bundled font, so an update replaces the file.
const FILE: &str = "NotoColorEmoji-2.047.ttf";

/// Call first thing in `main`, before any thread or window.
pub fn install() {
    if std::env::var_os("SLINT_FONT_PATH").is_some() {
        return;
    }
    let Some(path) = extracted() else { return };
    // SAFETY: called at the start of `main`, before any other thread exists.
    unsafe { std::env::set_var("SLINT_FONT_PATH", path) };
}

fn extracted() -> Option<PathBuf> {
    let dir = crate::settings::data_dir().join("font");
    let path = dir.join(FILE);
    let there = std::fs::metadata(&path).is_ok_and(|m| m.len() == FONT.len() as u64);
    if !there {
        // Older versions of the font, if any.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).ok()?;
        if let Err(e) = std::fs::write(&path, FONT) {
            eprintln!("emoji a colori non disponibili: {e}");
            return None;
        }
    }
    Some(path)
}
