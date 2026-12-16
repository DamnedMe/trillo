//! The phone's document reader: what crosses the WebAssembly border.
//!
//! It runs in a worker of its own (web/src/docs/worker.ts), apart from the
//! engine, so a long page never holds up the chats, and a PDF that breaks
//! the reader breaks only that worker.

use wasm_bindgen::prelude::*;

/// An open PDF, for the page.
#[wasm_bindgen]
pub struct Pdf {
    document: crate::Document,
}

#[wasm_bindgen]
impl Pdf {
    /// Opens a PDF; throws, in words for the person, when it cannot be read.
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: Vec<u8>) -> Result<Pdf, JsError> {
        crate::Document::open(bytes)
            .map(|document| Pdf { document })
            .map_err(|e| JsError::new(&e.to_string()))
    }

    /// Every page's width and height in points, one after the other.
    pub fn sizes(&self) -> Vec<f32> {
        self.document
            .sizes()
            .into_iter()
            .flat_map(|(w, h)| [w, h])
            .collect()
    }

    /// Draws page `index` (from 0) `width` pixels wide.
    pub fn draw(&mut self, index: usize, width: u32) -> Option<Page> {
        self.document.draw(index, width).map(|p| Page {
            width: p.width,
            height: p.height,
            rgba: p.rgba,
        })
    }
}

/// A drawn page.
#[wasm_bindgen]
pub struct Page {
    pub width: u32,
    pub height: u32,
    rgba: Vec<u8>,
}

#[wasm_bindgen]
impl Page {
    /// The pixels, RGBA (handed over: a second call gives nothing).
    pub fn take(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.rgba)
    }
}
