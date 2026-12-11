//! A computer that answers: the other half of the phone web app's tests.
//!
//! ```sh
//! cargo run -p trillo-core --example peer -- http://127.0.0.1:8787 TEAM-CODE [collega]
//! ```
//!
//! It signs up as a new colleague and prints `pronto <its user id>`.
//!
//! Without `collega` it waits for somebody to write "ciao dal telefono" in
//! a chat with it and answers "ciao dal computer". The test in `web/tests`
//! runs a browser as that somebody: if the two understand each other, the
//! engine compiled for the browser speaks the same MLS and the same
//! protocol as the desktop.
//!
//! With `collega` it is the computer of somebody who links a phone: it
//! opens a chat of its own, prints `collega <code of the QR>`, says yes to
//! the device that read it (printing `codice <the six digits>`), hands it
//! the chats so far (printing `cronologia <how many messages>`), then waits
//! for "ciao dal telefono" from its own account and answers. The browser of
//! the test is that phone.

use std::time::{Duration, Instant};

use trillo_core::client::{Client, LinkProgress, Update};
use trillo_core::content::Body;
use trillo_protocol::api::ChatKind;

const PATIENCE: Duration = Duration::from_secs(90);

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(server), Some(secret)) = (args.next(), args.next()) else {
        eprintln!("uso: peer SERVER CODICE-DEL-TEAM [collega]");
        std::process::exit(2);
    };
    let link = args.next().as_deref() == Some("collega");
    let dir = tempfile::tempdir().expect("a scratch folder");
    let mut client = Client::register(dir.path(), &server, &secret, "Computer di prova", "PC")
        .expect("the computer signs up");
    println!("pronto {}", client.me());
    let started = Instant::now();

    if link {
        client.sync().expect("sync");
        let notes = client
            .create_chat(ChatKind::Group, &[], Some("Appunti"))
            .expect("a chat of its own");
        client
            .send_text(&notes, "scritto prima del telefono")
            .expect("a note");
        let offer = client.offer_link().expect("a request to link");
        println!("collega {}", offer.code());
        loop {
            match client.link_progress(&offer).expect("the request's state") {
                LinkProgress::Asked { code, .. } => {
                    println!("codice {code}");
                    let phone = client
                        .answer_link(&offer, true)
                        .expect("the yes")
                        .expect("the new device's id");
                    // The phone needs a moment to come in with its keys.
                    let handed = loop {
                        match client.hand_history(&offer, &phone).expect("the history") {
                            Some(size) => break size,
                            None if started.elapsed() < PATIENCE => {
                                std::thread::sleep(Duration::from_millis(250));
                            }
                            None => {
                                eprintln!("il telefono non si è presentato");
                                std::process::exit(1);
                            }
                        }
                    };
                    println!("cronologia {}", handed.messages);
                    break;
                }
                LinkProgress::Waiting if started.elapsed() < PATIENCE => {
                    std::thread::sleep(Duration::from_millis(250));
                }
                other => {
                    eprintln!("collegamento non riuscito: {other:?}");
                    std::process::exit(1);
                }
            }
        }
    }

    while started.elapsed() < PATIENCE {
        for update in client.sync().expect("sync") {
            let Update::Message(message) = update else {
                continue;
            };
            let Body::Text { text, .. } = &message.content.body else {
                continue;
            };
            // Linked, the phone writes as this same account.
            let from_the_phone = (message.sender == client.me()) == link;
            if text == "ciao dal telefono" && from_the_phone {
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
