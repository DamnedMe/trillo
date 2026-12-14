//! Link previews made on this computer: the page is read from here, never
//! by the server, and what it says travels encrypted inside the message
//! (ADR 017).

use std::io::Read;
use std::time::Duration;

use image::ImageEncoder;
use trillo_core::links;
use ureq::ResponseExt;

pub use trillo_core::links::{domain, find, first};

/// What is read of a page, the largest picture downloaded, and the side of
/// the small copy that travels with the message.
const PAGE_MAX: u64 = 1024 * 1024;
const IMAGE_MAX: u64 = 5 * 1024 * 1024;
const SIDE: u32 = 720;
const AGENT: &str = "Mozilla/5.0 (compatible; TrilloLinkPreview/1.0)";

/// A page read and its picture made small (JPEG).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    pub url: String,
    pub title: String,
    pub description: String,
    pub site: String,
    pub image: Option<Vec<u8>>,
}

/// Reads `url` (blocking, a few seconds at most). None when there is
/// nothing to show.
pub fn fetch(url: &str) -> Option<Fetched> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(4)))
        .timeout_global(Some(Duration::from_secs(8)))
        .max_redirects(5)
        .user_agent(AGENT)
        .build()
        .into();
    let res = agent
        .get(url)
        .header("accept", "text/html,application/xhtml+xml")
        .header("accept-language", "it-IT,it;q=0.9,en;q=0.6")
        .call()
        .ok()?;
    let kind = res
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    if !kind.contains("html") {
        return None;
    }
    let landed = res.get_uri().to_string();
    let mut html = Vec::new();
    res.into_body()
        .into_reader()
        .take(PAGE_MAX)
        .read_to_end(&mut html)
        .ok()?;
    let page = links::read_page(&String::from_utf8_lossy(&html), &landed)?;
    let image = page.image.as_deref().and_then(|src| picture(&agent, src));
    Some(Fetched {
        url: url.to_string(),
        title: page.title,
        description: page.description,
        site: page.site,
        image,
    })
}

fn picture(agent: &ureq::Agent, src: &str) -> Option<Vec<u8>> {
    let res = agent.get(src).header("accept", "image/*").call().ok()?;
    let mut bytes = Vec::new();
    res.into_body()
        .into_reader()
        .take(IMAGE_MAX + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > IMAGE_MAX {
        return None;
    }
    small(&bytes)
}

/// The picture at most `SIDE` pixels wide or tall, as a JPEG.
pub fn small(bytes: &[u8]) -> Option<Vec<u8>> {
    let picture = image::load_from_memory(bytes).ok()?;
    if picture.width() < 32 || picture.height() < 32 {
        return None;
    }
    let picture = if picture.width() > SIDE || picture.height() > SIDE {
        picture.thumbnail(SIDE, SIDE)
    } else {
        picture
    };
    let rgb = picture.to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82)
        .write_image(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            image::ExtendedColorType::Rgb8,
        )
        .ok()?;
    Some(out)
}

/// Markdown for a message's text, with its links clickable. Every other
/// character is escaped, so what someone typed never turns into styling.
pub fn markdown(text: &str) -> String {
    let found = links::find(text);
    let mut out = String::with_capacity(text.len() + 16);
    let mut at = 0;
    for f in &found {
        escape(&text[at..f.start], &mut out);
        out.push('[');
        escape(&text[f.start..f.end], &mut out);
        out.push_str("](<");
        out.push_str(&f.url.replace(['<', '>', ' '], ""));
        out.push_str(">)");
        at = f.end;
    }
    escape(&text[at..], &mut out);
    out
}

fn escape(text: &str, out: &mut String) {
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        // Leading spaces would make a code block.
        for c in line.trim_start().chars() {
            if c.is_ascii_punctuation() {
                out.push('\\');
            }
            out.push(c);
        }
    }
}

/// Whether `url` may be opened from a message: only web addresses.
pub fn openable(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://"))
        && !url.contains(char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_escapes_and_links() {
        assert_eq!(
            markdown("# *ciao* vedi trillo.app/a_b."),
            "\\# \\*ciao\\* vedi [trillo\\.app\\/a\\_b](<https://trillo.app/a_b>)\\."
        );
        assert_eq!(markdown("a\n  - b"), "a\n\\- b");
        for text in [
            "# titolo",
            "> citazione",
            "1. uno\n2. due",
            "    codice",
            "---",
            "<b>x</b>",
            "![x](y)",
        ] {
            assert!(
                slint::StyledText::from_markdown(&markdown(text)).is_ok(),
                "{text}"
            );
        }
        assert!(openable("https://a.it/x"));
        assert!(!openable("file:///etc/passwd"));
        assert!(!openable("javascript:alert(1)"));
    }

    #[test]
    fn pictures_are_made_small() {
        let big = image::RgbImage::from_pixel(1600, 900, image::Rgb([200, 30, 120]));
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(big.as_raw(), 1600, 900, image::ExtendedColorType::Rgb8)
            .unwrap();
        let jpeg = small(&png).unwrap();
        let back = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((back.width(), back.height()), (720, 405));
        assert_eq!(small(b"not a picture"), None);
    }
}
