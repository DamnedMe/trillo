//! Files dragged onto the window on a Wayland desktop (the default on
//! Ubuntu, Fedora and most Linux PCs today).
//!
//! winit passes on files dragged from a folder on Windows, macOS and X11,
//! but not on Wayland: there nothing reached Trillo. So Trillo listens for
//! them itself, on the window's own Wayland connection with a queue and a
//! thread of its own (as the clipboard does): when the files are held over
//! the main window it says it wants them, keeps where the mouse is, and on
//! the drop reads the list of files from the program they come from.
//!
//! Wayland also tells where the mouse is during the drag, so the files land
//! in the chat under it, as on Windows.

use std::ffi::OsString;
use std::io::Read;
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use wayland_backend::client::Backend;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_data_device::{self, WlDataDevice};
use wayland_client::protocol::wl_data_device_manager::{DndAction, WlDataDeviceManager};
use wayland_client::protocol::wl_data_offer::{self, WlDataOffer};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};

/// What happens to a drag of files over the main window.
pub enum Drag {
    /// Files came over the window.
    Over,
    /// They left without being dropped.
    Gone,
    /// They were dropped: the files, in order.
    Dropped(Vec<PathBuf>),
}

/// The list of files, as file managers offer it.
const URI_LIST: &str = "text/uri-list";

/// The main window's surface (its `wl_surface` pointer), 0 before it shows.
/// Closing into the icon next to the clock destroys the window and opening
/// it makes a new one, so this follows it.
static SURFACE: AtomicUsize = AtomicUsize::new(0);
/// Where the mouse is over the window during a drag, in the surface's own
/// coordinates (the window's size before Trillo's zoom).
static WHERE: Mutex<Option<(f64, f64)>> = Mutex::new(None);
static STARTED: AtomicBool = AtomicBool::new(false);

/// Follows the main window and, the first time it is on a Wayland desktop,
/// starts listening. `emit` runs on the listening thread. Returns quietly
/// on X11, where winit passes the files on itself.
pub fn watch(window: &slint::Window, emit: impl Fn(Drag) + Send + 'static) {
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    use slint::winit_030::WinitWindowAccessor;
    let handles = window
        .with_winit_window(|w| {
            let display = match w.display_handle().ok()?.as_raw() {
                RawDisplayHandle::Wayland(d) => d.display.as_ptr() as usize,
                _ => return None,
            };
            let surface = match w.window_handle().ok()?.as_raw() {
                RawWindowHandle::Wayland(s) => s.surface.as_ptr() as usize,
                _ => return None,
            };
            Some((display, surface))
        })
        .flatten();
    let Some((display, surface)) = handles else {
        return;
    };
    SURFACE.store(surface, Ordering::Relaxed);
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    // SAFETY: the display is winit's connection, which lives as long as the
    // event loop, that is as long as the app.
    let backend = unsafe { Backend::from_foreign_display(display as *mut _) };
    let connection = Connection::from_backend(backend);
    let spawned = std::thread::Builder::new()
        .name("trascina-wayland".into())
        .spawn(move || {
            if let Err(e) = listen(connection, Box::new(emit)) {
                tracing::warn!("trascinamento dei file su Wayland non disponibile: {e}");
            }
        });
    if spawned.is_err() {
        STARTED.store(false, Ordering::Relaxed);
    }
}

/// Where the mouse is during a drag, in the window's surface coordinates
/// (None: no drag over the window).
pub fn pointer() -> Option<(f64, f64)> {
    *WHERE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The dropped files were handed on: the point of the drop is not needed.
pub fn forget() {
    set_pointer(None);
}

fn set_pointer(at: Option<(f64, f64)>) {
    *WHERE.lock().unwrap_or_else(|e| e.into_inner()) = at;
}

struct State {
    connection: Connection,
    emit: Arc<dyn Fn(Drag) + Send + Sync>,
    /// The offer of the drag now over one of Trillo's windows.
    offer: Option<WlDataOffer>,
    /// Whether it is over the main window and holds files.
    taken: bool,
    /// The last offer of the clipboard, destroyed when another comes.
    selection: Option<WlDataOffer>,
}

fn listen(
    connection: Connection,
    emit: Box<dyn Fn(Drag) + Send>,
) -> Result<(), Box<dyn std::error::Error>> {
    let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
    let qh = queue.handle();
    let manager: WlDataDeviceManager = globals.bind(&qh, 1..=3, ())?;
    let seat: WlSeat = globals.bind(&qh, 1..=1, ())?;
    let _device = manager.get_data_device(&seat, &qh, ());
    let emit = Mutex::new(emit);
    let mut state = State {
        connection,
        emit: Arc::new(move |d| (emit.lock().unwrap_or_else(|e| e.into_inner()))(d)),
        offer: None,
        taken: false,
        selection: None,
    };
    loop {
        queue.blocking_dispatch(&mut state)?;
    }
}

/// The types an offer comes in, as the source announces them.
#[derive(Default)]
struct Types(Mutex<Vec<String>>);

impl Types {
    fn has(&self, mime: &str) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|t| t == mime)
    }
}

impl State {
    /// The drag left, or ended: its offer goes.
    fn end(&mut self) {
        if let Some(offer) = self.offer.take() {
            offer.destroy();
        }
        // After a drop the point stays until the files are handed on (see
        // `forget`), so that they go to the chat under it.
        if std::mem::take(&mut self.taken) {
            set_pointer(None);
            (self.emit)(Drag::Gone);
        }
    }
}

impl Dispatch<WlDataDevice, ()> for State {
    event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, Types::default())
    ]);

    fn event(
        state: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::Enter {
                serial,
                surface,
                x,
                y,
                id,
            } => {
                state.end();
                let Some(offer) = id else { return };
                let main = surface.id().as_ptr() as usize == SURFACE.load(Ordering::Relaxed);
                let files = offer.data::<Types>().is_some_and(|t| t.has(URI_LIST));
                if main && files {
                    offer.accept(serial, Some(URI_LIST.into()));
                    if offer.version() >= 3 {
                        offer.set_actions(DndAction::Copy, DndAction::Copy);
                    }
                    state.taken = true;
                    set_pointer(Some((x, y)));
                    (state.emit)(Drag::Over);
                } else {
                    // Not files, or over another window (a call): refused.
                    offer.accept(serial, None);
                    if offer.version() >= 3 {
                        offer.set_actions(DndAction::empty(), DndAction::None);
                    }
                }
                state.offer = Some(offer);
            }
            wl_data_device::Event::Motion { x, y, .. } => {
                if state.taken {
                    set_pointer(Some((x, y)));
                }
            }
            wl_data_device::Event::Leave => state.end(),
            wl_data_device::Event::Drop => {
                let offer = state.offer.take();
                let taken = std::mem::take(&mut state.taken);
                match offer {
                    Some(offer) if taken => {
                        receive(offer, state.connection.clone(), state.emit.clone())
                    }
                    Some(offer) => offer.destroy(),
                    None => {}
                }
            }
            wl_data_device::Event::Selection { id } => {
                if let Some(old) = std::mem::replace(&mut state.selection, id) {
                    old.destroy();
                }
            }
            _ => {}
        }
    }
}

/// Reads the dropped list of files, on a thread of its own: the program
/// they come from writes it when it gets to it, and a slow or stuck one
/// must not stop the next drag.
fn receive(offer: WlDataOffer, connection: Connection, emit: Arc<dyn Fn(Drag) + Send + Sync>) {
    let read = move || -> std::io::Result<Vec<PathBuf>> {
        let (mut reader, writer) = std::io::pipe()?;
        offer.receive(URI_LIST.into(), writer.as_fd());
        drop(writer);
        connection.flush().map_err(std::io::Error::other)?;
        let mut bytes = Vec::new();
        let read = reader.read_to_end(&mut bytes);
        if offer.version() >= 3 {
            offer.finish();
        }
        offer.destroy();
        let _ = connection.flush();
        read?;
        Ok(paths(&String::from_utf8_lossy(&bytes)))
    };
    let _ = std::thread::Builder::new()
        .name("trascina-file".into())
        .spawn(move || {
            let files = read().unwrap_or_else(|e| {
                tracing::warn!("file trascinati non letti: {e}");
                Vec::new()
            });
            (emit)(Drag::Dropped(files));
        });
}

/// The local files of a `text/uri-list` (RFC 2483): one URI a line, lines
/// starting with # are comments. Other URIs (a web page) are left out.
pub fn paths(list: &str) -> Vec<PathBuf> {
    list.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let rest = l.strip_prefix("file://")?;
            // file:///home/… or file://host/home/…: the path starts at the
            // first slash after the host.
            let path = &rest[rest.find('/')?..];
            Some(PathBuf::from(OsString::from_vec(unescape(path))))
        })
        .collect()
}

/// Undoes the %XX escapes of a URI, byte by byte (names need not be UTF-8).
fn unescape(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

impl Dispatch<WlDataOffer, Types> for State {
    fn event(
        _: &mut Self,
        _: &WlDataOffer,
        event: wl_data_offer::Event,
        types: &Types,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_offer::Event::Offer { mime_type } = event {
            types
                .0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(mime_type);
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(
        _: &mut Self,
        _: &WlSeat,
        _: wayland_client::protocol::wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlDataDeviceManager, ()> for State {
    fn event(
        _: &mut Self,
        _: &WlDataDeviceManager,
        _: wayland_client::protocol::wl_data_device_manager::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_uri_list_gives_the_local_files() {
        let list = "# da Nautilus\r\nfile:///home/anna/Documenti/Preventivo%202026.pdf\r\n\
                    file://pc-anna/home/anna/foto%C3%A8.jpg\r\nhttps://example.com/x\r\n\r\n";
        assert_eq!(
            paths(list),
            vec![
                PathBuf::from("/home/anna/Documenti/Preventivo 2026.pdf"),
                PathBuf::from("/home/anna/fotoè.jpg"),
            ]
        );
    }

    #[test]
    fn a_broken_escape_is_kept_as_it_is() {
        assert_eq!(unescape("/a%2"), b"/a%2");
        assert_eq!(unescape("/a%zz"), b"/a%zz");
        assert_eq!(unescape("/100%25"), b"/100%");
    }
}
