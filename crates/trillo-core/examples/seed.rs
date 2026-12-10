//! Fills a test server with colleagues and conversations, to try the app.
//!
//! ```sh
//! cargo run -p trillo-core --example seed -- http://127.0.0.1:8787 CODICE "Nome di chi prova"
//! ```
//! Registers Giulia, Marco and Luca (in a temporary folder), then writes to
//! the person named on the command line, who must have opened Trillo once.

use trillo_core::client::Client;
use trillo_core::content::Body;
use trillo_protocol::{Presence, api::ChatKind};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [server, secret, target] = args.as_slice() else {
        eprintln!("uso: seed SERVER CODICE \"Nome\"");
        std::process::exit(2);
    };
    let base = std::env::temp_dir().join(format!("trillo-seed-{}", std::process::id()));
    let mut people: Vec<Client> = ["Giulia Ferri", "Marco Bassi", "Luca Moretti"]
        .iter()
        .map(|name| {
            Client::register(&base.join(name), server, secret, name, "PC").expect("registrazione")
        })
        .collect();
    for p in &mut people {
        p.sync().unwrap();
    }
    let me = people[0]
        .users()
        .unwrap()
        .into_iter()
        .find(|u| u.name == *target)
        .expect("apri Trillo una volta con quel nome prima di lanciare il seed")
        .id;
    let ids: Vec<String> = people.iter().map(|p| p.me().to_string()).collect();

    people[1]
        .set_presence(Presence::Busy, Some("In riunione fino alle 12".into()))
        .unwrap();
    people[2].set_presence(Presence::Available, None).unwrap();

    // A group with everyone.
    let group = people[0]
        .create_chat(
            ChatKind::Group,
            &[me.clone(), ids[1].clone(), ids[2].clone()],
            Some("Team Prodotto"),
        )
        .unwrap();
    for p in &mut people[1..] {
        p.sync().unwrap();
    }
    people[0]
        .send_text(
            &group,
            "Buongiorno! Ho caricato la bozza del preventivo per il cliente Rossi.",
        )
        .unwrap();
    let file = people[0]
        .upload(
            "Preventivo_Rossi_v2.pdf",
            "application/pdf",
            &vec![0u8; 1_250_000],
        )
        .unwrap();
    people[0]
        .send(
            &group,
            Body::File {
                file,
                caption: String::new(),
                forwarded_from: None,
            },
        )
        .unwrap();
    people[1]
        .send(
            &group,
            Body::Text {
                text: "Il cliente conferma la call di giovedì alle 15:00.".into(),
                reply_to: None,
                forwarded_from: Some("Sara".into()),
            },
        )
        .unwrap();
    let poll = people[2]
        .send(
            &group,
            Body::Poll {
                question: "Cena di team: quale sera?".into(),
                options: vec!["Giovedì".into(), "Venerdì".into()],
                multiple: false,
            },
        )
        .unwrap();
    for (i, p) in people.iter_mut().enumerate() {
        p.sync().unwrap();
        p.send(
            &group,
            Body::Vote {
                poll: poll.id.clone(),
                choices: vec![if i == 1 { 1 } else { 0 }],
            },
        )
        .unwrap();
    }
    people[2]
        .send_text(
            &group,
            "Ho aperto anche un sondaggio per la cena di team, votate!",
        )
        .unwrap();

    // Direct chats.
    let luca = people[2].open_direct(&me).unwrap();
    people[2]
        .send_text(&luca, "Ciao! Hai un minuto per la demo di domani?")
        .unwrap();
    people[2].send(&luca, Body::Trillo).unwrap();
    let giulia = people[0].open_direct(&me).unwrap();
    people[0]
        .send_text(&giulia, "Sì, ti scrivo entro pranzo.")
        .unwrap();
    println!("ok: gruppo {group}, chat {luca} e {giulia}");
}
