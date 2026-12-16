//! Documents read inside Trillo, without saving them anywhere.
//!
//! A file someone sent opens in a preview when it is a PDF or plain text
//! (notes, CSV tables, code, logs...). The same rules serve the desktop and
//! the phone: the desktop links this crate, the phone loads it as a small
//! WebAssembly file of its own, only when a PDF is opened (see [`web`]).
//!
//! PDF pages are drawn by hayro, a PDF renderer written in Rust without
//! unsafe code: a file from a colleague is parsed by nothing else. Pages
//! are drawn one at a time, at the width they are shown at, so a document
//! of hundreds of pages takes no more memory than the few on screen.

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::{LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};

#[cfg(target_arch = "wasm32")]
pub mod web;
pub mod words;

pub use words::{Character, Gap, Strip, Words};

/// What a file is shown as when it is opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Pdf,
    Text,
    /// Saved, not shown.
    Other,
}

/// Endings of the files read as plain text, whatever type they were sent
/// with (as `TEXT_ENDINGS` in web/src/docs/kind.ts). HTML and SVG are among
/// them on purpose: shown as text, never run.
const TEXT_ENDINGS: &[&str] = &[
    "txt",
    "text",
    "md",
    "markdown",
    "csv",
    "tsv",
    "log",
    "json",
    "xml",
    "yaml",
    "yml",
    "toml",
    "ini",
    "cfg",
    "conf",
    "env",
    "properties",
    "sql",
    "html",
    "htm",
    "css",
    "svg",
    "js",
    "mjs",
    "ts",
    "tsx",
    "jsx",
    "rs",
    "py",
    "java",
    "kt",
    "c",
    "h",
    "cpp",
    "hpp",
    "cs",
    "go",
    "rb",
    "php",
    "sh",
    "bat",
    "ps1",
    "swift",
    "dart",
    "lua",
    "r",
    "tex",
    "srt",
    "vtt",
    "diff",
    "patch",
];

/// What a file is shown as, by its type and the end of its name.
pub fn kind(name: &str, mime: &str) -> Kind {
    let ending = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    let mime = mime.to_ascii_lowercase();
    if mime == "application/pdf" || ending == "pdf" {
        Kind::Pdf
    } else if mime.starts_with("text/") || TEXT_ENDINGS.contains(&ending.as_str()) {
        Kind::Text
    } else {
        Kind::Other
    }
}

// ---- text ------------------------------------------------------------------

/// The most text shown; a longer file says so at the end.
pub const MAX_TEXT: usize = 512 * 1024;

/// Reads a text file: UTF-8, UTF-16 with its mark, or else the Windows
/// Western encoding that older Italian files are often written in. True
/// when the text was cut at [`MAX_TEXT`].
pub fn text(bytes: &[u8]) -> (String, bool) {
    let mut text = if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(rest).into_owned()
    } else if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        utf16(rest, u16::from_le_bytes)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        utf16(rest, u16::from_be_bytes)
    } else {
        match std::str::from_utf8(bytes) {
            Ok(text) => text.to_string(),
            // Cut in the middle of a character, by a sender or by us.
            Err(e) if e.error_len().is_none() => String::from_utf8_lossy(bytes).into_owned(),
            Err(_) => bytes.iter().map(|&b| windows_1252(b)).collect(),
        }
    };
    // Windows line ends, and the odd lone CR of old Mac files.
    text = text.replace("\r\n", "\n").replace('\r', "\n");
    if text.len() <= MAX_TEXT {
        return (text, false);
    }
    let mut end = MAX_TEXT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    (text, true)
}

fn utf16(bytes: &[u8], word: fn([u8; 2]) -> u16) -> String {
    let words = bytes.as_chunks::<2>().0.iter().map(|&p| word(p));
    char::decode_utf16(words)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

fn windows_1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž',
        '\u{8F}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}',
        'ž', 'Ÿ',
    ];
    match b {
        0x80..=0x9F => HIGH[(b - 0x80) as usize],
        _ => b as char,
    }
}

// ---- tables ----------------------------------------------------------------

/// The most rows and columns a table shows; a larger one says so.
pub const MAX_ROWS: usize = 1000;
pub const MAX_COLUMNS: usize = 60;

/// A CSV file read as a table: its first row is the header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub header: Vec<String>,
    /// Every row as long as the header (short ones are filled with "").
    pub rows: Vec<Vec<String>>,
    /// Columns whose cells are all numbers, amounts or dates: aligned right.
    pub numeric: Vec<bool>,
    /// Rows left out past [`MAX_ROWS`] (or columns past [`MAX_COLUMNS`]).
    pub cut: bool,
}

/// Reads a CSV or TSV file as a table, as spreadsheets write it: `;` (the
/// Italian Excel's), `,` or a tab between cells, picked by the first line;
/// quotes around cells holding them, `""` for a quote. `None` when it is
/// not one (another kind of file, or a single column): it shows as text.
pub fn table(name: &str, mime: &str, text: &str) -> Option<Table> {
    let ending = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    let mime = mime.to_ascii_lowercase();
    let tsv = ending == "tsv" || mime == "text/tab-separated-values";
    if !tsv && ending != "csv" && mime != "text/csv" {
        return None;
    }
    let first = text.lines().next().unwrap_or("");
    let separator = if tsv {
        '\t'
    } else {
        // The most frequent; on a tie, the first of these.
        let mut best = (';', 0);
        for c in [';', ',', '\t'] {
            let n = first.matches(c).count();
            if n > best.1 {
                best = (c, n);
            }
        }
        if best.1 == 0 {
            return None;
        }
        best.0
    };
    let mut rows = parse(text, separator);
    while rows
        .last()
        .is_some_and(|r| r.iter().all(|c| c.trim().is_empty()))
    {
        rows.pop();
    }
    if rows.is_empty() {
        return None;
    }
    let mut header = rows.remove(0);
    let columns = rows
        .iter()
        .map(Vec::len)
        .chain([header.len()])
        .max()
        .unwrap_or(0);
    if columns < 2 {
        return None;
    }
    let shown = columns.min(MAX_COLUMNS);
    let cut = rows.len() > MAX_ROWS || columns > MAX_COLUMNS;
    rows.truncate(MAX_ROWS);
    header.resize(shown, String::new());
    for row in &mut rows {
        row.resize(shown, String::new());
    }
    let numeric = (0..shown)
        .map(|c| {
            let mut cells = rows
                .iter()
                .map(|r| r[c].trim())
                .filter(|v| !v.is_empty())
                .peekable();
            cells.peek().is_some() && cells.all(looks_numeric)
        })
        .collect();
    Some(Table {
        header,
        rows,
        numeric,
        cut,
    })
}

fn parse(text: &str, separator: char) -> Vec<Vec<String>> {
    let mut rows = vec![];
    let mut row = vec![];
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    cell.push('"');
                    chars.next();
                }
                '"' => quoted = false,
                _ => cell.push(c),
            }
        } else if c == '"' && cell.trim().is_empty() {
            cell.clear();
            quoted = true;
        } else if c == separator {
            row.push(std::mem::take(&mut cell));
        } else if c == '\n' {
            row.push(std::mem::take(&mut cell));
            rows.push(std::mem::take(&mut row));
            if rows.len() > MAX_ROWS + 1 {
                // The rest is counted as cut, not read.
                rows.push(vec![]);
                return rows;
            }
        } else {
            cell.push(c);
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

/// "1.234,50", "-12", "€ 2.600", "45%", "15/12/2026", "2026-12-15".
fn looks_numeric(cell: &str) -> bool {
    let core = cell
        .trim_start_matches(['€', '$', '£', '-', '+', ' '])
        .trim_end_matches(['%', '€', ' ']);
    !core.is_empty()
        && core.chars().next().is_some_and(|c| c.is_ascii_digit())
        && core
            .chars()
            .all(|c| c.is_ascii_digit() || ".,/-: ".contains(c))
}

/// Cells copied from a table, as spreadsheets paste them: a tab between
/// cells, a line per row; a cell holding a tab, a line break or a quote is
/// quoted, its quotes doubled.
pub fn tsv<'a, R, C>(rows: R) -> String
where
    R: IntoIterator<Item = C>,
    C: IntoIterator<Item = &'a str>,
{
    let mut out = String::new();
    for (i, row) in rows.into_iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        for (j, cell) in row.into_iter().enumerate() {
            if j > 0 {
                out.push('\t');
            }
            if cell.contains(['\t', '\n', '"']) {
                out.push('"');
                out.push_str(&cell.replace('"', "\"\""));
                out.push('"');
            } else {
                out.push_str(cell);
            }
        }
    }
    out
}

// ---- PDF -------------------------------------------------------------------

/// The widest and tallest a drawn page may be, in pixels.
pub const MAX_PIXELS_WIDE: u32 = 4096;
pub const MAX_PIXELS_TALL: u32 = 8192;

/// Why a PDF cannot be shown, in words for the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfError {
    Locked,
    Unreadable,
    Empty,
}

impl std::fmt::Display for PdfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            PdfError::Locked => "Questo PDF è protetto da una password: salvalo per aprirlo.",
            PdfError::Unreadable => "Questo PDF non si può leggere qui: salvalo per aprirlo.",
            PdfError::Empty => "Questo PDF non ha pagine.",
        })
    }
}

impl std::error::Error for PdfError {}

/// A drawn page: its size in pixels and its pixels, RGBA, row by row.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// An open PDF.
pub struct Document {
    pdf: Pdf,
    settings: InterpreterSettings,
}

impl Document {
    pub fn open(bytes: Vec<u8>) -> Result<Self, PdfError> {
        let pdf = Pdf::new(bytes).map_err(|e| match e {
            LoadPdfError::Decryption(_) => PdfError::Locked,
            _ => PdfError::Unreadable,
        })?;
        if pdf.pages().is_empty() {
            return Err(PdfError::Empty);
        }
        Ok(Self {
            pdf,
            settings: InterpreterSettings::default(),
        })
    }

    /// Every page's size in points (1/72 of an inch), turned as it is read.
    pub fn sizes(&self) -> Vec<(f32, f32)> {
        self.pdf
            .pages()
            .iter()
            .map(|page| {
                let (w, h) = page.render_dimensions();
                (w.max(1.0), h.max(1.0))
            })
            .collect()
    }

    /// Draws page `index` (from 0) `width` pixels wide, on white.
    pub fn draw(&self, index: usize, width: u32) -> Option<Picture> {
        let pages = self.pdf.pages();
        let page = pages.get(index)?;
        let (w, h) = page.render_dimensions();
        let (w, h) = (w.max(1.0), h.max(1.0));
        let scale = (width.clamp(16, MAX_PIXELS_WIDE) as f32 / w).min(MAX_PIXELS_TALL as f32 / h);
        let pixmap = hayro::render(
            page,
            &RenderCache::new(),
            &self.settings,
            &RenderSettings::default(),
            &PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                bg_color: WHITE,
            },
        );
        // On an opaque white page, premultiplied colours are the colours.
        Some(Picture {
            width: u32::from(pixmap.width()),
            height: u32::from(pixmap.height()),
            rgba: pixmap.data_as_u8_slice().to_vec(),
        })
    }

    /// The text on page `index` (from 0), where it sits, in reading order.
    pub fn words(&self, index: usize) -> Option<Words> {
        let pages = self.pdf.pages();
        Some(words::read(pages.get(index)?, &self.settings))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_follow_the_type_and_the_ending() {
        assert_eq!(kind("Contratto.PDF", ""), Kind::Pdf);
        assert_eq!(kind("x", "application/pdf"), Kind::Pdf);
        assert_eq!(kind("note.txt", "application/octet-stream"), Kind::Text);
        assert_eq!(kind("dati.csv", ""), Kind::Text);
        assert_eq!(kind("senza-fine", "text/plain"), Kind::Text);
        assert_eq!(kind("pagina.html", "text/html"), Kind::Text);
        assert_eq!(kind("foto.jpg", "image/jpeg"), Kind::Other);
        assert_eq!(kind("relazione.docx", ""), Kind::Other);
        assert_eq!(kind("txt", ""), Kind::Other);
    }

    #[test]
    fn text_in_every_usual_encoding() {
        assert_eq!(text("perché\r\nsì".as_bytes()).0, "perché\nsì");
        assert_eq!(text(b"\xEF\xBB\xBFciao").0, "ciao");
        assert_eq!(text(b"\xFF\xFEc\0i\0a\0o\0").0, "ciao");
        assert_eq!(text(b"\xFE\xFF\0c\0i\0a\0o").0, "ciao");
        assert_eq!(text(b"perch\xE9 \x80 5").0, "perché € 5");
    }

    #[test]
    fn long_text_is_cut_on_a_character() {
        let long = "è".repeat(MAX_TEXT);
        let (shown, cut) = text(long.as_bytes());
        assert!(cut);
        assert!(shown.len() <= MAX_TEXT && shown.chars().all(|c| c == 'è'));
    }

    #[test]
    fn csv_reads_as_a_table() {
        let t = table(
            "ore.csv",
            "",
            "Persona;Ore;Nota\nGiulia;32;\"Analisi; prima parte\"\nMarco;28;\"Disse \"\"ok\"\"\nsu due righe\"\nLuca\n\n",
        )
        .unwrap();
        assert_eq!(t.header, ["Persona", "Ore", "Nota"]);
        assert_eq!(t.rows.len(), 3);
        assert_eq!(t.rows[0], ["Giulia", "32", "Analisi; prima parte"]);
        assert_eq!(t.rows[1][2], "Disse \"ok\"\nsu due righe");
        assert_eq!(t.rows[2], ["Luca", "", ""]);
        assert_eq!(t.numeric, [false, true, false]);
        assert!(!t.cut);
    }

    #[test]
    fn commas_tabs_and_not_tables() {
        let t = table("x.csv", "", "a,b\n1,\"2,5\"\n").unwrap();
        assert_eq!(t.rows[0], ["1", "2,5"]);
        assert_eq!(
            table("x.tsv", "", "a\tb\n€ 1.200,50\t15/12/2026\n")
                .unwrap()
                .numeric,
            [true, true]
        );
        assert_eq!(table("note.txt", "text/plain", "a;b\n1;2"), None);
        assert_eq!(table("lista.csv", "", "solo\nuna\ncolonna"), None);
        let long = format!("a;b\n{}", "1;2\n".repeat(MAX_ROWS + 50));
        let t = table("x.csv", "", &long).unwrap();
        assert!(t.cut && t.rows.len() == MAX_ROWS);
    }

    #[test]
    fn cells_copy_as_spreadsheets_paste_them() {
        assert_eq!(
            tsv([vec!["Persona", "Ore"], vec!["Giulia", "32"]]),
            "Persona\tOre\nGiulia\t32"
        );
        assert_eq!(
            tsv([vec!["a\tb", "disse \"ok\"\nfine"]]),
            "\"a\tb\"\t\"disse \"\"ok\"\"\nfine\""
        );
    }

    #[test]
    fn junk_is_not_a_pdf() {
        assert_eq!(
            Document::open(b"not a pdf".to_vec()).err(),
            Some(PdfError::Unreadable)
        );
    }

    #[test]
    fn a_pdf_page_is_drawn_at_the_width_asked() {
        let doc = Document::open(sample()).unwrap();
        assert_eq!(doc.sizes(), vec![(200.0, 100.0)]);
        let page = doc.draw(0, 400).unwrap();
        assert_eq!((page.width, page.height), (400, 200));
        assert_eq!(page.rgba.len(), 400 * 200 * 4);
        // White paper with a black square in the middle.
        assert_eq!(&page.rgba[..4], &[255, 255, 255, 255]);
        let middle = ((100 * 400 + 200) * 4) as usize;
        assert_eq!(&page.rgba[middle..middle + 4], &[0, 0, 0, 255]);
        assert!(doc.draw(1, 400).is_none());
    }

    /// A one-page PDF, 200 x 100 points, with a filled square in the middle.
    fn sample() -> Vec<u8> {
        let content = "80 30 40 40 re f";
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R >>".to_string(),
            format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            ),
        ];
        let mut pdf = b"%PDF-1.4\n".to_vec();
        let mut offsets = vec![];
        for (i, body) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend(format!("{} 0 obj\n{body}\nendobj\n", i + 1).bytes());
        }
        let xref = pdf.len();
        pdf.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
        for offset in offsets {
            pdf.extend(format!("{offset:010} 00000 n \n").bytes());
        }
        pdf.extend(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .bytes(),
        );
        pdf
    }
}
