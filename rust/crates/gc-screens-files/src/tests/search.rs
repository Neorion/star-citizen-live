//! Header search box.

use super::*;
use crate::search::{AppSearch, DEBOUNCE, HINT_LOCKED};
use serde_json::json;

fn search_fake() -> Arc<FakeTransport> {
    let f = FakeTransport::new();
    f.on(
        &format!("GET {P}/search"),
        200,
        json!({"type": "AppSearch", "data": {"query": "x", "hits": [
            {"kind": "file", "label": "File", "id": "doc00001", "title": "Readme.txt",
             "subtitle": "File", "href": "/files/doc00001"},
            {"kind": "channel", "label": "Channel", "id": "global", "title": "Global",
             "subtitle": "Public shoutbox", "hash": "chat", "tab": "chat", "href": null}
        ], "packs": []}}),
    );
    f
}

fn searches(fake: &FakeTransport) -> Vec<String> {
    sent(fake, "GET", &format!("{P}/search"))
        .into_iter()
        .map(|(p, _)| p)
        .collect()
}

#[test]
fn typing_sends_one_debounced_request() {
    let fake = search_fake();
    let mut c = Clocked::new(&fake);
    let mut s = AppSearch::new();
    let t0 = Instant::now();
    // Three keystrokes 50 ms apart.
    for (i, q) in ["r", "re", "rea"].iter().enumerate() {
        let t = t0 + Duration::from_millis(50 * i as u64);
        s.query = q.to_string();
        s.changed(t);
        c.frame(&mut s, t);
    }
    let last = t0 + Duration::from_millis(100);
    c.frame(&mut s, last + DEBOUNCE - Duration::from_millis(1));
    std::thread::sleep(Duration::from_millis(30));
    assert!(searches(&fake).is_empty(), "nothing before the debounce");
    c.until(&mut s, last + DEBOUNCE, "search", || {
        searches(&fake).len() == 1
    });
    std::thread::sleep(Duration::from_millis(30));
    c.frame(&mut s, last + DEBOUNCE);
    assert_eq!(searches(&fake), vec![format!("{P}/search?q=rea&limit=24")]);
    assert_eq!(s.hits.len(), 2);
    for k in 1..5 {
        c.frame(&mut s, last + DEBOUNCE * (k + 1));
    }
    assert_eq!(searches(&fake).len(), 1, "one request per query");
}

#[test]
fn a_newer_query_waits_for_the_request_in_flight() {
    let fake = search_fake();
    let mut s = AppSearch::new();
    let remote = fake.remote();
    let t0 = Instant::now();
    s.query = "ops".into();
    s.changed(t0);
    assert!(s.pump(&remote, t0 + DEBOUNCE).is_none());
    // Typed again while the first is in flight: the second waits for it.
    s.query = "ops wing".into();
    s.changed(t0 + DEBOUNCE);
    let t1 = t0 + DEBOUNCE * 2;
    for _ in 0..300 {
        s.pump(&remote, t1);
        if searches(&fake).len() == 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let got = searches(&fake);
    assert_eq!(got.len(), 2);
    assert!(got[1].ends_with("q=ops%20wing&limit=24"));
    // The stale answer to "ops" was dropped, not shown.
    for _ in 0..300 {
        s.pump(&remote, t1);
        if !s.loading() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(s.hits.len(), 2);
}

#[test]
fn hits_show_and_navigate() {
    let fake = search_fake();
    let mut h = harness(AppSearch::new(), &fake);
    h.run_steps(1);
    {
        let s = &mut h.state_mut().screen;
        s.query = "read".into();
        s.changed(Instant::now());
    }
    settle(&mut h, "hits", |h| {
        has_label(h, "Readme.txt") && has_label(h, "Public shoutbox")
    });
    h.get_by_label("Readme.txt").click();
    h.run_steps(1);
    assert_eq!(navigations(&h.state().env), vec!["/files/doc00001"]);
    assert!(h.state().screen.query.is_empty());
    assert!(!h.state().screen.open);
    // A tab hit goes to the tab.
    {
        let s = &mut h.state_mut().screen;
        s.query = "glob".into();
        s.changed(Instant::now());
    }
    settle(&mut h, "hits again", |h| has_label(h, "Global"));
    h.get_by_label("Global").click();
    h.run_steps(1);

    assert_eq!(
        navigations(&h.state().env),
        vec!["/files/doc00001".to_string(), "chat".to_string()]
    );
}

#[test]
fn locked_search_sends_nothing() {
    let fake = search_fake();
    let mut g = gates();
    g.identity = None;
    let mut h = harness_with(AppSearch::new(), &fake, g);
    h.run_steps(1);
    {
        let s = &mut h.state_mut().screen;
        s.query = "read".into();
        s.changed(Instant::now());
    }
    for _ in 0..30 {
        h.run_steps(1);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(has_label(&h, HINT_LOCKED));
    assert!(fake.requests().is_empty());
}

#[test]
fn search_errors_show_in_the_list() {
    let fake = FakeTransport::new();
    fake.on(
        &format!("GET {P}/search"),
        401,
        json!({"error": "Sign in required"}),
    );
    let mut h = harness(AppSearch::new(), &fake);
    h.run_steps(1);
    {
        let s = &mut h.state_mut().screen;
        s.query = "x".into();
        s.changed(Instant::now());
    }
    settle(&mut h, "error", |h| has_label(h, "Sign in required"));
}

#[test]
fn no_hits_hint() {
    let fake = FakeTransport::new();
    fake.on(
        &format!("GET {P}/search"),
        200,
        json!({"type": "AppSearch", "data": {"hits": [], "packs": []}}),
    );
    let mut h = harness(AppSearch::new(), &fake);
    h.run_steps(1);
    {
        let s = &mut h.state_mut().screen;
        s.query = "zz".into();
        s.changed(Instant::now());
    }
    settle(&mut h, "hint", |h| has_label(h, crate::search::HINT_NONE));
}
