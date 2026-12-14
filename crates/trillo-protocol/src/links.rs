//! Links in a message: where they are in the text, and what a page says
//! about itself (for the preview card).
//!
//! Only pure functions live here, so the computer, the phone and the server
//! (which fetches previews for the phone) follow the same rules. Downloading
//! a page is the caller's job.

/// A link found in a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Byte range of the link in the text, as it was written.
    pub start: usize,
    pub end: usize,
    /// The address to open, always with its scheme.
    pub url: String,
}

/// Endings that make a bare `name.ending/…` a link without `https://`.
/// A short list on purpose: "file.txt" or "v1.2" must stay text.
const ENDINGS: &[&str] = &[
    "com", "it", "org", "net", "io", "app", "dev", "eu", "co", "uk", "de", "fr", "es", "ch", "at",
    "be", "nl", "info", "me", "ai", "tv", "gov", "edu", "ly", "gg", "xyz", "cloud", "tech", "news",
    "page", "site", "online", "store", "shop", "blog", "studio", "design", "link", "live", "us",
    "ca", "sm", "va", "pt", "pl", "se", "no", "dk", "fi", "ie", "gr",
];

/// Every link in `text`, in order: addresses with `http://` or `https://`,
/// ones that start with `www.`, and bare ones like `trillo.app/blog`.
pub fn find(text: &str) -> Vec<Found> {
    let mut out = Vec::new();
    let mut at = 0;
    for word in text.split_inclusive(char::is_whitespace) {
        let start = at;
        at += word.len();
        let word = word.trim_end_matches(char::is_whitespace);
        // Brackets and quotes around a link are not part of it.
        let lead = word.len()
            - word
                .trim_start_matches(['(', '<', '"', '\'', '«', '[', '“'])
                .len();
        let mut core = &word[lead..];
        loop {
            let trimmed = core
                .trim_end_matches(['.', ',', ';', ':', '!', '?', '>', '"', '\'', '»', ']', '”']);
            // A closing bracket stays when the link opened one (Wikipedia).
            let trimmed = match trimmed.strip_suffix(')') {
                Some(less) if less.matches('(').count() < trimmed.matches(')').count() => less,
                _ => trimmed,
            };
            if trimmed.len() == core.len() {
                break;
            }
            core = trimmed;
        }
        if let Some(url) = address(core) {
            out.push(Found {
                start: start + lead,
                end: start + lead + core.len(),
                url,
            });
        }
    }
    out
}

/// The first link in `text`, the one that gets a preview.
pub fn first(text: &str) -> Option<String> {
    find(text).into_iter().next().map(|f| f.url)
}

/// The address to open for `word`, when it is a link.
fn address(word: &str) -> Option<String> {
    let lower = word.to_ascii_lowercase();
    let (url, rest) = if lower.starts_with("https://") || lower.starts_with("http://") {
        let cut = word.find("://")? + 3;
        (word.to_string(), &word[cut..])
    } else {
        // "www.example.com" and bare "example.com" both open over https.
        (format!("https://{word}"), word)
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    // "name:password@host" hides where a link really goes.
    if authority.contains('@') || authority.is_empty() {
        return None;
    }
    let host = authority.rsplit_once(':').map_or(authority, |(h, port)| {
        if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) {
            h
        } else {
            authority
        }
    });
    let labels: Vec<&str> = host.split('.').collect();
    let well_formed = labels.len() >= 2
        && labels.iter().all(|l| {
            !l.is_empty()
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.chars().all(|c| c.is_alphanumeric() || c == '-')
        });
    if !well_formed {
        return None;
    }
    let ending = labels.last()?.to_lowercase();
    if !ending.chars().all(char::is_alphabetic) || ending.chars().count() < 2 {
        return None;
    }
    let explicit = lower.starts_with("http") || lower.starts_with("www.");
    if !explicit && !ENDINGS.contains(&ending.as_str()) {
        return None;
    }
    Some(url)
}

/// The domain of an address, without `www.`: "trillo.app".
pub fn domain(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#', ':']).next().unwrap_or_default();
    host.strip_prefix("www.").unwrap_or(host).to_lowercase()
}

/// What a page says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Page {
    pub title: String,
    pub description: String,
    pub site: String,
    /// Absolute address of the page's picture.
    pub image: Option<String>,
}

/// The longest title and description kept, in characters.
const TITLE_MAX: usize = 140;
const DESCRIPTION_MAX: usize = 300;

/// Reads the Open Graph tags (and the plain `<title>` and description as a
/// fallback) of the page at `url`. None when it has no title at all.
pub fn read_page(html: &str, url: &str) -> Option<Page> {
    // What a preview needs is in the head; the body can be huge.
    let head = match find_ci(html, "</head") {
        Some(end) => &html[..end],
        None => html,
    };
    let og = |key: &str| -> Option<String> {
        meta(head, key).map(|v| clean(&v)).filter(|v| !v.is_empty())
    };
    let title = og("og:title").or_else(|| og("twitter:title")).or_else(|| {
        tag_text(head, "title")
            .map(|t| clean(&t))
            .filter(|t| !t.is_empty())
    })?;
    let description = og("og:description")
        .or_else(|| og("twitter:description"))
        .or_else(|| og("description"))
        .unwrap_or_default();
    let site = og("og:site_name").unwrap_or_else(|| domain(url));
    let image = og("og:image:secure_url")
        .or_else(|| og("og:image"))
        .or_else(|| og("twitter:image"))
        .and_then(|i| absolute(&i, url));
    Some(Page {
        title: cut(&title, TITLE_MAX),
        description: cut(&description, DESCRIPTION_MAX),
        site: cut(&site, 60),
        image,
    })
}

/// The value of `<meta property|name="key" content="…">`.
fn meta(head: &str, key: &str) -> Option<String> {
    let mut from = 0;
    while let Some(i) = find_ci(&head[from..], "<meta") {
        let start = from + i;
        let end = head[start..].find('>').map_or(head.len(), |e| start + e);
        let attrs = attributes(&head[start + 5..end]);
        let named = attrs.iter().any(|(k, v)| {
            (k == "property" || k == "name" || k == "itemprop") && v.eq_ignore_ascii_case(key)
        });
        if named && let Some((_, v)) = attrs.iter().find(|(k, _)| k == "content") {
            return Some(v.clone());
        }
        from = end.max(start + 5);
        if from >= head.len() {
            break;
        }
    }
    None
}

/// The attributes of one tag: lower-case names, decoded values.
fn attributes(tag: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let b = tag.as_bytes();
    let mut i = 0;
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        let name_start = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'=' && b[i] != b'/' {
            i += 1;
        }
        let name = tag[name_start..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < b.len() && b[i] == b'=' {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < b.len() && (b[i] == b'"' || b[i] == b'\'') {
                let q = b[i];
                let v_start = i + 1;
                i = v_start;
                while i < b.len() && b[i] != q {
                    i += 1;
                }
                value = tag[v_start..i.min(b.len())].to_string();
                i += 1;
            } else {
                let v_start = i;
                while i < b.len() && !b[i].is_ascii_whitespace() {
                    i += 1;
                }
                value = tag[v_start..i].to_string();
            }
        }
        if !name.is_empty() {
            out.push((name, decode(&value)));
        } else if i == name_start {
            i += 1;
        }
    }
    out
}

/// The text inside the first `<name>…</name>`.
fn tag_text(html: &str, name: &str) -> Option<String> {
    let open = find_ci(html, &format!("<{name}"))?;
    let body = open + html[open..].find('>')? + 1;
    let close = find_ci(&html[body..], &format!("</{name}")).map_or(html.len(), |c| body + c);
    Some(decode(&html[body..close]))
}

/// Case-insensitive search for an ASCII needle.
fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    let n = needle.as_bytes();
    hay.as_bytes()
        .windows(n.len())
        .position(|w| w.eq_ignore_ascii_case(n))
}

/// HTML character references in attribute values and titles.
fn decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(semi) = rest[..rest.len().min(12)].find(';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..semi];
        let ch = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ => entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// One line, spaces collapsed.
fn clean(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cut(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max - 1).collect();
    out = out.trim_end().to_string();
    out.push('…');
    out
}

/// `image` made absolute against the page at `page`; only http(s).
fn absolute(image: &str, page: &str) -> Option<String> {
    let image = image.trim();
    let lower = image.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return Some(image.to_string());
    }
    if lower.contains(':') && !lower.starts_with('/') && lower.find(':') < lower.find('/') {
        // data:, javascript: and the like.
        return None;
    }
    let (scheme, rest) = page.split_once("://")?;
    if let Some(net) = image.strip_prefix("//") {
        return Some(format!("{scheme}://{net}"));
    }
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let origin = format!("{scheme}://{}", &rest[..host_end]);
    if image.starts_with('/') {
        return Some(format!("{origin}{image}"));
    }
    let path = &rest[host_end..];
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let dir = path.rfind('/').map_or("/", |i| &path[..=i]);
    Some(format!("{origin}{dir}{image}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn urls(text: &str) -> Vec<String> {
        find(text).into_iter().map(|f| f.url).collect()
    }

    #[test]
    fn finds_links_and_leaves_the_rest() {
        assert_eq!(
            urls("Ecco l'articolo: trillo.app/blog/novita-dicembre."),
            ["https://trillo.app/blog/novita-dicembre"]
        );
        assert_eq!(
            urls("vedi https://Example.org/a?b=1#c, poi"),
            ["https://Example.org/a?b=1#c"]
        );
        assert_eq!(urls("(www.rust-lang.org)"), ["https://www.rust-lang.org"]);
        assert_eq!(
            urls("https://it.wikipedia.org/wiki/Trillo_(musica)"),
            ["https://it.wikipedia.org/wiki/Trillo_(musica)"]
        );
        assert_eq!(urls("http://localhost:8080/x"), Vec::<String>::new());
        assert_eq!(urls("http://192.168.1.10:8080/x"), Vec::<String>::new());
        for text in [
            "file.txt",
            "versione 1.2.3",
            "mario@rossi.it",
            "ciao.",
            "a..b.com",
            "https://user@evil.com",
        ] {
            assert!(urls(text).is_empty(), "{text}");
        }
        let text = "due: trillo.app e doc.rust-lang.org/book";
        let found = find(text);
        assert_eq!(&text[found[0].start..found[0].end], "trillo.app");
        assert_eq!(
            &text[found[1].start..found[1].end],
            "doc.rust-lang.org/book"
        );
        assert_eq!(first("niente qui"), None);
        assert_eq!(domain("https://www.YouTube.com/watch?v=1"), "youtube.com");
    }

    #[test]
    fn reads_open_graph_then_falls_back() {
        let html = r#"<html><head>
            <title>Ignorato</title>
            <meta property="og:title" content="Le novit&agrave; &amp; altro">
            <meta name='description' content='Due righe'>
            <META PROPERTY="og:image" CONTENT="/img/a.png" />
            <meta property="og:site_name" content="Trillo">
            </head><body><meta property="og:title" content="nel corpo"></body>"#;
        let page = read_page(html, "https://trillo.app/blog/x?y").unwrap();
        // Unknown named entities stay as they are.
        assert_eq!(page.title, "Le novit&agrave; & altro");
        assert_eq!(page.description, "Due righe");
        assert_eq!(page.site, "Trillo");
        assert_eq!(page.image.as_deref(), Some("https://trillo.app/img/a.png"));

        let plain = read_page(
            "<title>\n  Solo  titolo &#8211; ok </title>",
            "https://www.esempio.it/a/b",
        )
        .unwrap();
        assert_eq!(plain.title, "Solo titolo – ok");
        assert_eq!(plain.site, "esempio.it");
        assert_eq!(plain.image, None);
        assert_eq!(read_page("<p>nulla</p>", "https://a.it"), None);

        assert_eq!(
            absolute("x.jpg", "https://a.it/b/c.html").as_deref(),
            Some("https://a.it/b/x.jpg")
        );
        assert_eq!(
            absolute("//cdn.a.it/x.jpg", "https://a.it/").as_deref(),
            Some("https://cdn.a.it/x.jpg")
        );
        assert_eq!(absolute("data:image/png;base64,AA", "https://a.it/"), None);
        assert_eq!(cut("abcdef", 4), "abc…");
    }
}
