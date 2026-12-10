//! Tries the cut-out on a picture, without calling Google:
//!
//!     cargo run -p trillo-stickers --example cutout -- picture.png sticker.png

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(from), Some(to)) = (args.next(), args.next()) else {
        eprintln!("uso: cutout IMMAGINE ADESIVO.png");
        std::process::exit(2);
    };
    let picture = std::fs::read(&from).expect("the picture can be read");
    match trillo_stickers::cutout::sticker_png(&picture) {
        Ok(png) => {
            std::fs::write(&to, &png).expect("the sticker can be written");
            println!("{to}: {} KB", png.len() / 1024);
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}
