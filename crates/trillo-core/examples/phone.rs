//! A phone being linked, without a phone: the other half of a manual test
//! of the desktop's "Collega un telefono".
//!
//! ```sh
//! cargo run -p trillo-core --example phone -- 'http://127.0.0.1:8787/#collega=…'
//! ```
//!
//! The argument is what the computer's QR code says (its dialog can copy it
//! as a link). It prints `codice <the six digits>` to compare with the ones
//! on the computer, waits for the yes, takes the chats the computer hands
//! over and prints `cronologia <chats> <messages>`, then one line per chat:
//! `chat <how many messages> <title>`.

use std::time::{Duration, Instant};

use trillo_core::client::{LinkEnd, LinkRequest};

const PATIENCE: Duration = Duration::from_secs(180);

fn main() {
    let address = std::env::args().nth(1).unwrap_or_default();
    let Some((server, code)) = address.split_once("/#collega=") else {
        eprintln!("uso: phone 'SERVER/#collega=CODICE'");
        std::process::exit(2);
    };
    let dir = tempfile::tempdir().expect("a scratch folder");
    let request =
        LinkRequest::begin(server, code, "Telefono di prova").expect("the code is accepted");
    println!("codice {}", request.code());
    let started = Instant::now();
    let wait = || {
        if started.elapsed() > PATIENCE {
            eprintln!("il computer non ha risposto in tempo");
            std::process::exit(1);
        }
        std::thread::sleep(Duration::from_millis(500));
    };
    let mut phone = loop {
        match request.collect(dir.path()).expect("the answer") {
            LinkEnd::Linked(client) => break client,
            LinkEnd::Refused => {
                println!("rifiutato");
                return;
            }
            LinkEnd::Waiting => wait(),
        }
    };
    println!("collegato {}", phone.account().device_id);
    let size = loop {
        match phone.take_history().expect("the history") {
            Some(size) => break size,
            None => wait(),
        }
    };
    println!("cronologia {} {}", size.chats, size.messages);
    phone.sync().expect("sync");
    for chat in phone.chats().expect("chats") {
        let messages = phone.messages(&chat.id, None, 10_000).expect("messages");
        println!("chat {} {}", messages.len(), chat.title);
    }
}
