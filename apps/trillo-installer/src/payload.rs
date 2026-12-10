//! The Trillo app carried inside the installer (see `build.rs`).

use std::io::Read;

use sha2::{Digest, Sha256};

static PACKED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.bin"));
static DIGEST: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.sha256"));
static SIZE: &[u8; 8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.size"));

/// Whether this build carries the app (development builds may not).
pub fn present() -> bool {
    !PACKED.is_empty()
}

/// The app's size once installed, in bytes.
pub fn size() -> u64 {
    u64::from_le_bytes(*SIZE)
}

/// Unpacks the app; `progress` gets 0 to 1 as it goes.
pub fn unpack(progress: &dyn Fn(f32)) -> std::io::Result<Vec<u8>> {
    let total = size().max(1);
    let mut out = Vec::with_capacity(total as usize);
    let mut z = flate2::read::DeflateDecoder::new(PACKED);
    let mut chunk = vec![0u8; 1 << 20];
    loop {
        let n = z.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        out.extend_from_slice(&chunk[..n]);
        progress(out.len() as f32 / total as f32);
    }
    Ok(out)
}

/// Whether the unpacked app is exactly the one built in CI.
pub fn intact(app: &[u8]) -> bool {
    app.len() as u64 == size() && Sha256::digest(app).as_slice() == DIGEST
}
