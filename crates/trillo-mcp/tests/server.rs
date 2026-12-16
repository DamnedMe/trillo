//! An agent talks to Trillo through the MCP server, end to end: real
//! accounts on a running Trillo server (for example `wrangler dev`), the
//! encrypted chat, and HTTP requests as an agent sends them.
//!
//! Skipped unless `TRILLO_TEST_SERVER` and `TRILLO_TEST_SECRET` are set:
//!
//! ```sh
//! TRILLO_TEST_SERVER=http://127.0.0.1:8787 TRILLO_TEST_SECRET=… \
//!     cargo test -p trillo-mcp --test server -- --nocapture
//! ```

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use trillo_core::client::Client;
use trillo_core::content::Body;
use trillo_mcp::{Access, Host, Hub, Job, Policy};
use trillo_protocol::api::ChatKind;

fn server() -> Option<(String, String)> {
    Some((
        std::env::var("TRILLO_TEST_SERVER").ok()?,
        std::env::var("TRILLO_TEST_SECRET").ok()?,
    ))
}

/// The app around the server: one thread owns Anna's client, runs the
/// jobs, syncs now and then (as the live socket would make it) and tells
/// the hub after each change.
struct TestHost {
    jobs: Mutex<Sender<Option<Job>>>,
}

impl Host for TestHost {
    fn run(&self, job: Job, _writes: bool) -> bool {
        self.jobs.lock().unwrap().send(Some(job)).is_ok()
    }
    fn file_text(&self, _name: &str, bytes: &[u8]) -> Option<String> {
        String::from_utf8(bytes.to_vec()).ok()
    }
    fn changed(&self) {}
}

fn engine(mut client: Client, rx: Receiver<Option<Job>>, hub: Arc<Mutex<Option<Arc<Hub>>>>) {
    loop {
        match rx.recv_timeout(Duration::from_millis(300)) {
            Ok(Some(job)) => job(&mut client),
            Ok(None) => return,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let _ = client.sync();
            }
            Err(_) => return,
        }
        if let Some(h) = hub.lock().unwrap().as_ref() {
            h.scan(&client);
        }
    }
}

/// A small MCP client over HTTP.
struct Agent {
    url: String,
    token: String,
    session: Option<String>,
    next: u64,
}

impl Agent {
    fn post(&mut self, body: Value) -> Result<(u16, String), String> {
        let mut req = ureq::post(&self.url)
            .header("Authorization", &format!("Bearer {}", self.token))
            .header("Accept", "application/json, text/event-stream")
            .header("Content-Type", "application/json")
            .config()
            .http_status_as_error(false)
            .build();
        if let Some(s) = &self.session {
            req = req
                .header("Mcp-Session-Id", s)
                .header("MCP-Protocol-Version", "2025-06-18");
        }
        let mut resp = req.send(body.to_string()).map_err(|e| e.to_string())?;
        if let Some(s) = resp.headers().get("mcp-session-id") {
            self.session = Some(s.to_str().unwrap().to_string());
        }
        let status = resp.status().as_u16();
        let text = resp.body_mut().read_to_string().unwrap_or_default();
        Ok((status, text))
    }

    fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        let (status, text) = self
            .post(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .unwrap();
        assert_eq!(status, 200, "{method}: {text}");
        // A plain JSON answer, or server-sent events with it inside.
        let found = std::iter::once(text.as_str())
            .chain(text.lines().filter_map(|l| l.strip_prefix("data:")))
            .filter_map(|t| serde_json::from_str::<Value>(t.trim()).ok())
            .find(|v| v["id"] == id);
        found.unwrap_or_else(|| panic!("{method}: no answer in {text}"))
    }

    fn start(&mut self) {
        let init = self.rpc(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "claude-code", "version": "1.0"},
            }),
        );
        assert_eq!(init["result"]["serverInfo"]["name"], "trillo", "{init}");
        let (status, _) = self
            .post(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .unwrap();
        assert!(status == 202 || status == 200);
    }

    /// Calls a tool: its JSON answer, or the error text.
    fn call(&mut self, tool: &str, args: Value) -> Result<Value, String> {
        let r = self.rpc("tools/call", json!({"name": tool, "arguments": args}));
        let result = &r["result"];
        let text = result["content"]
            .as_array()
            .and_then(|c| c.iter().find(|b| b["type"] == "text"))
            .and_then(|b| b["text"].as_str())
            .unwrap_or_default()
            .to_string();
        if result["isError"] == true || r.get("error").is_some() {
            return Err(format!("{text}{}", r["error"]));
        }
        Ok(serde_json::from_str(&text).unwrap_or(Value::String(text)))
    }

    fn ok(&mut self, tool: &str, args: Value) -> Value {
        self.call(tool, args)
            .unwrap_or_else(|e| panic!("{tool} failed: {e}"))
    }

    /// Waits for an event of `kind` (at most a few rounds).
    fn event(&mut self, since: &mut Option<u64>, kind: &str) -> Value {
        for _ in 0..6 {
            let mut args = json!({"timeout_seconds": 10});
            if let Some(s) = since {
                args["since"] = (*s).into();
            }
            let r = self.ok("wait_for_event", args);
            *since = r["next"].as_u64();
            if let Some(e) = r["events"]
                .as_array()
                .and_then(|l| l.iter().find(|e| e["type"] == kind))
            {
                return e.clone();
            }
        }
        panic!("no {kind} event");
    }
}

fn tiny_png() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(40, 20, image::Rgba([200, 30, 120, 255]));
    let mut out = std::io::Cursor::new(vec![]);
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn text(t: &str) -> Body {
    Body::Text {
        text: t.into(),
        reply_to: None,
        forwarded_from: None,
        link: None,
    }
}

#[test]
fn an_agent_reads_and_writes_through_trillo() {
    let Some((url, secret)) = server() else {
        eprintln!("TRILLO_TEST_SERVER non impostato: salto");
        return;
    };
    let dirs: Vec<_> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let mut anna = Client::register(dirs[0].path(), &url, &secret, "Anna Agente", "PC").unwrap();
    let mut bruno = Client::register(dirs[1].path(), &url, &secret, "Bruno Rossi", "PC").unwrap();
    let mut carla = Client::register(dirs[2].path(), &url, &secret, "Carla Verdi", "PC").unwrap();
    for c in [&mut anna, &mut bruno, &mut carla] {
        c.refresh_users().unwrap();
        c.refresh_key_packages().unwrap();
    }
    let bruno_id = bruno.me().to_string();
    let carla_id = carla.me().to_string();

    // Bruno opens a group with Anna; Carla writes to Anna alone.
    let group = bruno
        .create_chat(
            ChatKind::Group,
            &[anna.me().to_string()],
            Some("Progetto Agenti"),
        )
        .unwrap();
    bruno
        .send(
            &group,
            text("Ci vediamo giovedì per la riunione con Rossi?"),
        )
        .unwrap();
    let note = bruno
        .upload(
            "note.txt",
            "text/plain",
            "Verbale: budget approvato, 12000 euro.".as_bytes(),
        )
        .unwrap();
    bruno
        .send(
            &group,
            Body::File {
                file: note,
                caption: "il verbale".into(),
                forwarded_from: None,
            },
        )
        .unwrap();
    let png = bruno
        .upload("grafico.png", "image/png", &tiny_png())
        .unwrap();
    bruno
        .send(
            &group,
            Body::File {
                file: png,
                caption: String::new(),
                forwarded_from: None,
            },
        )
        .unwrap();
    let poll = bruno
        .send(
            &group,
            Body::Poll {
                question: "Pizza o sushi?".into(),
                options: vec!["Pizza".into(), "Sushi".into()],
                multiple: false,
            },
        )
        .unwrap();
    let private = carla.open_direct(anna.me()).unwrap();
    carla.send(&private, text("Questo è privato")).unwrap();
    for _ in 0..3 {
        anna.sync().unwrap();
    }
    assert!(anna.chats().unwrap().iter().any(|c| c.id == group));

    // Anna's app with the agents' server.
    let (tx, rx) = mpsc::channel();
    let slot = Arc::new(Mutex::new(None));
    let engine_slot = Arc::clone(&slot);
    let engine_thread = std::thread::spawn(move || engine(anna, rx, engine_slot));
    let token = trillo_mcp::new_token();
    let host = Arc::new(TestHost {
        jobs: Mutex::new(tx.clone()),
    });
    let hub = Hub::new(
        host,
        Policy {
            enabled: true,
            port: 0,
            token: token.clone(),
            chats: Access::Scelte,
            chosen: vec![group.clone()],
            write: true,
            review: true,
            calendar: true,
            meetings: true,
        },
    );
    *slot.lock().unwrap() = Some(Arc::clone(&hub));
    let running = trillo_mcp::start(Arc::clone(&hub), 0, token.clone()).unwrap();

    // Without the secret nobody gets in.
    let mut stranger = Agent {
        url: running.url(),
        token: "sbagliato".into(),
        session: None,
        next: 0,
    };
    let (status, _) = stranger
        .post(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
        .unwrap();
    assert_eq!(status, 401);

    let mut agent = Agent {
        url: running.url(),
        token,
        session: None,
        next: 0,
    };
    agent.start();
    let tools = agent.rpc("tools/list", json!({}));
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    for wanted in [
        "list_chats",
        "list_people",
        "read_messages",
        "recent_messages",
        "search_messages",
        "get_image",
        "get_file",
        "list_calls",
        "list_meetings",
        "find_availability",
        "write_message",
        "add_reaction",
        "create_poll",
        "vote_poll",
        "send_trillo",
        "create_meeting",
        "answer_meeting",
        "wait_for_event",
    ] {
        assert!(names.contains(&wanted), "{wanted} missing from {names:?}");
    }

    // Only the allowed chat exists.
    let chats = agent.ok("list_chats", json!({}));
    let list = chats["chats"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{chats}");
    assert_eq!(list[0]["title"], "Progetto Agenti");
    assert!(
        agent
            .call("read_messages", json!({"chat_id": private}))
            .is_err()
    );
    let people = agent.ok("list_people", json!({}));
    assert!(
        people["people"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["name"] == "Carla Verdi")
    );

    // Reading.
    let read = agent.ok("read_messages", json!({"chat_id": group}));
    let messages = read["messages"].as_array().unwrap();
    assert!(messages.iter().any(
        |m| m["text"] == "Ci vediamo giovedì per la riunione con Rossi?"
            && m["sender"] == "Bruno Rossi"
    ));
    let file_msg = messages
        .iter()
        .find(|m| m["file"]["name"] == "note.txt")
        .unwrap();
    let img_msg = messages
        .iter()
        .find(|m| m["file"]["name"] == "grafico.png")
        .unwrap();
    let poll_msg = messages
        .iter()
        .find(|m| m["poll"]["question"] == "Pizza o sushi?")
        .unwrap();
    assert_eq!(poll_msg["message_id"], poll.id.as_str());
    let recent = agent.ok("recent_messages", json!({}));
    assert!(recent["messages"].as_array().unwrap().len() >= 4);
    assert!(
        recent["messages"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["chat_id"] == group.as_str())
    );
    let unread = agent.ok("recent_messages", json!({"unread_only": true}));
    assert!(!unread["messages"].as_array().unwrap().is_empty());

    // Searching.
    let found = agent.ok("search_messages", json!({"query": "riun ross"}));
    assert_eq!(found["hits"].as_array().unwrap().len(), 1, "{found}");
    let found = agent.ok("search_messages", json!({"query": "from:bruno verbale"}));
    assert_eq!(found["hits"].as_array().unwrap().len(), 1, "{found}");
    let none = agent.ok("search_messages", json!({"query": "privato"}));
    assert!(none["hits"].as_array().unwrap().is_empty(), "{none}");

    // Files and pictures.
    let file = agent.ok(
        "get_file",
        json!({"chat_id": group, "message_id": file_msg["message_id"]}),
    );
    assert!(
        file["text"].as_str().unwrap().contains("12000 euro"),
        "{file}"
    );
    let r = agent.rpc("tools/call", json!({"name": "get_image", "arguments": {"chat_id": group, "message_id": img_msg["message_id"]}}));
    let blocks = r["result"]["content"].as_array().unwrap();
    assert!(
        blocks
            .iter()
            .any(|b| b["type"] == "image" && b["mimeType"] == "image/png"),
        "{r}"
    );

    // Writing with review: a card waits; the user lets it go and grants
    // a window; then the agent writes alone.
    let mut since = None;
    let _ = agent.ok("wait_for_event", json!({"timeout_seconds": 1}));
    let w = agent.ok(
        "write_message",
        json!({
            "chat_id": group,
            "text": "Sì, giovedì alle 15 va bene.",
            "reply_to_message_id": messages[0]["message_id"],
            "ask_free_writing": {"minutes": 30, "reason": "seguire la conversazione"},
        }),
    );
    assert_eq!(w["state"], "pending", "{w}");
    let cards = hub.cards();
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].agent, "Claude Code");
    assert_eq!(cards[0].ask_minutes, 30);
    hub.approve(&cards[0].id, true);
    let done = agent.event(&mut since, "proposal_resolved");
    assert_eq!(done["outcome"], "sent", "{done}");
    assert!(done["free_until"].is_string());
    let chats = agent.ok("list_chats", json!({}));
    assert!(chats["chats"][0]["free_until"].is_string());
    let alone = agent.ok(
        "write_message",
        json!({"chat_id": group, "text": "Porto io le slide."}),
    );
    assert_eq!(alone["state"], "sent", "{alone}");
    hub.stop_free(&group);

    // A reaction the user discards; a vote the user accepts.
    let r = agent.ok(
        "add_reaction",
        json!({"chat_id": group, "message_id": messages[0]["message_id"], "emoji": "👍"}),
    );
    hub.discard(r["proposal_id"].as_str().unwrap());
    assert_eq!(
        agent.event(&mut since, "proposal_resolved")["outcome"],
        "discarded"
    );
    let v = agent.ok(
        "vote_poll",
        json!({"chat_id": group, "message_id": poll_msg["message_id"], "choices": [1]}),
    );
    assert!(
        agent
            .call(
                "vote_poll",
                json!({"chat_id": group, "message_id": poll_msg["message_id"], "choices": [0, 1]})
            )
            .is_err()
    );
    hub.approve(v["proposal_id"].as_str().unwrap(), false);
    assert_eq!(
        agent.event(&mut since, "proposal_resolved")["outcome"],
        "sent"
    );

    // A meeting, then the calendar and who is busy.
    let start = chrono::Local::now() + chrono::Duration::days(1);
    let end = start + chrono::Duration::hours(1);
    let m = agent.ok(
        "create_meeting",
        json!({
            "chat_id": group, "title": "Riunione con Rossi",
            "start": start.to_rfc3339(), "end": end.to_rfc3339(),
        }),
    );
    hub.approve(m["proposal_id"].as_str().unwrap(), false);
    assert_eq!(
        agent.event(&mut since, "proposal_resolved")["outcome"],
        "sent"
    );
    let cal = agent.ok("list_meetings", json!({}));
    assert!(
        cal["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["title"] == "Riunione con Rossi"),
        "{cal}"
    );
    let busy = agent.ok(
        "find_availability",
        json!({"user_ids": [bruno_id, carla_id]}),
    );
    assert_eq!(
        busy["people"][0]["busy"].as_array().unwrap().len(),
        1,
        "{busy}"
    );
    assert!(busy["people"][1]["busy"].as_array().unwrap().is_empty());

    // Bruno got everything, encrypted end to end.
    for _ in 0..3 {
        bruno.sync().unwrap();
    }
    let seen = bruno.messages(&group, None, 50).unwrap();
    let texts: Vec<String> = seen
        .iter()
        .filter_map(|m| match &m.content.body {
            Body::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert!(
        texts.contains(&"Sì, giovedì alle 15 va bene.".to_string()),
        "{texts:?}"
    );
    assert!(texts.contains(&"Porto io le slide.".to_string()));
    let polled = seen.iter().find(|m| m.content.id == poll.id).unwrap();
    assert_eq!(polled.tally.as_ref().unwrap().counts, vec![0, 1]);
    assert!(seen.iter().all(|m| m.reactions.is_empty()));

    // News: Bruno writes, the agent hears it.
    bruno.send(&group, text("Perfetto, a giovedì!")).unwrap();
    let news = agent.event(&mut since, "new_message");
    assert_eq!(news["message"]["text"], "Perfetto, a giovedì!");
    assert_eq!(news["chat_id"], group.as_str());

    // Taking the chat away hides it at once.
    hub.set_policy(Policy {
        chats: Access::Nessuna,
        ..hub.policy()
    });
    assert!(
        agent.ok("list_chats", json!({}))["chats"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    drop(running);
    tx.send(None).unwrap();
    engine_thread.join().unwrap();
}
