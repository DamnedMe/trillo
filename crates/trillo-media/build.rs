//! Links GIO on Linux for LiveKit's screen sharing.
//!
//! libwebrtc talks to the xdg-desktop-portal (Wayland screen capture) through
//! GIO, but webrtc-sys only uses its headers and leaves linking to the app.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let linux = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux");
    let livekit = std::env::var_os("CARGO_FEATURE_LIVEKIT").is_some();
    // docs.rs-style type checks (DOCS_RS=1) skip linking altogether.
    let docs = std::env::var_os("DOCS_RS").is_some();
    if linux && livekit && !docs {
        // gio-2.0 also pulls in gobject-2.0 and glib-2.0.
        if let Err(e) = pkg_config::probe_library("gio-2.0") {
            panic!("serve la libreria di sviluppo di GIO (libglib2.0-dev / glib2): {e}");
        }
    }
}
