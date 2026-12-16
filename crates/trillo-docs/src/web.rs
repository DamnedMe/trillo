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

    /// The text of page `index`, where it sits (see [`crate::Words`]).
    pub fn words(&self, index: usize) -> Option<PageWords> {
        let words = self.document.words(index)?;
        let mut texts = Vec::with_capacity(words.characters.len());
        let mut boxes = Vec::with_capacity(words.characters.len() * 4);
        let mut gaps = Vec::with_capacity(words.characters.len());
        for c in words.characters {
            boxes.extend([c.left, c.top, c.right, c.bottom]);
            gaps.push(match c.gap {
                crate::Gap::None => 0,
                crate::Gap::Space => 1,
                crate::Gap::Line => 2,
            });
            texts.push(c.text);
        }
        Some(PageWords { texts, boxes, gaps })
    }
}

/// The characters of a page, in reading order: their text, their boxes
/// (left, top, right, bottom as shares of the page, four numbers each),
/// and what comes before each (0 nothing, 1 a space, 2 a new line).
#[wasm_bindgen]
pub struct PageWords {
    texts: Vec<String>,
    boxes: Vec<f32>,
    gaps: Vec<u8>,
}

#[wasm_bindgen]
impl PageWords {
    pub fn texts(&mut self) -> Vec<String> {
        std::mem::take(&mut self.texts)
    }
    pub fn boxes(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.boxes)
    }
    pub fn gaps(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.gaps)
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
