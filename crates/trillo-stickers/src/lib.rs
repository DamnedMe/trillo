//! Stickers made with Nano Banana, Google's image models of the Gemini API.
//!
//! Each person uses their own API key, so this crate talks to Google
//! directly and never to the Trillo server:
//!
//! 1. [`Gemini::image_models`] checks a key and lists the image models it
//!    can use, cheapest first (free: it generates nothing);
//! 2. [`Gemini::sticker`] asks for a picture of what the person described,
//!    drawn as a sticker on a flat green background (a few cents each);
//! 3. [`cutout::sticker_png`] removes that background, trims and shrinks the
//!    picture to a 512 pixel PNG with a transparent background, ready to be
//!    sent in a chat.
//!
//! The models cannot draw on a transparent background, hence the green.
//!
//! [`picture`] opens the stickers that arrive from colleagues, which are
//! checked before they are shown.

pub mod cutout;
mod gemini;
pub mod picture;
mod prompt;

pub use gemini::{DEFAULT_MODEL, Error, Gemini, Model};
pub use prompt::{STYLES, Style, prompt};
