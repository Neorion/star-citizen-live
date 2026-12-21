//! Chat tab and global dock.

use super::*;
use crate::chat::ChatScreen;
use crate::dock::GlobalChatDock;
use serde_json::json;

const P: &str = "/services/star-citizen";

fn chat_fake() -> Arc<FakeTransport> {
    let f = FakeTransport::new();
    f.on(
        &format!("GET {P}/chat/channels"),
        200,
        json!({"type": "Collection", "data": [
            {"key": "global", "label": "Global", "kind": "global"},
            {"key": "group:grp00001", "label": "Ops Wing", "kind": "group", "groupId": "grp00001",
             "members": [me(), pk('b')], "creator": me()}
        ]}),
    );
    f.on(
        &format!("GET {P}/chat/messages"),
        200,
        json!({"type": "Collection", "data": [
            {"id": "m1", "channel": "global", "author": pk('b'), "handle": "TestPilot",
             "body": "o7 pilots", "ts": "2026-12-02T10:11:00.000Z", "pinned": false}
        ]}),
    );
    f.on(
        &format!("POST {P}/chat/messages"),
        200,
        json!({"type": "ChatMessage", "data": {"id": "m2"}}),
    );
    f.on(
        &format!("POST {P}/chat/messages/m1/pin"),
        200,
        json!({"type": "ChatMessagePin", "data": {"id": "m1", "pinned": true}}),
    );
    f
}

#[test]
fn chat_lists_channels_and_messages_and_send_posts_the_body() {
    let fake = chat_fake();
    let mut h = harness(ChatScreen::new(), &fake);
    settle(&mut h, "channels and messages", |h| {
        has_label(h, "Ops Wing") && has_label(h, "o7 pilots")
    });
    let gets = sent(&fake, "GET", &format!("{P}/chat/messages"));
    assert_eq!(
        gets[0].0,
        format!("{P}/chat/messages?channel=global&limit=200")
    );

    h.get_by_label("Ops Wing").click();
    settle(&mut h, "group channel fetch", |_| {
        !sent(
            &fake,
            "GET",
            &format!("{P}/chat/messages?channel=group%3Agrp00001"),
        )
        .is_empty()
    });
    assert_eq!(h.state().screen.channel, "group:grp00001");

    h.state_mut().screen.draft = "  hello wing ".into();
    h.run_steps(1);
    h.get_by_label("Send").click();
    settle(&mut h, "send", |_| {
        !sent(&fake, "POST", &format!("{P}/chat/messages")).is_empty()
    });
    let posts = sent(&fake, "POST", &format!("{P}/chat/messages"));
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].0, format!("{P}/chat/messages"));
    assert_eq!(
        posts[0].1,
        Some(json!({"channel": "group:grp00001", "body": "hello wing"}))
    );
    settle(&mut h, "draft cleared", |h| {
        h.state().screen.draft.is_empty()
    });
}

#[test]
fn pin_posts_the_toggle() {
    let fake = chat_fake();
    let mut h = harness(ChatScreen::new(), &fake);
    settle(&mut h, "messages", |h| has_label(h, "o7 pilots"));
    h.get_by_label("Pin").click();
    settle(&mut h, "pin", |h| has_label(h, "Unpin"));
    let pins = sent(&fake, "POST", &format!("{P}/chat/messages/m1/pin"));
    assert_eq!(pins.len(), 1);
    assert_eq!(pins[0].1, Some(json!({"pinned": true})));
}

/// Wait (real time) until `cond` holds; requests are logged by a worker.
fn wait_for(what: &str, cond: impl Fn() -> bool) {
    for _ in 0..500 {
        if cond() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for {what}");
}

#[test]
fn chat_polls_every_three_seconds_while_shown() {
    let fake = chat_fake();
    let mut c = Clocked::new(&fake);
    let mut chat = ChatScreen::new();
    let t0 = Instant::now();
    let msgs = || sent(&fake, "GET", &format!("{P}/chat/messages")).len();
    c.frame(&mut chat, t0);
    wait_for("first fetch", || msgs() == 1);
    // Collect the answer without moving the clock.
    for _ in 0..100 {
        c.frame(&mut chat, t0);
        std::thread::sleep(Duration::from_millis(5));
    }
    for ms in [100, 600, 1100, 1600, 2100, 2600, 2900] {
        c.frame(&mut chat, t0 + Duration::from_millis(ms));
    }
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(msgs(), 1, "no second fetch before 3 s");
    c.frame(&mut chat, t0 + Duration::from_millis(3100));
    wait_for("second fetch", || msgs() == 2);
}

fn dock_fake(bodies: &[(&str, String)]) -> Arc<FakeTransport> {
    let f = FakeTransport::new();
    set_global(&f, bodies);
    f
}

fn set_global(f: &FakeTransport, bodies: &[(&str, String)]) {
    let data: Vec<Value> = bodies
        .iter()
        .map(|(id, author)| {
            json!({"id": id, "channel": "global", "author": author, "handle": "TestPilot",
                   "body": format!("msg {id}"), "ts": "2026-12-02T10:00:00Z"})
        })
        .collect();
    f.on(
        &format!("GET {P}/chat/messages"),
        200,
        json!({"type": "Collection", "data": data}),
    );
}

#[test]
fn dock_counts_unread_and_polls_no_faster_than_ten_seconds_collapsed() {
    let fake = dock_fake(&[("g1", pk('b'))]);
    let mut c = Clocked::new(&fake);
    let mut dock = GlobalChatDock::new();
    let t0 = Instant::now();
    let polls = || sent(&fake, "GET", &format!("{P}/chat/messages")).len();

    // Frame at a fixed time until the answer is in.
    let settle_at = |c: &mut Clocked, dock: &mut GlobalChatDock, t: Instant| {
        for _ in 0..500 {
            c.frame(dock, t);
            if dock.got == Some(t) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("no answer");
    };

    c.frame(&mut dock, t0);
    wait_for("first poll", || polls() == 1);
    assert_eq!(
        sent(&fake, "GET", &format!("{P}/chat/messages"))[0].0,
        format!("{P}/chat/messages?channel=global&limit=80")
    );
    let t1 = t0 + Duration::from_millis(100);
    settle_at(&mut c, &mut dock, t1);
    assert_eq!(dock.unread, 0, "first load is acknowledged");

    // Two new messages: one from someone else, one of ours.
    set_global(&fake, &[("g1", pk('b')), ("g2", pk('c')), ("g3", me())]);
    for s in 1..10 {
        c.frame(&mut dock, t0 + Duration::from_secs(s));
    }
    c.frame(&mut dock, t0 + Duration::from_millis(9_900));
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(polls(), 1, "collapsed dock waits 10 s");

    c.frame(&mut dock, t0 + Duration::from_millis(10_100));
    wait_for("second poll", || polls() == 2);
    settle_at(&mut c, &mut dock, t0 + Duration::from_millis(10_200));
    assert_eq!(dock.unread, 1, "own message is not unread");
    assert_eq!(dock.open, Some(false), "collapsed by default");

    // Open: polls every 3 s and clears unread.
    dock.open = Some(true);
    let t2 = t0 + Duration::from_millis(10_300);
    c.frame(&mut dock, t2);
    wait_for("poll on open", || polls() == 3);
    settle_at(&mut c, &mut dock, t0 + Duration::from_millis(10_400));
    assert_eq!(dock.unread, 0);
    c.frame(&mut dock, t2 + Duration::from_millis(2_900));
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(polls(), 3);
    c.frame(&mut dock, t2 + Duration::from_millis(3_000));
    wait_for("open poll after 3 s", || polls() == 4);
}

#[test]
fn dock_shows_the_unread_badge() {
    let fake = dock_fake(&[("g1", pk('b')), ("g2", pk('c'))]);
    let mut dock = GlobalChatDock::new();
    dock.bootstrapped = true; // as if a first load happened earlier
    let mut h = harness(dock, &fake);
    settle(&mut h, "unread badge", |h| has_label(h, "Global chat (2)"));
    assert!(has_label(&h, "2 unread"));
    h.get_by_label("Global chat (2)").click();
    settle(&mut h, "dock open", |h| has_label(h, "msg g2"));
    assert_eq!(h.state().screen.unread, 0);
    assert!(h.state().env.prefs.bool("chatDock.open"));
}

#[test]
fn dock_stands_down_while_the_chat_tab_is_active() {
    let fake = dock_fake(&[("g1", pk('b'))]);
    let mut c = Clocked::new(&fake);
    let mut dock = GlobalChatDock::new();
    let polls = || sent(&fake, "GET", &format!("{P}/chat/messages")).len();
    let t0 = Instant::now();

    // Load once on another tab.
    c.env.active_tab = "home".into();
    c.frame(&mut dock, t0);
    wait_for("first poll", || polls() == 1);
    for _ in 0..500 {
        c.frame(&mut dock, t0);
        if dock.got.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(dock.bootstrapped);

    // On the Chat tab: no poll even long past the interval, no badge.
    set_global(&fake, &[("g1", pk('b')), ("g2", pk('c'))]);
    c.env.active_tab = crate::CHAT_TAB.0.into();
    for s in 1..=30 {
        c.frame(&mut dock, t0 + Duration::from_secs(s));
    }
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(polls(), 1, "no dock poll under the Chat tab");
    assert_eq!(dock.unread, 0);
    assert!(c.env.actions.is_empty(), "no notifications");

    // Back on another tab: polls at once, and what came meanwhile is read.
    c.env.active_tab = "home".into();
    let t1 = t0 + Duration::from_secs(31);
    c.frame(&mut dock, t1);
    wait_for("poll after leaving Chat", || polls() == 2);
    for _ in 0..500 {
        c.frame(&mut dock, t1);
        if dock.got == Some(t1) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(dock.got, Some(t1));
    assert_eq!(dock.unread, 0, "seen on the Chat tab");
    assert!(!c
        .env
        .actions
        .iter()
        .any(|a| matches!(a, gc_screen::Action::Notify { .. })));
}

#[test]
fn dock_draws_nothing_on_the_chat_tab() {
    let fake = dock_fake(&[("g1", pk('b')), ("g2", pk('c'))]);
    let mut dock = GlobalChatDock::new();
    dock.bootstrapped = true;
    let mut h = harness(dock, &fake);
    settle(&mut h, "unread badge", |h| has_label(h, "Global chat (2)"));
    h.state_mut().env.active_tab = crate::CHAT_TAB.0.into();
    h.run_steps(2);
    assert!(!has_label(&h, "Global chat (2)"));
    assert!(!has_label(&h, "Global chat"));
}

/// The message box (the page has search boxes too).
fn message_box<S>(h: &H<S>) -> egui_kittest::Node<'_> {
    h.get_by(|n| {
        n.placeholder()
            .is_some_and(|t| t == "Message" || t == "Message everyone")
    })
}

/// Type into the message box and press Enter, as a player would.
fn type_and_enter<S>(h: &mut H<S>, text: &str) {
    message_box(h).type_text(text);
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(2);
}

/// The message box holds keyboard focus.
fn box_focused<S>(h: &H<S>) -> bool {
    message_box(h).is_focused()
}

/// Review finding 8: after Enter sends a message the box keeps the cursor,
/// so the next message can be typed straight away.
#[test]
fn chat_box_keeps_focus_after_enter() {
    let fake = chat_fake();
    let mut h = harness(ChatScreen::new(), &fake);
    settle(&mut h, "messages", |h| has_label(h, "o7 pilots"));
    message_box(&h).focus();
    h.run_steps(1);
    type_and_enter(&mut h, "hello");
    settle(&mut h, "first send", |_| {
        sent(&fake, "POST", &format!("{P}/chat/messages")).len() == 1
    });
    settle(&mut h, "draft cleared", |h| {
        h.state().screen.draft.is_empty()
    });
    assert!(box_focused(&h), "message box lost focus after Enter");

    // No click in between: the second message goes out too.
    type_and_enter(&mut h, "again");
    settle(&mut h, "second send", |_| {
        sent(&fake, "POST", &format!("{P}/chat/messages")).len() == 2
    });
    let posts = sent(&fake, "POST", &format!("{P}/chat/messages"));
    assert_eq!(
        posts[1].1,
        Some(json!({"channel": "global", "body": "again"}))
    );
}

/// The same for the global chat dock.
#[test]
fn dock_box_keeps_focus_after_enter() {
    let fake = dock_fake(&[("g1", pk('b'))]);
    fake.on(
        &format!("POST {P}/chat/messages"),
        200,
        json!({"type": "ChatMessage", "data": {"id": "g2"}}),
    );
    let mut dock = GlobalChatDock::new();
    dock.bootstrapped = true;
    let mut h = harness(dock, &fake);
    settle(&mut h, "dock button", |h| has_label(h, "Global chat (1)"));
    h.get_by_label("Global chat (1)").click();
    settle(&mut h, "dock open", |h| has_label(h, "msg g1"));
    message_box(&h).focus();
    h.run_steps(1);
    type_and_enter(&mut h, "hello");
    settle(&mut h, "send", |_| {
        sent(&fake, "POST", &format!("{P}/chat/messages")).len() == 1
    });
    assert!(box_focused(&h), "dock box lost focus after Enter");
}
