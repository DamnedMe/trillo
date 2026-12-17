//! Which program opens a file someone sent (Impostazioni > File).
//!
//! Three kinds of file, each with its own choice: PDF, text and tables, and
//! the other documents (Word, Excel, PowerPoint...). A PDF or a text file
//! opens in Trillo's reader unless the person picks the computer's program
//! or one of their own; another document asks where to save it unless they
//! pick a program.
//!
//! To be opened by another program the file is decrypted into a folder of
//! Trillo's own in the temporary files, emptied every time the app starts
//! (as videos are). Only documents go there, by a short list of endings:
//! whatever its sender called it, a program, a script or a shortcut is
//! never handed to the computer to "open", which would run it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use trillo_core::content::FileRef;
use trillo_docs::Kind;

/// The three kinds of file with a choice of their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Pdf,
    Text,
    Other,
}

impl Class {
    pub fn of(file: &FileRef) -> Self {
        match trillo_docs::kind(&file.name, &file.mime) {
            Kind::Pdf => Class::Pdf,
            Kind::Text => Class::Text,
            Kind::Other => Class::Other,
        }
    }

    /// The id the settings window uses.
    pub fn id(self) -> &'static str {
        match self {
            Class::Pdf => "pdf",
            Class::Text => "testo",
            Class::Other => "altri",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "pdf" => Some(Class::Pdf),
            "testo" => Some(Class::Text),
            "altri" => Some(Class::Other),
            _ => None,
        }
    }
}

/// What opens a kind of file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opener {
    /// Trillo's reader for PDF and text; "save" for the other documents.
    Trillo,
    /// The program the computer opens that kind of file with.
    System,
    /// A program the person picked.
    Program(PathBuf),
}

impl Opener {
    /// As saved in the settings: "", "sistema" or a program's path.
    pub fn parse(saved: &str) -> Self {
        match saved {
            "" => Opener::Trillo,
            "sistema" => Opener::System,
            path => Opener::Program(PathBuf::from(path)),
        }
    }

    pub fn saved(&self) -> String {
        match self {
            Opener::Trillo => String::new(),
            Opener::System => "sistema".into(),
            Opener::Program(p) => p.to_string_lossy().into_owned(),
        }
    }

    /// "trillo", "sistema" or "programma", for the settings window.
    pub fn id(&self) -> &'static str {
        match self {
            Opener::Trillo => "trillo",
            Opener::System => "sistema",
            Opener::Program(_) => "programma",
        }
    }

    /// The program's name as people know it: "LibreOffice", "Acrobat".
    pub fn program_name(&self) -> String {
        match self {
            Opener::Program(p) => program_name(p),
            _ => String::new(),
        }
    }
}

fn program_name(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Endings of the documents another program may be handed. No scripts
/// (js, bat, ps1, sh...), no web pages and no programs, even among the
/// text files Trillo itself shows.
const OUTSIDE: &[&str] = &[
    "pdf", "txt", "text", "md", "csv", "tsv", "log", "json", "xml", "yaml", "yml", "toml", "ini",
    "srt", "vtt", "doc", "docx", "dot", "dotx", "odt", "ott", "rtf", "xls", "xlsx", "xlsm", "ods",
    "ppt", "pptx", "odp", "pps", "ppsx", "pages", "numbers", "key", "epub", "vsdx", "mpp", "pub",
    "dwg", "dxf", "psd", "ai", "indd", "sketch", "fig", "zip", "7z", "rar",
];

/// The file's ending, if another program may open it.
pub fn outside_ending(name: &str) -> Option<String> {
    let ending = name.rsplit_once('.')?.1.to_ascii_lowercase();
    OUTSIDE.contains(&ending.as_str()).then_some(ending)
}

/// The folder the copies for other programs go to.
pub fn folder() -> PathBuf {
    std::env::temp_dir().join("trillo-file")
}

/// Empties the folder (at start: nothing stays decrypted from last time).
pub fn tidy() {
    let _ = std::fs::remove_dir_all(folder());
}

/// Where the decrypted copy of `file` goes for another program: a folder
/// named by the server's id, the sender's name cleaned of anything that
/// could lead elsewhere, and an ending from [`OUTSIDE`]. `None` when it
/// may not go anywhere.
pub fn copy_path(file: &FileRef) -> Option<PathBuf> {
    let ending = outside_ending(&file.name)?;
    let id_ok = (1..=96).contains(&file.blob.len())
        && file
            .blob
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !id_ok {
        return None;
    }
    // Only the last part of a name that looks like a path.
    let name = file.name.rsplit(['/', '\\']).next().unwrap_or("");
    let stem = name.rsplit_once('.').map_or("", |(s, _)| s);
    let mut clean: String = stem
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_()[],'".contains(c) {
                c
            } else {
                '_'
            }
        })
        .take(80)
        .collect();
    clean = clean.trim().trim_start_matches('.').to_string();
    if clean.is_empty() {
        clean = "documento".into();
    }
    Some(folder().join(&file.blob).join(format!("{clean}.{ending}")))
}

/// Where the decrypted copy of `file` goes when it is copied to the
/// clipboard ("Copia" on a photo, video or file): a folder named by the
/// server's id, holding the file under the name it was sent with, so that
/// it is pasted with that name. `None` when the id could lead elsewhere.
pub fn clip_path(file: &FileRef) -> Option<PathBuf> {
    let id_ok = (1..=96).contains(&file.blob.len())
        && file
            .blob
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    id_ok.then(|| {
        folder()
            .join("copiati")
            .join(&file.blob)
            .join(safe_name(&file.name))
    })
}

/// Writes `bytes` at `path` once: a file already there stays as it is.
pub fn write_once(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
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

/// Writes the copy (once) and hands it to `opener`.
pub fn open(path: &Path, bytes: &[u8], opener: &Opener) -> std::io::Result<()> {
    write_once(path, bytes)?;
    match opener {
        Opener::Program(program) => run(program, path),
        _ => crate::stickers::open_url(&path.to_string_lossy()),
    }
}

/// A file name safe to write: the last part of what the sender called it,
/// without characters folders do not allow nor a leading dot (which would
/// hide it), "file" when nothing is left.
pub fn safe_name(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or("");
    let clean: String = name
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| if "<>:\"|?*".contains(c) { '_' } else { c })
        .take(150)
        .collect();
    let clean = clean
        .trim()
        .trim_start_matches('.')
        .trim_end_matches(['.', ' ']);
    if clean.is_empty() {
        "file".into()
    } else {
        clean.to_string()
    }
}

/// Writes `bytes` in `dir` as `name`, or "name (2).ext" and on when that is
/// taken: nothing already there is ever overwritten. Gives the path.
pub fn write_new(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    use std::io::Write;
    let name = safe_name(name);
    let (stem, ending) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.clone(), String::new()),
    };
    for n in 1..1000 {
        let path = if n == 1 {
            dir.join(&name)
        } else {
            dir.join(format!("{stem} ({n}){ending}"))
        };
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                if let Err(e) = f.write_all(bytes) {
                    drop(f);
                    let _ = std::fs::remove_file(&path);
                    return Err(e);
                }
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("troppi file con lo stesso nome"))
}

/// The files of the chats saved on this computer (the arrow on a file's
/// bubble, or «Salva con nome»): blob → where. Kept in the data folder so
/// that after a restart a saved file still shows its folder instead of
/// asking where to save it again. A file moved or deleted since counts as
/// not saved.
pub struct Saved {
    file: PathBuf,
    /// None: on its way.
    map: HashMap<String, Option<PathBuf>>,
}

impl Saved {
    pub fn load(file: PathBuf) -> Self {
        let map = std::fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice::<HashMap<String, PathBuf>>(&b).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|(blob, path)| (blob, Some(path)))
            .collect();
        Saved { file, map }
    }

    /// Where a file is: Some(None) while it downloads, None if not saved.
    pub fn get(&self, blob: &str) -> Option<Option<PathBuf>> {
        match self.map.get(blob)? {
            None => Some(None),
            Some(path) if path.is_file() => Some(Some(path.clone())),
            Some(_) => None,
        }
    }

    pub fn pending(&mut self, blob: &str) {
        self.map.insert(blob.to_string(), None);
    }

    pub fn done(&mut self, blob: &str, path: PathBuf) {
        self.map.insert(blob.to_string(), Some(path));
        self.store();
    }

    pub fn forget(&mut self, blob: &str) {
        if self.map.remove(blob).flatten().is_some() {
            self.store();
        }
    }

    fn store(&mut self) {
        // Files deleted since are not worth keeping.
        self.map
            .retain(|_, p| p.as_ref().is_none_or(|p| p.is_file()));
        let saved: HashMap<&String, &PathBuf> = self
            .map
            .iter()
            .filter_map(|(b, p)| Some((b, p.as_ref()?)))
            .collect();
        let Ok(bytes) = serde_json::to_vec(&saved) else {
            return;
        };
        let tmp = self.file.with_extension("tmp");
        if std::fs::write(&tmp, bytes).is_ok() {
            let _ = std::fs::rename(&tmp, &self.file);
        }
    }
}

/// Opens the folder holding `path`, with the file selected where the
/// computer allows it (Windows, Mac, and Linux file managers that answer
/// the common request for it: Files, Dolphin, Nemo, Caja, Thunar; with
/// any other the folder opens).
pub fn reveal(path: &Path) -> std::io::Result<()> {
    let mut command = if cfg!(windows) {
        let mut c = std::process::Command::new("explorer");
        let mut arg = std::ffi::OsString::from("/select,");
        arg.push(path);
        c.arg(arg);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg("-R").arg(path);
        c
    } else {
        let (path, folder) = (
            path.to_path_buf(),
            path.parent().unwrap_or(path).to_path_buf(),
        );
        std::thread::spawn(move || {
            if !show_items(&path) {
                let _ = crate::stickers::open_url(&folder.to_string_lossy());
            }
        });
        return Ok(());
    };
    let mut child = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Asks the file manager to show the file selected, over D-Bus
/// (org.freedesktop.FileManager1.ShowItems), with the `dbus-send` or
/// `gdbus` that desktops come with. False: nobody answered.
fn show_items(path: &Path) -> bool {
    let uri = file_uri(path);
    let tries: [(&str, Vec<String>); 2] = [
        (
            "dbus-send",
            vec![
                "--session".into(),
                "--print-reply".into(),
                "--reply-timeout=3000".into(),
                "--dest=org.freedesktop.FileManager1".into(),
                "/org/freedesktop/FileManager1".into(),
                "org.freedesktop.FileManager1.ShowItems".into(),
                format!("array:string:{uri}"),
                "string:".into(),
            ],
        ),
        (
            "gdbus",
            vec![
                "call".into(),
                "--session".into(),
                "--timeout=3".into(),
                "--dest".into(),
                "org.freedesktop.FileManager1".into(),
                "--object-path".into(),
                "/org/freedesktop/FileManager1".into(),
                "--method".into(),
                "org.freedesktop.FileManager1.ShowItems".into(),
                format!("['{uri}']"),
                "''".into(),
            ],
        ),
    ];
    tries.into_iter().any(|(program, args)| {
        std::process::Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

/// `file:///…` with every byte that is not plainly safe written as %XX
/// (spaces, accents, quotes, commas: none can break the request above).
fn file_uri(path: &Path) -> String {
    #[cfg(unix)]
    let bytes = {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    };
    // Only Linux asks for it; elsewhere it just has to compile.
    #[cfg(not(unix))]
    let bytes = path.to_string_lossy().into_owned().into_bytes();
    let mut uri = String::from("file://");
    for b in bytes {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            uri.push(b as char);
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

/// Starts `program` on `path`. On a Mac an application is a folder that
/// `open -a` starts.
fn run(program: &Path, path: &Path) -> std::io::Result<()> {
    let mut command =
        if cfg!(target_os = "macos") && program.extension().is_some_and(|e| e == "app") {
            let mut c = std::process::Command::new("open");
            c.arg("-a").arg(program);
            c
        } else {
            std::process::Command::new(program)
        };
    let mut child = command
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    // Reaped when it ends, so it does not linger in the process table.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, blob: &str) -> FileRef {
        FileRef {
            blob: blob.into(),
            key: vec![],
            name: name.into(),
            size: 1,
            mime: String::new(),
            deflate: false,
        }
    }

    #[test]
    fn downloads_never_overwrite_and_keep_to_their_folder() {
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name("C:\\Windows\\x.pdf"), "x.pdf");
        assert_eq!(safe_name(".bashrc"), "bashrc");
        assert_eq!(safe_name("a<b>:c?.txt"), "a_b__c_.txt");
        assert_eq!(safe_name(" .. "), "file");
        let dir = std::env::temp_dir().join(format!("trillo-scarica-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = write_new(&dir, "Preventivo.pdf", b"uno").unwrap();
        let b = write_new(&dir, "Preventivo.pdf", b"due").unwrap();
        let c = write_new(&dir, "LEGGIMI", b"tre").unwrap();
        let d = write_new(&dir, "LEGGIMI", b"quattro").unwrap();
        assert_eq!(a.file_name().unwrap(), "Preventivo.pdf");
        assert_eq!(b.file_name().unwrap(), "Preventivo (2).pdf");
        assert_eq!(d.file_name().unwrap(), "LEGGIMI (2)");
        assert_eq!(std::fs::read(&a).unwrap(), b"uno");
        assert_eq!(std::fs::read(&c).unwrap(), b"tre");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_documents_go_to_other_programs() {
        assert_eq!(outside_ending("Relazione.DOCX").as_deref(), Some("docx"));
        assert_eq!(outside_ending("preventivo.pdf").as_deref(), Some("pdf"));
        for bad in [
            "setup.exe",
            "script.js",
            "avvia.bat",
            "x.ps1",
            "link.lnk",
            "pagina.html",
            "noend",
        ] {
            assert_eq!(outside_ending(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_copy_keeps_a_clean_name_under_its_id() {
        let p = copy_path(&file("../../Preventivo Rossi v2.pdf", "b_123")).unwrap();
        assert!(p.ends_with("b_123/Preventivo Rossi v2.pdf"), "{p:?}");
        let p = copy_path(&file("..\\C:\\x:y.docx", "b1")).unwrap();
        assert_eq!(p.file_name().unwrap(), "x_y.docx");
        assert!(copy_path(&file("a.pdf", "../x")).is_none());
        assert!(copy_path(&file("virus.exe", "b1")).is_none());
        assert!(
            copy_path(&file(".pdf", "b1"))
                .unwrap()
                .ends_with("b1/documento.pdf")
        );
    }

    #[test]
    fn the_copied_file_keeps_its_name_inside_its_own_folder() {
        let p = clip_path(&file("Foto del 12.jpg", "b_123")).unwrap();
        assert_eq!(
            p,
            folder()
                .join("copiati")
                .join("b_123")
                .join("Foto del 12.jpg")
        );
        let p = clip_path(&file("../../x:y.mp4", "b1")).unwrap();
        assert_eq!(p, folder().join("copiati").join("b1").join("x_y.mp4"));
        assert!(clip_path(&file("a.png", "../x")).is_none());
        assert!(clip_path(&file("a.png", "")).is_none());
    }

    #[test]
    fn openers_are_saved_and_read_back() {
        for o in [
            Opener::Trillo,
            Opener::System,
            Opener::Program("/usr/bin/libreoffice".into()),
        ] {
            assert_eq!(Opener::parse(&o.saved()), o);
        }
        assert_eq!(
            Opener::Program("C:/x/AcroRd32.exe".into()).program_name(),
            "AcroRd32"
        );
    }
}
