//! Members' online state on the group page (JS `functions/groupPresence.js`
//! and `GroupComposition.js`), from `GET P/presence/roster`: what other
//! players chose to share with us, by public key.

use crate::group_data::{ago, iso_ms, same_key};
use crate::util::{self, opt, short_key};
use egui::Ui;
use gc_ui_kit::theme::{self, Status};
use gc_ui_kit::widgets::{badge, pill};
use serde_json::Value;

/// A sharing app sends its state every minute. One that said "online" and
/// then went quiet this long has probably closed (JS `ONLINE_WINDOW_MS`).
const QUIET_MS: i64 = 10 * 60 * 1000;

pub fn presence_for<'a>(roster: Option<&'a Value>, key: &str) -> Option<&'a Value> {
    let rows = roster?.as_object()?;
    rows.get(key)
        .or_else(|| rows.iter().find(|(k, _)| same_key(k, key)).map(|(_, v)| v))
}

/// "You", the shared nickname, or a short key.
pub fn who(key: &str, roster: Option<&Value>, me: Option<&str>) -> String {
    if me.is_some_and(|m| same_key(m, key)) {
        return "You".into();
    }
    presence_for(roster, key)
        .and_then(|p| opt(p, "nickname"))
        .map(str::to_string)
        .unwrap_or_else(|| short_key(key))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    /// Nothing received from this member.
    NotShared,
    Offline,
    Online,
    /// Said "online", then nothing for a while.
    Quiet,
}

pub fn seen(p: Option<&Value>, now: i64) -> Seen {
    let Some(p) = p else {
        return Seen::NotShared;
    };
    if p.get("online").and_then(Value::as_bool) != Some(true) {
        return Seen::Offline;
    }
    match opt(p, "updatedAt").and_then(iso_ms) {
        Some(t) if now - t > QUIET_MS => Seen::Quiet,
        _ => Seen::Online,
    }
}

fn name<'a>(p: &'a Value, key: &str) -> Option<&'a str> {
    let v = p.get(key)?;
    opt(v, "name").or_else(|| opt(v, "slug"))
}

/// Ship, place, destination and status text, as shared.
pub fn details(p: &Value) -> String {
    let mut bits: Vec<String> = Vec::new();
    bits.extend(name(p, "ship").map(str::to_string));
    bits.extend(name(p, "location").map(|l| format!("at {l}")));
    bits.extend(name(p, "destination").map(|d| format!("going to {d}")));
    bits.extend(opt(p, "statusText").map(|t| format!("\"{t}\"")));
    bits.join(" · ")
}

/// The state part of a member's row.
pub fn state_ui(ui: &mut Ui, p: Option<&Value>, now: i64) {
    let state = seen(p, now);
    match state {
        Seen::NotShared => {
            ui.label(
                egui::RichText::new("not shared")
                    .small()
                    .color(theme::faint()),
            )
            .on_hover_text(
                "Nothing received from this member. They may not share their online state \
                 with you, or have not been online at the same time as you.",
            );
        }
        Seen::Offline => {
            badge(ui, "offline", Status::Neutral);
        }
        Seen::Online => {
            badge(ui, "online", Status::Friendly);
        }
        Seen::Quiet => {
            badge(ui, "no news", Status::Neutral)
                .on_hover_text("Was online, but has sent nothing for over 10 minutes.");
        }
    }
    let Some(p) = p else { return };
    if matches!(state, Seen::Online | Seen::Quiet) {
        let d = details(p);
        if !d.is_empty() {
            util::muted(ui, d);
        }
    }
    if matches!(state, Seen::Offline | Seen::Quiet) {
        let heard = opt(p, "updatedAt").map(|t| ago(t, now)).unwrap_or_default();
        // Our own row is always fresh; "just now" would say nothing.
        if !heard.is_empty() && p.get("sharing").is_none() {
            util::muted(ui, format!("last heard {heard}"));
        }
    }
    if p.get("sharing").and_then(Value::as_bool) == Some(false) {
        pill(ui, "only you see this", theme::muted()).on_hover_text(
            "You do not share your online state. The Identity page has the switch for it.",
        );
    }
}

/// `(name, count)`, most first.
pub type Counts = Vec<(String, usize)>;

/// Members online now, and which ships and places they shared.
pub fn summary(members: &[String], roster: Option<&Value>, now: i64) -> (usize, Counts, Counts) {
    fn add(to: &mut Counts, n: Option<&str>) {
        let Some(n) = n else { return };
        match to.iter_mut().find(|(k, _)| k == n) {
            Some((_, c)) => *c += 1,
            None => to.push((n.to_string(), 1)),
        }
    }
    let (mut online, mut ships, mut places) = (0, Counts::new(), Counts::new());
    for m in members {
        let p = presence_for(roster, m);
        if seen(p, now) != Seen::Online {
            continue;
        }
        online += 1;
        if let Some(p) = p {
            add(&mut ships, name(p, "ship"));
            add(&mut places, name(p, "location"));
        }
    }
    for c in [&mut ships, &mut places] {
        c.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    }
    (online, ships, places)
}

/// The creator's summary line above the member rows.
pub fn summary_ui(ui: &mut Ui, members: &[String], roster: Option<&Value>, now: i64) {
    let (online, ships, places) = summary(members, roster, now);
    util::muted(
        ui,
        format!("{online} of {} known to be online", members.len()),
    );
    for (label, rows) in [("Ships", ships), ("Places", places)] {
        if rows.is_empty() {
            continue;
        }
        let text: Vec<String> = rows
            .iter()
            .take(8)
            .map(|(n, c)| format!("{c} × {n}"))
            .collect();
        util::muted(ui, format!("{label}: {}", text.join(", ")));
    }
}
