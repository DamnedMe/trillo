//! Stickers in the desktop app: my collection, the pictures of the stickers
//! in the chats, and the window that makes new ones with Nano Banana.
//!
//! On disk, next to the chats (`adesivi/` in the data folder):
//! - `miei/<id>.png` and `indice.json`: my collection, the one used last
//!   first;
//! - `ricevuti/<blob>.png`: the stickers colleagues sent, kept so that a
//!   chat opens without downloading them again (the oldest go).
//!
//! Pictures are opened on a thread of their own and kept at the very size
//! they are drawn at: a chat full of stickers must neither make the window
//! wait nor weigh on the memory, and a picture that is not scaled on screen
//! stays sharp with every renderer. What a colleague sends is checked
//! before it is shown or written anywhere (`trillo_stickers::picture`).
//!
//! Making a sticker asks Google with the person's own key and costs them a
//! few cents each time: nothing here generates one unless they press the
//! button.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use trillo_core::content::FileRef;
use trillo_stickers::{Error, Gemini, STYLES, picture};

use crate::{MainWindow, StickerCell, StickerModel, Stk};

/// How large a sticker is drawn in a chat, in the grid of mine and in the
/// maker's preview, in logical pixels (as in chat.slint and stickers.slint).
const IN_CHAT: f32 = 152.0;
const IN_GRID: f32 = 92.0;
const IN_PREVIEW: f32 = 212.0;
/// Pictures of chat stickers kept in memory (about 90 KB each on a screen
/// at 100%, four times as much at 200%).
const KEPT: usize = 48;
/// Received stickers kept on disk.
const CACHED: usize = 300;
/// A download that failed is tried again after this long.
const RETRY: Duration = Duration::from_secs(60);

/// The longest description sent to Google, and the longest label kept with
/// a sticker (it travels with every message that shows it), in characters.
const MAX_SUBJECT: usize = 500;
const MAX_LABEL: usize = 200;

/// The pages of Google the guide opens, in the order the window knows them:
/// the keys, billing, spending, prices.
const PAGES: [&str; 4] = [
    "https://aistudio.google.com/apikey",
    "https://aistudio.google.com/projects",
    "https://aistudio.google.com/spend",
    "https://ai.google.dev/gemini-api/docs/pricing",
];

type Pixels = SharedPixelBuffer<Rgba8Pixel>;

// ---- my collection on disk ----------------------------------------------------

/// One sticker of mine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    label: String,
    /// Where its file is on a server, once it was sent there: sending it
    /// again uploads nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file: Option<FileRef>,
    /// The server `file` is on (another team's server never had it).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    server: String,
}

/// My stickers: PNG files and an index that keeps their order.
#[derive(Debug)]
pub struct Collection {
    dir: PathBuf,
    entries: Vec<Entry>,
}

impl Collection {
    /// Reads the collection in `dir` (nothing there yet: an empty one).
    pub fn open(dir: PathBuf) -> Self {
        let entries: Vec<Entry> = std::fs::read(dir.join("indice.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let mut seen = HashSet::new();
        let entries = entries
            .into_iter()
            // The index is a file anyone could have edited.
            .filter(|e| safe_name(&e.id) && seen.insert(e.id.clone()))
            .filter(|e| dir.join(format!("{}.png", e.id)).is_file())
            .collect();
        Self { dir, entries }
    }

    fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.png"))
    }

    fn save(&self) -> std::io::Result<()> {
        let json = serde_json::to_vec_pretty(&self.entries).map_err(std::io::Error::other)?;
        write_whole(&self.dir.join("indice.json"), &json)
    }

    /// Adds a sticker in front of the others and returns its id. `file`
    /// says where it already is on `server`, for one a colleague sent.
    pub fn add(
        &mut self,
        png: &[u8],
        label: &str,
        file: Option<(FileRef, &str)>,
    ) -> std::io::Result<String> {
        let id = trillo_core::content::new_message_id();
        write_whole(&self.path(&id), png)?;
        let (file, server) = match file {
            Some((file, server)) => (Some(file), server.to_string()),
            None => (None, String::new()),
        };
        self.entries.insert(
            0,
            Entry {
                id: id.clone(),
                label: self::label(label),
                file,
                server,
            },
        );
        // Half saved is not saved: the caller is told, and can try again.
        if let Err(e) = self.save() {
            self.entries.remove(0);
            let _ = std::fs::remove_file(self.path(&id));
            return Err(e);
        }
        Ok(id)
    }

    /// Takes a sticker out of the collection. The chats one was sent to on
    /// `server` still show it: its picture moves to `received`, where the
    /// stickers of the chats are kept. Any other is deleted.
    pub fn remove(&mut self, id: &str, received: &Path, server: &str) {
        let Some(i) = self.entries.iter().position(|e| e.id == id) else {
            return;
        };
        let entry = self.entries.remove(i);
        let from = self.path(id);
        let kept = entry
            .file
            .as_ref()
            .filter(|f| entry.server == server && safe_name(&f.blob))
            .map(|f| received.join(format!("{}.png", f.blob)));
        let moved = kept.is_some_and(|to| {
            std::fs::create_dir_all(received).is_ok() && std::fs::rename(&from, to).is_ok()
        });
        if !moved {
            let _ = std::fs::remove_file(&from);
        }
        if let Err(e) = self.save() {
            tracing::warn!("indice degli adesivi non salvato: {e}");
        }
    }

    /// The one used last comes first.
    pub fn used(&mut self, id: &str) {
        if let Some(i) = self.entries.iter().position(|e| e.id == id)
            && i > 0
        {
            let entry = self.entries.remove(i);
            self.entries.insert(0, entry);
            if let Err(e) = self.save() {
                tracing::warn!("indice degli adesivi non salvato: {e}");
            }
        }
    }

    /// Remembers where the file of a sticker is on `server`.
    pub fn sent(&mut self, id: &str, file: FileRef, server: &str) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.file = Some(file);
            entry.server = server.to_string();
            if let Err(e) = self.save() {
                tracing::warn!("indice degli adesivi non salvato: {e}");
            }
        }
    }

    fn get(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Where the file of a sticker is on `server`, if it was sent there.
    fn known(&self, id: &str, server: &str) -> Option<FileRef> {
        self.get(id)
            .filter(|e| e.server == server)
            .and_then(|e| e.file.clone())
    }

    /// The sticker of mine whose file on `server` is `blob`.
    fn by_blob(&self, blob: &str, server: &str) -> Option<&Entry> {
        self.entries
            .iter()
            .find(|e| e.server == server && e.file.as_ref().is_some_and(|f| f.blob == blob))
    }
}

/// What a sticker is called: the words it was asked with, or the ones its
/// sender gave it, never longer than a line or two.
pub fn label(text: &str) -> String {
    text.trim().chars().take(MAX_LABEL).collect()
}

/// What is asked of Google: the person's words, within reason.
pub fn subject(text: &str) -> String {
    text.trim().chars().take(MAX_SUBJECT).collect()
}

/// Whether an id may be a file name: ids come from an index on disk and
/// from messages, and neither may point outside the stickers' folder.
fn safe_name(id: &str) -> bool {
    (1..=96).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Writes a file whole or not at all (a crash leaves the old one).
fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let draft = path.with_extension("parziale");
    std::fs::write(&draft, bytes)?;
    std::fs::rename(&draft, path)
}

// ---- the picture thread -------------------------------------------------------

enum Job {
    /// The picture of one of mine, for its cell in the grid, `side` pixels
    /// a side at most.
    Mine {
        id: String,
        path: PathBuf,
        side: u32,
    },
    /// The picture of a sticker in a chat: read from `path` or, when it was
    /// just downloaded, checked and then written there.
    Chat {
        blob: String,
        path: PathBuf,
        png: Option<Vec<u8>>,
        side: u32,
    },
    /// Throws away the oldest received stickers.
    Tidy(PathBuf),
}

/// A picture is ready (or cannot be had: no pixels).
pub enum Loaded {
    Mine {
        id: String,
        pixels: Option<Pixels>,
    },
    Chat {
        blob: String,
        pixels: Option<Pixels>,
    },
}

fn work(jobs: Receiver<Job>, loaded: impl Fn(Loaded)) {
    let open = |png: &[u8], side: u32| {
        pixels(png, side)
            .map_err(|e| tracing::warn!("adesivo non mostrato: {e}"))
            .ok()
    };
    for job in jobs {
        match job {
            Job::Mine { id, path, side } => {
                let pixels = std::fs::read(&path).ok().and_then(|png| open(&png, side));
                loaded(Loaded::Mine { id, pixels });
            }
            Job::Chat {
                blob,
                path,
                png,
                side,
            } => {
                let pixels = match png {
                    Some(png) => {
                        // Only what is a sticker reaches the disk.
                        let pixels = open(&png, side);
                        if pixels.is_some()
                            && let Err(e) = write_whole(&path, &png)
                        {
                            tracing::warn!("adesivo non conservato: {e}");
                        }
                        pixels
                    }
                    None => std::fs::read(&path).ok().and_then(|png| open(&png, side)),
                };
                loaded(Loaded::Chat { blob, pixels });
            }
            Job::Tidy(dir) => tidy(&dir, CACHED),
        }
    }
}

/// A sticker file as pixels for the screen, checked and shrunk to `side`.
fn pixels(png: &[u8], side: u32) -> Result<Pixels, Error> {
    let small = picture::thumbnail(png, side)?;
    Ok(Pixels::clone_from_slice(
        &small.rgba,
        small.width,
        small.height,
    ))
}

/// Keeps the `keep` newest stickers of a folder.
fn tidy(dir: &Path, keep: usize) {
    let Ok(listing) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = listing
        .flatten()
        .filter(|f| f.path().extension().is_some_and(|e| e == "png"))
        .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path())))
        .collect();
    files.sort_by_key(|file| std::cmp::Reverse(file.0));
    for (_, old) in files.into_iter().skip(keep) {
        let _ = std::fs::remove_file(old);
    }
}

// ---- what the window holds ----------------------------------------------------

/// A sticker just drawn, shown in the maker until it is kept or discarded.
struct Made {
    png: Vec<u8>,
    label: String,
}

/// What the generation thread hands back.
pub struct Drawn {
    png: Vec<u8>,
    pixels: Pixels,
}

/// What it takes to send one of mine.
pub struct ToSend {
    pub png: Vec<u8>,
    pub known: Option<FileRef>,
    pub label: String,
}

pub struct Stickers {
    /// The window the pictures are for (its scale decides their size).
    window: slint::Weak<MainWindow>,
    collection: Collection,
    received: PathBuf,
    /// The server the chats are on.
    server: String,
    cells: Rc<VecModel<StickerCell>>,
    /// The grid was shown at least once: only then are its pictures loaded.
    shown: bool,
    /// Pictures of the stickers in the chats, by blob, oldest first.
    pictures: HashMap<String, Image>,
    order: VecDeque<String>,
    /// Being read or downloaded now ("mine:" and the id for my cells).
    asked: HashSet<String>,
    /// Not had: when the download failed, or never again (not a sticker).
    failed: HashMap<String, Option<Instant>>,
    jobs: Sender<Job>,
    /// The image models of the key, once listed.
    models: Vec<trillo_stickers::Model>,
    /// The number of the last check of a key: answers to older ones are
    /// dropped, so that a slow one cannot bring back a key that was replaced
    /// or removed in the meantime.
    check: u64,
    made: Option<Made>,
}

impl Stickers {
    /// Opens the collection in `dir` and fills the window's `Stk` global.
    /// `loaded` is called on the picture thread for every picture that is
    /// ready.
    pub fn new(
        window: &MainWindow,
        dir: PathBuf,
        settings: &crate::settings::Settings,
        loaded: impl Fn(Loaded) + Send + 'static,
    ) -> Self {
        let (jobs, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("trillo-adesivi".into())
            .spawn(move || work(rx, loaded))
            .expect("the picture thread starts");
        let received = dir.join("ricevuti");
        let _ = jobs.send(Job::Tidy(received.clone()));
        let stickers = Self {
            window: window.as_weak(),
            collection: Collection::open(dir.join("miei")),
            received,
            server: settings.server.trim_end_matches('/').to_string(),
            cells: Rc::new(VecModel::default()),
            shown: false,
            pictures: HashMap::new(),
            order: VecDeque::new(),
            asked: HashSet::new(),
            failed: HashMap::new(),
            jobs,
            models: vec![],
            check: 0,
            made: None,
        };
        stickers.refresh_cells();
        let stk = window.global::<Stk>();
        stk.set_mine(ModelRc::from(stickers.cells.clone()));
        let styles: Vec<slint::SharedString> =
            STYLES.iter().map(|(_, name)| (*name).into()).collect();
        stk.set_styles(ModelRc::new(VecModel::from(styles)));
        stk.set_key_hint(key_hint(&settings.gemini_key).into());
        stickers
    }

    /// The pixels of a picture drawn `logical` pixels wide on this screen.
    fn side(&self, logical: f32) -> u32 {
        let scale = self
            .window
            .upgrade()
            .map_or(1.0, |w| w.window().scale_factor());
        ((logical * scale.clamp(1.0, 3.0)).round() as u32).min(picture::SIZE)
    }

    /// The rows of the grid follow the collection; pictures already loaded
    /// stay.
    fn refresh_cells(&self) {
        let loaded: HashMap<String, Image> = self
            .cells
            .iter()
            .map(|c| (c.id.to_string(), c.picture))
            .collect();
        let rows: Vec<StickerCell> = self
            .collection
            .entries
            .iter()
            .map(|e| StickerCell {
                id: e.id.clone().into(),
                label: e.label.clone().into(),
                picture: loaded.get(&e.id).cloned().unwrap_or_default(),
            })
            .collect();
        self.cells.set_vec(rows);
    }

    fn set_cell_picture(&self, id: &str, picture: Image) {
        if let Some(i) = self.cells.iter().position(|c| c.id == id)
            && let Some(mut cell) = self.cells.row_data(i)
        {
            cell.picture = picture;
            self.cells.set_row_data(i, cell);
        }
    }

    fn has_cell_picture(&self, id: &str) -> bool {
        self.cells
            .iter()
            .any(|c| c.id == id && c.picture.size().width > 0)
    }

    /// The grid is on screen: the pictures it lacks are loaded.
    pub fn show(&mut self) {
        self.shown = true;
        let side = self.side(IN_GRID);
        for e in &self.collection.entries {
            let key = format!("mine:{}", e.id);
            if !self.has_cell_picture(&e.id) && self.asked.insert(key) {
                let _ = self.jobs.send(Job::Mine {
                    id: e.id.clone(),
                    path: self.collection.path(&e.id),
                    side,
                });
            }
        }
    }

    /// After the collection changed: the grid follows, if it was ever seen.
    fn changed(&mut self) {
        self.refresh_cells();
        if self.shown {
            self.show();
        }
    }

    /// The picture of a sticker in a chat, if it is in memory.
    pub fn picture(&self, blob: &str) -> Option<Image> {
        self.pictures.get(blob).cloned()
    }

    fn remember(&mut self, blob: &str, picture: Image) {
        if self.pictures.insert(blob.to_string(), picture).is_none() {
            self.order.push_back(blob.to_string());
        }
        // The rows on screen hold their own picture: forgetting one here
        // only means reading it again the next time it is wanted.
        while self.order.len() > KEPT {
            if let Some(old) = self.order.pop_front() {
                self.pictures.remove(&old);
            }
        }
    }

    /// A chat shows this sticker: its picture is fetched from where it is.
    /// True when that is the server, and the caller must download it.
    pub fn want(&mut self, file: &FileRef) -> bool {
        let blob = &file.blob;
        if self.pictures.contains_key(blob) || self.asked.contains(blob) {
            return false;
        }
        match self.failed.get(blob) {
            Some(None) => return false,
            Some(Some(at)) if at.elapsed() < RETRY => return false,
            _ => {}
        }
        // A name that could leave the folder, or a file too large to be a
        // sticker: never fetched.
        if !safe_name(blob) || file.size > picture::MAX_BYTES as u64 {
            self.failed.insert(blob.clone(), None);
            return false;
        }
        self.asked.insert(blob.clone());
        let mine = self
            .collection
            .by_blob(blob, &self.server)
            .map(|e| self.collection.path(&e.id));
        let cached = self.received.join(format!("{blob}.png"));
        match mine.or_else(|| cached.is_file().then_some(cached)) {
            Some(path) => {
                let _ = self.jobs.send(Job::Chat {
                    blob: blob.clone(),
                    path,
                    png: None,
                    side: self.side(IN_CHAT),
                });
                false
            }
            None => true,
        }
    }

    /// A download ended, with the file or without.
    pub fn downloaded(&mut self, blob: &str, png: Option<Vec<u8>>) {
        match png {
            Some(png) if safe_name(blob) => {
                let _ = self.jobs.send(Job::Chat {
                    blob: blob.to_string(),
                    path: self.received.join(format!("{blob}.png")),
                    png: Some(png),
                    side: self.side(IN_CHAT),
                });
            }
            _ => {
                self.asked.remove(blob);
                self.failed.insert(blob.to_string(), Some(Instant::now()));
            }
        }
    }

    /// The picture thread answered. Returns the blob of a chat sticker that
    /// can now be shown.
    pub fn loaded(&mut self, loaded: Loaded) -> Option<String> {
        match loaded {
            Loaded::Mine { id, pixels } => {
                self.asked.remove(&format!("mine:{id}"));
                if let Some(pixels) = pixels {
                    self.set_cell_picture(&id, Image::from_rgba8(pixels));
                }
                None
            }
            Loaded::Chat { blob, pixels } => {
                self.asked.remove(&blob);
                match pixels {
                    Some(pixels) => {
                        self.remember(&blob, Image::from_rgba8(pixels));
                        Some(blob)
                    }
                    None => {
                        self.failed.insert(blob, None);
                        None
                    }
                }
            }
        }
    }

    /// Whether a sticker in a chat is already one of mine.
    pub fn has(&self, blob: &str) -> bool {
        self.collection.by_blob(blob, &self.server).is_some()
    }

    /// Adds a sticker a colleague sent to mine. `Ok(false)`: it was there
    /// already.
    pub fn keep(&mut self, file: &FileRef, label: &str) -> Result<bool, String> {
        if let Some(id) = self
            .collection
            .by_blob(&file.blob, &self.server)
            .map(|e| e.id.clone())
        {
            self.collection.used(&id);
            self.changed();
            return Ok(false);
        }
        if !safe_name(&file.blob) {
            return Err("non è un adesivo valido".into());
        }
        let png = std::fs::read(self.received.join(format!("{}.png", file.blob)))
            .map_err(|_| "non è ancora arrivato, riprova tra un attimo".to_string())?;
        self.collection
            .add(&png, label, Some((file.clone(), &self.server)))
            .map_err(|e| e.to_string())?;
        self.changed();
        Ok(true)
    }

    /// Takes one out of mine; the messages it was sent in stay as they are.
    pub fn remove(&mut self, id: &str) {
        self.collection.remove(id, &self.received, &self.server);
        self.changed();
    }

    /// What it takes to send one of mine, which then comes first in the
    /// grid.
    pub fn sending(&mut self, id: &str) -> Result<ToSend, String> {
        let entry = self
            .collection
            .get(id)
            .cloned()
            .ok_or("non è più tra i tuoi adesivi")?;
        let png = std::fs::read(self.collection.path(id)).map_err(|e| e.to_string())?;
        let known = self.collection.known(id, &self.server);
        self.collection.used(id);
        self.changed();
        Ok(ToSend {
            png,
            known,
            label: entry.label,
        })
    }

    /// The file of one of mine is on the server now: the chats will show
    /// it from my own copy.
    pub fn sent(&mut self, id: &str, file: FileRef) {
        let server = self.server.clone();
        self.collection.sent(id, file, &server);
    }

    // ---- the key and the model ------------------------------------------

    /// The model stickers are made with: the saved one, or the usual one.
    pub fn model(saved: &str) -> String {
        if saved.is_empty() {
            trillo_stickers::DEFAULT_MODEL.to_string()
        } else {
            saved.to_string()
        }
    }

    pub fn models_listed(&self) -> bool {
        !self.models.is_empty()
    }

    /// "Verifico…": returns the number of this check, for [`Self::checked`].
    pub fn checking(&mut self, window: &MainWindow) -> u64 {
        let stk = window.global::<Stk>();
        stk.set_key_state(1);
        stk.set_key_message("".into());
        self.check += 1;
        self.check
    }

    /// The key was checked. With models, returns the one to use: `saved` if
    /// the key has it, else the usual one, else the cheapest. Nothing for
    /// a check that is not the last one asked.
    pub fn checked(
        &mut self,
        window: &MainWindow,
        check: u64,
        key: &str,
        saved: &str,
        models: Result<Vec<trillo_stickers::Model>, Error>,
    ) -> Option<String> {
        if check != self.check {
            return None;
        }
        let stk = window.global::<Stk>();
        let models = match models {
            Ok(models) if models.is_empty() => {
                stk.set_key_state(3);
                stk.set_key_message(
                    "La chiave funziona, ma Google non le offre nessun modello di immagini.".into(),
                );
                return None;
            }
            Ok(models) => models,
            Err(e) => {
                stk.set_key_state(3);
                stk.set_key_message(sentence(&e).into());
                return None;
            }
        };
        let wanted = [saved, trillo_stickers::DEFAULT_MODEL];
        let chosen = wanted
            .iter()
            .find_map(|id| models.iter().position(|m| m.id == *id))
            .unwrap_or(0);
        let rows: Vec<StickerModel> = models
            .iter()
            .map(|m| StickerModel {
                id: m.id.clone().into(),
                name: m.name.clone().into(),
            })
            .collect();
        stk.set_models(ModelRc::new(VecModel::from(rows)));
        stk.set_model(chosen as i32);
        stk.set_key_hint(key_hint(key).into());
        stk.set_key_changing(false);
        stk.set_key_state(2);
        stk.set_key_message("La chiave funziona.".into());
        let id = models[chosen].id.clone();
        self.models = models;
        Some(id)
    }

    /// The person picked another model: its id.
    pub fn choose_model(&self, window: &MainWindow, index: i32) -> Option<String> {
        let model = self.models.get(usize::try_from(index).ok()?)?;
        window.global::<Stk>().set_model(index);
        Some(model.id.clone())
    }

    pub fn key_removed(&mut self, window: &MainWindow) {
        self.models.clear();
        // A check still on its way is about a key that is gone.
        self.check += 1;
        let stk = window.global::<Stk>();
        stk.set_models(ModelRc::default());
        stk.set_model(-1);
        stk.set_key_hint("".into());
        stk.set_key_changing(false);
        stk.set_key_state(0);
        stk.set_key_message("Chiave rimossa da questo computer.".into());
    }

    // ---- the maker --------------------------------------------------------

    /// "Nano Banana sta disegnando…": what was drawn before is gone.
    /// Returns how wide the preview is to be, in pixels.
    pub fn drawing(&mut self, window: &MainWindow) -> u32 {
        self.made = None;
        let stk = window.global::<Stk>();
        stk.set_maker_state(1);
        stk.set_maker_message("".into());
        stk.set_maker_help(0);
        self.side(IN_PREVIEW)
    }

    /// Whether Nano Banana is drawing now.
    pub fn is_drawing(&self, window: &MainWindow) -> bool {
        window.global::<Stk>().get_maker_state() == 1
    }

    /// The generation ended: the maker shows the sticker, or what went
    /// wrong. If the maker was closed in the meantime the sticker goes
    /// straight among mine, and the words returned say how it went.
    pub fn drawn(
        &mut self,
        window: &MainWindow,
        label: &str,
        drawn: Result<Drawn, Error>,
    ) -> Option<String> {
        let stk = window.global::<Stk>();
        let open = stk.get_maker_open();
        match drawn {
            Ok(drawn) => {
                stk.set_preview(Image::from_rgba8(drawn.pixels));
                stk.set_maker_state(2);
                self.made = Some(Made {
                    png: drawn.png,
                    label: label.to_string(),
                });
                if open {
                    return None;
                }
                Some(match self.keep_made(window) {
                    Ok(_) => "Adesivo pronto: è tra i tuoi adesivi".to_string(),
                    Err(e) => {
                        // It was paid for: it waits in the maker.
                        stk.set_maker_open(true);
                        format!("Adesivo non salvato: {e}")
                    }
                })
            }
            Err(e) => {
                stk.set_maker_help(match e {
                    Error::Billing(_) => 1,
                    Error::Key(_) | Error::Model { .. } => 2,
                    _ => 0,
                });
                stk.set_maker_message(sentence(&e).into());
                stk.set_maker_state(3);
                if open {
                    return None;
                }
                stk.set_maker_unseen(true);
                Some("Adesivo non riuscito: il motivo è in «Nuovo adesivo»".to_string())
            }
        }
    }

    /// Keeps the sticker in the maker among mine and returns its id. If it
    /// cannot be saved it stays in the maker: it was paid for.
    pub fn keep_made(&mut self, window: &MainWindow) -> Result<String, String> {
        let made = self.made.as_ref().ok_or("non c'è un adesivo da salvare")?;
        let id = self
            .collection
            .add(&made.png, &made.label, None)
            .map_err(|e| e.to_string())?;
        self.forget_made(window);
        self.changed();
        Ok(id)
    }

    /// Throws away the sticker in the maker.
    pub fn forget_made(&mut self, window: &MainWindow) {
        self.made = None;
        let stk = window.global::<Stk>();
        stk.set_maker_state(0);
        stk.set_preview(Image::default());
    }
}

/// One sticker from Google, cut out, with its preview `side` pixels wide.
/// Runs on its own thread: it takes ten seconds or more, and it is what
/// costs money.
pub fn draw(
    key: &str,
    model: &str,
    subject: &str,
    style: usize,
    side: u32,
) -> Result<Drawn, Error> {
    let style = STYLES.get(style).map(|s| s.0).unwrap_or_default();
    let png = gemini(key).sticker(model, subject, style)?;
    Ok(Drawn {
        pixels: pixels(&png, side)?,
        png,
    })
}

/// Google's API with this key. `TRILLO_GEMINI_URL` points it at a stand-in
/// on this computer instead, to try the windows without a key or a cent
/// (see the docs).
pub fn gemini(key: &str) -> Gemini {
    match std::env::var("TRILLO_GEMINI_URL") {
        Ok(base) if stand_in(&base) => Gemini::at(&base, key),
        Ok(base) if !base.is_empty() => {
            tracing::warn!("TRILLO_GEMINI_URL ignorata: non è su questo computer");
            Gemini::new(key)
        }
        _ => Gemini::new(key),
    }
}

/// A stand-in for Google is only ever on this computer: whatever starts
/// Trillo cannot have the key sent anywhere else.
fn stand_in(base: &str) -> bool {
    ["http://127.0.0.1:", "http://localhost:", "http://[::1]:"]
        .iter()
        .any(|local| {
            base.strip_prefix(local).is_some_and(|rest| {
                let port = rest.split('/').next().unwrap_or_default();
                !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit())
            })
        })
}

/// The end of a key, to tell which one is saved without showing it.
fn key_hint(key: &str) -> String {
    let key = key.trim();
    if key.is_empty() {
        return String::new();
    }
    let tail: String = key
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    // A key too short to be one is not shown at all.
    if key.chars().count() < 12 {
        "…".into()
    } else {
        format!("…{tail}")
    }
}

/// An error as a sentence: capital first, full stop last.
fn sentence(e: &impl std::fmt::Display) -> String {
    let text = e.to_string();
    let mut chars = text.chars();
    let mut out: String = match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => return String::new(),
    };
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

/// Opens one of Google's pages in the browser. When there is no browser to
/// ask, the error is the address, to be typed by hand.
pub fn open_page(page: i32) -> Result<(), String> {
    let Some(url) = usize::try_from(page).ok().and_then(|p| PAGES.get(p)) else {
        return Ok(());
    };
    open_url(url).map_err(|e| {
        tracing::warn!("pagina non aperta ({url}): {e}");
        url.trim_start_matches("https://").to_string()
    })
}

#[cfg(not(windows))]
pub(crate) fn open_url(url: &str) -> std::io::Result<()> {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut child = std::process::Command::new(opener)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    // The opener ends as soon as the browser has the address: wait for it,
    // or it stays in the process table for as long as Trillo runs.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(windows)]
pub(crate) fn open_url(url: &str) -> std::io::Result<()> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (verb, url) = (wide("open"), wide(url));
    // SAFETY: both strings are NUL-terminated and outlive the call.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            url.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // Above 32 means it worked (a leftover of 16-bit Windows).
    if result as usize > 32 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(blob: &str) -> FileRef {
        FileRef {
            blob: blob.into(),
            key: vec![7; 32],
            name: "adesivo.png".into(),
            size: 3,
            mime: "image/png".into(),
            deflate: false,
        }
    }

    #[test]
    fn the_collection_keeps_its_order_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().join("miei");
        let mut mine = Collection::open(at.clone());
        assert!(mine.entries.is_empty());
        let cat = mine.add(b"gatto", " gatto con caffè ", None).unwrap();
        let dog = mine.add(b"cane", "", None).unwrap();
        let ids = |c: &Collection| c.entries.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&mine), [dog.clone(), cat.clone()], "the newest first");
        assert_eq!(mine.get(&cat).unwrap().label, "gatto con caffè");
        mine.used(&cat);
        assert_eq!(
            ids(&mine),
            [cat.clone(), dog.clone()],
            "the one used last first"
        );

        // Where its file is, per server.
        mine.sent(&cat, file("blob1"), "https://a.example");
        assert_eq!(mine.known(&cat, "https://a.example"), Some(file("blob1")));
        assert_eq!(mine.known(&cat, "https://b.example"), None);
        assert_eq!(mine.known(&dog, "https://a.example"), None);
        assert_eq!(mine.by_blob("blob1", "https://a.example").unwrap().id, cat);
        assert!(mine.by_blob("blob1", "https://b.example").is_none());

        // The same after closing and opening again.
        let again = Collection::open(at.clone());
        assert_eq!(again.entries, mine.entries);
        assert_eq!(std::fs::read(again.path(&cat)).unwrap(), b"gatto");

        // One that was sent stays for the chats that show it; one that was
        // never sent is deleted.
        let received = dir.path().join("ricevuti");
        mine.remove(&cat, &received, "https://a.example");
        assert!(!mine.path(&cat).exists());
        assert_eq!(std::fs::read(received.join("blob1.png")).unwrap(), b"gatto");
        assert_eq!(
            ids(&Collection::open(at.clone())),
            std::slice::from_ref(&dog)
        );
        mine.remove(&dog, &received, "https://a.example");
        assert!(!mine.path(&dog).exists());
        assert_eq!(std::fs::read_dir(&received).unwrap().count(), 1);
        assert!(Collection::open(at).entries.is_empty());
    }

    #[test]
    fn a_sticker_that_cannot_be_saved_is_not_half_saved() {
        let dir = tempfile::tempdir().unwrap();
        // The folder of the collection cannot be made: a file has its name.
        let at = dir.path().join("miei");
        std::fs::write(&at, b"x").unwrap();
        let mut mine = Collection::open(at);
        assert!(mine.add(b"gatto", "gatto", None).is_err());
        assert!(mine.entries.is_empty());
    }

    #[test]
    fn an_edited_index_cannot_point_elsewhere() {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path().join("miei");
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(dir.path().join("segreto.png"), b"x").unwrap();
        std::fs::write(at.join("buono.png"), b"x").unwrap();
        std::fs::write(
            at.join("indice.json"),
            br#"[{"id":"../segreto"},{"id":"buono"},{"id":"buono"},{"id":"manca"}]"#,
        )
        .unwrap();
        let mine = Collection::open(at);
        assert_eq!(mine.entries.len(), 1);
        assert_eq!(mine.entries[0].id, "buono");
        assert!(safe_name("a1B2-c3_d4"));
        for bad in ["", "..", "a/b", "a\\b", "a.png", "è", &"x".repeat(97)] {
            assert!(!safe_name(bad), "{bad}");
        }
    }

    #[test]
    fn old_received_stickers_go() {
        let dir = tempfile::tempdir().unwrap();
        for (i, name) in ["a.png", "b.png", "c.png", "note.txt"].iter().enumerate() {
            let path = dir.path().join(name);
            std::fs::write(&path, b"x").unwrap();
            let when = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1000 + i as u64);
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(when)
                .unwrap();
        }
        tidy(dir.path(), 2);
        let mut left: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|f| f.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["b.png", "c.png", "note.txt"]);
    }

    #[test]
    fn keys_are_hinted_and_errors_are_sentences() {
        assert_eq!(key_hint(""), "");
        assert_eq!(key_hint("  chiave-di-esempio_1a2B "), "…1a2B");
        assert_eq!(key_hint("corta"), "…");
        assert_eq!(
            sentence(&Error::Model {
                id: "gemini-x".into(),
                message: String::new()
            }),
            "Il modello «gemini-x» non è disponibile per questa chiave: scegline un altro."
        );
        assert_eq!(sentence(&"già finita."), "Già finita.");
        assert_eq!(Stickers::model(""), trillo_stickers::DEFAULT_MODEL);
        assert_eq!(Stickers::model("altro"), "altro");
        assert_eq!(label("  un gatto  "), "un gatto");
        assert_eq!(label(&"è".repeat(1000)).chars().count(), MAX_LABEL);
        assert_eq!(subject(&"è".repeat(1000)).chars().count(), MAX_SUBJECT);
    }

    #[test]
    fn a_stand_in_for_google_is_on_this_computer() {
        for local in [
            "http://127.0.0.1:8791/v1beta",
            "http://localhost:8791",
            "http://[::1]:9000/v1beta",
        ] {
            assert!(stand_in(local), "{local}");
        }
        for elsewhere in [
            "",
            "https://example.com/v1beta",
            "http://127.0.0.1.example.com:80/v1beta",
            "http://127.0.0.1:80@example.com/v1beta",
            "http://localhost:@example.com/",
            "http://127.0.0.1:/v1beta",
            "http://192.168.1.10:8791/v1beta",
        ] {
            assert!(!stand_in(elsewhere), "{elsewhere}");
        }
    }
}
