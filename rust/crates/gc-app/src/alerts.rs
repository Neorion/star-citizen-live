//! Desktop pop-ups for what other players send: register inbox rows,
//! mission broadcasts and chat (ports of `MissionBroadcastBanner.js`,
//! `functions/desktopInboxKinds.js` and `GlobalChatDock.watchNotifications`).
//!
//! The Electron window kept polling while hidden; our screens do not, so a
//! small thread asks the sidecar instead ([`crate::runtime`] runs it while
//! an identity is unlocked and Offline Mode is off). This module is the
//! rules only: it reads through a closure and returns what to show.

use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

pub const EVERY: Duration = Duration::from_secs(10);
/// An invite younger than this at the first look still pops up (it arrived
/// while the app was starting).
const FRESH_MS: f64 = 5.0 * 60.0 * 1000.0;
/// Newest messages of one channel shown per look.
const PER_CHANNEL: usize = 3;
/// Most pop-ups per look, so a long sleep does not flood the desktop.
const PER_LOOK: usize = 6;
const P: &str = gc_screen::P;

/// Route of one conversation: this, then the channel key.
pub const CHAT: &str = "chat:";

/// One pop-up. Clicking it opens `route`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    pub title: String,
    pub body: String,
    pub route: String,
}

/// What the player already saw or was told about. Kept for one identity.
#[derive(Debug, Default)]
pub struct Alerts {
    inbox: Option<HashSet<String>>,
    broadcasts: Option<HashSet<String>>,
    /// By channel key; a channel's first look is never announced.
    chat: HashMap<String, HashSet<String>>,
    /// Direct conversations that existed at the first look. One that appears
    /// later is somebody writing for the first time, and is announced.
    old_dms: Option<HashSet<String>>,
}

/// The sidecar's switches (`functions/settingsStore.js`); missing means the
/// default there.
struct Switches {
    desktop: bool,
    missions: bool,
    global: bool,
    groups: bool,
    direct: bool,
    focused: bool,
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

/// Chat names authors by the 64-character form of the key, the identity by
/// the 66-character one (`02…`/`03…`); both are the same player.
fn same_key(a: &str, b: &str) -> bool {
    fn x(k: &str) -> &str {
        match k.len() {
            66 if k.is_ascii() => &k[2..],
            _ => k,
        }
    }
    !a.is_empty() && x(a).eq_ignore_ascii_case(x(b))
}

fn rows(v: &Value) -> &[Value] {
    v["data"].as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// The sender's name, or a short form of the key. One line of plain text.
fn who(v: &Value, key: &str) -> String {
    match s(v, "handle") {
        "" => {
            let k: String = s(v, key).chars().take(10).collect();
            if k.is_empty() {
                "Someone".into()
            } else {
                format!("{k}…")
            }
        }
        h => clip(h, 40),
    }
}

/// Text from another player: control characters out, cut to `max`.
fn clip(t: &str, max: usize) -> String {
    t.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max)
        .collect()
}

fn enc(v: &str) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for b in v.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// Pop-up title of an inbox kind; `None` for kinds that never pop up.
fn kind_title(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "FederationInvite" => "Group invite",
        "FederationInviteDecision" => "Invite response",
        "MultisigWalletInvite" => "Shared wallet invite",
        "GroupOffer" => "Group offer",
        "GroupApplication" => "Group join request",
        "GroupApplicationDecision" => "Group join decision",
        "GroupChangeProposal" => "Group proposal",
        "MissionClaim" => "Mission completion",
        "MissionClaimDecision" => "Completion decision",
        "WalletEscrow" => "Mission escrow",
        "WalletPayout" => "Wallet payout",
        "WalletWithdrawal" => "Group withdrawal",
        "DelegationRequest" => "Signing request",
        _ => return None,
    })
}

/// JS `shouldDesktopToast`.
fn wants_popup(row: &Value) -> bool {
    let (kind, status) = (s(row, "kind"), s(row, "status"));
    if kind_title(kind).is_none() {
        return false;
    }
    let decided = matches!(status, "accepted" | "rejected");
    (status == "pending" && row["actionable"] == true)
        || (kind.ends_with("Decision") && decided)
        || (kind.starts_with("Wallet") && matches!(status, "info" | "pending" | "accepted"))
        || (matches!(
            kind,
            "MultisigWalletInvite" | "FederationInvite" | "GroupApplication"
        ) && decided
            && row["actionable"] == false)
}

fn inbox_route(row: &Value) -> String {
    let kind = s(row, "kind");
    let refs = &row["refs"];
    let (mission, group) = (s(refs, "missionId"), s(refs, "groupId"));
    if kind.starts_with("MissionClaim") && !mission.is_empty() {
        format!("/missions/{}", enc(mission))
    } else if kind != "GroupOffer" && !kind.starts_with("MissionClaim") && !group.is_empty() {
        format!("/groups/{}", enc(group))
    } else {
        "/notifications".into()
    }
}

impl Alerts {
    /// One look. `get` answers a sidecar path or `None` when it failed (that
    /// part is then skipped and asked again next time). `focused`: the
    /// player is looking at the window. `me` is the unlocked key.
    pub fn look(
        &mut self,
        get: &dyn Fn(&str) -> Option<Value>,
        me: &str,
        focused: bool,
        now_ms: f64,
    ) -> Vec<Alert> {
        // Without the switches nothing is shown: better late than unwanted.
        let Some(set) = get("/settings") else {
            return Vec::new();
        };
        let flag = |k: &str, d: bool| set["settings"][k].as_bool().unwrap_or(d);
        let sw = Switches {
            desktop: flag("notifyDesktop", true),
            missions: flag("notifyMissionBroadcasts", true),
            global: flag("notifyChatGlobal", true),
            groups: flag("notifyChatGroups", true),
            direct: flag("notifyChatDirect", true),
            focused: flag("notifyWhenFocused", false),
        };
        let mut out = Vec::new();
        self.look_inbox(get, &sw, now_ms, &mut out);
        self.look_broadcasts(get, &sw, me, &mut out);
        self.look_chat(get, &sw, me, focused, &mut out);
        if out.len() > PER_LOOK {
            let more = out.len() - (PER_LOOK - 1);
            out.truncate(PER_LOOK - 1);
            out.push(Alert {
                title: "GoonCitizen".into(),
                body: format!("{more} more notifications"),
                route: "/notifications".into(),
            });
        }
        out
    }

    fn look_inbox(
        &mut self,
        get: &dyn Fn(&str) -> Option<Value>,
        sw: &Switches,
        now_ms: f64,
        out: &mut Vec<Alert>,
    ) {
        let Some(v) = get(&format!("{P}/inbox?scope=notifications&pending=1")) else {
            return;
        };
        let cutoff = gc_insights::time::iso_from_ms((now_ms - FRESH_MS) as i64);
        let first = self.inbox.is_none();
        let seen = self.inbox.get_or_insert_default();
        for r in rows(&v) {
            // The same row again with another status is news (a decision).
            let id = format!("{} {}", s(r, "id"), s(r, "status"));
            if !wants_popup(r) || !seen.insert(id) {
                continue;
            }
            let old = first && s(r, "ts") < cutoff.as_str();
            if !sw.desktop || old {
                continue;
            }
            let title = kind_title(s(r, "kind")).unwrap_or("Notification");
            let what = match s(r, "title") {
                "" => title.to_string(),
                t => clip(t, 140),
            };
            out.push(Alert {
                title: title.into(),
                body: format!("{}: {what}", who(r, "source")),
                route: inbox_route(r),
            });
        }
    }

    fn look_broadcasts(
        &mut self,
        get: &dyn Fn(&str) -> Option<Value>,
        sw: &Switches,
        me: &str,
        out: &mut Vec<Alert>,
    ) {
        let Some(v) = get(&format!("{P}/missionbroadcasts?pending=1")) else {
            return;
        };
        let first = self.broadcasts.is_none();
        let seen = self.broadcasts.get_or_insert_default();
        let on = sw.desktop && sw.missions && v["notify"] != false;
        for b in rows(&v) {
            let id = s(b, "id");
            if id.is_empty()
                || !seen.insert(id.into())
                || first
                || !on
                || same_key(s(b, "source"), me)
            {
                continue;
            }
            let m = &b["mission"];
            let title = match s(m, "title") {
                "" => "Untitled".to_string(),
                t => clip(t, 140),
            };
            let reward = m["reward"]
                .as_i64()
                .or_else(|| s(m, "reward").parse().ok())
                .filter(|n| *n > 0)
                .map(|n| format!(" · {n} sats"))
                .unwrap_or_default();
            out.push(Alert {
                title: "Mission broadcast".into(),
                body: format!("{}: {title}{reward}", who(b, "source")),
                route: "/notifications".into(),
            });
        }
    }

    fn look_chat(
        &mut self,
        get: &dyn Fn(&str) -> Option<Value>,
        sw: &Switches,
        me: &str,
        focused: bool,
        out: &mut Vec<Alert>,
    ) {
        if !sw.desktop || !(sw.global || sw.groups || sw.direct) {
            // Switched on later, chat starts from what is there then.
            self.chat.clear();
            self.old_dms = None;
            return;
        }
        let Some(v) = get(&format!("{P}/chat/channels")) else {
            return;
        };
        let old_dms = self
            .old_dms
            .get_or_insert_with(|| {
                rows(&v)
                    .iter()
                    .filter(|c| s(c, "kind").ends_with("dm"))
                    .map(|c| s(c, "key").to_string())
                    .collect()
            })
            .clone();
        for ch in rows(&v) {
            let label = match s(ch, "kind") {
                "global" if sw.global => "Public chat".to_string(),
                "group" if sw.groups => match s(ch, "label") {
                    "" => "Group chat".to_string(),
                    l => clip(l, 60),
                },
                "dm" | "discord-dm" if sw.direct => "Direct message".to_string(),
                _ => continue,
            };
            let key = s(ch, "key");
            let new_dm = s(ch, "kind").ends_with("dm") && !old_dms.contains(key);
            let path = format!("{P}/chat/messages?channel={}&limit=30", enc(key));
            let Some(v) = get(&path) else { continue };
            let msgs = rows(&v);
            let first = !self.chat.contains_key(key);
            let seen = self.chat.entry(key.to_string()).or_default();
            let fresh: Vec<&Value> = msgs
                .iter()
                .filter(|m| !seen.contains(s(m, "id")) && !same_key(s(m, "author"), me))
                .collect();
            *seen = msgs.iter().map(|m| s(m, "id").to_string()).collect();
            if (first && !new_dm) || (focused && !sw.focused) {
                continue;
            }
            for m in fresh.iter().skip(fresh.len().saturating_sub(PER_CHANNEL)) {
                out.push(Alert {
                    title: format!("{label} · {}", who(m, "author")),
                    body: clip(&gc_screens_social::chat_preview(m), 180),
                    route: format!("{CHAT}{key}"),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;

    const NOW: f64 = 1_781_683_200_000.0; // 2026-06-17T08:00:00Z

    /// Answers by path; a missing path fails like a broken route.
    struct Net(RefCell<HashMap<String, Value>>);
    impl Net {
        fn new() -> Self {
            let n = Net(RefCell::default());
            n.set("/settings", json!({"settings": {}}));
            n.set(
                "/services/star-citizen/inbox?scope=notifications&pending=1",
                json!({"data": []}),
            );
            n.set(
                "/services/star-citizen/missionbroadcasts?pending=1",
                json!({"data": []}),
            );
            n.set(
                "/services/star-citizen/chat/channels",
                json!({"data": [
                    {"key": "global", "kind": "global"},
                    {"key": "group:g1", "kind": "group", "label": "Test group"},
                    {"key": "dm:x", "kind": "dm"}
                ]}),
            );
            n.chat("global", json!([]));
            n.chat("group%3Ag1", json!([]));
            n
        }
        fn set(&self, p: &str, v: Value) {
            self.0.borrow_mut().insert(p.into(), v);
        }
        fn inbox(&self, v: Value) {
            self.set(
                "/services/star-citizen/inbox?scope=notifications&pending=1",
                json!({ "data": v }),
            );
        }
        fn chat(&self, ch: &str, v: Value) {
            self.set(
                &format!("/services/star-citizen/chat/messages?channel={ch}&limit=30"),
                json!({ "data": v }),
            );
        }
        fn look(&self, a: &mut Alerts, focused: bool) -> Vec<Alert> {
            a.look(&|p| self.0.borrow().get(p).cloned(), "02me", focused, NOW)
        }
    }

    fn msg(id: &str, author: &str) -> Value {
        json!({"id": id, "author": author, "handle": "TestPilot", "body": "hello\nthere"})
    }

    #[test]
    fn invites_pop_up_once_and_old_ones_not_at_start() {
        let n = Net::new();
        let mut a = Alerts::default();
        let row = |id: &str, ts: &str, status: &str| {
            json!({"id": id, "ts": ts, "status": status, "actionable": status == "pending",
                   "kind": "FederationInvite", "handle": "TestPilot", "title": "Join Test group",
                   "refs": {"groupId": "g 1"}})
        };
        let old = row("old", "2026-06-17T07:00:00.000Z", "pending");
        let new = row("new", "2026-06-17T07:58:00.000Z", "pending");
        n.inbox(json!([old, new]));
        let got = n.look(&mut a, true);
        assert_eq!(
            got,
            [Alert {
                title: "Group invite".into(),
                body: "TestPilot: Join Test group".into(),
                route: "/groups/g%201".into()
            }]
        );
        assert!(n.look(&mut a, true).is_empty(), "told once");
        // The answer to it is news.
        n.inbox(json!([row("new", "2026-06-17T07:58:00.000Z", "accepted")]));
        assert_eq!(n.look(&mut a, true).len(), 1);
    }

    #[test]
    fn kinds_follow_the_original() {
        let r = |kind: &str, status: &str, actionable: bool| {
            wants_popup(&json!({"kind": kind, "status": status, "actionable": actionable}))
        };
        assert!(r("GroupApplication", "pending", true));
        assert!(!r("GroupApplication", "pending", false));
        assert!(r("MissionClaimDecision", "rejected", false));
        assert!(r("WalletPayout", "info", false));
        assert!(!r("MissionBroadcast", "pending", true), "has its own list");
        assert!(!r("Something", "pending", true));
    }

    #[test]
    fn chat_pops_up_when_away_and_never_for_my_own() {
        let n = Net::new();
        let mut a = Alerts::default();
        n.chat("global", json!([msg("1", "02aa")]));
        assert!(n.look(&mut a, false).is_empty(), "what was there");
        n.chat(
            "global",
            json!([msg("1", "02aa"), msg("2", "02aa"), msg("3", "02me")]),
        );
        n.chat("group%3Ag1", json!([msg("9", "02bb")]));
        let got = n.look(&mut a, false);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].title, "Public chat · TestPilot");
        assert_eq!(got[0].body, "hello there");
        assert_eq!(got[1].title, "Test group · TestPilot");
        // Looking at the window: read, not announced later.
        n.chat("global", json!([msg("4", "02aa")]));
        assert!(n.look(&mut a, true).is_empty());
        assert!(n.look(&mut a, false).is_empty());
    }

    #[test]
    fn direct_messages_pop_up_from_the_first_one() {
        let n = Net::new();
        let mut a = Alerts::default();
        let list = |keys: &[&str]| {
            let c: Vec<Value> = keys
                .iter()
                .map(|k| json!({"key": k, "kind": "dm", "label": "DM"}))
                .collect();
            n.set("/services/star-citizen/chat/channels", json!({ "data": c }));
        };
        list(&["dm:old"]);
        n.chat("dm%3Aold", json!([msg("1", "02aa")]));
        assert!(n.look(&mut a, false).is_empty(), "what was there");
        // Somebody new writes, with a file: its name, never the raw line.
        list(&["dm:old", "dm:new"]);
        let mut m = msg("2", "02bb");
        m["body"] = json!("fabric-doc:{\"id\":\"d1\",\"name\":\"route.txt\"}");
        m["attachment"] = json!({"documentId": "d1", "name": "route.txt"});
        n.chat("dm%3Anew", json!([m]));
        let got = n.look(&mut a, false);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].title, "Direct message · TestPilot");
        assert!(got[0].body.contains("route.txt") && !got[0].body.contains("fabric-doc"));
        assert_eq!(got[0].route, "chat:dm:new");
        assert!(n.look(&mut a, false).is_empty(), "told once");
        n.set(
            "/settings",
            json!({"settings": {"notifyChatDirect": false}}),
        );
        n.chat("dm%3Anew", json!([msg("3", "02bb")]));
        assert!(n.look(&mut a, false).is_empty());
    }

    #[test]
    fn both_forms_of_my_key_are_me() {
        let x = "ab".repeat(32);
        assert!(same_key(&x, &format!("02{x}")));
        assert!(same_key(&format!("03{x}"), &x));
        assert!(!same_key(&"cd".repeat(32), &format!("02{x}")));
        assert!(!same_key("", ""));
    }

    #[test]
    fn switches_and_failures_keep_quiet() {
        let n = Net::new();
        let mut a = Alerts::default();
        n.look(&mut a, false);
        n.chat("global", json!([msg("1", "02aa")]));
        n.set("/settings", json!({"settings": {"notifyDesktop": false}}));
        assert!(n.look(&mut a, false).is_empty());
        n.set(
            "/settings",
            json!({"settings": {"notifyChatGlobal": false}}),
        );
        n.look(&mut a, false);
        n.chat("group%3Ag1", json!([msg("5", "02bb")]));
        assert_eq!(n.look(&mut a, false).len(), 1, "groups only");
        n.0.borrow_mut().remove("/settings");
        n.chat("group%3Ag1", json!([msg("6", "02bb")]));
        assert!(n.look(&mut a, false).is_empty());
        n.set("/settings", json!({"settings": {}}));
        assert_eq!(n.look(&mut a, false).len(), 1, "told once it works again");
    }

    #[test]
    fn a_flood_is_one_summary() {
        let n = Net::new();
        let mut a = Alerts::default();
        n.look(&mut a, false);
        let b: Vec<Value> = (0..20)
            .map(|i| json!({"id": format!("b{i}"), "source": "02aa", "mission": {"title": "T", "reward": 5}}))
            .collect();
        n.set(
            "/services/star-citizen/missionbroadcasts?pending=1",
            json!({ "data": b }),
        );
        let got = n.look(&mut a, false);
        assert_eq!(got.len(), PER_LOOK);
        assert_eq!(got[5].body, "15 more notifications");
        assert!(got[0].body.ends_with("T · 5 sats"));
    }
}
