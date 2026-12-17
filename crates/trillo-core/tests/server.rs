//! End-to-end test against a running server (for example `wrangler dev`).
//!
//! Skipped unless `TRILLO_TEST_SERVER` and `TRILLO_TEST_SECRET` are set:
//!
//! ```sh
//! TRILLO_TEST_SERVER=http://127.0.0.1:8787 TRILLO_TEST_SECRET=… \
//!     cargo test -p trillo-core --test server -- --nocapture
//! ```

use std::sync::{Mutex, mpsc};
use std::time::Duration;

use trillo_core::client::{Client, LinkEnd, LinkProgress, LinkRequest, Update};
use trillo_core::content::{Body, EventInfo, Rsvp};
use trillo_core::live::{Live, Signal};
use trillo_crypto::link::{LinkCode, LinkSecret};
use trillo_protocol::api::ChatKind;

/// One test at a time: each counts the people on the server.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

fn server() -> Option<(String, String)> {
    Some((
        std::env::var("TRILLO_TEST_SERVER").ok()?,
        std::env::var("TRILLO_TEST_SECRET").ok()?,
    ))
}

#[test]
fn three_colleagues_chat_end_to_end() {
    let Some((url, secret)) = server() else {
        eprintln!("TRILLO_TEST_SERVER non impostato: salto");
        return;
    };
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let dirs: Vec<_> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let mut anna = Client::register(dirs[0].path(), &url, &secret, "Anna", "PC").unwrap();
    let mut bruno = Client::register(dirs[1].path(), &url, &secret, "Bruno", "PC").unwrap();
    let mut carla = Client::register(dirs[2].path(), &url, &secret, "Carla", "Portatile").unwrap();
    assert!(
        Client::register(
            tempfile::tempdir().unwrap().path(),
            &url,
            "sbagliato",
            "X",
            "PC"
        )
        .is_err()
    );

    // Bruno listens live.
    let (tx, rx) = mpsc::channel();
    let _live = Live::start(
        bruno.api().socket_url(),
        bruno.account().token.clone(),
        move |s| {
            let _ = tx.send(s);
        },
    );
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(10)).unwrap(),
        Signal::Connected
    );

    for c in [&mut anna, &mut bruno, &mut carla] {
        c.sync().unwrap();
    }
    assert!(anna.users().unwrap().iter().any(|u| u.name == "Carla"));

    // A direct chat Anna -> Bruno.
    let direct = anna.open_direct(bruno.me()).unwrap();
    assert_eq!(anna.open_direct(bruno.me()).unwrap(), direct);
    anna.send_text(&direct, "Ciao Bruno!").unwrap();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(10)).unwrap(),
        Signal::Activity
    );

    let updates = bruno.sync().unwrap();
    assert!(updates.iter().any(|u| matches!(u, Update::Message(m)
        if matches!(&m.content.body, Body::Text { text, .. } if text == "Ciao Bruno!"))));
    let chats = bruno.chats().unwrap();
    let chat = chats.iter().find(|c| c.id == direct).unwrap();
    assert_eq!(chat.title, "Anna");
    assert_eq!(chat.unread, 1);

    // Reply, reaction, trillo, read receipt.
    let hello = &bruno
        .messages(&direct, None, 10)
        .unwrap()
        .last()
        .unwrap()
        .content
        .id
        .clone();
    bruno
        .send(
            &direct,
            Body::Text {
                text: "Ciao!".into(),
                reply_to: Some(hello.clone()),
                forwarded_from: None,
                link: None,
            },
        )
        .unwrap();
    bruno
        .send(
            &direct,
            Body::Reaction {
                target: hello.clone(),
                emoji: "👋".into(),
            },
        )
        .unwrap();
    bruno.mark_read(&direct).unwrap();
    bruno.send(&direct, Body::Trillo).unwrap();
    let updates = anna.sync().unwrap();
    assert!(updates.iter().any(|u| matches!(u, Update::Trillo { .. })));
    let msgs = anna.messages(&direct, None, 50).unwrap();
    let first = msgs.iter().find(|m| &m.content.id == hello).unwrap();
    assert_eq!(first.reactions[0].0, "👋");
    assert_eq!(anna.read_by(&direct, first.seq).unwrap(), 1);
    assert!(anna.chats().unwrap()[0].trillo);

    // A group: Anna creates it with Bruno, then adds Carla, then removes Bruno.
    let group = anna
        .create_chat(
            ChatKind::Group,
            &[bruno.me().to_string()],
            Some("Progetto Trillo"),
        )
        .unwrap();
    bruno.sync().unwrap();
    assert_eq!(
        bruno.chat(&group).unwrap().unwrap().title,
        "Progetto Trillo"
    );

    // Both commit at once: one wins, the other retries after catching up.
    bruno
        .add_members(&group, &[carla.me().to_string()])
        .unwrap();
    anna.add_members(&group, &[carla.me().to_string()]).unwrap();
    carla.sync().unwrap();
    anna.sync().unwrap();
    let members = carla.chat(&group).unwrap().unwrap().members;
    assert_eq!(members.len(), 3, "{members:?}");

    // Same call key for everyone.
    let key = anna.call_key(&group).unwrap();
    assert_eq!(bruno.call_key(&group).unwrap(), key);
    assert_eq!(carla.call_key(&group).unwrap(), key);

    // A poll and an encrypted file.
    let poll = carla
        .send(
            &group,
            Body::Poll {
                question: "Pizza venerdì?".into(),
                options: vec!["Sì".into(), "No".into()],
                multiple: false,
            },
        )
        .unwrap();
    let file = carla
        .upload("nota.txt", "text/plain", &vec![7u8; 2_500_000])
        .unwrap();
    carla
        .send(
            &group,
            Body::File {
                file: file.clone(),
                caption: "la nota".into(),
                forwarded_from: None,
            },
        )
        .unwrap();
    for c in [&mut anna, &mut bruno] {
        c.sync().unwrap();
        c.send(
            &group,
            Body::Vote {
                poll: poll.id.clone(),
                choices: vec![0],
            },
        )
        .unwrap();
    }
    carla.sync().unwrap();
    let msgs = carla.messages(&group, None, 50).unwrap();
    let tally = msgs
        .iter()
        .find(|m| m.content.id == poll.id)
        .unwrap()
        .tally
        .clone()
        .unwrap();
    assert_eq!(tally.counts, vec![2, 0]);
    let received = anna.messages(&group, None, 50).unwrap();
    let Body::File { file: got, .. } = &received
        .iter()
        .find(|m| matches!(m.content.body, Body::File { .. }))
        .unwrap()
        .content
        .body
    else {
        unreachable!()
    };
    assert_eq!(anna.download(got).unwrap(), vec![7u8; 2_500_000]);

    // A sticker: its file goes up once, and every message that shows it
    // names that file. Withdrawn, nothing of it stays with who received it.
    let picture = carla
        .upload("adesivo.png", "image/png", b"un png finto")
        .unwrap();
    let sticker = || Body::Sticker {
        file: picture.clone(),
        label: "un gatto".into(),
    };
    let first = carla.send(&group, sticker()).unwrap();
    carla.send(&group, sticker()).unwrap();
    anna.sync().unwrap();
    let shown: Vec<_> = anna
        .messages(&group, None, 50)
        .unwrap()
        .into_iter()
        .filter_map(|m| match m.content.body {
            Body::Sticker { file, .. } => Some(file),
            _ => None,
        })
        .collect();
    assert_eq!(shown, [picture.clone(), picture.clone()]);
    assert_eq!(anna.download(&shown[0]).unwrap(), b"un png finto");
    carla
        .send(
            &group,
            Body::Delete {
                target: first.id.clone(),
            },
        )
        .unwrap();
    anna.sync().unwrap();
    let msgs = anna.messages(&group, None, 50).unwrap();
    let gone = msgs.iter().find(|m| m.content.id == first.id).unwrap();
    assert!(gone.deleted);
    assert!(matches!(&gone.content.body, Body::Text { text, .. } if text.is_empty()));
    assert_eq!(
        msgs.iter()
            .filter(|m| matches!(m.content.body, Body::Sticker { .. }))
            .count(),
        1,
        "the other message with the same sticker stays"
    );

    anna.remove_members(&group, &[bruno.me().to_string()])
        .unwrap();
    bruno.sync().unwrap();
    assert!(!bruno.chat(&group).unwrap().unwrap().active);
    anna.send_text(&group, "solo io e Carla").unwrap();
    assert!(
        bruno
            .sync()
            .unwrap()
            .iter()
            .all(|u| !matches!(u, Update::Message(_)))
    );
    carla.sync().unwrap();
    assert_eq!(carla.chat(&group).unwrap().unwrap().members.len(), 2);
    assert_ne!(carla.call_key(&group).unwrap(), key);

    // Call tokens: members only, with the same end-to-end key.
    let ticket = carla.join_call(&group).unwrap();
    assert!(ticket.url.starts_with("ws"), "{}", ticket.url);
    assert!(!ticket.token.is_empty());
    assert_eq!(ticket.key, anna.call_key(&group).unwrap());
    assert!(bruno.api().call_token(&group).is_err());

    // A meeting for the group: Carla sees it, answers, Anna moves it and
    // then calls it off; Bruno, removed, never hears of it.
    let hour = 3_600_000;
    let start = (now_ms() / hour + 24) * hour;
    let info = EventInfo {
        title: "Revisione grafica".into(),
        start_ms: start,
        end_ms: start + hour,
        notes: "porta le bozze".into(),
        online: true,
        reminder_min: 10,
    };
    let meeting = anna.plan_event(&group, info.clone()).unwrap();
    let ups = carla.sync().unwrap();
    assert!(ups.iter().any(|u| matches!(u, Update::Calendar)));
    let seen = carla
        .events_between(start - hour, start + 2 * hour)
        .unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].info, info);
    assert_eq!(carla.next_event().unwrap().unwrap().id, meeting.id);
    carla
        .answer_event(&group, &meeting.id, Rsvp::Maybe)
        .unwrap();
    anna.sync().unwrap();
    let e = anna.event(&group, &meeting.id).unwrap().unwrap();
    assert_eq!(e.answer_of(carla.me()), Some(Rsvp::Maybe));
    assert_eq!(e.answer_of(anna.me()), Some(Rsvp::Yes));
    // Only Anna can move it.
    let later = EventInfo {
        start_ms: start + 2 * hour,
        end_ms: start + 3 * hour,
        ..info.clone()
    };
    carla
        .move_event(&group, &meeting.id, later.clone())
        .unwrap();
    anna.sync().unwrap();
    assert_eq!(anna.event(&group, &meeting.id).unwrap().unwrap().info, info);
    anna.move_event(&group, &meeting.id, later.clone()).unwrap();
    carla.sync().unwrap();
    assert_eq!(
        carla.event(&group, &meeting.id).unwrap().unwrap().info,
        later
    );
    anna.cancel_event(&group, &meeting.id).unwrap();
    carla.sync().unwrap();
    assert!(carla.event(&group, &meeting.id).unwrap().unwrap().cancelled);
    assert!(carla.next_event().unwrap().is_none());
    bruno.sync().unwrap();
    assert!(bruno.event(&group, &meeting.id).unwrap().is_none());

    // The team chat: the first one creates it, whoever sees a newcomer
    // first adds them, and everybody ends up with the same call key.
    anna.ensure_team().unwrap();
    let team = anna
        .chats()
        .unwrap()
        .into_iter()
        .find(|c| c.kind == ChatKind::Team);
    match team {
        None => eprintln!("il server ha già un gruppo del team: salto quella prova"),
        Some(team) => {
            assert_eq!(team.title, "Team");
            assert!(team.members.len() >= 3, "{:?}", team.members);
            for c in [&mut bruno, &mut carla] {
                c.sync().unwrap();
                assert!(c.chat(&team.id).unwrap().unwrap().active);
            }
            // Nobody is removed from the team chat.
            assert!(
                anna.remove_members(&team.id, &[bruno.me().to_string()])
                    .is_err()
            );
            let dir = tempfile::tempdir().unwrap();
            let mut dario = Client::register(dir.path(), &url, &secret, "Dario", "PC").unwrap();
            assert!(!dario.ensure_team().unwrap(), "non tocca a Dario crearlo");
            // Bruno and Carla both try; Carla finds Dario already there.
            for c in [&mut bruno, &mut carla] {
                c.sync().unwrap();
                c.ensure_team().unwrap();
            }
            dario.sync().unwrap();
            anna.sync().unwrap();
            let members = dario.chat(&team.id).unwrap().unwrap().members;
            assert_eq!(members.len(), team.members.len() + 1, "{members:?}");
            let key = dario.call_key(&team.id).unwrap();
            for c in [&anna, &bruno, &carla] {
                assert_eq!(c.call_key(&team.id).unwrap(), key);
            }
            let last = anna.messages(&team.id, None, 5).unwrap();
            assert!(
                last.iter().any(|m| m.sender.is_empty()
                    && matches!(&m.content.body, Body::Text { text, .. }
                        if text.contains("Dario è entrato nel team"))),
                "{last:?}"
            );
        }
    }

    // Reopening from disk keeps everything.
    drop(anna);
    let anna = Client::open(dirs[0].path()).unwrap().unwrap();
    assert!(anna.messages(&direct, None, 50).unwrap().len() >= 3);
    eprintln!("ok: {} chat per Anna", anna.chats().unwrap().len());
}

#[test]
fn one_trillo_a_minute_per_person_and_chat() {
    let Some((url, secret)) = server() else {
        eprintln!("TRILLO_TEST_SERVER non impostato: salto");
        return;
    };
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let dirs: Vec<_> = (0..2).map(|_| tempfile::tempdir().unwrap()).collect();
    let mut anna = Client::register(dirs[0].path(), &url, &secret, "Anna T", "PC").unwrap();
    let mut bruno = Client::register(dirs[1].path(), &url, &secret, "Bruno T", "PC").unwrap();
    anna.sync().unwrap();
    bruno.sync().unwrap();
    let direct = anna.open_direct(bruno.me()).unwrap();

    // The first one goes, and Anna's button starts its minute.
    assert_eq!(anna.trillo_wait_ms(&direct).unwrap(), 0);
    anna.send(&direct, Body::Trillo).unwrap();
    let wait = anna.trillo_wait_ms(&direct).unwrap();
    assert!(wait > 50_000 && wait <= 60_000, "{wait}");
    let chat = anna
        .chats()
        .unwrap()
        .into_iter()
        .find(|c| c.id == direct)
        .unwrap();
    assert!(chat.my_trillo_at.is_some());

    // A second one inside the minute stays home.
    assert!(matches!(
        anna.send(&direct, Body::Trillo),
        Err(trillo_core::client::ClientError::TrilloTooSoon(s)) if s > 50 && s <= 60
    ));
    // Messages are not limited.
    anna.send_text(&direct, "scusa, era urgente").unwrap();

    // An app that skips the wait is refused by the server.
    let refused = anna
        .api()
        .send(
            &direct,
            &trillo_protocol::api::SendMessage {
                kind: trillo_protocol::api::MessageKind::Application,
                epoch: 0,
                payload: vec![0; 16],
                welcome: None,
                welcome_to: vec![],
                add_members: vec![],
                remove_members: vec![],
                notify: Some(trillo_protocol::api::Notify::Trillo),
            },
        )
        .unwrap_err();
    assert_eq!(refused.status(), Some(429));

    // Bruno rang once; his own trillo back is his, not limited by Anna's.
    let updates = bruno.sync().unwrap();
    assert_eq!(
        updates
            .iter()
            .filter(|u| matches!(u, Update::Trillo { .. }))
            .count(),
        1
    );
    assert_eq!(bruno.trillo_wait_ms(&direct).unwrap(), 0);
    bruno.send(&direct, Body::Trillo).unwrap();
}

fn texts(client: &Client, chat: &str) -> Vec<String> {
    client
        .messages(chat, None, 50)
        .unwrap()
        .into_iter()
        .filter_map(|m| match m.content.body {
            Body::Text { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

/// The words the chat itself says ("X ha aggiunto Y").
fn notices(client: &Client, chat: &str) -> usize {
    client
        .messages(chat, None, 50)
        .unwrap()
        .iter()
        .filter(|m| m.sender.is_empty())
        .count()
}

#[test]
fn a_phone_is_linked_then_signed_out() {
    let Some((url, secret)) = server() else {
        eprintln!("TRILLO_TEST_SERVER non impostato: salto");
        return;
    };
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let dirs: Vec<_> = (0..4).map(|_| tempfile::tempdir().unwrap()).collect();
    let mut elisa = Client::register(dirs[0].path(), &url, &secret, "Elisa", "PC").unwrap();
    let mut fabio = Client::register(dirs[1].path(), &url, &secret, "Fabio", "PC").unwrap();
    for c in [&mut elisa, &mut fabio] {
        c.sync().unwrap();
    }
    let direct = elisa.open_direct(fabio.me()).unwrap();
    elisa.send_text(&direct, "prima del telefono").unwrap();
    let group = elisa
        .create_chat(ChatKind::Group, &[fabio.me().to_string()], Some("Progetto"))
        .unwrap();
    fabio.sync().unwrap();
    let fabio_notices = notices(&fabio, &direct);
    // A reaction is a switch: the history must bring it over as it stands.
    let said = fabio.messages(&direct, None, 5).unwrap();
    let before = said
        .iter()
        .find(
            |m| matches!(&m.content.body, Body::Text { text, .. } if text == "prima del telefono"),
        )
        .unwrap();
    fabio
        .send(
            &direct,
            Body::Reaction {
                target: before.content.id.clone(),
                emoji: "👍".into(),
            },
        )
        .unwrap();

    // Somebody who knows the request but did not read the QR code: the
    // server cannot tell, Elisa's computer can.
    let offer = elisa.offer_link().unwrap();
    assert_eq!(elisa.link_progress(&offer).unwrap(), LinkProgress::Waiting);
    assert!(LinkRequest::begin(&url, "non-un-codice", "Telefono").is_err());
    let guess = LinkCode {
        link_id: offer.link_id.clone(),
        secret: LinkSecret::generate(),
    }
    .encode();
    let intruder = LinkRequest::begin(&url, &guess, "iPhone di Elisa").unwrap();
    assert_eq!(elisa.link_progress(&offer).unwrap(), LinkProgress::Forged);
    assert!(elisa.answer_link(&offer, true).is_err());
    assert!(matches!(
        intruder.collect(dirs[3].path()).unwrap(),
        LinkEnd::Waiting
    ));
    assert_eq!(elisa.answer_link(&offer, false).unwrap(), None);
    assert!(matches!(
        intruder.collect(dirs[3].path()).unwrap(),
        LinkEnd::Refused
    ));

    // The real phone, with a new code (the old one is spent).
    assert!(LinkRequest::begin(&url, &offer.code(), "iPhone di Elisa").is_err());
    let offer = elisa.offer_link().unwrap();
    assert!(
        offer
            .address(&url)
            .starts_with(&format!("{}/#collega=l_", url.trim_end_matches('/')))
    );
    let request = LinkRequest::begin(&url, &offer.code(), "iPhone di Elisa").unwrap();
    assert!(
        LinkRequest::begin(&url, &offer.code(), "Un altro").is_err(),
        "un codice vale per un dispositivo solo"
    );
    match elisa.link_progress(&offer).unwrap() {
        LinkProgress::Asked { device_name, code } => {
            assert_eq!(device_name, "iPhone di Elisa");
            assert_eq!(code, request.code());
            assert_eq!(code.len(), 7, "{code}");
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        request.collect(dirs[2].path()).unwrap(),
        LinkEnd::Waiting
    ));
    let new_device = elisa.answer_link(&offer, true).unwrap().unwrap();
    let LinkEnd::Linked(mut phone) = request.collect(dirs[2].path()).unwrap() else {
        panic!("il telefono doveva essere collegato");
    };
    assert_eq!(phone.me(), elisa.me());
    assert_eq!(phone.account().device_id, new_device);
    assert_ne!(phone.account().token, elisa.account().token);
    // The request is gone: nobody collects a second token with it.
    assert!(request.collect(dirs[3].path()).is_err());

    // The phone waits for the history before it reads anything else.
    assert!(phone.awaits_history().unwrap());
    assert_eq!(phone.take_history().unwrap(), None);
    assert!(
        elisa.hand_history(&offer, "d_nessuno").unwrap().is_none(),
        "la cronologia va solo a un dispositivo dell'account"
    );
    // Said while the phone is being let in: only the history can bring it.
    fabio
        .send_text(&direct, "mentre arriva il telefono")
        .unwrap();
    // Elisa's computer lets the phone into her conversations and hands it
    // what was said so far.
    let handed = elisa.hand_history(&offer, &new_device).unwrap().unwrap();
    assert!(handed.chats >= 2 && handed.messages >= 2, "{handed:?}");
    assert!(elisa.sync().unwrap().contains(&Update::Chats));
    assert_eq!(phone.take_history().unwrap(), Some(handed));
    assert!(!phone.awaits_history().unwrap());
    // Taken once: there is nothing more to wait for.
    assert_eq!(phone.take_history().unwrap(), Some(Default::default()));
    phone.sync().unwrap();
    let chats = phone.chats().unwrap();
    assert_eq!(
        chats.iter().find(|c| c.id == direct).unwrap().title,
        "Fabio"
    );
    assert_eq!(
        chats.iter().find(|c| c.id == group).unwrap().title,
        "Progetto"
    );
    // What was said before came over with the history, exactly as the
    // computer has it, and the chat does not announce a phone.
    assert_eq!(texts(&phone, &direct), texts(&elisa, &direct));
    assert!(texts(&phone, &direct).contains(&"mentre arriva il telefono".to_string()));
    assert_eq!(
        phone.messages(&direct, None, 50).unwrap(),
        elisa.messages(&direct, None, 50).unwrap()
    );
    assert_eq!(
        phone.messages(&group, None, 50).unwrap(),
        elisa.messages(&group, None, 50).unwrap()
    );
    assert_eq!(notices(&phone, &direct), notices(&elisa, &direct));
    fabio.sync().unwrap();
    assert_eq!(notices(&fabio, &direct), fabio_notices);
    assert_eq!(
        phone.call_key(&direct).unwrap(),
        fabio.call_key(&direct).unwrap()
    );
    assert_eq!(
        elisa.call_key(&group).unwrap(),
        phone.call_key(&group).unwrap()
    );

    // Both devices get what Fabio writes; read on one, read on the other.
    fabio.send_text(&direct, "dopo il telefono").unwrap();
    for c in [&mut elisa, &mut phone] {
        c.sync().unwrap();
        assert!(texts(c, &direct).contains(&"dopo il telefono".to_string()));
        // With the one Fabio wrote while the phone was coming in.
        assert_eq!(c.chat(&direct).unwrap().unwrap().unread, 2);
    }
    elisa.mark_read(&direct).unwrap();
    phone.sync().unwrap();
    assert_eq!(phone.chat(&direct).unwrap().unwrap().unread, 0);

    // What the phone writes is Elisa's, on her computer too.
    phone.send_text(&direct, "dal telefono").unwrap();
    phone.send(&direct, Body::Trillo).unwrap();
    let updates = elisa.sync().unwrap();
    assert!(!updates.iter().any(|u| matches!(u, Update::Trillo { .. })));
    let mine = elisa.messages(&direct, None, 5).unwrap();
    assert!(mine.iter().any(|m| m.sender == elisa.me()
        && matches!(&m.content.body, Body::Text { text, .. } if text == "dal telefono")));
    assert_eq!(elisa.chat(&direct).unwrap().unwrap().unread, 0);
    let updates = fabio.sync().unwrap();
    assert!(
        updates
            .iter()
            .any(|u| matches!(u, Update::Trillo { from, .. } if from.as_str() == elisa.me()))
    );

    // New conversations reach both devices, whoever starts them.
    let from_fabio = fabio
        .create_chat(ChatKind::Group, &[elisa.me().to_string()], Some("Da Fabio"))
        .unwrap();
    let from_phone = phone
        .create_chat(
            ChatKind::Group,
            &[fabio.me().to_string()],
            Some("Dal telefono"),
        )
        .unwrap();
    for c in [&mut elisa, &mut phone, &mut fabio] {
        c.sync().unwrap();
    }
    for c in [&elisa, &phone, &fabio] {
        let titles: Vec<String> = c.chats().unwrap().into_iter().map(|c| c.title).collect();
        assert!(titles.contains(&"Da Fabio".to_string()), "{titles:?}");
        assert!(titles.contains(&"Dal telefono".to_string()), "{titles:?}");
    }
    assert_eq!(
        elisa.call_key(&from_phone).unwrap(),
        fabio.call_key(&from_phone).unwrap()
    );
    assert_eq!(
        phone.call_key(&from_fabio).unwrap(),
        fabio.call_key(&from_fabio).unwrap()
    );

    // The list of devices, then the phone is signed out from the computer.
    let devices = elisa.devices().unwrap();
    assert_eq!(devices.len(), 2, "{devices:?}");
    assert_eq!(devices[0].name, "PC");
    assert!(devices[0].current && !devices[1].current);
    assert_eq!(devices[1].name, "iPhone di Elisa");
    assert_eq!(devices[1].device_id, new_device);
    assert!(fabio.api().remove_device(&new_device).is_err());

    let key_before = fabio.call_key(&direct).unwrap();
    elisa.remove_device(&new_device).unwrap();
    assert_eq!(elisa.devices().unwrap().len(), 1);
    let own = elisa.account().device_id.clone();
    assert!(
        elisa.remove_device(&own).is_err(),
        "l'ultimo dispositivo resta"
    );
    let refused = phone.sync().unwrap_err();
    assert!(
        refused.to_string().contains("non riconosciuto"),
        "{refused}"
    );
    // The conversations moved on to keys the phone never had.
    fabio.sync().unwrap();
    elisa.sync().unwrap();
    let key_after = fabio.call_key(&direct).unwrap();
    assert_ne!(key_after, key_before);
    assert_eq!(elisa.call_key(&direct).unwrap(), key_after);
    fabio.send_text(&direct, "senza il telefono").unwrap();
    elisa.sync().unwrap();
    assert!(texts(&elisa, &direct).contains(&"senza il telefono".to_string()));
    assert_eq!(notices(&fabio, &direct), fabio_notices);

    // A browser's live connection: a ticket instead of the token, once.
    let ticket = elisa.api().socket_ticket().unwrap().ticket;
    let address = format!("{}?ticket={ticket}", elisa.api().socket_url());
    let (mut socket, _) = tungstenite::connect(&address).unwrap();
    socket.send(tungstenite::Message::text("ping")).unwrap();
    assert_eq!(socket.read().unwrap().to_text().unwrap(), "pong");
    assert!(
        tungstenite::connect(&address).is_err(),
        "un biglietto, una volta"
    );
    let with_token = format!(
        "{}?token={}",
        elisa.api().socket_url(),
        elisa.account().token
    );
    assert!(tungstenite::connect(&with_token).is_err());
}

#[test]
fn a_profile_photo_reaches_the_team() {
    let Some((url, secret)) = server() else {
        eprintln!("TRILLO_TEST_SERVER non impostato: salto");
        return;
    };
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let dirs: Vec<_> = (0..2).map(|_| tempfile::tempdir().unwrap()).collect();
    let anna = Client::register(dirs[0].path(), &url, &secret, "Anna", "PC").unwrap();
    let mut bruno = Client::register(dirs[1].path(), &url, &secret, "Bruno", "PC").unwrap();

    let jpeg = [&[0xff, 0xd8, 0xff, 0xe0][..], &[7u8; 2000]].concat();
    anna.set_photo(Some(&jpeg)).unwrap();
    bruno.sync().unwrap();
    let seen = bruno
        .users()
        .unwrap()
        .into_iter()
        .find(|u| u.id == anna.me())
        .unwrap();
    let avatar = seen.avatar.expect("Bruno sees that Anna has a photo");
    assert_eq!(bruno.photo(&avatar).unwrap(), jpeg);

    // Nobody wears someone else's photo, and a photo stays small.
    let stolen = trillo_protocol::api::UpdateMe {
        avatar: Some(Some(avatar.clone())),
        ..Default::default()
    };
    assert!(bruno.api().update_me(&stolen).is_err());
    let big = vec![1u8; trillo_protocol::api::MAX_PHOTO_SIZE + 1];
    assert!(bruno.set_photo(Some(&big)).is_err());
    let uploaded = bruno.api().upload_blob(&big).unwrap().blob_id;
    let too_big = trillo_protocol::api::UpdateMe {
        avatar: Some(Some(uploaded)),
        ..Default::default()
    };
    assert!(bruno.api().update_me(&too_big).is_err());

    anna.set_photo(None).unwrap();
    bruno.sync().unwrap();
    let seen = bruno
        .users()
        .unwrap()
        .into_iter()
        .find(|u| u.id == anna.me())
        .unwrap();
    assert_eq!(seen.avatar, None);
}

/// Archive, delete for me, leave a group and delete one for everyone, with
/// a second device of the same person following along.
#[test]
fn chats_are_archived_left_and_deleted() {
    let Some((url, secret)) = server() else {
        eprintln!("TRILLO_TEST_SERVER non impostato: salto");
        return;
    };
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let dirs: Vec<_> = (0..4).map(|_| tempfile::tempdir().unwrap()).collect();
    let mut gaia = Client::register(dirs[0].path(), &url, &secret, "Gaia", "PC").unwrap();
    let mut hugo = Client::register(dirs[1].path(), &url, &secret, "Hugo", "PC").unwrap();
    let mut irene = Client::register(dirs[2].path(), &url, &secret, "Irene", "PC").unwrap();
    for c in [&mut gaia, &mut hugo, &mut irene] {
        c.sync().unwrap();
    }
    let direct = gaia.open_direct(hugo.me()).unwrap();
    gaia.send_text(&direct, "ciao Hugo").unwrap();
    let lunch = hugo
        .create_chat(
            ChatKind::Group,
            &[gaia.me().to_string(), irene.me().to_string()],
            Some("Pranzo"),
        )
        .unwrap();
    let alfa = gaia
        .create_chat(
            ChatKind::Group,
            &[hugo.me().to_string(), irene.me().to_string()],
            Some("Alfa"),
        )
        .unwrap();
    for c in [&mut gaia, &mut hugo, &mut irene] {
        c.sync().unwrap();
    }

    // Gaia's phone.
    let offer = gaia.offer_link().unwrap();
    let request = LinkRequest::begin(&url, &offer.code(), "Telefono di Gaia").unwrap();
    let new_device = gaia.answer_link(&offer, true).unwrap().unwrap();
    let LinkEnd::Linked(mut phone) = request.collect(dirs[3].path()).unwrap() else {
        panic!("il telefono doveva essere collegato");
    };
    gaia.hand_history(&offer, &new_device).unwrap().unwrap();
    gaia.sync().unwrap();
    phone.take_history().unwrap();
    phone.sync().unwrap();
    let find = |c: &Client, id: &str| c.chats().unwrap().into_iter().find(|s| s.id == id);
    assert!(find(&phone, &direct).is_some());

    // Who created what, as the server says.
    assert_eq!(
        find(&gaia, &alfa).unwrap().owner.as_deref(),
        Some(gaia.me())
    );
    assert_eq!(
        find(&irene, &alfa).unwrap().owner.as_deref(),
        Some(gaia.me())
    );
    assert!(gaia.may_delete_for_everyone(&find(&gaia, &alfa).unwrap()));
    assert!(!gaia.may_delete_for_everyone(&find(&gaia, &lunch).unwrap()));

    // Archived on the computer, archived on the phone; Hugo writes and it
    // comes out on both.
    gaia.set_archived(&direct, true).unwrap();
    assert!(find(&gaia, &direct).unwrap().archived);
    phone.sync().unwrap();
    assert!(find(&phone, &direct).unwrap().archived);
    hugo.sync().unwrap();
    hugo.send_text(&direct, "ci sei?").unwrap();
    for c in [&mut gaia, &mut phone] {
        c.sync().unwrap();
        assert!(!find(c, &direct).unwrap().archived);
    }
    // Silenced and archived: it stays aside when Hugo writes.
    gaia.set_muted(&direct, true).unwrap();
    gaia.set_archived(&direct, true).unwrap();
    hugo.send_text(&direct, "silenzio").unwrap();
    gaia.sync().unwrap();
    assert!(find(&gaia, &direct).unwrap().archived);
    gaia.set_muted(&direct, false).unwrap();
    gaia.set_archived(&direct, false).unwrap();

    // Deleted for Gaia: gone from her devices, Hugo keeps it all.
    gaia.delete_for_me(&direct).unwrap();
    assert!(find(&gaia, &direct).is_none());
    assert!(gaia.messages(&direct, None, 50).unwrap().is_empty());
    phone.sync().unwrap();
    assert!(find(&phone, &direct).is_none());
    hugo.sync().unwrap();
    assert!(texts(&hugo, &direct).contains(&"ciao Hugo".to_string()));
    // Hugo writes again: it comes back, with only the new message.
    hugo.send_text(&direct, "di nuovo").unwrap();
    for c in [&mut gaia, &mut phone] {
        c.sync().unwrap();
        assert!(find(c, &direct).is_some());
        assert_eq!(texts(c, &direct), vec!["di nuovo".to_string()]);
    }

    // One message deleted for Gaia: gone from her devices, Hugo keeps it.
    hugo.send_text(&direct, "solo per oggi").unwrap();
    gaia.sync().unwrap();
    let id = gaia
        .messages(&direct, None, 50)
        .unwrap()
        .into_iter()
        .find(|m| matches!(&m.content.body, Body::Text { text, .. } if text == "solo per oggi"))
        .unwrap()
        .content
        .id;
    gaia.hide_message(&direct, &id).unwrap();
    phone.sync().unwrap();
    hugo.sync().unwrap();
    for c in [&gaia, &phone] {
        assert_eq!(texts(c, &direct), vec!["di nuovo".to_string()]);
    }
    assert!(texts(&hugo, &direct).contains(&"solo per oggi".to_string()));

    // Gaia leaves Hugo's group: the others are told and take her out.
    gaia.delete_for_me(&lunch).unwrap();
    assert!(find(&gaia, &lunch).is_none());
    phone.sync().unwrap();
    assert!(find(&phone, &lunch).is_none());
    hugo.sync().unwrap();
    assert!(texts(&hugo, &lunch).contains(&"Gaia è uscito dal gruppo".to_string()));
    assert!(
        !find(&hugo, &lunch)
            .unwrap()
            .members
            .contains(&gaia.me().to_string())
    );
    irene.sync().unwrap();
    hugo.sync().unwrap();
    hugo.send_text(&lunch, "senza Gaia").unwrap();
    irene.sync().unwrap();
    assert!(texts(&irene, &lunch).contains(&"senza Gaia".to_string()));
    let leave_notes = texts(&irene, &lunch)
        .iter()
        .filter(|t| t.contains("uscito") || t.contains("tolto"))
        .count();
    assert_eq!(leave_notes, 1, "{:?}", texts(&irene, &lunch));
    gaia.sync().unwrap();
    assert!(find(&gaia, &lunch).is_none());

    // Only Gaia may delete her group for everyone; the team never.
    assert!(irene.delete_for_everyone(&alfa).is_err());
    gaia.send_text(&alfa, "prima della fine").unwrap();
    gaia.delete_for_everyone(&alfa).unwrap();
    assert!(find(&gaia, &alfa).is_none());
    for c in [&mut hugo, &mut irene] {
        c.sync().unwrap();
        let gone = find(c, &alfa).unwrap();
        assert!(gone.gone && !gone.active);
        assert_eq!(
            texts(c, &alfa),
            vec!["Gaia ha eliminato il gruppo".to_string()]
        );
        assert!(c.send_text(&alfa, "c'è nessuno?").is_err());
    }
    phone.sync().unwrap();
    assert!(find(&phone, &alfa).is_none());
    // Hugo takes the dead group off his list.
    hugo.delete_for_me(&alfa).unwrap();
    assert!(find(&hugo, &alfa).is_none());
}

#[test]
fn call_traffic_adds_up_for_the_month() {
    let Some((url, secret)) = server() else {
        eprintln!("TRILLO_TEST_SERVER non impostato: salto");
        return;
    };
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let anna = Client::register(dir.path(), &url, &secret, "Anna", "PC").unwrap();
    let ci = trillo_core::api::Api::new(&url, None);
    assert!(
        ci.usage_totals("sbagliato").is_err(),
        "the totals need the team code"
    );
    let before = ci.usage_totals(&secret).unwrap();
    assert_eq!(before.month, trillo_protocol::api::usage_month(now_ms()));
    assert!(before.storage_bytes > 0);

    anna.report_call_usage(12_345_678, 60).unwrap();
    anna.report_call_usage(1_000, 30).unwrap();
    // A broken device cannot add more than the cap in one report.
    let cap = trillo_protocol::api::MAX_USAGE_BYTES;
    anna.report_call_usage(cap * 3, 0).unwrap();
    let after = ci.usage_totals(&secret).unwrap();
    assert_eq!(after.call_bytes - before.call_bytes, 12_346_678 + cap);
    assert_eq!(after.call_seconds - before.call_seconds, 90);
    // Only a device of the team may report.
    assert!(
        trillo_core::api::Api::new(&url, Some("nessuno".into()))
            .report_call_usage(&trillo_protocol::api::CallUsageReport {
                bytes: 1,
                seconds: 1
            })
            .is_err()
    );
}

/// "Consegna e cancella": a file goes from the server once the computers
/// of the chat downloaded it; who then lacks it asks the chat, and the
/// sender's computer uploads it again. Needs the server started with
/// `TRILLO_FILE_GRACE_MS=1000` (a second instead of an hour).
#[test]
fn files_go_once_delivered_and_come_back_when_asked() {
    let Some((url, secret)) = server() else {
        eprintln!("TRILLO_TEST_SERVER non impostato: salto");
        return;
    };
    if std::env::var("TRILLO_TEST_FILE_GRACE").is_err() {
        eprintln!("TRILLO_TEST_FILE_GRACE non impostato: salto");
        return;
    }
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    use trillo_core::files::Keep;
    let dirs: Vec<_> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let mut anna = Client::register(dirs[0].path(), &url, &secret, "Anna", "PC").unwrap();
    let mut bruno = Client::register(dirs[1].path(), &url, &secret, "Bruno", "PC").unwrap();
    let mut carla = Client::register(dirs[2].path(), &url, &secret, "Carla", "PC").unwrap();
    let keeps: Vec<Keep> = dirs
        .iter()
        .map(|d| Keep::new(d.path().join("file")).unwrap())
        .collect();
    anna.keep_files(keeps[0].clone()).unwrap();
    bruno.keep_files(keeps[1].clone()).unwrap();
    carla.keep_files(keeps[2].clone()).unwrap();
    for c in [&mut anna, &mut bruno, &mut carla] {
        c.sync().unwrap();
    }

    let direct = anna.open_direct(bruno.me()).unwrap();
    let csv = "data;cliente;ore\n2026-12-17;Rossi;3\n".repeat(2000);
    let file = anna
        .upload_to(&direct, "ore.csv", "text/csv", csv.as_bytes())
        .unwrap();
    assert!(file.deflate, "a table is squeezed");
    anna.send(
        &direct,
        Body::File {
            file: file.clone(),
            caption: String::new(),
            forwarded_from: None,
        },
    )
    .unwrap();
    assert!(keeps[0].has(&file.blob), "the sender keeps its copy");

    // Bruno's computer downloads it in the background.
    bruno.sync().unwrap();
    assert_eq!(
        bruno.missing_files(10).unwrap(),
        vec![(file.blob.clone(), file.blob.clone())]
    );
    assert_eq!(bruno.download(&file).unwrap(), csv.as_bytes());
    assert!(keeps[1].has(&file.blob));
    assert!(bruno.missing_files(10).unwrap().is_empty());

    // Delivered to every computer: after the grace it is gone.
    std::thread::sleep(Duration::from_millis(2500));
    anna.upload_to(&direct, "altro.txt", "text/plain", b"spazzino")
        .unwrap();
    let status = carla.api().download_blob(&file.blob).unwrap_err().status();
    assert_eq!(status, Some(404));

    // Bruno loses his copy; asking, Anna's computer sends it again.
    std::fs::remove_file(dirs[1].path().join("file").join(&file.blob)).unwrap();
    let err = bruno.download(&file).unwrap_err().to_string();
    assert!(err.contains("non è più sul server"), "{err}");
    anna.sync().unwrap();
    bruno.sync().unwrap();
    assert_eq!(bruno.download(&file).unwrap(), csv.as_bytes());
    // Asked once: not again at once.
    assert!(!bruno.ask_for_file(&file.blob).unwrap());

    // A forward of the gone file goes up again from Anna's copy.
    let to_carla = anna.open_direct(carla.me()).unwrap();
    anna.send(
        &to_carla,
        Body::File {
            file: file.clone(),
            caption: String::new(),
            forwarded_from: Some("Anna".into()),
        },
    )
    .unwrap();
    carla.sync().unwrap();
    let got = carla
        .messages(&to_carla, None, 10)
        .unwrap()
        .into_iter()
        .find_map(|m| match m.content.body {
            Body::File { file, .. } => Some(file),
            _ => None,
        })
        .unwrap();
    assert_ne!(got.blob, file.blob, "uploaded again");
    assert_eq!(carla.download(&got).unwrap(), csv.as_bytes());

    // Nothing about asking shows in the chats.
    for m in bruno.messages(&direct, None, 50).unwrap() {
        assert!(
            !matches!(
                m.content.body,
                Body::FileWanted { .. } | Body::FileAgain { .. }
            ),
            "{m:?}"
        );
    }
}

/// Old messages leave the server once every device has them; the changes
/// of the groups stay. Needs its own server started with
/// `TRILLO_MESSAGE_LIFETIME_MS=2000`, given as `TRILLO_TEST_PRUNE_SERVER`
/// (on the usual one, the other tests would lose their messages).
#[test]
fn old_messages_leave_the_server_once_everybody_has_them() {
    let (Ok(url), Some((_, secret))) = (std::env::var("TRILLO_TEST_PRUNE_SERVER"), server()) else {
        eprintln!("TRILLO_TEST_PRUNE_SERVER non impostato: salto");
        return;
    };
    use trillo_protocol::api::{EventBody, MessageKind};
    let dirs: Vec<_> = (0..2).map(|_| tempfile::tempdir().unwrap()).collect();
    let mut anna = Client::register(dirs[0].path(), &url, &secret, "Anna", "PC").unwrap();
    let mut bruno = Client::register(dirs[1].path(), &url, &secret, "Bruno", "PC").unwrap();
    anna.sync().unwrap();
    bruno.sync().unwrap();
    let direct = anna.open_direct(bruno.me()).unwrap();
    anna.send_text(&direct, "un messaggio di tanto tempo fa")
        .unwrap();
    let kinds = |c: &Client| -> Vec<MessageKind> {
        c.api()
            .events(0, 500)
            .unwrap()
            .events
            .into_iter()
            .filter_map(|e| match e.body {
                EventBody::Message { chat_id, kind, .. } if chat_id == direct => Some(kind),
                _ => None,
            })
            .collect()
    };
    assert!(kinds(&bruno).contains(&MessageKind::Application));
    // Both have it (the server learns it at their next request)...
    bruno.sync().unwrap();
    anna.sync().unwrap();
    bruno.sync().unwrap();
    let had = bruno.messages(&direct, None, 10).unwrap().len();
    assert!(had >= 1, "Bruno has it in his archive");
    // ...and it is old enough.
    std::thread::sleep(Duration::from_millis(3000));
    anna.sync().unwrap();
    bruno.sync().unwrap();
    let left = kinds(&bruno);
    assert!(!left.contains(&MessageKind::Application), "{left:?}");
    // Still in the archives, and the chat goes on.
    assert_eq!(bruno.messages(&direct, None, 10).unwrap().len(), had);
    anna.send_text(&direct, "e uno nuovo").unwrap();
    bruno.sync().unwrap();
    assert_eq!(bruno.messages(&direct, None, 10).unwrap().len(), had + 1);
}
