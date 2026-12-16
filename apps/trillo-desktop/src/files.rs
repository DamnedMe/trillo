//! The search over the files of a chat (board "Cercare tra i file", option
//! C, of the design canvas): by name, by who sent it, by type, and by the
//! words written inside PDFs and text files.
//!
//! Everything happens on this computer. The files are downloaded and
//! decrypted like when they are opened, their words stay in memory for the
//! session, and nothing about the search leaves the PC.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Larger files are not read for their words (the name still counts).
pub const READ_LIMIT: u64 = 25 * 1024 * 1024;
/// Words kept per file: a long book is still searched in its first part.
const TEXT_LIMIT: usize = 2 * 1024 * 1024;
/// A PDF that takes longer than this to read is left out.
const PDF_TIMEOUT: Duration = Duration::from_secs(20);
/// The option that turns the app into the PDF reader (see `pdf_child`).
pub const PDF_ARG: &str = "--testo-pdf";
/// Between the pages of a PDF in the words read from it.
const PAGE_BREAK: char = '\u{c}';

/// The type filter of the panel, in its order: 0 every type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Doc = 1,
    Image = 2,
    Video = 3,
    Other = 4,
}

fn ext(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, e)) if !stem.is_empty() => e.to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// Text files whose words can be read as they are.
const TEXT: &[&str] = &[
    "txt", "md", "markdown", "csv", "tsv", "json", "log", "xml", "html", "htm", "yaml", "yml",
    "toml", "ini", "cfg", "conf", "rs", "py", "js", "ts", "tsx", "jsx", "c", "h", "cpp", "hpp",
    "cs", "java", "kt", "go", "rb", "php", "sql", "sh", "ps1", "bat", "css", "scss", "svg", "srt",
    "vtt", "tex", "rtf",
];

pub fn kind_of(name: &str) -> Kind {
    let e = ext(name);
    match e.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "heic" | "heif" | "tif" | "tiff"
        | "svg" | "ico" | "avif" => Kind::Image,
        "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v" | "wmv" => Kind::Video,
        "pdf" | "doc" | "docx" | "odt" | "xls" | "xlsx" | "ods" | "ppt" | "pptx" | "odp"
        | "pages" | "numbers" | "key" | "epub" => Kind::Doc,
        _ if TEXT.contains(&e.as_str()) => Kind::Doc,
        _ => Kind::Other,
    }
}

/// How the words of a file can be read, if they can.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reader {
    Text,
    Pdf,
}

pub fn reader_of(name: &str, size: u64) -> Option<Reader> {
    if size > READ_LIMIT {
        return None;
    }
    let e = ext(name);
    if e == "pdf" {
        Some(Reader::Pdf)
    } else if TEXT.contains(&e.as_str()) {
        Some(Reader::Text)
    } else {
        None
    }
}

/// The words of a downloaded file (`None`: none could be read).
pub fn text_of(reader: Reader, bytes: &[u8]) -> Option<String> {
    let mut text = match reader {
        Reader::Text => {
            // A "text" file full of zeros is not one.
            if bytes.iter().take(4096).filter(|b| **b == 0).count() > 8 {
                return None;
            }
            String::from_utf8_lossy(bytes).into_owned()
        }
        Reader::Pdf => pdf_text(bytes)?,
    };
    if text.len() > TEXT_LIMIT {
        let mut end = TEXT_LIMIT;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    (!text.trim().is_empty()).then_some(text)
}

/// Reads a PDF in a child process: this same program started with
/// [`PDF_ARG`]. A broken PDF can make the reader panic, and the release
/// build aborts on panic: in the child, it only ends the child.
fn pdf_text(bytes: &[u8]) -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let mut child = Command::new(exe)
        .arg(PDF_ARG)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let input = bytes.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stdout.read_to_end(&mut out);
        out
    });
    let start = Instant::now();
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if start.elapsed() < PDF_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(30));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let _ = writer.join();
    let out = reader.join().ok()?;
    ok.then(|| String::from_utf8_lossy(&out).into_owned())
}

/// The program started with [`PDF_ARG`]: a PDF on stdin, its words on
/// stdout, the pages split by a form feed. Returns the exit code.
pub fn pdf_child() -> i32 {
    let mut bytes = Vec::new();
    if std::io::stdin().read_to_end(&mut bytes).is_err() {
        return 1;
    }
    match pdf_extract::extract_text_from_mem_by_pages(&bytes) {
        Ok(pages) => {
            let text = pages.join(&PAGE_BREAK.to_string());
            if std::io::stdout().write_all(text.as_bytes()).is_err() {
                return 1;
            }
            0
        }
        Err(_) => 1,
    }
}

// ---- matching ----------------------------------------------------------------

/// One character as the search compares it: lower case, no accent, and
/// the separators of file names as spaces ("Preventivo_Rossi" = "preventivo
/// rossi"). Always one character for one, so places line up.
fn fold_char(c: char) -> char {
    let c = c.to_lowercase().next().unwrap_or(c);
    match c {
        'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' => 'a',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ò' | 'ó' | 'ô' | 'ö' | 'õ' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        '_' | '-' | '.' | '\u{c}' | '\n' | '\r' | '\t' => ' ',
        c => c,
    }
}

fn fold(s: &str) -> Vec<char> {
    s.chars().map(fold_char).collect()
}

/// The words of a query, folded.
pub fn words(query: &str) -> Vec<Vec<char>> {
    let folded: String = fold(query).into_iter().collect();
    folded
        .split_whitespace()
        .map(|w| w.chars().collect())
        .collect()
}

/// Where `word` first appears in `hay` (both folded), in characters.
fn find(hay: &[char], word: &[char]) -> Option<usize> {
    if word.is_empty() || word.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - word.len()).find(|&i| hay[i..i + word.len()] == *word)
}

/// A piece of text with the part that matched set apart.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parts {
    pub pre: String,
    pub hit: String,
    pub post: String,
}

impl Parts {
    fn plain(s: &str) -> Self {
        Self {
            pre: s.to_string(),
            ..Self::default()
        }
    }
}

/// `s` with the first of `words` it contains set apart.
fn mark(s: &str, words: &[Vec<char>]) -> Parts {
    let hay = fold(s);
    let found = words
        .iter()
        .filter_map(|w| find(&hay, w).map(|i| (i, w.len())))
        .min();
    let Some((at, len)) = found else {
        return Parts::plain(s);
    };
    let chars: Vec<char> = s.chars().collect();
    Parts {
        pre: chars[..at].iter().collect(),
        hit: chars[at..at + len].iter().collect(),
        post: chars[at + len..].iter().collect(),
    }
}

/// Characters of context on each side of a word found inside a file.
const CONTEXT: usize = 40;

/// The words around `word` in `text`, on one line, and where it is: "a
/// pagina 3" in a PDF, "riga 12" in a text file.
fn snippet(text: &str, folded: &[char], word: &[char], pdf: bool) -> Option<(String, Parts)> {
    let at = find(folded, word)?;
    let chars: Vec<char> = text.chars().collect();
    let place = if pdf {
        let page = chars[..at].iter().filter(|c| **c == PAGE_BREAK).count() + 1;
        format!("a pagina {page}")
    } else {
        let line = chars[..at].iter().filter(|c| **c == '\n').count() + 1;
        format!("riga {line}")
    };
    // Back to the start of a word, and on to the end of one.
    let mut from = at.saturating_sub(CONTEXT);
    while from > 0 && from < at && !chars[from - 1].is_whitespace() {
        from += 1;
    }
    let mut to = (at + word.len() + CONTEXT).min(chars.len());
    while to < chars.len() && to > at + word.len() && !chars[to].is_whitespace() {
        to -= 1;
    }
    let flat = |cs: &[char]| -> String {
        let s: String = cs
            .iter()
            .map(|c| {
                if c.is_whitespace() || c.is_control() {
                    ' '
                } else {
                    *c
                }
            })
            .collect();
        s.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let mut pre = flat(&chars[from..at]);
    if from > 0 {
        pre = format!("…{pre}");
    }
    if !pre.is_empty() && chars[at - 1].is_whitespace() {
        pre.push(' ');
    }
    let mut post = flat(&chars[at + word.len()..to]);
    if at + word.len() < to && chars[at + word.len()].is_whitespace() {
        post.insert(0, ' ');
    }
    if to < chars.len() {
        post.push('…');
    }
    Some((
        place,
        Parts {
            pre,
            hit: chars[at..at + word.len()].iter().collect(),
            post,
        },
    ))
}

/// A file shared in the chat, as the search sees it.
#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub who: String,
    pub sender: String,
    pub kind: Kind,
    pub blob: String,
    pub pdf: bool,
}

/// The words read from the files, by blob, with the same words folded.
#[derive(Default)]
pub struct Texts {
    read: HashMap<String, Option<(String, Vec<char>)>>,
}

impl Texts {
    pub fn has(&self, blob: &str) -> bool {
        self.read.contains_key(blob)
    }

    pub fn put(&mut self, blob: String, text: Option<String>) {
        let entry = text.map(|t| {
            let f = fold(&t);
            (t, f)
        });
        self.read.insert(blob, entry);
    }

    fn get(&self, blob: &str) -> Option<&(String, Vec<char>)> {
        self.read.get(blob).and_then(|t| t.as_ref())
    }
}

/// What the panel asks for.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub query: String,
    /// 0 every type, else a [`Kind`].
    pub kind: i32,
    /// A sender's id ("" anyone).
    pub who: String,
    pub inside: bool,
}

/// A file that matched, with the matching parts set apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// Its place in the list of entries.
    pub index: usize,
    pub name: Parts,
    pub who: Parts,
    /// Where inside the file the words are, and the words around them.
    pub inside: Option<(String, Parts)>,
}

/// The entries that answer `filter`, in their order.
pub fn search(entries: &[Entry], texts: &Texts, filter: &Filter) -> Vec<Hit> {
    let words = words(&filter.query);
    entries
        .iter()
        .enumerate()
        .filter(|(_, e)| filter.kind == 0 || e.kind as i32 == filter.kind)
        .filter(|(_, e)| filter.who.is_empty() || e.sender == filter.who)
        .filter_map(|(index, e)| {
            if words.is_empty() {
                return Some(Hit {
                    index,
                    name: Parts::plain(&e.name),
                    who: Parts::plain(&e.who),
                    inside: None,
                });
            }
            let name = fold(&e.name);
            let who = fold(&e.who);
            let text = if filter.inside {
                texts.get(&e.blob)
            } else {
                None
            };
            // Every word somewhere: in the name, in who sent it, or inside.
            let mut inside_word = None;
            for w in &words {
                if find(&name, w).is_some() || find(&who, w).is_some() {
                    continue;
                }
                match text {
                    Some((_, folded)) if find(folded, w).is_some() => {
                        inside_word.get_or_insert(w);
                    }
                    _ => return None,
                }
            }
            let inside = inside_word.and_then(|w| {
                let (t, folded) = text?;
                snippet(t, folded, w, e.pdf)
            });
            Some(Hit {
                index,
                name: mark(&e.name, &words),
                who: mark(&e.who, &words),
                inside,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, who: &str) -> Entry {
        Entry {
            name: name.into(),
            who: who.into(),
            sender: who.to_lowercase(),
            kind: kind_of(name),
            blob: format!("b-{name}"),
            pdf: name.ends_with(".pdf"),
        }
    }

    fn list() -> Vec<Entry> {
        vec![
            entry("Preventivo_Rossi_v2.pdf", "Giulia"),
            entry("Logo_nuovo.png", "Mattia"),
            entry("Verbale stand-up.txt", "Luca"),
            entry("Demo_cliente.mp4", "Mattia"),
            entry("Fatture.zip", "Luca"),
        ]
    }

    fn names(hits: &[Hit], entries: &[Entry]) -> Vec<String> {
        hits.iter().map(|h| entries[h.index].name.clone()).collect()
    }

    #[test]
    fn files_are_sorted_into_the_types_of_the_panel() {
        assert_eq!(kind_of("a.PDF"), Kind::Doc);
        assert_eq!(kind_of("conti.xlsx"), Kind::Doc);
        assert_eq!(kind_of("note.md"), Kind::Doc);
        assert_eq!(kind_of("foto.JPEG"), Kind::Image);
        assert_eq!(kind_of("demo.mov"), Kind::Video);
        assert_eq!(kind_of("archivio.zip"), Kind::Other);
        assert_eq!(kind_of(".bashrc"), Kind::Other);
        assert_eq!(reader_of("a.pdf", 10), Some(Reader::Pdf));
        assert_eq!(reader_of("a.csv", 10), Some(Reader::Text));
        assert_eq!(reader_of("a.docx", 10), None);
        assert_eq!(reader_of("enorme.pdf", READ_LIMIT + 1), None);
    }

    #[test]
    fn names_match_without_case_accents_or_underscores() {
        let e = list();
        let t = Texts::default();
        let f = |q: &str| Filter {
            query: q.into(),
            ..Filter::default()
        };
        assert_eq!(
            names(&search(&e, &t, &f("rossi")), &e),
            ["Preventivo_Rossi_v2.pdf"]
        );
        assert_eq!(
            names(&search(&e, &t, &f("preventivo rossi")), &e),
            ["Preventivo_Rossi_v2.pdf"]
        );
        assert_eq!(
            names(&search(&e, &t, &f("STAND UP")), &e),
            ["Verbale stand-up.txt"]
        );
        // Who sent it counts too, and every word must be somewhere.
        assert_eq!(
            names(&search(&e, &t, &f("mattia")), &e),
            ["Logo_nuovo.png", "Demo_cliente.mp4"]
        );
        assert_eq!(
            names(&search(&e, &t, &f("mattia logo")), &e),
            ["Logo_nuovo.png"]
        );
        assert!(search(&e, &t, &f("mattia rossi")).is_empty());
        // No words: everything, in order.
        assert_eq!(search(&e, &t, &f("  ")).len(), 5);

        let hit = &search(&e, &t, &f("rossi"))[0];
        assert_eq!(
            hit.name,
            Parts {
                pre: "Preventivo_".into(),
                hit: "Rossi".into(),
                post: "_v2.pdf".into()
            }
        );
        assert_eq!(hit.who, Parts::plain("Giulia"));
    }

    #[test]
    fn type_and_sender_filters_narrow_the_list() {
        let e = list();
        let t = Texts::default();
        let docs = Filter {
            kind: Kind::Doc as i32,
            ..Filter::default()
        };
        assert_eq!(
            names(&search(&e, &t, &docs), &e),
            ["Preventivo_Rossi_v2.pdf", "Verbale stand-up.txt"]
        );
        let luca = Filter {
            who: "luca".into(),
            ..Filter::default()
        };
        assert_eq!(
            names(&search(&e, &t, &luca), &e),
            ["Verbale stand-up.txt", "Fatture.zip"]
        );
        let both = Filter {
            who: "luca".into(),
            kind: Kind::Other as i32,
            ..Filter::default()
        };
        assert_eq!(names(&search(&e, &t, &both), &e), ["Fatture.zip"]);
    }

    #[test]
    fn words_inside_a_file_find_it_and_say_where() {
        let e = list();
        let mut t = Texts::default();
        t.put(
            "b-Verbale stand-up.txt".into(),
            Some(
                "Presenti: tutti\nDecisioni:\nspostare la demo con il cliente Rossi a giovedì\n"
                    .into(),
            ),
        );
        t.put(
            "b-Preventivo_Rossi_v2.pdf".into(),
            Some("Pagina uno\u{c}Pagina due\u{c}Totale del preventivo: 18.400 euro più IVA".into()),
        );
        let on = |q: &str| Filter {
            query: q.into(),
            inside: true,
            ..Filter::default()
        };
        let hits = search(&e, &t, &on("giovedi"));
        assert_eq!(names(&hits, &e), ["Verbale stand-up.txt"]);
        let (place, parts) = hits[0].inside.clone().unwrap();
        assert_eq!(place, "riga 3");
        assert_eq!(parts.hit, "giovedì");
        assert!(parts.pre.ends_with("cliente Rossi a "), "{parts:?}");

        let hits = search(&e, &t, &on("18.400"));
        assert_eq!(names(&hits, &e), ["Preventivo_Rossi_v2.pdf"]);
        assert_eq!(hits[0].inside.as_ref().unwrap().0, "a pagina 3");

        // A word in the name needs no snippet; off, the words inside do not count.
        assert!(search(&e, &t, &on("rossi"))[0].inside.is_none());
        let off = Filter {
            query: "giovedi".into(),
            ..Filter::default()
        };
        assert!(search(&e, &t, &off).is_empty());
    }

    #[test]
    fn snippets_stay_short_and_on_one_line() {
        let long = format!("{} parola {}", "alfa ".repeat(40), "omega ".repeat(40));
        let folded = fold(&long);
        let (_, p) = snippet(&long, &folded, &fold("parola"), false).unwrap();
        assert!(p.pre.starts_with('…') && p.post.ends_with('…'), "{p:?}");
        assert!(p.pre.chars().count() <= CONTEXT + 3);
        assert!(p.post.chars().count() <= CONTEXT + 3);
        assert_eq!(p.hit, "parola");
    }

    #[test]
    fn text_files_are_read_and_binaries_are_not() {
        assert_eq!(
            text_of(Reader::Text, "ciao Rossi".as_bytes()).as_deref(),
            Some("ciao Rossi")
        );
        assert_eq!(text_of(Reader::Text, &[0u8; 100]), None);
        assert_eq!(text_of(Reader::Text, b"   \n "), None);
    }
}
