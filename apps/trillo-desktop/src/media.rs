//! Photos and videos in the chats: shown inside the message, as the phone
//! does, instead of as a file to save.
//!
//! A photo is downloaded, decrypted by the engine, and opened on a thread
//! of its own, shrunk to the very size it is drawn at in the bubble (sharp
//! with every renderer, light on the memory). A click opens it large over
//! the window, decoded again for the window's size. Only the formats a
//! phone or a PC sends as photos are opened (PNG, JPEG, GIF, WebP); the
//! rest stays a file. A photo that cannot be read goes back to being a file
//! too.
//!
//! A video shows as a tile with a play button; a click plays it in the
//! same large view, inside Trillo (`trillo_media::video`: the computer's
//! own decoders, nothing added to the app). Only a video the computer
//! cannot read there goes to its own player. Its decrypted copy goes to a
//! folder of Trillo's own in the temporary files, emptied every time the
//! app starts, and it is always named by the server's id with an extension
//! from a short list of video formats: whatever its sender called it,
//! nothing but a video reader is ever asked to open it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use image::{DynamicImage, ImageDecoder, ImageReader, Limits, imageops::FilterType};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use trillo_core::content::FileRef;

/// The largest box a photo is drawn in, in a bubble, in logical pixels.
pub const BOX_WIDTH: f32 = 280.0;
pub const BOX_HEIGHT: f32 = 320.0;
/// Narrower than this, a photo is drawn this wide (a thin strip would be
/// hard to hit).
const MIN_SIDE: f32 = 72.0;
/// Photos up to this size show by themselves; larger ones wait for a click
/// (as on the phone, `LARGEST_SHOWN` in web/src/media.ts).
pub const LARGEST_SHOWN: u64 = 12 * 1024 * 1024;
/// The most a photo may measure to be opened, on its longest side.
const MAX_SIDE: u32 = 16_384;
/// The memory a decoder may take for one photo.
const MAX_ALLOC: u64 = 512 * 1024 * 1024;
/// Photos of the chats kept in memory, as drawn.
const KEPT: usize = 60;
/// Downloaded photo files kept in memory, for the large view, in bytes.
const KEPT_BYTES: usize = 96 * 1024 * 1024;
/// A download that failed is tried again after this long.
const RETRY: Duration = Duration::from_secs(60);

/// What a file of a message is shown as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Photo,
    Video,
}

/// The kinds of picture opened here: the ones a browser shows without
/// running anything (as `PICTURES` in web/src/media.ts).
pub const PHOTOS: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

/// Video kinds and the extension their copy on disk gets.
const VIDEOS: [(&str, &str); 7] = [
    ("video/mp4", "mp4"),
    ("video/quicktime", "mov"),
    ("video/webm", "webm"),
    ("video/x-matroska", "mkv"),
    ("video/x-m4v", "m4v"),
    ("video/3gpp", "3gp"),
    ("video/x-msvideo", "avi"),
];

pub fn kind(file: &FileRef) -> Kind {
    let mime = file.mime.to_ascii_lowercase();
    if PHOTOS.contains(&mime.as_str()) {
        Kind::Photo
    } else if video_extension(&mime).is_some() {
        Kind::Video
    } else {
        Kind::File
    }
}

fn video_extension(mime: &str) -> Option<&'static str> {
    VIDEOS
        .iter()
        .find(|(m, _)| m.eq_ignore_ascii_case(mime))
        .map(|(_, ext)| *ext)
}

/// Whether a server id may be part of a file name.
fn safe_name(id: &str) -> bool {
    (1..=96).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Where the videos opened in the player are written.
fn video_dir() -> PathBuf {
    std::env::temp_dir().join("trillo-video")
}

/// Where the decrypted copy of a video goes, if it may go anywhere.
pub fn video_path(file: &FileRef) -> Option<PathBuf> {
    let ext = video_extension(&file.mime)?;
    safe_name(&file.blob).then(|| video_dir().join(format!("{}.{ext}", file.blob)))
}

/// The size a photo of `width` x `height` pixels is drawn at in a bubble,
/// in logical pixels.
pub fn fit(width: u32, height: u32) -> (f32, f32) {
    if width == 0 || height == 0 {
        return (BOX_WIDTH, BOX_HEIGHT * 0.66);
    }
    let (w, h) = (width as f32, height as f32);
    let scale = (BOX_WIDTH / w).min(BOX_HEIGHT / h);
    ((w * scale).max(MIN_SIDE), (h * scale).max(MIN_SIDE))
}

// ---- the picture thread -------------------------------------------------------

type Pixels = SharedPixelBuffer<Rgba8Pixel>;

enum Job {
    /// A photo for its bubble, on a screen of this scale.
    Bubble {
        blob: String,
        bytes: Arc<[u8]>,
        scale: f32,
    },
    /// A photo for the large view.
    Large {
        blob: String,
        bytes: Arc<[u8]>,
        width: u32,
        height: u32,
    },
}

/// A photo is ready, or cannot be read (no pixels).
pub enum Loaded {
    Bubble {
        blob: String,
        pixels: Option<Pixels>,
        /// The photo's own size, turned the right way up.
        size: (u32, u32),
    },
    Large {
        blob: String,
        pixels: Option<Pixels>,
    },
}

fn work(jobs: Receiver<Job>, loaded: impl Fn(Loaded)) {
    for job in jobs {
        match job {
            Job::Bubble { blob, bytes, scale } => match open(&bytes) {
                Ok(photo) => {
                    let size = (photo.width(), photo.height());
                    let (w, h) = fit(size.0, size.1);
                    let pixels = shrink(
                        photo,
                        (w * scale).round() as u32,
                        (h * scale).round() as u32,
                    );
                    loaded(Loaded::Bubble {
                        blob,
                        pixels: Some(pixels),
                        size,
                    });
                }
                Err(e) => {
                    tracing::warn!("foto non mostrata: {e}");
                    loaded(Loaded::Bubble {
                        blob,
                        pixels: None,
                        size: (0, 0),
                    });
                }
            },
            Job::Large {
                blob,
                bytes,
                width,
                height,
            } => {
                let pixels = open(&bytes)
                    .map(|photo| {
                        let (w, h) = (photo.width() as f32, photo.height() as f32);
                        let scale = (width as f32 / w).min(height as f32 / h).min(1.0);
                        shrink(
                            photo,
                            (w * scale).round() as u32,
                            (h * scale).round() as u32,
                        )
                    })
                    .map_err(|e| tracing::warn!("foto non aperta: {e}"))
                    .ok();
                loaded(Loaded::Large { blob, pixels });
            }
        }
    }
}

/// Opens a photo, turned the way the camera says (phones write it in the
/// file instead of turning the pixels).
pub fn open(bytes: &[u8]) -> Result<DynamicImage, image::ImageError> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation().ok();
    let mut photo = DynamicImage::from_decoder(decoder)?;
    if let Some(orientation) = orientation {
        photo.apply_orientation(orientation);
    }
    Ok(photo)
}

/// Shrinks a photo to `width` x `height` (never enlarges it: that only
/// blurs) and hands its pixels over for the screen.
fn shrink(photo: DynamicImage, width: u32, height: u32) -> Pixels {
    let small = if width.max(1) < photo.width() || height.max(1) < photo.height() {
        photo.resize_exact(width.max(1), height.max(1), FilterType::Triangle)
    } else {
        photo
    };
    let rgba = small.to_rgba8();
    Pixels::clone_from_slice(rgba.as_raw(), rgba.width(), rgba.height())
}

// ---- what the window holds ----------------------------------------------------

/// A photo in a bubble: its picture and the size it is drawn at.
#[derive(Clone)]
pub struct Shown {
    pub picture: Image,
    pub width: f32,
    pub height: f32,
}

pub struct Media {
    window: slint::Weak<crate::MainWindow>,
    jobs: Sender<Job>,
    /// Photos as drawn in the bubbles, by blob, oldest first.
    shown: HashMap<String, Shown>,
    order: VecDeque<String>,
    /// Downloaded files, by blob, oldest first.
    bytes: HashMap<String, Arc<[u8]>>,
    bytes_order: VecDeque<String>,
    /// Being downloaded or opened now.
    asked: HashSet<String>,
    /// Not had: the download failed (tried again later) or the file is not
    /// a photo after all (never again: shown as a file).
    failed: HashMap<String, Option<Instant>>,
    /// The photo in the large view, waiting for its download.
    large: Option<String>,
}

impl Media {
    /// `loaded` is called on the picture thread for every photo ready.
    pub fn new(window: &crate::MainWindow, loaded: impl Fn(Loaded) + Send + 'static) -> Self {
        let (jobs, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("trillo-foto".into())
            .spawn(move || {
                // Videos opened last time are not kept around decrypted.
                let _ = std::fs::remove_dir_all(video_dir());
                work(rx, loaded)
            })
            .expect("the photo thread starts");
        use slint::ComponentHandle;
        Self {
            window: window.as_weak(),
            jobs,
            shown: HashMap::new(),
            order: VecDeque::new(),
            bytes: HashMap::new(),
            bytes_order: VecDeque::new(),
            asked: HashSet::new(),
            failed: HashMap::new(),
            large: None,
        }
    }

    fn scale(&self) -> f32 {
        use slint::ComponentHandle;
        self.window
            .upgrade()
            .map_or(1.0, |w| w.window().scale_factor())
            .clamp(1.0, 4.0)
    }

    /// The photo of a bubble, if it is in memory.
    pub fn shown(&self, blob: &str) -> Option<Shown> {
        self.shown.get(blob).cloned()
    }

    /// Whether this photo turned out not to be one: shown as a file.
    pub fn unreadable(&self, blob: &str) -> bool {
        matches!(self.failed.get(blob), Some(None))
    }

    /// A chat shows this photo. True when it must be downloaded; a large
    /// one waits for a click.
    pub fn want(&mut self, file: &FileRef) -> bool {
        let blob = &file.blob;
        if file.size > LARGEST_SHOWN || self.shown.contains_key(blob) || self.asked.contains(blob) {
            return false;
        }
        match self.failed.get(blob) {
            Some(None) => return false,
            Some(Some(at)) if at.elapsed() < RETRY => return false,
            _ => {}
        }
        if let Some(bytes) = self.bytes.get(blob).cloned() {
            self.asked.insert(blob.clone());
            self.open_bubble(blob, bytes);
            return false;
        }
        self.asked.insert(blob.clone());
        true
    }

    fn open_bubble(&self, blob: &str, bytes: Arc<[u8]>) {
        let _ = self.jobs.send(Job::Bubble {
            blob: blob.to_string(),
            bytes,
            scale: self.scale(),
        });
    }

    /// A download ended, with the file or without. A file I just sent
    /// arrives here too, without going to the server and back.
    pub fn downloaded(&mut self, blob: &str, bytes: Option<Vec<u8>>) {
        let Some(bytes) = bytes else {
            self.asked.remove(blob);
            self.failed.insert(blob.to_string(), Some(Instant::now()));
            if self.large.as_deref() == Some(blob) {
                self.large = None;
                if let Some(w) = self.window.upgrade() {
                    w.set_viewer_note("Foto non scaricata. Riprova più tardi.".into());
                }
            }
            return;
        };
        let bytes: Arc<[u8]> = bytes.into();
        self.keep_bytes(blob, bytes.clone());
        // Its bubble shows it too (a large one that waited for a click,
        // or one I just sent).
        if !self.shown.contains_key(blob) {
            self.asked.insert(blob.to_string());
            self.open_bubble(blob, bytes.clone());
        }
        if self.large.as_deref() == Some(blob) {
            self.open_large(blob, bytes);
        }
    }

    fn keep_bytes(&mut self, blob: &str, bytes: Arc<[u8]>) {
        if self.bytes.insert(blob.to_string(), bytes).is_none() {
            self.bytes_order.push_back(blob.to_string());
        }
        let mut total: usize = self.bytes.values().map(|b| b.len()).sum();
        while total > KEPT_BYTES && self.bytes_order.len() > 1 {
            if let Some(old) = self.bytes_order.pop_front()
                && let Some(gone) = self.bytes.remove(&old)
            {
                total -= gone.len();
            }
        }
    }

    /// The picture thread has a photo ready. Returns the blob of a bubble
    /// photo that changed (now shown, or now a file), for its rows.
    pub fn loaded(&mut self, loaded: Loaded) -> Option<String> {
        match loaded {
            Loaded::Bubble { blob, pixels, size } => {
                self.asked.remove(&blob);
                match pixels {
                    Some(pixels) => {
                        let (width, height) = fit(size.0, size.1);
                        let shown = Shown {
                            picture: Image::from_rgba8(pixels),
                            width,
                            height,
                        };
                        if self.shown.insert(blob.clone(), shown).is_none() {
                            self.order.push_back(blob.clone());
                        }
                        // The rows on screen hold their own picture.
                        while self.order.len() > KEPT {
                            if let Some(old) = self.order.pop_front() {
                                self.shown.remove(&old);
                            }
                        }
                    }
                    None => {
                        self.failed.insert(blob.clone(), None);
                    }
                }
                Some(blob)
            }
            Loaded::Large { blob, pixels } => {
                let w = self.window.upgrade()?;
                if w.get_viewer_blob() != blob.as_str() {
                    return None;
                }
                match pixels {
                    Some(pixels) => {
                        w.set_viewer_picture(Image::from_rgba8(pixels));
                        w.set_viewer_note("".into());
                    }
                    None => w.set_viewer_note("Questa foto non si può aprire.".into()),
                }
                None
            }
        }
    }

    /// Opens a photo large over the window. True when it must be
    /// downloaded first.
    pub fn view(&mut self, file: &FileRef, title: &str) -> bool {
        let Some(w) = self.window.upgrade() else {
            return false;
        };
        w.set_viewer_blob(file.blob.clone().into());
        w.set_viewer_title(title.into());
        // The small one stands in until the large one is ready.
        w.set_viewer_picture(
            self.shown
                .get(&file.blob)
                .map(|s| s.picture.clone())
                .unwrap_or_default(),
        );
        w.set_viewer_note("Apertura…".into());
        w.set_viewer_open(true);
        match self.bytes.get(&file.blob).cloned() {
            Some(bytes) => {
                self.open_large(&file.blob, bytes);
                false
            }
            None => {
                let first = self.large.as_deref() != Some(file.blob.as_str());
                self.large = Some(file.blob.clone());
                first
            }
        }
    }

    fn open_large(&mut self, blob: &str, bytes: Arc<[u8]>) {
        self.large = None;
        let Some(w) = self.window.upgrade() else {
            return;
        };
        use slint::ComponentHandle;
        let size = w.window().size();
        let _ = self.jobs.send(Job::Large {
            blob: blob.to_string(),
            bytes,
            width: size.width.max(320),
            height: size.height.max(240),
        });
    }

    /// The large view closed.
    pub fn closed(&mut self) {
        self.large = None;
        if let Some(w) = self.window.upgrade() {
            w.set_viewer_open(false);
            w.set_viewer_blob("".into());
            w.set_viewer_picture(Image::default());
        }
    }
}

/// Writes a downloaded video where the player can read it.
pub fn write_video(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if !path.is_file() {
        let draft = path.with_extension("parziale");
        std::fs::write(&draft, bytes)?;
        std::fs::rename(&draft, path)?;
    }
    Ok(())
}

/// Opens a video already written in the computer's own player (for the
/// videos Trillo cannot read itself).
pub fn play_outside(path: &std::path::Path) -> std::io::Result<()> {
    crate::stickers::open_url(&path.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(mime: &str, blob: &str) -> FileRef {
        FileRef {
            blob: blob.into(),
            key: vec![7; 32],
            name: "x.exe".into(),
            size: 3,
            mime: mime.into(),
            deflate: false,
        }
    }

    #[test]
    fn kinds_follow_the_mime_type() {
        assert_eq!(kind(&file("image/jpeg", "a")), Kind::Photo);
        assert_eq!(kind(&file("IMAGE/PNG", "a")), Kind::Photo);
        assert_eq!(kind(&file("image/svg+xml", "a")), Kind::File);
        assert_eq!(kind(&file("video/quicktime", "a")), Kind::Video);
        assert_eq!(kind(&file("video/x-unknown", "a")), Kind::File);
        assert_eq!(kind(&file("", "a")), Kind::File);
    }

    #[test]
    fn a_video_is_written_under_its_id_with_a_video_extension() {
        let path = video_path(&file("video/mp4", "abc_1")).unwrap();
        assert_eq!(path, video_dir().join("abc_1.mp4"));
        // The sender's name ("x.exe") is never used.
        assert!(video_path(&file("video/mp4", "../x")).is_none());
        assert!(video_path(&file("application/x-msdownload", "abc")).is_none());
    }

    #[test]
    fn photos_fit_the_box() {
        assert_eq!(fit(4000, 3000), (280.0, 210.0));
        assert_eq!(fit(3000, 4000), (240.0, 320.0));
        // A thin strip is never thinner than can be clicked.
        assert_eq!(fit(4000, 100).1, MIN_SIDE);
    }

    #[test]
    fn a_photo_is_turned_and_shrunk() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(400, 200, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let photo = open(&png).unwrap();
        let pixels = shrink(photo, 100, 50);
        assert_eq!((pixels.width(), pixels.height()), (100, 50));
        assert!(open(b"not a picture").is_err());
    }
}
