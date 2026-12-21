//! Direct messages, people, search, files, slash commands and pins.
//!
//! Answers are shaped like the real sidecar's: message authors are x-only
//! keys, the presence list uses compressed ones.

use super::*;
use crate::chat::ChatScreen;
use crate::chat_open::PREF_CHAT_OPEN;
use crate::dock::GlobalChatDock;
use gc_screen::{Action, PickKind, ShellEvent};
use serde_json::json;
use std::path::PathBuf;

const P: &str = "/services/star-citizen";

fn x(c: char) -> String {
    c.to_string().repeat(64)
}

fn dm(a: char, b: char) -> String {
    format!("dm:{}:{}", x(a), x(b))
}

fn fake() -> Arc<FakeTransport> {
    let f = FakeTransport::new();
    f.on(
        &format!("GET {P}/chat/channels"),
        200,
        json!({"type": "Collection", "data": [
            {"key": "global", "label": "Global", "kind": "global"},
            {"key": "group:grp00001", "label": "Ops Wing", "kind": "group", "groupId": "grp00001"},
            // Named by another app with the long form of the keys.
            {"key": format!("dm:{}:{}", me(), pk('c')), "label": "DM cccccccc…", "kind": "dm",
             "peerPubkey": pk('c'), "lastTs": "2026-12-02T10:00:00.000Z"}
        ]}),
    );
    messages(
        &f,
        json!([{"id": "m1", "channel": "global", "author": x('b'), "handle": "TestPilot",
                "body": "o7 pilots", "ts": "2026-12-02T10:11:00.000Z"}]),
    );
    f.on(
        &format!("GET {P}/groups"),
        200,
        json!({"type": "Collection", "data": [
            {"id": "grp00001", "name": "Ops Wing", "creator": me(), "validators": [me()],
             "members": [me(), pk('b'), pk('d')]}
        ]}),
    );
    f.on(
        &format!("GET {P}/presence/roster"),
        200,
        json!({"type": "PeerPresenceRoster", "data": {
            (pk('b')): {"online": true, "nickname": "TestPilot",
                "ship": {"slug": "avenger", "name": "Avenger Titan"},
                "location": {"name": "Port Tressler"}, "destination": null},
            (me()): {"online": false, "sharing": false, "ship": null,
                "location": {"name": "Lorville"}},
            (pk('c')): {"online": false, "nickname": "Wingmate", "ship": null, "location": null}
        }}),
    );
    f.on(
        &format!("GET {P}/profiles/{}", pk('b')),
        200,
        json!({"type": "PeerProfileDetail", "data": {"pubkey": pk('b'),
            "profile": {"nickname": "TestPilot", "scHandle": "TestPilot_SC", "bio": "Hauler"}}}),
    );
    f.on(
        "GET /settings",
        200,
        json!({"settings": {}, "runtime": {"groupChatSeal": false,
            "documents": {"enable": true, "defaultPriceSats": 716}}}),
    );
    f.on(
        &format!("POST {P}/chat/messages"),
        200,
        json!({"type": "ChatMessage", "data": {"id": "m2",
            "attachment": {"documentId": "d1", "name": "note.txt"}}}),
    );
    f
}

fn messages(f: &FakeTransport, rows: Value) {
    f.on(
        &format!("GET {P}/chat/messages"),
        200,
        json!({"type": "Collection", "data": rows}),
    );
}

fn open(f: &Arc<FakeTransport>) -> H<ChatScreen> {
    let mut h = harness(ChatScreen::new(), f);
    h.state_mut()
        .env
        .gates
        .features
        .insert("documents".into(), true);
    settle(&mut h, "chat", |h| {
        has_label(h, "Ops Wing")
            && h.query_by_label_contains("3 people, 1 online").is_some()
            && h.query_all_by_label("DM Wingmate").count() == 1
    });
    h
}

fn contains<S>(h: &H<S>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

fn posts(f: &FakeTransport) -> Vec<Value> {
    sent(f, "POST", &format!("{P}/chat/messages"))
        .into_iter()
        .filter_map(|(_, b)| b)
        .collect()
}

fn box_with<'a, S>(h: &'a H<S>, hint: &'a str) -> egui_kittest::Node<'a> {
    h.get_by(move |n| n.placeholder() == Some(hint))
}

#[test]
fn a_pasted_key_opens_a_direct_message_and_sends_nothing_until_send() {
    let f = fake();
    let mut h = open(&f);
    h.get_by_label("New direct message").click();
    h.run_steps(2);
    box_with(&h, "Paste a public key").focus();
    h.run_steps(1);
    box_with(&h, "Paste a public key").type_text("not a key");
    h.run_steps(2);
    h.get_by_label("Open conversation").click();
    h.run_steps(2);
    assert!(contains(&h, "That is not a public key"));
    assert_eq!(h.state().screen.channel, "global");

    h.state_mut().screen.new_dm = Some((format!(" {} ", pk('e')), None));
    h.run_steps(2);
    h.get_by_label("Open conversation").click();
    h.run_steps(3);
    // Same channel name the sidecar and the other person's app build.
    assert_eq!(h.state().screen.channel, dm('a', 'e'));
    assert!(contains(&h, "Not encrypted."), "says so before sending");
    assert!(posts(&f).is_empty(), "opening sends nothing");

    h.state_mut().screen.draft = "hello".into();
    h.run_steps(1);
    h.get_by_label("Send").click();
    settle(&mut h, "send", |_| !posts(&f).is_empty());
    assert_eq!(
        posts(&f),
        vec![json!({"channel": dm('a', 'e'), "body": "hello"})]
    );
}

#[test]
fn a_failed_send_keeps_the_text_and_shows_why() {
    let f = fake();
    f.on(
        &format!("POST {P}/chat/messages"),
        403,
        json!({"error": "forbidden: not a member of this channel"}),
    );
    let mut h = open(&f);
    h.state_mut().screen.draft = "keep me".into();
    h.run_steps(1);
    h.get_by_label("Send").click();
    settle(&mut h, "error", |h| contains(h, "forbidden: not a member"));
    assert_eq!(h.state().screen.draft, "keep me");
}

#[test]
fn a_person_card_shows_what_they_share_and_opens_message_and_group() {
    let f = fake();
    let mut h = open(&f);
    // The people list comes before the messages, where they are an author.
    let role = egui::accesskit::Role::Button;
    h.query_all_by_role_and_label(role, "TestPilot")
        .next()
        .unwrap()
        .click();
    settle(&mut h, "profile", |h| contains(h, "TestPilot_SC"));
    assert!(has_label(&h, "Ship: Avenger Titan"));
    assert!(has_label(&h, "Place: Port Tressler"));
    assert!(has_label(&h, &pk('b')), "full key");
    // The panel starts right of the conversation, also with a card open.
    let edge = h.get_by_label("Hide people").rect().right();
    let left = h.get_by_label("Ship: Avenger Titan").rect().left();
    assert!(left > edge, "card cut off: {left} is not right of {edge}");
    h.get_by_label("Open Ops Wing").click();
    h.run_steps(2);
    h.get_by_label("Profile").click();
    h.run_steps(2);
    let routes: Vec<String> = h
        .state()
        .env
        .actions
        .iter()
        .filter_map(|a| match a {
            Action::Navigate(r) => Some(r.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        routes,
        vec![
            "/groups/grp00001".to_string(),
            format!("/profiles/{}", pk('b'))
        ]
    );
    h.get_by_label("Message").click();
    h.run_steps(3);
    assert_eq!(h.state().screen.channel, dm('a', 'b'));
    assert!(has_label(&h, "2 people, 1 online"));
    assert!(posts(&f).is_empty());
}

#[test]
fn your_own_card_says_when_your_place_is_not_shared() {
    let f = fake();
    let mut h = open(&f);
    h.state_mut().screen.people.select(&me());
    h.run_steps(2);
    assert!(has_label(&h, "Place: Lorville"));
    assert!(contains(&h, "Only on this computer"));
    assert!(!has_label(&h, "Message"), "no message to yourself");
}

#[test]
fn group_members_show_their_role() {
    let f = fake();
    let mut h = open(&f);
    h.get_by_label("Ops Wing").click();
    settle(&mut h, "members", |h| has_label(h, "Group members"));
    assert!(has_label(&h, "3 people, 1 online"));
    assert!(has_label(&h, "creator"));
    assert!(contains(&h, "not encrypted"), "seal is off");
}

#[test]
fn another_screen_can_open_a_conversation() {
    let f = fake();
    let mut h = open(&f);
    let ask = |h: &mut H<ChatScreen>, v: Value| {
        h.state_mut().env.prefs.set(PREF_CHAT_OPEN, v);
        h.run_steps(2);
        assert_eq!(h.state().env.prefs.get(PREF_CHAT_OPEN), Some(&Value::Null));
        h.state().screen.channel.clone()
    };
    assert_eq!(
        ask(&mut h, json!({"channel": "group:grp00001"})),
        "group:grp00001"
    );
    assert_eq!(
        ask(&mut h, json!({"person": pk('e'), "name": "Newcomer"})),
        dm('a', 'e')
    );
    assert_eq!(h.query_all_by_label("DM Newcomer").count(), 2);
    // An existing conversation is reused, whatever its channel is called.
    assert_eq!(
        ask(&mut h, json!({"person": x('c')})),
        format!("dm:{}:{}", me(), pk('c'))
    );
    ask(&mut h, json!({"people": "wing"}));
    assert_eq!(h.state().screen.people.query, "wing");
    assert!(posts(&f).is_empty());
}

#[test]
fn channel_and_people_search() {
    let f = fake();
    let mut h = open(&f);
    h.state_mut().screen.channel_query = "ops".into();
    h.run_steps(2);
    assert!(has_label(&h, "Ops Wing"));
    assert!(!has_label(&h, "DM Wingmate"));
    // The open channel stays.
    assert!(h.query_all_by_label("Global").count() >= 1);
    h.state_mut().screen.channel_query.clear();
    h.get_by_label("Direct").click();
    h.run_steps(2);
    assert!(!has_label(&h, "Ops Wing"));
    assert!(has_label(&h, "DM Wingmate"));

    // Someone known only through a group is found.
    h.state_mut().screen.people.query = "dddd".into();
    h.run_steps(2);
    assert!(has_label(&h, "No one here matches."));
    assert!(has_label(&h, "ELSEWHERE") || contains(&h, "Elsewhere"));
    assert!(has_label(&h, "02dddddd…"));
}

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gc-chat-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The id of the last picker asked for.
fn last_pick(h: &H<ChatScreen>, want: PickKind) -> Option<u64> {
    h.state().env.actions.iter().rev().find_map(|a| match a {
        Action::Pick { id, kind } if *kind == want => Some(*id),
        _ => None,
    })
}

fn pick(h: &mut H<ChatScreen>, id: u64, paths: Vec<String>) {
    h.state_mut()
        .screen
        .on_shell(&ShellEvent::Picked { id, paths });
}

#[test]
fn a_file_is_shown_with_its_audience_before_it_is_sent() {
    let f = fake();
    let dir = temp("send");
    let path = dir.join("note.txt");
    std::fs::write(&path, b"hello").unwrap();
    let mut h = open(&f);
    h.get_by_label("Attach file").click();
    h.run_steps(2);
    let id = last_pick(&h, PickKind::File).expect("file picker");
    // Another screen's pick is ignored.
    pick(&mut h, id + 7, vec!["nope".into()]);
    pick(&mut h, id, vec![path.to_string_lossy().to_string()]);
    settle(&mut h, "preview", |h| h.state().screen.file.is_some());
    h.run_steps(2);
    assert!(has_label(&h, "note.txt · 5 bytes · text/plain"));
    assert!(contains(&h, "Who sees the message: Public"));
    assert!(contains(&h, "listed"));
    assert!(posts(&f).is_empty(), "nothing is sent by picking");

    // A failed send keeps the file.
    f.on(
        &format!("POST {P}/chat/messages"),
        400,
        json!({"error": "document exceeds 5 bytes"}),
    );
    h.get_by_label("Send file").click();
    settle(&mut h, "error", |h| contains(h, "document exceeds"));
    assert!(h.state().screen.file.is_some());

    f.on(
        &format!("POST {P}/chat/messages"),
        200,
        json!({"type": "ChatMessage", "data": {"id": "m2",
            "attachment": {"documentId": "d1", "name": "note.txt"}}}),
    );
    h.state_mut().screen.fee = Some("0".into());
    h.state_mut().screen.draft = "look".into();
    h.run_steps(2);
    h.get_by_label("Send file").click();
    settle(&mut h, "sent", |h| h.state().screen.file.is_none());
    let all = posts(&f);
    assert_eq!(
        all.last().unwrap(),
        &json!({"channel": "global", "body": "look", "purchasePriceSats": 0,
            "file": {"name": "note.txt", "mime": "text/plain", "size": 5,
                     "contentBase64": "aGVsbG8="}})
    );
    // The first try used the sidecar's default fee, as in the JS.
    assert_eq!(all[0]["purchasePriceSats"], 716);
    std::fs::remove_dir_all(&dir).unwrap();
}

fn with_file(f: &FakeTransport, name: &str) {
    let meta = json!({"kind": "DocumentPublish", "documentId": "d1", "name": name,
        "mime": "text/plain", "purchasePriceSats": 0, "sealed": false, "size": 5});
    messages(
        f,
        json!([{"id": "m1", "channel": "global", "author": x('b'), "handle": "TestPilot",
                "body": format!("fabric-doc:{meta}\nsee this"), "ts": "2026-12-02T10:11:00.000Z",
                "attachment": meta}]),
    );
}

#[test]
fn a_received_file_is_saved_where_the_player_says_under_a_safe_name() {
    let f = fake();
    with_file(&f, "..\\..\\evil.bat");
    f.on(
        &format!("GET {P}/documents/d1"),
        200,
        json!({"type": "Document", "data": {"document": {"id": "d1", "contentBase64": "aGVsbG8="}}}),
    );
    let dir = temp("save");
    let mut h = open(&f);
    settle(&mut h, "card", |h| has_label(h, "📎 evil.bat"));
    assert!(has_label(&h, "see this"));
    assert!(!contains(&h, "fabric-doc"), "the raw line is hidden");
    assert!(contains(&h, "can run code"));
    assert!(sent(&f, "GET", &format!("{P}/documents")).is_empty());

    h.get_by_label("Save to a folder…").click();
    settle(&mut h, "folder picker", |h| {
        last_pick(h, PickKind::Folder).is_some()
    });
    let id = last_pick(&h, PickKind::Folder).unwrap();
    // Cancelled: nothing written, and it can be tried again.
    pick(&mut h, id, vec![]);
    h.run_steps(2);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);

    h.get_by_label("Save to a folder…").click();
    settle(&mut h, "second picker", |h| {
        last_pick(h, PickKind::Folder).is_some_and(|n| n != id)
    });
    let id = last_pick(&h, PickKind::Folder).unwrap();
    pick(&mut h, id, vec![dir.to_string_lossy().to_string()]);
    settle(&mut h, "saved", |h| contains(h, "Saved to "));
    assert_eq!(std::fs::read(dir.join("evil.bat")).unwrap(), b"hello");
    assert!(
        !h.state()
            .env
            .actions
            .iter()
            .any(|a| !matches!(a, Action::Pick { .. })),
        "never opened"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_file_this_computer_does_not_have_says_so() {
    let f = fake();
    with_file(&f, "map.png");
    // A peer's listing: no content.
    f.on(
        &format!("GET {P}/documents/d1"),
        200,
        json!({"type": "Document", "data": {"document": {"id": "d1", "local": false}}, "local": false}),
    );
    let mut h = open(&f);
    settle(&mut h, "card", |h| has_label(h, "📎 map.png"));
    h.get_by_label("Save to a folder…").click();
    settle(&mut h, "reason", |h| {
        contains(h, "This computer does not have that file")
    });
    assert!(last_pick(&h, PickKind::Folder).is_none());

    // With Document Exchange off there is no Save button to fail.
    h.state_mut().env.gates.features.clear();
    h.run_steps(2);
    assert!(!has_label(&h, "Save to a folder…"));
    assert!(contains(&h, "Document Exchange is off"));
}

#[test]
fn slash_commands_run_and_lookup_says_who_sees_it() {
    let f = fake();
    let mut h = open(&f);
    box_with(&h, "Message").focus();
    h.run_steps(1);
    box_with(&h, "Message").type_text("/pr");
    h.run_steps(2);
    assert!(contains(&h, "/price  Set the download fee"));
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    assert_eq!(h.state().screen.draft, "/price ");
    h.state_mut().screen.draft = "/price 0".into();
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    assert_eq!(h.state().screen.fee.as_deref(), Some("0"));
    assert!(posts(&f).is_empty(), "commands are not posted");

    h.state_mut().screen.draft = "/".into();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(1);
    assert_eq!(h.state().screen.slash_at, 1);
    h.state_mut().screen.draft = "/help".into();
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
    assert!(has_label(&h, "Close help"));

    h.state_mut().screen.draft = "/Lookup TestPilot".into();
    h.run_steps(2);
    assert!(contains(&h, "A lookup goes to every peer"));
    h.get_by_label("Send").click();
    settle(&mut h, "lookup", |_| !posts(&f).is_empty());
    assert_eq!(posts(&f)[0]["body"], "/lookup TestPilot");
}

#[test]
fn too_long_a_message_is_not_sent() {
    let f = fake();
    let mut h = open(&f);
    h.state_mut().screen.draft = "x".repeat(2001);
    h.run_steps(2);
    assert!(has_label(&h, "That message is too long to send."));
    h.get_by_label("Send").click();
    h.run_steps(3);
    assert!(posts(&f).is_empty());
}

#[test]
fn pinned_messages_are_listed_and_marked_on_click() {
    let f = fake();
    messages(
        &f,
        json!([
            {"id": "m1", "channel": "global", "author": x('b'), "handle": "TestPilot",
             "body": "meet at Hurston", "ts": "2026-12-02T10:11:00.000Z", "pinned": true},
            {"id": "m2", "channel": "global", "author": x('b'), "handle": "TestPilot",
             "body": "later", "ts": "2026-12-02T10:12:00.000Z"}
        ]),
    );
    let mut h = open(&f);
    h.get_by_label("Pinned (1)").click();
    h.run_steps(2);
    h.get_by_label("TestPilot: meet at Hurston").click();
    h.run_steps(3);
    assert_eq!(h.state().screen.highlight.as_deref(), Some("m1"));
    assert!(h.state().screen.jump.is_none());
}

#[test]
fn a_receipt_is_sent_only_on_click() {
    let f = fake();
    messages(
        &f,
        json!([
            {"id": "m1", "channel": "group:grp00001", "author": x('b'), "body": "form up",
             "ts": "2026-12-02T10:11:00.000Z", "wireHash": "AB12",
             "delivery": {"wireHash": "AB12", "contractId": "c1", "readers": 3, "receivedCount": 2,
                "receiptCount": 1, "aggregate": {"received": false, "receipt": false},
                "local": {"received": true, "receipt": false}}},
            {"id": "m2", "channel": "group:grp00001", "author": x('a'), "body": "mine",
             "ts": "2026-12-02T10:12:00.000Z", "delivery": null}
        ]),
    );
    f.on(
        &format!("POST {P}/delivery/ab12/receipt"),
        200,
        json!({"type": "DeliveryReceipt", "data": {}}),
    );
    let mut h = open(&f);
    settle(&mut h, "ticks", |h| has_label(h, "○ received 2/3"));
    assert!(has_label(&h, "not on the network yet"));
    let receipts = || sent(&f, "POST", &format!("{P}/delivery"));
    assert!(receipts().is_empty());
    h.get_by_label("Send receipt").click();
    settle(&mut h, "receipt", |_| !receipts().is_empty());
    assert_eq!(
        receipts()[0].1,
        Some(json!({"chatMessageId": "m1", "contractId": "c1"}))
    );
}

#[test]
fn people_and_presence_are_not_asked_for_while_the_panel_is_hidden() {
    let f = fake();
    let mut h = harness_sized(ChatScreen::new(), &f, egui::vec2(800.0, 700.0));
    settle(&mut h, "narrow chat", |h| has_label(h, "o7 pilots"));
    h.run_steps(5);
    assert!(sent(&f, "GET", &format!("{P}/presence")).is_empty());
    // Clicking a name opens the panel on that person.
    h.get_by_label("TestPilot").click();
    settle(&mut h, "card", |h| {
        contains(h, "TestPilot_SC") || has_label(h, "Copy key")
    });
}

#[test]
fn an_identity_change_drops_conversations_and_the_unsent_file() {
    let f = fake();
    let mut h = open(&f);
    h.state_mut()
        .screen
        .open_dm(&me(), &pk('e'), Some("Newcomer"));
    h.state_mut().screen.on_shell(&ShellEvent::IdentityChanged);
    h.run_steps(2);
    assert_eq!(h.state().screen.channel, "global");
    assert!(!has_label(&h, "DM Newcomer"));
}

/// The sidecar stores our own messages under the short form of our key.
#[test]
fn dock_does_not_count_own_messages_and_hides_the_file_line() {
    let f = fake();
    messages(
        &f,
        json!([
            {"id": "g1", "channel": "global", "author": x('a'), "body": "mine",
             "ts": "2026-12-02T10:00:00Z"},
            {"id": "g2", "channel": "global", "author": x('b'), "handle": "TestPilot",
             "body": "fabric-doc:{\"documentId\":\"d1\",\"name\":\"map.png\"}\n📎 map.png",
             "ts": "2026-12-02T10:01:00Z"}
        ]),
    );
    let mut dock = GlobalChatDock::new();
    dock.bootstrapped = true;
    let mut h = harness(dock, &f);
    settle(&mut h, "one unread", |h| has_label(h, "Global chat (1)"));
    h.get_by_label("Global chat (1)").click();
    settle(&mut h, "file name", |h| has_label(h, "File: map.png"));
}
