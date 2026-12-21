//! Subgroups, and pinned groups in the list.

use super::group_page::{collection, page, refusing, row, P};
use super::*;
use crate::group_tree::{order, pinned, toggle_pin};
use crate::groups::GroupsScreen;
use gc_screen::{Action, Prefs};
use serde_json::json;

fn small(id: &str, name: &str, parent: Option<&str>) -> Value {
    json!({"id": id, "name": name, "creator": me(), "members": [me()], "threshold": 1,
           "visibility": "private", "parentId": parent})
}

#[test]
fn pinned_groups_come_first_and_subgroups_follow_their_parent() {
    let groups = [
        small("g-sub", "Sub", Some("g-top")),
        small("g-other", "Other", None),
        small("g-top", "Top", None),
        // Two groups that claim each other as parent must still be listed.
        small("g-x", "X", Some("g-y")),
        small("g-y", "Y", Some("g-x")),
    ];
    let ids = |pins: &[&str]| -> Vec<(String, usize)> {
        let pins: Vec<String> = pins.iter().map(|p| p.to_string()).collect();
        order(&groups, &pins)
            .iter()
            .map(|r| (r.group["id"].as_str().unwrap().to_string(), r.depth))
            .collect()
    };
    let want = |v: &[(&str, usize)]| -> Vec<(String, usize)> {
        v.iter().map(|(i, d)| (i.to_string(), *d)).collect()
    };
    assert_eq!(
        ids(&[]),
        want(&[
            ("g-other", 0),
            ("g-top", 0),
            ("g-sub", 1),
            ("g-x", 0),
            ("g-y", 1)
        ])
    );
    assert_eq!(
        ids(&["g-sub", "gone"]),
        want(&[
            ("g-sub", 0),
            ("g-other", 0),
            ("g-top", 0),
            ("g-x", 0),
            ("g-y", 1)
        ])
    );
}

#[test]
fn a_pin_is_kept_in_the_preferences() {
    let mut prefs = Prefs::default();
    toggle_pin(&mut prefs, "g-1");
    toggle_pin(&mut prefs, "g-2");
    assert_eq!(pinned(&prefs), ["g-1", "g-2"]);
    toggle_pin(&mut prefs, "g-1");
    assert_eq!(pinned(&prefs), ["g-2"]);
    assert!(prefs.take_dirty());
}

#[test]
fn pinning_in_the_tab_sends_nothing() {
    let fake = refusing(row(me(), 1));
    let mut h = harness(GroupsScreen::new(), &fake);
    settle(&mut h, "pin button", |h| has_label(h, "Pin to my list"));
    h.get_by_label("Pin to my list").click();
    settle(&mut h, "pinned", |h| {
        has_label(h, "pinned") && has_label(h, "Unpin from my list")
    });
    assert!(sent(&fake, "POST", "/").is_empty() && sent(&fake, "PUT", "/").is_empty());
}

#[test]
fn a_subgroup_is_created_under_this_group_and_can_be_opened() {
    let fake = refusing(row(me(), 1));
    fake.on(
        &format!("GET {P}/groups"),
        200,
        collection(json!([
            row(me(), 1),
            small("grp00002", "Test Squad", Some("grp00001"))
        ])),
    );
    // The first attempt fails: the reason shows and the name stays.
    fake.on(
        &format!("POST {P}/groups"),
        403,
        json!({"error": "forbidden: only a parent-group member may create a subgroup"}),
    );
    let mut h = page(&fake);
    settle(&mut h, "subgroup", |h| has_label(h, "Test Squad"));
    assert!(has_label(&h, "Subgroups (1)"));
    open_form(&mut h);
    h.state_mut().screen.detail.tree.name = "Second Squad".into();
    h.run_steps(2);
    h.get_by_label("Create subgroup").click();
    settle(&mut h, "refusal", |h| {
        h.query_by_label_contains("only a parent-group member")
            .is_some()
    });
    assert_eq!(h.state().screen.detail.tree.name, "Second Squad");
    assert_eq!(
        sent(&fake, "POST", P)[0].1,
        Some(
            json!({"name": "Second Squad", "members": [], "threshold": 1,
                    "parentId": "grp00001", "visibility": "private", "creator": me()})
        )
    );
    fake.on(
        &format!("POST {P}/groups"),
        200,
        json!({"type": "Group", "data": small("grp00003", "Second Squad", Some("grp00001"))}),
    );
    h.get_by_label("Create subgroup").click();
    settle(&mut h, "created", |h| {
        has_label(h, "\"Second Squad\" created. Open it to invite people.")
    });

    h.get_by_label("Open").click();
    h.run_steps(2);
    assert!(h
        .state()
        .env
        .actions
        .iter()
        .any(|a| matches!(a, Action::Navigate(r) if r == "/groups/grp00002")));
}

#[test]
fn opening_a_subgroup_in_the_tab_selects_it() {
    let fake = refusing(row(me(), 1));
    fake.on(
        &format!("GET {P}/groups"),
        200,
        collection(json!([
            row(me(), 1),
            small("grp00002", "Test Squad", Some("grp00001"))
        ])),
    );
    let mut h = harness(GroupsScreen::new(), &fake);
    settle(&mut h, "subgroup", |h| has_label(h, "Open"));
    h.get_by_label("Open").click();
    settle(&mut h, "the subgroup", |h| has_label(h, "Part of Ops Wing"));
}

/// Press "New subgroup" until the form shows. On a slow machine late answers
/// can redraw the page between finding the button and the click.
fn open_form<S>(h: &mut H<S>) {
    for _ in 0..300 {
        if has_label(h, "Create subgroup") {
            return;
        }
        if let Some(b) = h.query_by_label("New subgroup") {
            b.click();
        }
        h.run_steps(2);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the subgroup form did not open");
}
