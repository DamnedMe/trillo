//! Compiles the window and packs Trillo inside the installer.
//!
//! `TRILLO_PAYLOAD` names the `trillo` (or `trillo.exe`) to install: CI
//! builds the app first, then this. Without it the installer still builds,
//! with nothing inside, and says so when asked to install (handy for
//! working on its window).

use std::io::Write;
use std::path::PathBuf;

use sha2::{Digest, Sha256};

fn main() {
    slint_build::compile_with_config(
        "ui/installer.slint",
        slint_build::CompilerConfiguration::new().with_style("fluent".into()),
    )
    .expect("the installer window must compile");

    println!("cargo:rerun-if-env-changed=TRILLO_PAYLOAD");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    let payload = std::env::var_os("TRILLO_PAYLOAD").filter(|p| !p.is_empty());
    let (packed, digest, size) = match payload {
        Some(path) => {
            println!("cargo:rerun-if-changed={}", PathBuf::from(&path).display());
            let bytes = std::fs::read(&path).expect("TRILLO_PAYLOAD must name the built app");
            let mut z = flate2::write::DeflateEncoder::new(vec![], flate2::Compression::best());
            z.write_all(&bytes).expect("compress");
            let packed = z.finish().expect("compress");
            (packed, Sha256::digest(&bytes).to_vec(), bytes.len() as u64)
        }
        None => (vec![], vec![0; 32], 0),
    };
    std::fs::write(out.join("payload.bin"), packed).expect("write payload");
    std::fs::write(out.join("payload.sha256"), digest).expect("write digest");
    std::fs::write(out.join("payload.size"), size.to_le_bytes()).expect("write size");

    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set("ProductName", "Trillo");
        res.set("FileDescription", "Installa Trillo");
        res.set_icon("../trillo-desktop/assets/trillo.ico");
        // Runs as the person who opened it: it installs in their own folder,
        // so Windows must not ask for an administrator.
        res.set_manifest(
            r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
</assembly>"#,
        );
        res.compile().expect("Windows resources");
    }
}
