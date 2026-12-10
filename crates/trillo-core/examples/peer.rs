//! A computer that answers: the other half of the phone web app's test.
//!
//! ```sh
//! cargo run -p trillo-core --example peer -- http://127.0.0.1:8787 TEAM-CODE
//! ```
//!
//! It signs up as a new colleague, prints `pronto <its user id>`, waits for
//! somebody to write "ciao dal telefono" in a chat with it and answers
//! "ciao dal computer". The test in `web/tests` runs a browser as that
//! somebody: if the two understand each other, the engine compiled for the
//! browser speaks the same MLS and the same protocol as the desktop.

use std::time::{Duration, Instant};

use trillo_core::client::{Client, Update};
use trillo_core::content::Body;

const PATIENCE: Duration = Duration::from_secs(90);

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(server), Some(secret)) = (args.next(), args.next()) else {
        eprintln!("uso: peer SERVER CODICE-DEL-TEAM");
        std::process::exit(2);
    };
    let dir = tempfile::tempdir().expect("a scratch folder");
    let mut client = Client::register(dir.path(), &server, &secret, "Computer di prova", "PC")
        .expect("the computer signs up");
    println!("pronto {}", client.me());

    let started = Instant::now();
    while started.elapsed() < PATIENCE {
        for update in client.sync().expect("sync") {
            let Update::Message(message) = update else {
                continue;
            };
            let Body::Text { text, .. } = &message.content.body else {
                continue;
            };
            if text == "ciao dal telefono" && message.sender != client.me() {
                client
                    .send_text(&message.chat_id, "ciao dal computer")
                    .expect("the answer goes out");
                println!("risposto");
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    eprintln!(
        "nessun messaggio dal telefono in {} secondi",
        PATIENCE.as_secs()
    );
    std::process::exit(1);
}
