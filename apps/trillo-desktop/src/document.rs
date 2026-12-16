//! Documents read over the window, without saving them: a PDF page by
//! page, or a text file (see the `trillo-docs` crate for what is read and
//! how).
//!
//! The file is downloaded and decrypted by the engine and stays in memory.
//! A PDF is opened on a thread of its own, which draws one page at a time,
//! at the very size it is shown at: only the pages on screen and those
//! around them are drawn, and the ones far off are let go, so a long
//! document weighs no more than a short one.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use slint::{ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use trillo_core::content::FileRef;
use trillo_docs::{Kind, Words};

use crate::{Doc, DocCell, DocMark, DocPage, MainWindow};

/// The widest a page is shown at the window's width, in logical pixels.
const FIT_MAX: f32 = 860.0;
/// Space left and right of the pages (as `padding-left` in document.slint).
const SIDES: f32 = 64.0;
/// Above the first page and between pages (`padding-top`, `spacing`).
const TOP: f32 = 8.0;
const GAP: f32 = 16.0;
/// Zoom steps, as a share of the window's width.
const ZOOMS: [f32; 7] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0];
const FIT: usize = 2;
/// Lines of text in each piece the window lays out.
const LINES_PER_PIECE: usize = 60;
/// The table's rows, header and side space (as in document.slint).
const HEADER_TALL: f32 = 40.0;
const ROW_TALL: f32 = 34.0;
const TABLE_SIDE: f32 = 10.0;
/// How close to the top or bottom edge a drag scrolls the pages.
const EDGE: f32 = 32.0;

type Pixels = SharedPixelBuffer<Rgba8Pixel>;

enum Job {
    Open {
        generation: u64,
        bytes: Vec<u8>,
    },
    Draw {
        generation: u64,
        page: usize,
        width: u32,
    },
    /// The text of a page, to select it.
    Words {
        generation: u64,
        page: usize,
    },
}

/// What the document thread has ready.
pub enum Ready {
    Opened {
        generation: u64,
        sizes: Result<Vec<(f32, f32)>, String>,
    },
    Page {
        generation: u64,
        page: usize,
        width: u32,
        pixels: Option<Pixels>,
    },
    Words {
        generation: u64,
        page: usize,
        words: Words,
    },
}

/// The pages wanted now, as (page, width in pixels); the thread skips any
/// other it was asked for while the reader scrolled past.
type Wanted = Arc<Mutex<HashMap<usize, u32>>>;

fn work(jobs: Receiver<Job>, current: Arc<AtomicU64>, wanted: Wanted, ready: impl Fn(Ready)) {
    let mut open: Option<(u64, trillo_docs::Document)> = None;
    // Pages whose text was already handed over.
    let mut read: HashSet<usize> = HashSet::new();
    for job in jobs {
        match job {
            Job::Open { generation, bytes } => {
                open = None;
                read.clear();
                if generation != current.load(Ordering::Relaxed) {
                    continue;
                }
                match trillo_docs::Document::open(bytes) {
                    Ok(doc) => {
                        let sizes = doc.sizes();
                        open = Some((generation, doc));
                        ready(Ready::Opened {
                            generation,
                            sizes: Ok(sizes),
                        });
                    }
                    Err(e) => ready(Ready::Opened {
                        generation,
                        sizes: Err(e.to_string()),
                    }),
                }
            }
            Job::Draw {
                generation,
                page,
                width,
            } => {
                let Some((at, doc)) = &open else { continue };
                let still_wanted = wanted
                    .lock()
                    .map(|w| w.get(&page) == Some(&width))
                    .unwrap_or(false);
                if *at != generation
                    || generation != current.load(Ordering::Relaxed)
                    || !still_wanted
                {
                    continue;
                }
                let pixels = doc
                    .draw(page, width)
                    .map(|p| Pixels::clone_from_slice(&p.rgba, p.width, p.height));
                ready(Ready::Page {
                    generation,
                    page,
                    width,
                    pixels,
                });
                // A drawn page can be selected: its text comes along (it
                // takes a millisecond or two).
                if read.insert(page) {
                    let words = doc.words(page).unwrap_or_default();
                    ready(Ready::Words {
                        generation,
                        page,
                        words,
                    });
                }
            }
            Job::Words { generation, page } => {
                let Some((at, doc)) = &open else { continue };
                if *at != generation || generation != current.load(Ordering::Relaxed) {
                    continue;
                }
                if read.insert(page) {
                    let words = doc.words(page).unwrap_or_default();
                    ready(Ready::Words {
                        generation,
                        page,
                        words,
                    });
                }
            }
        }
    }
}

pub struct Documents {
    window: slint::Weak<MainWindow>,
    jobs: Sender<Job>,
    /// Bumped at every open and close: whatever comes back for an older
    /// one is dropped.
    current: Arc<AtomicU64>,
    wanted: Wanted,
    /// The file on screen, and its kind.
    file: Option<(FileRef, Kind)>,
    /// Its bytes, while they are being opened (kept to open it again).
    bytes: Option<(String, Arc<[u8]>)>,
    /// Page sizes in points.
    sizes: Vec<(f32, f32)>,
    /// Each page's top and height as shown, in logical pixels.
    tops: Vec<(f32, f32)>,
    /// The width the pages are shown at when they fit the window.
    fit: f32,
    zoom: usize,
    /// The width in pixels each page holds a picture at.
    drawn: HashMap<usize, u32>,
    /// What is on screen: from, and how tall.
    view: (f32, f32),
    pages: Rc<VecModel<DocPage>>,
    /// The text of the pages read so far.
    words: HashMap<usize, Words>,
    /// The text file or the table on screen, to copy it.
    text: String,
    table: Option<trillo_docs::Table>,
    /// Where the mouse was pressed, and what is selected.
    pressed: Option<Spot>,
    selected: Selected,
    /// Pages that show a selection now.
    marked: HashSet<usize>,
}

/// A place in the document: a character of a PDF page, or a table cell
/// (row -1 is the header).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Spot {
    Character(usize, usize),
    Cell(i64, usize),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Selected {
    Nothing,
    /// From one spot to another, either order.
    Range(Spot, Spot),
    /// Everything (Ctrl+A).
    All,
}

impl Documents {
    /// `ready` is called on the document thread.
    pub fn new(window: &MainWindow, ready: impl Fn(Ready) + Send + 'static) -> Self {
        let (jobs, rx) = mpsc::channel();
        let current = Arc::new(AtomicU64::new(0));
        let wanted: Wanted = Arc::default();
        {
            let current = current.clone();
            let wanted = wanted.clone();
            std::thread::Builder::new()
                .name("trillo-documenti".into())
                .spawn(move || {
                    // Copies handed to other programs last time are not
                    // kept around decrypted.
                    crate::opener::tidy();
                    work(rx, current, wanted, ready)
                })
                .expect("the document thread starts");
        }
        let pages = Rc::new(VecModel::<DocPage>::default());
        window
            .global::<Doc>()
            .set_pages(ModelRc::from(pages.clone()));
        Self {
            window: window.as_weak(),
            jobs,
            current,
            wanted,
            file: None,
            bytes: None,
            sizes: vec![],
            tops: vec![],
            fit: FIT_MAX,
            zoom: FIT,
            drawn: HashMap::new(),
            view: (0.0, 800.0),
            pages,
            words: HashMap::new(),
            text: String::new(),
            table: None,
            pressed: None,
            selected: Selected::Nothing,
            marked: HashSet::new(),
        }
    }

    fn generation(&self) -> u64 {
        self.current.load(Ordering::Relaxed)
    }

    /// Opens `file` over the window. True when it must be downloaded.
    pub fn view(&mut self, file: &FileRef, kind: Kind) -> bool {
        let Some(w) = self.window.upgrade() else {
            return false;
        };
        self.reset();
        let d = w.global::<Doc>();
        d.set_kind(if kind == Kind::Pdf { 0 } else { 1 });
        d.set_title(file.name.as_str().into());
        d.set_info(crate::chat::human_size(file.size).into());
        d.set_note("Apertura…".into());
        d.set_text_font(text_font(&file.name).into());
        d.set_open(true);
        self.file = Some((file.clone(), kind));
        match self.bytes.clone() {
            Some((blob, bytes)) if blob == file.blob => {
                self.opened_bytes(bytes);
                false
            }
            _ => true,
        }
    }

    /// The file on screen, to save it.
    pub fn file(&self) -> Option<FileRef> {
        self.file.as_ref().map(|(f, _)| f.clone())
    }

    /// A download ended, with the file or without.
    pub fn downloaded(&mut self, blob: &str, bytes: Option<Vec<u8>>) {
        if self.file.as_ref().is_none_or(|(f, _)| f.blob != blob) {
            return;
        }
        match bytes {
            Some(bytes) => {
                let bytes: Arc<[u8]> = bytes.into();
                self.bytes = Some((blob.to_string(), bytes.clone()));
                self.opened_bytes(bytes);
            }
            None => self.note("Documento non scaricato: controlla la connessione e riprova."),
        }
    }

    fn opened_bytes(&mut self, bytes: Arc<[u8]>) {
        let Some((file, kind)) = self.file.clone() else {
            return;
        };
        match kind {
            Kind::Pdf => {
                let _ = self.jobs.send(Job::Open {
                    generation: self.generation(),
                    bytes: bytes.to_vec(),
                });
            }
            _ => self.show_text(&file, &bytes),
        }
    }

    fn show_text(&mut self, file: &FileRef, bytes: &[u8]) {
        let Some(w) = self.window.upgrade() else {
            return;
        };
        let (text, cut) = trillo_docs::text(bytes);
        if let Some(table) = trillo_docs::table(&file.name, &file.mime, &text) {
            return self.show_table(file, table, cut);
        }
        self.text = text.clone();
        let lines: Vec<&str> = text.split('\n').collect();
        let mut pieces: Vec<slint::SharedString> = lines
            .chunks(LINES_PER_PIECE)
            .map(|c| c.join("\n").into())
            .collect();
        if cut {
            pieces.push("\n…\n\nMostro solo l'inizio: salva il file per leggerlo tutto.".into());
        }
        let d = w.global::<Doc>();
        // A last line end starts no new line.
        let count = lines.len() - usize::from(text.ends_with('\n')) - usize::from(text.is_empty());
        d.set_info(
            format!(
                "{} · {} · {}",
                ending_label(&file.name, "Testo"),
                plural(count, "riga", "righe"),
                crate::chat::human_size(file.size)
            )
            .into(),
        );
        d.set_note(if text.trim().is_empty() {
            "Il file è vuoto.".into()
        } else {
            "".into()
        });
        d.set_text(ModelRc::new(VecModel::from(pieces)));
    }

    fn show_table(&mut self, file: &FileRef, table: trillo_docs::Table, cut: bool) {
        let Some(w) = self.window.upgrade() else {
            return;
        };
        let d = w.global::<Doc>();
        let cells = |row: &[String]| -> ModelRc<DocCell> {
            ModelRc::new(VecModel::from(
                row.iter()
                    .zip(&table.numeric)
                    .map(|(text, &right)| DocCell {
                        // One line per cell: the rest shows when saved.
                        text: text.lines().next().unwrap_or("").into(),
                        right,
                    })
                    .collect::<Vec<_>>(),
            ))
        };
        let widths = column_widths(&table);
        let total: f32 = widths.iter().sum::<f32>() + 20.0;
        d.set_info(
            format!(
                "{} · {} · {} · {}",
                ending_label(&file.name, "CSV"),
                plural(table.rows.len(), "riga", "righe"),
                plural(table.header.len(), "colonna", "colonne"),
                crate::chat::human_size(file.size)
            )
            .into(),
        );
        d.set_header(cells(&table.header));
        d.set_rows(ModelRc::new(VecModel::from(
            table.rows.iter().map(|r| cells(r)).collect::<Vec<_>>(),
        )));
        d.set_widths(ModelRc::new(VecModel::from(widths)));
        d.set_table_width(total);
        d.set_table_note(if table.cut || cut {
            format!(
                "Mostro le prime {} righe: salva il file per vederlo tutto.",
                plural(table.rows.len(), "", "").trim()
            )
            .into()
        } else {
            "".into()
        });
        d.set_kind(2);
        d.set_note("".into());
        self.table = Some(table);
    }

    /// The document thread has something ready.
    pub fn ready(&mut self, ready: Ready) {
        match ready {
            Ready::Opened { generation, sizes } => {
                if generation != self.generation() {
                    return;
                }
                match sizes {
                    Ok(sizes) => {
                        self.sizes = sizes;
                        if let (Some(w), Some((file, _))) = (self.window.upgrade(), &self.file) {
                            let d = w.global::<Doc>();
                            d.set_info(
                                format!(
                                    "PDF · {} · {}",
                                    plural(self.sizes.len(), "pagina", "pagine"),
                                    crate::chat::human_size(file.size)
                                )
                                .into(),
                            );
                            d.set_note("".into());
                        }
                        self.layout(None);
                    }
                    Err(why) => self.note(&why),
                }
            }
            Ready::Page {
                generation,
                page,
                width,
                pixels,
            } => {
                if generation != self.generation() || self.wanted_width(page) != Some(width) {
                    return;
                }
                if let Ok(mut w) = self.wanted.lock() {
                    w.remove(&page);
                }
                let Some(pixels) = pixels else { return };
                if let Some(mut row) = self.pages.row_data(page) {
                    row.picture = Image::from_rgba8(pixels);
                    self.pages.set_row_data(page, row);
                    self.drawn.insert(page, width);
                }
            }
            Ready::Words {
                generation,
                page,
                words,
            } => {
                if generation != self.generation() {
                    return;
                }
                self.words.insert(page, words);
                // A selection reaching this page shows on it now.
                if self.selected != Selected::Nothing {
                    self.mark();
                }
            }
        }
    }

    fn wanted_width(&self, page: usize) -> Option<u32> {
        self.wanted.lock().ok()?.get(&page).copied()
    }

    fn note(&self, text: &str) {
        if let Some(w) = self.window.upgrade() {
            w.global::<Doc>().set_note(text.into());
        }
    }

    /// The space for the pages is now `width` wide.
    pub fn resized(&mut self, width: f32) {
        let fit = (width - SIDES).clamp(200.0, FIT_MAX);
        if (fit - self.fit).abs() < 1.0 {
            return;
        }
        self.fit = fit;
        if !self.sizes.is_empty() {
            self.layout(None);
        }
    }

    /// -1 smaller, 1 larger, 0 back to the window's width.
    pub fn zoom(&mut self, step: i32) {
        let zoom = match step {
            0 => FIT,
            s if s < 0 => self.zoom.saturating_sub(1),
            _ => (self.zoom + 1).min(ZOOMS.len() - 1),
        };
        if zoom == self.zoom || self.sizes.is_empty() {
            return;
        }
        // The same spot stays at the top of the screen.
        let total = self.tops.last().map_or(1.0, |(t, h)| t + h).max(1.0);
        let at = self.view.0 / total;
        self.zoom = zoom;
        self.layout(Some(at));
    }

    /// Sizes every page for the current width and zoom; `keep` is the share
    /// of the document to bring back to the top of the screen.
    fn layout(&mut self, keep: Option<f32>) {
        let Some(w) = self.window.upgrade() else {
            return;
        };
        let width = self.fit * ZOOMS[self.zoom];
        let mut top = TOP;
        self.tops = self
            .sizes
            .iter()
            .map(|&(pw, ph)| {
                let h = (width * ph / pw).round();
                let at = (top, h);
                top += h + GAP;
                at
            })
            .collect();
        let rows: Vec<DocPage> = self
            .tops
            .iter()
            .enumerate()
            .map(|(i, &(_, h))| DocPage {
                // The old picture stands in, stretched, until the new one.
                picture: self
                    .pages
                    .row_data(i)
                    .map(|r| r.picture)
                    .unwrap_or_default(),
                width,
                height: h,
                marks: self.pages.row_data(i).map(|r| r.marks).unwrap_or_default(),
            })
            .collect();
        if self.pages.row_count() == rows.len() {
            for (i, row) in rows.into_iter().enumerate() {
                self.pages.set_row_data(i, row);
            }
        } else {
            self.pages.set_vec(rows);
        }
        let d = w.global::<Doc>();
        d.set_widest(width);
        d.set_zoom_label(format!("{}%", (ZOOMS[self.zoom] * 100.0).round()).into());
        d.set_can_zoom_in(self.zoom + 1 < ZOOMS.len());
        d.set_can_zoom_out(self.zoom > 0);
        if let Some(share) = keep {
            let total = self.tops.last().map_or(0.0, |(t, h)| t + h);
            self.view.0 = share * total;
            d.set_viewport_y(-self.view.0);
        }
        self.draw_visible();
    }

    /// The reader scrolled: `top` from the start, `height` on screen.
    pub fn scrolled(&mut self, top: f32, height: f32) {
        self.view = (top.max(0.0), height.max(1.0));
        self.draw_visible();
    }

    /// Asks for the pages on screen and next to it, and lets the far ones go.
    fn draw_visible(&mut self) {
        let Some(w) = self.window.upgrade() else {
            return;
        };
        if self.tops.is_empty() {
            return;
        }
        let (top, height) = self.view;
        let scale = w.window().scale_factor().clamp(1.0, 4.0);
        let pixels = (self.fit * ZOOMS[self.zoom] * scale).round() as u32;
        // Drawn ahead: one screen above and two below.
        let near = |&(t, h): &(f32, f32)| t + h >= top - height && t <= top + 3.0 * height;
        // Kept: a little further.
        let kept = |&(t, h): &(f32, f32)| t + h >= top - 3.0 * height && t <= top + 5.0 * height;
        // The page that fills most of the screen gives "Pagina 3 di 12".
        let current = most_visible(&self.tops, top, height);
        w.global::<Doc>()
            .set_where(format!("Pagina {} di {}", current + 1, self.tops.len()).into());
        // The middle page first, then outwards.
        let mut order: Vec<usize> = (0..self.tops.len())
            .filter(|&i| near(&self.tops[i]))
            .collect();
        order.sort_by_key(|&i| i.abs_diff(current));
        let generation = self.generation();
        if let Ok(mut wanted) = self.wanted.lock() {
            wanted.retain(|page, _| near(&self.tops[*page]));
            for page in order {
                let fresh = self
                    .drawn
                    .get(&page)
                    .is_some_and(|&d| d.abs_diff(pixels) * 10 < pixels);
                if fresh || wanted.get(&page) == Some(&pixels) {
                    continue;
                }
                wanted.insert(page, pixels);
                let _ = self.jobs.send(Job::Draw {
                    generation,
                    page,
                    width: pixels,
                });
            }
        }
        let far: Vec<usize> = self
            .drawn
            .keys()
            .copied()
            .filter(|&p| !kept(&self.tops[p]))
            .collect();
        for page in far {
            self.drawn.remove(&page);
            if let Some(mut row) = self.pages.row_data(page) {
                row.picture = Image::default();
                self.pages.set_row_data(page, row);
            }
        }
    }

    fn reset(&mut self) {
        self.current.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut w) = self.wanted.lock() {
            w.clear();
        }
        self.file = None;
        self.sizes.clear();
        self.tops.clear();
        self.drawn.clear();
        self.zoom = FIT;
        self.view = (0.0, self.view.1);
        self.pages.set_vec(vec![]);
        self.words.clear();
        self.text.clear();
        self.table = None;
        self.pressed = None;
        self.selected = Selected::Nothing;
        self.marked.clear();
        if let Some(w) = self.window.upgrade() {
            let d = w.global::<Doc>();
            d.set_text(ModelRc::default());
            d.set_header(ModelRc::default());
            d.set_rows(ModelRc::default());
            d.set_table_note("".into());
            d.set_viewport_y(0.0);
            d.set_where("".into());
            d.set_widest(0.0);
            d.set_has_selection(false);
            d.set_table_mark_height(0.0);
        }
    }

    // ---- selecting and copying ------------------------------------------

    /// The character of page `page` at `x`, `y` (logical pixels from the
    /// page's corner; past its edges while dragging). A drag may run onto
    /// the pages above and below.
    fn character_at(&self, page: usize, x: f32, y: f32) -> Option<Spot> {
        let &(top, _) = self.tops.get(page)?;
        let at = top + y;
        // The page under that height, or the nearest.
        let p = self
            .tops
            .iter()
            .position(|&(t, h)| at < t + h + GAP / 2.0)
            .unwrap_or(self.tops.len() - 1);
        let (t, h) = self.tops[p];
        let width = self.fit * ZOOMS[self.zoom];
        let index = self.words.get(&p)?.at(x / width, (at - t) / h)?;
        Some(Spot::Character(p, index))
    }

    /// The mouse went down on page `page`.
    pub fn page_pressed(&mut self, page: usize, x: f32, y: f32) {
        self.pressed = self.character_at(page, x, y);
        self.select(Selected::Nothing);
    }

    /// The mouse moved with its button down, from page `page`.
    pub fn page_dragged(&mut self, page: usize, x: f32, y: f32) {
        let Some(from) = self.pressed else { return };
        if let Some(to) = self.character_at(page, x, y) {
            self.select(if to == from {
                Selected::Nothing
            } else {
                Selected::Range(from, to)
            });
        }
        // Near the top or bottom of the screen, the pages scroll along.
        let Some(&(top, _)) = self.tops.get(page) else {
            return;
        };
        let at = top + y;
        let (view, height) = self.view;
        let total = self.tops.last().map_or(0.0, |(t, h)| t + h + 88.0);
        let step = if at < view + EDGE {
            -(view.min(EDGE))
        } else if at > view + height - EDGE {
            (total - height - view).clamp(0.0, EDGE)
        } else {
            0.0
        };
        if step != 0.0
            && let Some(w) = self.window.upgrade()
        {
            w.global::<Doc>().set_viewport_y(-(view + step));
        }
    }

    /// A double click on page `page`: its word.
    pub fn page_double_clicked(&mut self, page: usize, x: f32, y: f32) {
        let Some(Spot::Character(p, i)) = self.character_at(page, x, y) else {
            return;
        };
        if let Some((a, b)) = self.words.get(&p).and_then(|w| w.word(i)) {
            self.select(Selected::Range(
                Spot::Character(p, a),
                Spot::Character(p, b),
            ));
        }
    }

    /// The cell at `x`, `y` in the table (row -1 is the header).
    fn cell_at(&self, x: f32, y: f32) -> Option<Spot> {
        let table = self.table.as_ref()?;
        let row = if y < HEADER_TALL {
            -1
        } else {
            (((y - HEADER_TALL) / ROW_TALL).floor() as i64).clamp(0, table.rows.len() as i64 - 1)
        };
        let widths = column_widths(table);
        let mut left = TABLE_SIDE;
        let mut column = widths.len().saturating_sub(1);
        for (c, w) in widths.iter().enumerate() {
            if x < left + w {
                column = c;
                break;
            }
            left += w;
        }
        Some(Spot::Cell(row, column))
    }

    pub fn table_pressed(&mut self, x: f32, y: f32) {
        self.pressed = self.cell_at(x, y);
        self.select(match self.pressed {
            Some(cell) => Selected::Range(cell, cell),
            None => Selected::Nothing,
        });
    }

    pub fn table_dragged(&mut self, x: f32, y: f32) {
        if let (Some(from), Some(to)) = (self.pressed, self.cell_at(x, y)) {
            self.select(Selected::Range(from, to));
        }
    }

    /// Ctrl+A: the whole document (a PDF's pages are read for it).
    pub fn select_all(&mut self) {
        if self.sizes.is_empty() && self.table.is_none() {
            return;
        }
        let generation = self.generation();
        for page in (0..self.sizes.len()).filter(|p| !self.words.contains_key(p)) {
            let _ = self.jobs.send(Job::Words { generation, page });
        }
        self.select(Selected::All);
    }

    fn select(&mut self, selected: Selected) {
        self.selected = selected;
        self.mark();
    }

    /// Shows the selection: strips on the pages, a frame on the table.
    fn mark(&mut self) {
        let Some(w) = self.window.upgrade() else {
            return;
        };
        let d = w.global::<Doc>();
        d.set_has_selection(self.selected != Selected::Nothing);
        if let Some(table) = &self.table {
            let range = match self.selected {
                Selected::All => Some((
                    (-1, 0),
                    (table.rows.len() as i64 - 1, table.header.len() - 1),
                )),
                Selected::Range(Spot::Cell(r1, c1), Spot::Cell(r2, c2)) => {
                    Some(((r1.min(r2), c1.min(c2)), (r1.max(r2), c1.max(c2))))
                }
                _ => None,
            };
            let Some(((r0, c0), (r1, c1))) = range else {
                d.set_table_mark_height(0.0);
                return;
            };
            let widths = column_widths(table);
            let row_top = |r: i64| {
                if r < 0 {
                    0.0
                } else {
                    HEADER_TALL + r as f32 * ROW_TALL
                }
            };
            let row_bottom = |r: i64| {
                if r < 0 {
                    HEADER_TALL
                } else {
                    HEADER_TALL + (r + 1) as f32 * ROW_TALL
                }
            };
            d.set_table_mark_x(TABLE_SIDE + widths[..c0].iter().sum::<f32>());
            d.set_table_mark_width(widths[c0..=c1].iter().sum());
            d.set_table_mark_y(row_top(r0));
            d.set_table_mark_height(row_bottom(r1) - row_top(r0));
            return;
        }
        let ranges = self.page_ranges();
        let now: HashSet<usize> = ranges.keys().copied().collect();
        for page in self.marked.union(&now).copied().collect::<Vec<_>>() {
            let Some(mut row) = self.pages.row_data(page) else {
                continue;
            };
            let marks: Vec<DocMark> = match (ranges.get(&page), self.words.get(&page)) {
                (Some(&(a, b)), Some(words)) => words
                    .strips(a, b)
                    .into_iter()
                    .map(|s| DocMark {
                        x: s.left,
                        y: s.top,
                        w: s.right - s.left,
                        h: s.bottom - s.top,
                    })
                    .collect(),
                _ => vec![],
            };
            row.marks = ModelRc::new(VecModel::from(marks));
            self.pages.set_row_data(page, row);
        }
        self.marked = now;
    }

    /// For each PDF page with selected text (and its text read), the
    /// first and last character selected.
    fn page_ranges(&self) -> HashMap<usize, (usize, usize)> {
        let mut out = HashMap::new();
        let (from, to) = match self.selected {
            Selected::Nothing => return out,
            Selected::All => ((0, 0), (usize::MAX, usize::MAX)),
            Selected::Range(Spot::Character(p1, i1), Spot::Character(p2, i2)) => {
                let (a, b) = ((p1, i1), (p2, i2));
                (a.min(b), a.max(b))
            }
            Selected::Range(..) => return out,
        };
        for (&page, words) in &self.words {
            if page < from.0 || page > to.0 || words.is_empty() {
                continue;
            }
            let last = words.characters.len() - 1;
            let a = if page == from.0 { from.1.min(last) } else { 0 };
            let b = if page == to.0 { to.1.min(last) } else { last };
            out.insert(page, (a, b));
        }
        out
    }

    /// The text to copy: what is selected, or everything when nothing is.
    pub fn copy(&mut self) -> Copied {
        if let Some(table) = &self.table {
            let (r0, c0, r1, c1) = match self.selected {
                Selected::Range(Spot::Cell(r1, c1), Spot::Cell(r2, c2)) => {
                    (r1.min(r2), c1.min(c2), r1.max(r2), c1.max(c2))
                }
                _ => (-1, 0, table.rows.len() as i64 - 1, table.header.len() - 1),
            };
            let row = |r: i64| -> Vec<&str> {
                let cells = if r < 0 {
                    &table.header
                } else {
                    &table.rows[r as usize]
                };
                cells[c0..=c1].iter().map(|c| c.as_str()).collect()
            };
            return Copied::Text(trillo_docs::tsv((r0..=r1).map(row)));
        }
        if self.sizes.is_empty() {
            return match self.text.trim().is_empty() {
                true => Copied::Nothing,
                false => Copied::Text(self.text.clone()),
            };
        }
        if self.selected == Selected::Nothing {
            self.select_all();
        }
        if self.selected == Selected::All && self.words.len() < self.sizes.len() {
            return Copied::NotYet;
        }
        let ranges = self.page_ranges();
        let mut pages: Vec<_> = ranges.into_iter().collect();
        pages.sort();
        let text = pages
            .into_iter()
            .map(|(page, (a, b))| self.words[&page].copy(a, b))
            .collect::<Vec<_>>()
            .join("\n\n");
        if text.trim().is_empty() {
            Copied::Nothing
        } else {
            Copied::Text(text)
        }
    }

    /// The viewer closed.
    pub fn closed(&mut self) {
        self.reset();
        if let Some(w) = self.window.upgrade() {
            w.global::<Doc>().set_open(false);
        }
    }
}

/// What Ctrl+C found.
pub enum Copied {
    Text(String),
    /// A PDF with no text: scanned pages, pictures only.
    Nothing,
    /// The pages are still being read (Ctrl+A on a long PDF).
    NotYet,
}

/// The page with the most of itself on screen (the first, on a tie).
fn most_visible(tops: &[(f32, f32)], top: f32, height: f32) -> usize {
    let mut best = (0, 0.0);
    for (i, &(t, h)) in tops.iter().enumerate() {
        let shown = (t + h).min(top + height) - t.max(top);
        if shown > best.1 + 0.5 {
            best = (i, shown);
        }
    }
    best.0
}

/// Each column as wide as its longest cell (in a rough measure of the
/// font), between a narrow and a wide limit; the rest is cut with "…".
fn column_widths(table: &trillo_docs::Table) -> Vec<f32> {
    (0..table.header.len())
        .map(|c| {
            let longest = std::iter::once(&table.header[c])
                .chain(table.rows.iter().map(|r| &r[c]))
                .map(|t| t.lines().next().unwrap_or("").chars().count())
                .max()
                .unwrap_or(0);
            (longest as f32 * 7.6 + 16.0).clamp(64.0, 320.0)
        })
        .collect()
}

/// Code and tables read better in a font with even letters; prose does not.
fn text_font(name: &str) -> &'static str {
    let ending = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    if matches!(
        ending.as_deref(),
        Some("txt" | "text" | "md" | "markdown") | None
    ) {
        return "";
    }
    if cfg!(windows) {
        "Consolas"
    } else if cfg!(target_os = "macos") {
        "Menlo"
    } else {
        "DejaVu Sans Mono"
    }
}

/// "CSV", or `otherwise` for plain text.
fn ending_label(name: &str, otherwise: &str) -> String {
    match name.rsplit_once('.').map(|(_, e)| e.to_ascii_uppercase()) {
        Some(e) if e != "TXT" && e != "TEXT" && e.len() <= 8 => e,
        _ => otherwise.to_string(),
    }
}

/// "1 pagina", "12 pagine", "1.240 righe".
fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        return format!("1 {one}");
    }
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    format!("{out} {many}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_in_italian() {
        assert_eq!(plural(1, "pagina", "pagine"), "1 pagina");
        assert_eq!(plural(12, "pagina", "pagine"), "12 pagine");
        assert_eq!(plural(1240, "riga", "righe"), "1.240 righe");
        assert_eq!(plural(0, "riga", "righe"), "0 righe");
    }

    #[test]
    fn the_page_on_screen_is_the_one_shown_most() {
        let pages = [(8.0, 1000.0), (1024.0, 1000.0), (2040.0, 1000.0)];
        assert_eq!(most_visible(&pages, 0.0, 800.0), 0);
        assert_eq!(most_visible(&pages, 700.0, 800.0), 1);
        assert_eq!(most_visible(&pages, 2000.0, 800.0), 2);
        // Two short pages, both whole on screen: the first.
        assert_eq!(most_visible(&[(8.0, 100.0), (124.0, 100.0)], 0.0, 800.0), 0);
    }

    #[test]
    fn labels_and_fonts_follow_the_ending() {
        assert_eq!(ending_label("dati.csv", "Testo"), "CSV");
        assert_eq!(ending_label("note.txt", "Testo"), "Testo");
        assert_eq!(text_font("note.txt"), "");
        assert_eq!(text_font("README"), "");
        assert_ne!(text_font("main.rs"), "");
    }
}
