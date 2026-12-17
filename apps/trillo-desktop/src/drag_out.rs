//! A photo, a video, a file or the words of a message dragged out of a
//! chat, into a folder, onto the desktop or into another program: the
//! file is copied there, the words are written there.
//!
//! Slint and winit only take drags in, so the drag is handed to the
//! system: on Windows the shell's own drag (the one of Explorer), on a
//! Wayland desktop the window's Wayland connection (see `wayland_drop.rs`).
//!
//! A file is first decrypted next to the copies of "Copia" (see
//! `opener::clip_path`). On Wayland that happens at the drop, while the
//! program it lands in waits; Windows needs the file before the drag
//! starts, so a file not yet on the computer starts its drag as soon as it
//! is ready, if the button is still held.

use std::path::{Path, PathBuf};

/// The files of a drag out of Trillo: dropped back onto Trillo they are
/// not attached again (Windows tells about the drag only after it ends).
pub fn is_own(path: &Path) -> bool {
    path.starts_with(crate::opener::folder().join("copiati"))
}

/// What to drag.
pub enum What {
    /// Words, as they are written.
    Text(String),
    /// A file: `ready` when its copy is already on the computer, else
    /// `fetch` gets it (blocking: it downloads).
    File {
        name: String,
        ready: Option<PathBuf>,
        fetch: Box<dyn Fn() -> Result<PathBuf, String> + Send + Sync>,
    },
}

/// How a drag went.
pub enum Started {
    /// The system has it.
    Yes,
    /// The file must come first: on Windows the drag starts by itself
    /// when it is ready, if the button is still held.
    #[cfg_attr(not(windows), allow(dead_code))]
    Preparing,
    /// Not on this desktop.
    No,
}

/// Starts dragging `what` out of `window`, during a press on it. `failed`
/// runs (on any thread) when the file cannot be had.
pub fn start(
    window: &slint::Window,
    what: What,
    failed: impl Fn(String) + Send + Sync + 'static,
) -> Started {
    #[cfg(target_os = "linux")]
    {
        let _ = window;
        linux(what, failed)
    }
    #[cfg(windows)]
    {
        windows::start(window, what, failed)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (window, what, failed);
        Started::No
    }
}

#[cfg(target_os = "linux")]
fn linux(what: What, failed: impl Fn(String) + Send + Sync + 'static) -> Started {
    use std::io::Write;
    let (types, give): (Vec<String>, crate::wayland_drop::Give) = match what {
        What::Text(text) => (
            [
                "text/plain;charset=utf-8",
                "UTF8_STRING",
                "text/plain",
                "TEXT",
                "STRING",
            ]
            .map(String::from)
            .to_vec(),
            Box::new(move |_mime, fd| {
                let _ = std::fs::File::from(fd).write_all(text.as_bytes());
            }),
        ),
        What::File { ready, fetch, .. } => (
            vec!["text/uri-list".to_string()],
            Box::new(move |_mime, fd| {
                let path = match ready
                    .clone()
                    .filter(|p| p.is_file())
                    .map(Ok)
                    .unwrap_or_else(&fetch)
                {
                    Ok(path) => path,
                    Err(e) => {
                        failed(e);
                        // An empty list: nothing is dropped.
                        return;
                    }
                };
                let list = format!("{}\r\n", uri(&path));
                let _ = std::fs::File::from(fd).write_all(list.as_bytes());
            }),
        ),
    };
    if crate::wayland_drop::start_drag(crate::wayland_drop::Offer { types, give }) {
        Started::Yes
    } else {
        Started::No
    }
}

/// `file://` and the path, with the bytes a URI cannot hold as %XX
/// (RFC 8089, as file managers write it).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn uri(path: &Path) -> String {
    #[cfg(unix)]
    let bytes = {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    };
    #[cfg(not(unix))]
    let bytes = path.to_string_lossy().into_owned().into_bytes();
    let mut out = String::from("file://");
    for b in bytes {
        if b.is_ascii_alphanumeric() || b"/-._~!$&'()*+,;=:@".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(windows)]
mod windows {
    //! The shell's drag (`SHDoDragDrop`) with the shell's data object: for
    //! a file the one Explorer makes for it (so it lands as a copy in a
    //! folder, and as an attachment in a mail), for words one holding
    //! Unicode text. The shell gives the drag picture and the drop source.

    use super::{Started, What};
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows_sys::Win32::Foundation::{GlobalFree, HWND};
    use windows_sys::Win32::System::Memory::{
        GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock,
    };
    use windows_sys::Win32::System::Ole::{
        CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY, OleInitialize,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    use windows_sys::Win32::UI::Shell::{
        ILClone, ILCreateFromPathW, ILFindLastID, ILFree, ILRemoveLastID, SHCreateDataObject,
        SHDoDragDrop,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::IsWindow;
    use windows_sys::core::GUID;

    /// IID_IDataObject.
    const IID_IDATAOBJECT: GUID = GUID::from_u128(0x0000010e_0000_0000_c000_000000000046);

    /// The start of IDataObject's table of methods, up to SetData.
    #[repr(C)]
    struct DataObjectVtbl {
        query_interface: usize,
        add_ref: usize,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        get_data: usize,
        get_data_here: usize,
        query_get_data: usize,
        get_canonical_format_etc: usize,
        set_data:
            unsafe extern "system" fn(*mut c_void, *const FormatEtc, *const StgMedium, i32) -> i32,
    }

    #[repr(C)]
    struct FormatEtc {
        cf_format: u16,
        ptd: *mut c_void,
        dw_aspect: u32,
        lindex: i32,
        tymed: u32,
    }

    #[repr(C)]
    struct StgMedium {
        tymed: u32,
        h_global: *mut c_void,
        unk_for_release: *mut c_void,
    }

    const TYMED_HGLOBAL: u32 = 1;
    const DVASPECT_CONTENT: u32 = 1;

    /// An IDataObject, released when dropped.
    struct Data(*mut c_void);

    impl Data {
        unsafe fn vtbl(&self) -> &DataObjectVtbl {
            // SAFETY: a COM object starts with its table of methods.
            unsafe { &**(self.0 as *const *const DataObjectVtbl) }
        }
    }

    impl Drop for Data {
        fn drop(&mut self) {
            // SAFETY: the object is alive and this is its last use.
            unsafe { (self.vtbl().release)(self.0) };
        }
    }

    pub fn start(
        window: &slint::Window,
        what: What,
        failed: impl Fn(String) + Send + Sync + 'static,
    ) -> Started {
        let Some(hwnd) = hwnd(window) else {
            return Started::No;
        };
        match what {
            What::Text(text) => {
                if let Some(data) = text_data(&text) {
                    drag(hwnd, &data);
                }
                Started::Yes
            }
            What::File {
                ready: Some(path), ..
            } if path.is_file() => {
                file_drag(hwnd, &path);
                Started::Yes
            }
            What::File { name, fetch, .. } => {
                // Downloaded on a thread; the drag starts when it is here,
                // on the window's thread, if the button is still held.
                let window = hwnd as usize;
                let _ = std::thread::Builder::new()
                    .name("trascina-scarica".into())
                    .spawn(move || match fetch() {
                        Err(e) => failed(e),
                        Ok(path) => {
                            let _ = slint::invoke_from_event_loop(move || {
                                let hwnd = window as HWND;
                                // SAFETY: plain call; a closed window is skipped.
                                if held() && unsafe { IsWindow(hwnd) } != 0 {
                                    file_drag(hwnd, &path);
                                    crate::chat::drag_ended();
                                } else {
                                    crate::chat::notice(format!(
                                        "«{name}» è pronto: trascinalo di nuovo"
                                    ));
                                }
                            });
                        }
                    });
                Started::Preparing
            }
        }
    }

    /// The left button is down now.
    fn held() -> bool {
        // SAFETY: plain call.
        (unsafe { GetAsyncKeyState(VK_LBUTTON as i32) } as u16 & 0x8000) != 0
    }

    fn hwnd(window: &slint::Window) -> Option<HWND> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use slint::winit_030::WinitWindowAccessor;
        window
            .with_winit_window(|w| match w.window_handle().ok()?.as_raw() {
                RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
                _ => None,
            })
            .flatten()
    }

    fn file_drag(hwnd: HWND, path: &Path) {
        if !held() {
            return;
        }
        match file_data(path) {
            Some(data) => drag(hwnd, &data),
            None => tracing::warn!("trascinamento di {} non avviato", path.display()),
        }
    }

    /// The modal drag of the shell: returns once dropped or given up.
    fn drag(hwnd: HWND, data: &Data) {
        // Already done by winit for the files dropped in; harmless again.
        // SAFETY: plain calls on the window's thread.
        unsafe {
            OleInitialize(std::ptr::null());
            let mut effect: DROPEFFECT = 0;
            let hr = SHDoDragDrop(
                hwnd,
                data.0,
                std::ptr::null_mut(),
                DROPEFFECT_COPY,
                &mut effect,
            );
            if hr < 0 {
                tracing::warn!("trascinamento fuori non riuscito: {hr:#x}");
            }
        }
    }

    /// The data object Explorer makes for the file at `path`.
    fn file_data(path: &Path) -> Option<Data> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: the item lists are made, used and freed here; the data
        // object copies them.
        unsafe {
            let full = ILCreateFromPathW(wide.as_ptr());
            if full.is_null() {
                return None;
            }
            let parent = ILClone(full);
            let child = ILFindLastID(full);
            let mut out: *mut c_void = std::ptr::null_mut();
            let hr = if !parent.is_null() && ILRemoveLastID(parent) != 0 {
                let items = [child as *const _];
                SHCreateDataObject(
                    parent,
                    1,
                    items.as_ptr(),
                    std::ptr::null_mut(),
                    &IID_IDATAOBJECT,
                    &mut out,
                )
            } else {
                -1
            };
            if !parent.is_null() {
                ILFree(parent);
            }
            ILFree(full);
            (hr >= 0 && !out.is_null()).then(|| Data(out))
        }
    }

    /// An empty data object of the shell, holding `text` as Unicode text.
    fn text_data(text: &str) -> Option<Data> {
        let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
        // SAFETY: the memory is allocated here and given to the data
        // object (released by it) only when SetData takes it.
        unsafe {
            let mut out: *mut c_void = std::ptr::null_mut();
            let hr = SHCreateDataObject(
                std::ptr::null(),
                0,
                std::ptr::null(),
                std::ptr::null_mut(),
                &IID_IDATAOBJECT,
                &mut out,
            );
            if hr < 0 || out.is_null() {
                return None;
            }
            let data = Data(out);
            let bytes = wide.len() * 2;
            let global = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if global.is_null() {
                return None;
            }
            let dst = GlobalLock(global) as *mut u16;
            if dst.is_null() {
                GlobalFree(global);
                return None;
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
            GlobalUnlock(global);
            let format = FormatEtc {
                cf_format: CF_UNICODETEXT,
                ptd: std::ptr::null_mut(),
                dw_aspect: DVASPECT_CONTENT,
                lindex: -1,
                tymed: TYMED_HGLOBAL,
            };
            let medium = StgMedium {
                tymed: TYMED_HGLOBAL,
                h_global: global,
                unk_for_release: std::ptr::null_mut(),
            };
            if (data.vtbl().set_data)(data.0, &format, &medium, 1) < 0 {
                GlobalFree(global);
                return None;
            }
            Some(data)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_path_becomes_a_uri_the_way_back_reads_it() {
        let p = Path::new("/home/anna/.local/share/trillo/file/copiati/b1/Preventivo 2026 è#1.pdf");
        let u = uri(p);
        assert_eq!(
            u,
            "file:///home/anna/.local/share/trillo/file/copiati/b1/Preventivo%202026%20%C3%A8%231.pdf"
        );
        assert_eq!(crate::wayland_drop::paths(&u), vec![p.to_path_buf()]);
    }
}
