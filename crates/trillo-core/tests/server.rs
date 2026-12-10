//! End-to-end test against a running server (for example `wrangler dev`).
//!
//! Skipped unless `TRILLO_TEST_SERVER` and `TRILLO_TEST_SECRET` are set:
//!
//! ```sh
//! TRILLO_TEST_SERVER=http://127.0.0.1:8787 TRILLO_TEST_SECRET=… \
//!     cargo test -p trillo-core --test server -- --nocapture
//! ```

use std::sync::mpsc;
use std::time::Duration;

use trillo_core::client::{Client, Update};
use trillo_core::content::{Body, EventInfo, Rsvp};
use trillo_core::live::{Live, Signal};
use trillo_protocol::api::ChatKind;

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
