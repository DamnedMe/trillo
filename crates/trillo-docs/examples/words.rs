//! Prints the text of every page of a PDF as it would be copied, and how
//! long reading it took: `cargo run --release -p trillo-docs --example words -- file.pdf`.
fn main() {
    let path = std::env::args().nth(1).expect("a PDF");
    let doc = trillo_docs::Document::open(std::fs::read(path).unwrap()).unwrap();
    for i in 0..doc.sizes().len() {
        let at = std::time::Instant::now();
        let words = doc.words(i).unwrap();
        println!(
            "--- page {} ({} characters, {:?})\n{}",
            i + 1,
            words.characters.len(),
            at.elapsed(),
            words.all()
        );
    }
}
