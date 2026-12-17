//! Fills a test server with colleagues and conversations, to try the app.
//!
//! ```sh
//! cargo run -p trillo-core --example seed -- http://127.0.0.1:8787 CODICE "Nome di chi prova"
//! ```
//! Registers Giulia, Marco and Luca (in a temporary folder), then writes to
//! the person named on the command line, who must have opened Trillo once.

use trillo_core::client::Client;
use trillo_core::content::{Body, EventInfo, Rsvp};
use trillo_media::voice;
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
    // A profile photo for Marco, from a small square JPEG or PNG.
    if let Ok(path) = std::env::var("TRILLO_SEED_PHOTO") {
        let photo = std::fs::read(path).expect("foto non letta");
        people[1].set_photo(Some(&photo)).unwrap();
    }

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
    // Real files for the search over the files of a chat: each file of the
    // folder, from a different colleague; after the first, enough chatter
    // that it is older than what the screen shows.
    if let Ok(dir) = std::env::var("TRILLO_SEED_FILES") {
        let mut paths: Vec<_> = std::fs::read_dir(dir)
            .expect("cartella non letta")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_file())
            .collect();
        paths.sort();
        for (i, path) in paths.iter().enumerate() {
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            let bytes = std::fs::read(path).unwrap();
            let who = &mut people[i % 3];
            let file = who
                .upload(&name, "application/octet-stream", &bytes)
                .unwrap();
            who.send(
                &group,
                Body::File {
                    file,
                    caption: String::new(),
                    forwarded_from: None,
                },
            )
            .unwrap();
            if i == 0 {
                for n in 0..140 {
                    people[(n % 2) + 1]
                        .send_text(&group, &format!("Messaggio di prova numero {n}"))
                        .unwrap();
                }
            }
        }
    }
    // A real video, to play inside the app.
    if let Ok(path) = std::env::var("TRILLO_SEED_VIDEO") {
        let path = std::path::Path::new(&path);
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let bytes = std::fs::read(path).expect("video non letto");
        let file = people[1].upload(&name, "video/mp4", &bytes).unwrap();
        people[1]
            .send(
                &group,
                Body::File {
                    file,
                    caption: "Il giro del magazzino".into(),
                    forwarded_from: None,
                },
            )
            .unwrap();
    }
    people[0]
        .send_text(
            &group,
            "Buongiorno! Ho caricato la bozza del preventivo per il cliente Rossi.",
        )
        .unwrap();
    // A real PDF to read in the preview, when one is given.
    let pdf = std::env::var("TRILLO_SEED_PDF")
        .map(|path| std::fs::read(path).expect("PDF non letto"))
        .unwrap_or_else(|_| vec![0u8; 1_250_000]);
    let file = people[0]
        .upload("Preventivo_Rossi_v2.pdf", "application/pdf", &pdf)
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
    let csv = "Settimana;Persona;Ore;Attività\n49;Giulia Ferri;32;Analisi\n49;Marco Bassi;28;Design\n50;Giulia Ferri;36;Sviluppo area clienti\n50;Luca Moretti;40;Pagamenti\n";
    let file = people[2]
        .upload("Ore_progetto.csv", "text/csv", csv.as_bytes())
        .unwrap();
    people[2]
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
                link: None,
            },
        )
        .unwrap();
    // A voice message: syllable-like bursts, for the waveform and player.
    let pcm = fake_speech(6.5);
    let file = people[1]
        .upload("vocale.trv", "audio/x-trillo-voice", &voice::encode(&pcm))
        .unwrap();
    people[1]
        .send(
            &group,
            Body::Voice {
                file,
                duration_ms: voice::duration_ms(&pcm),
                waveform: voice::waveform(&pcm, voice::WAVEFORM_BARS),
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

    // Meetings: today, tomorrow, later in the week, one called off.
    let hour = 3_600_000;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let soon = (now / hour + 1) * hour;
    let meeting = |title: &str, start: i64, minutes: i64, notes: &str, online: bool| EventInfo {
        title: title.into(),
        start_ms: start,
        end_ms: start + minutes * 60_000,
        notes: notes.into(),
        online,
        reminder_min: 10,
    };
    let review = people[0]
        .plan_event(
            &group,
            meeting(
                "Revisione preventivo Rossi",
                soon,
                60,
                "Porto i numeri aggiornati, guardate la bozza prima.",
                true,
            ),
        )
        .unwrap();
    let demo = people[1]
        .plan_event(
            &group,
            meeting("Demo al cliente", soon + 20 * hour, 90, "", true),
        )
        .unwrap();
    people[1]
        .plan_event(
            &group,
            meeting("Allineamento grafica", soon + 30 * 60_000, 30, "", true),
        )
        .unwrap();
    people[2]
        .plan_event(
            &luca,
            meeting(
                "Caffè e due chiacchiere sulla demo",
                soon + 44 * hour,
                30,
                "",
                false,
            ),
        )
        .unwrap();
    let retro = people[2]
        .plan_event(
            &group,
            meeting("Retrospettiva", soon + 50 * hour, 60, "", true),
        )
        .unwrap();
    for p in &mut people {
        p.sync().unwrap();
    }
    people[1]
        .answer_event(&group, &review.id, Rsvp::Yes)
        .unwrap();
    people[2]
        .answer_event(&group, &review.id, Rsvp::Maybe)
        .unwrap();
    people[0].answer_event(&group, &demo.id, Rsvp::No).unwrap();
    people[2].cancel_event(&group, &retro.id).unwrap();
    println!("ok: gruppo {group}, chat {luca} e {giulia}");
}

/// Something that looks and sounds vaguely like speech: voiced syllables
/// with a wandering pitch and pauses between words.
fn fake_speech(seconds: f32) -> Vec<i16> {
    let rate = voice::RATE as f32;
    let n = (seconds * rate) as usize;
    let mut out = Vec::with_capacity(n);
    let mut phase = 0.0f32;
    let mut seed = 12345u32;
    let mut next = || {
        seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
        (seed >> 8) as f32 / (1u32 << 24) as f32
    };
    // Syllables: (start, length, loudness).
    let mut syllables = vec![];
    let mut t = 0.15;
    while t < seconds - 0.3 {
        let len = 0.12 + next() * 0.2;
        syllables.push((t, len, 0.4 + next() * 0.6));
        t += len + if next() < 0.25 { 0.35 } else { 0.04 };
    }
    for i in 0..n {
        let t = i as f32 / rate;
        let pitch = 150.0 + 30.0 * (t * 1.7).sin();
        phase += std::f32::consts::TAU * pitch / rate;
        let env: f32 = syllables
            .iter()
            .map(|(s, l, a)| {
                let x = (t - s) / l;
                if (0.0..1.0).contains(&x) {
                    a * (x * std::f32::consts::PI).sin()
                } else {
                    0.0
                }
            })
            .sum();
        let v = (1..8)
            .map(|h| (phase * h as f32).sin() / h as f32)
            .sum::<f32>();
        out.push((v * env * 9000.0) as i16);
    }
    out
}
