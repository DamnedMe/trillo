//! `GET /api/v1/preview?url=…`: reads a page for a phone, which cannot read
//! other sites from the browser. The computer reads pages itself.
//!
//! The server sees the address it is asked for, and only that: nothing is
//! stored and the address is never written to the log (ADR 017).

use trillo_protocol::api::PagePreview;
use trillo_protocol::links;
use worker::{Fetch, Headers, Method, Request, RequestInit, Response};

/// What is read of a page (its head is at the top) and the largest picture.
const PAGE_MAX: usize = 1024 * 1024;
const IMAGE_MAX: usize = 3 * 1024 * 1024;
const AGENT: &str = "Mozilla/5.0 (compatible; TrilloLinkPreview/1.0)";

/// None when the address is not a link Trillo would show, or the page has
/// nothing to show.
pub async fn read(url: &str) -> Option<PagePreview> {
    // Only what the apps themselves recognise as a link: http(s) and a
    // public-looking name, never an address of the server's own network.
    if links::find(url).first().map(|f| f.url.as_str()) != Some(url) {
        return None;
    }
    let mut res = get(url, "text/html,application/xhtml+xml").await?;
    let kind = res
        .headers()
        .get("content-type")
        .ok()
        .flatten()
        .unwrap_or_default();
    if !kind.contains("html") {
        return None;
    }
    let mut bytes = res.bytes().await.ok()?;
    bytes.truncate(PAGE_MAX);
    // Relative pictures are taken relative to the address asked for (the
    // worker crate does not say where a redirect led; og:image is absolute
    // on nearly every site).
    let page = links::read_page(&String::from_utf8_lossy(&bytes), url)?;
    let (image, image_mime) = match &page.image {
        Some(src) => picture(src).await.unwrap_or_default(),
        None => Default::default(),
    };
    Some(PagePreview {
        url: url.to_string(),
        title: page.title,
        description: page.description,
        site: page.site,
        image,
        image_mime,
    })
}

async fn picture(src: &str) -> Option<(Vec<u8>, String)> {
    let mut res = get(src, "image/*").await?;
    let mime = res
        .headers()
        .get("content-type")
        .ok()
        .flatten()
        .unwrap_or_default();
    if !mime.starts_with("image/") || mime.contains("svg") {
        return None;
    }
    let bytes = res.bytes().await.ok()?;
    (bytes.len() <= IMAGE_MAX).then_some((bytes, mime))
}

async fn get(url: &str, accept: &str) -> Option<Response> {
    let headers = Headers::new();
    headers.set("user-agent", AGENT).ok()?;
    headers.set("accept", accept).ok()?;
    headers
        .set("accept-language", "it-IT,it;q=0.9,en;q=0.6")
        .ok()?;
    let mut init = RequestInit::new();
    init.with_method(Method::Get).with_headers(headers);
    let request = Request::new_with_init(url, &init).ok()?;
    let res = Fetch::Request(request).send().await.ok()?;
    (res.status_code() == 200).then_some(res)
}
