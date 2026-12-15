//! Draws every page of a PDF and says how long each took:
//! `cargo run --release -p trillo-docs --example draw -- file.pdf 800`.
fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("a PDF");
    let width: u32 = args.next().and_then(|w| w.parse().ok()).unwrap_or(800);
    let doc = trillo_docs::Document::open(std::fs::read(path).unwrap()).unwrap();
    for (i, size) in doc.sizes().iter().enumerate() {
        let at = std::time::Instant::now();
        let page = doc.draw(i, width).unwrap();
        println!(
            "{i}: {size:?} -> {}x{} in {:?}",
            page.width,
            page.height,
            at.elapsed()
        );
    }
}
