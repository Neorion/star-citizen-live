//! What a group page knows, and where it comes from.
//!
//! The sidecar answers the per-group routes (`/groups/:id`, `/proposals`,
//! `/applications`, `/statechain`, `/fleets`) for a signed-in web session.
//! This app has none (it holds the per-launch token instead), so for a
//! private group they answer 403, and a public group is described as if to a
//! visitor. The routes the app may read hold the same facts: the full record
//! is in `GET /groups`, proposals, join requests and history are in
//! `GET /inbox?groupId=`. Each fact is asked for on its own route first and
//! read from there when that is refused.

use crate::util::{arr, list, num, opt, s};
use gc_screen::{Poller, Remote};
use serde_json::{json, Map, Value};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Lowercase x-only form (64 hex) of a compressed (66) or x-only key.
pub fn x_only(key: &str) -> Option<String> {
    let k = key.trim().to_ascii_lowercase();
    let hex = |t: &str| t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit());
    let x = if hex(&k) {
        k.as_str()
    } else {
        k.strip_prefix("02").or_else(|| k.strip_prefix("03"))?
    };
    hex(x).then(|| x.to_string())
}

/// Same person, whichever form each key is in (JS `pubkeysMatch`). Groups,
/// presence and the audit log use compressed keys, chat and wallets x-only.
pub fn same_key(a: &str, b: &str) -> bool {
    matches!((x_only(a), x_only(b)), (Some(x), Some(y)) if x == y)
}

fn role_in(row: &Value, me: Option<&str>) -> Option<&'static str> {
    let me = me?;
    if same_key(s(row, "creator"), me) {
        return Some("creator");
    }
    arr(row, "members")
        .iter()
        .filter_map(Value::as_str)
        .any(|m| same_key(m, me))
        .then_some("member")
}

/// The group to show: the route's own answer when it knows us as a member,
/// else the full record from the group list, else the public summary.
pub fn resolve(
    detail: Option<&Value>,
    groups: &[Value],
    key: &str,
    me: Option<&str>,
) -> Option<Value> {
    if let Some(d) = detail.filter(|d| matches!(s(d, "role"), "member" | "creator")) {
        return Some(d.clone());
    }
    let id = detail.and_then(|d| opt(d, "id")).unwrap_or(key);
    let row = groups
        .iter()
        .find(|g| s(g, "id") == id)
        .or_else(|| groups.iter().find(|g| opt(g, "slug") == Some(key)));
    if let Some((row, role)) = row.and_then(|r| role_in(r, me).map(|role| (r, role))) {
        let mut o: Map<String, Value> = row
            .as_object()?
            .iter()
            .filter(|(k, _)| !k.starts_with('_'))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        o.insert("role".into(), role.into());
        return Some(Value::Object(o));
    }
    detail.cloned()
}

/// A per-group route that may be refused. After a 403 it is not asked again
/// until [`Guarded::retry`].
pub struct Guarded {
    poll: Poller,
    denied: bool,
}

impl Guarded {
    pub fn new(poll: Poller) -> Self {
        Guarded {
            poll,
            denied: false,
        }
    }
    pub fn tick(&mut self, ctx: &egui::Context, remote: &Remote, now: Instant) {
        if !self.denied {
            self.poll.tick(ctx, remote, now);
            self.denied = self.poll.error().is_some_and(|e| e.status == 403);
        }
    }
    pub fn denied(&self) -> bool {
        self.denied
    }
    pub fn value(&self) -> Option<&Value> {
        self.poll.value().filter(|_| !self.denied)
    }
    pub fn error(&self) -> Option<&gc_model::ApiError> {
        self.poll.error().filter(|_| !self.denied)
    }
    pub fn refresh(&mut self) {
        self.poll.refresh();
    }
    pub fn retry(&mut self) {
        self.denied = false;
        self.poll.refresh();
    }
}

fn reference<'a>(row: &'a Value, key: &str) -> Option<&'a str> {
    row.get("refs").and_then(|r| opt(r, key))
}

/// Open proposals rebuilt from the inbox, in the shape of `/proposals`
/// (`signatures` maps each signer to `true`).
pub fn proposals_from_inbox(rows: &[Value], threshold: u64) -> Vec<Value> {
    rows.iter()
        .filter(|r| s(r, "kind") == "GroupChangeProposal" && s(r, "status") == "pending")
        // The audit log's copy of the same proposal has no details.
        .filter(|r| s(r, "id").starts_with("inbox-gcp-"))
        .filter_map(|r| {
            let id = reference(r, "proposalId")?;
            let mut signed: Vec<&str> = Vec::new();
            for v in rows {
                let vote =
                    s(v, "kind") == "GroupChangeVote" && reference(v, "proposalId") == Some(id);
                if vote && !signed.iter().any(|k| same_key(k, s(v, "source"))) {
                    signed.push(s(v, "source"));
                }
            }
            // "Proposal update (1/2 votes)": opening one signs it, which is
            // not always a vote row of its own.
            let count = s(r, "title")
                .rsplit_once('(')
                .and_then(|(_, t)| t.split_once('/'))
                .and_then(|(n, _)| n.trim().parse::<usize>().ok())
                .unwrap_or(0);
            let by = s(r, "source");
            if count > signed.len() && !signed.iter().any(|k| same_key(k, by)) {
                signed.push(by);
            }
            let body = s(r, "body");
            let patch: Option<Value> = serde_json::from_str(body).ok().filter(Value::is_object);
            let member = (patch.is_none() && crate::util::is_pubkey(body)).then_some(body);
            let signatures: Map<String, Value> = signed
                .iter()
                .map(|k| (k.to_string(), Value::Bool(true)))
                .collect();
            Some(json!({
                "id": id, "action": reference(r, "action"), "member": member, "patch": patch,
                "proposedBy": by, "threshold": threshold, "signatures": signatures,
                "status": "pending", "createdAt": r.get("ts"),
            }))
        })
        .collect()
}

/// Pending join requests from the inbox, in the shape of `/applications`.
pub fn applications_from_inbox(rows: &[Value]) -> Vec<Value> {
    rows.iter()
        .filter(|r| s(r, "kind") == "GroupApplication" && s(r, "status") == "pending")
        .filter_map(|r| {
            let id = reference(r, "applicationId")?;
            let who = reference(r, "applicantId").unwrap_or(s(r, "source"));
            Some(json!({ "id": id, "applicantId": who, "status": "pending" }))
        })
        .collect()
}

/// Fleets shared into `group_id`, from `GET /fleets?scope=shared`.
pub fn fleets_from_list(v: Option<&Value>, group_id: &str) -> Vec<Value> {
    list(v)
        .iter()
        .filter(|f| {
            arr(f, "groupIds")
                .iter()
                .any(|g| g.as_str() == Some(group_id))
                && (f.get("remote") == Some(&Value::Bool(true)) || opt(f, "sharedAt").is_some())
        })
        .cloned()
        .collect()
}

/// True when some open proposal would change this setting.
pub fn proposal_changes(proposals: &[Value], field: &str) -> bool {
    proposals
        .iter()
        .any(|p| p.get("patch").is_some_and(|x| x.get(field).is_some()))
}

/// Members who sign decisions (`validators`; an old record without them
/// means every member).
pub fn signers(g: &Value) -> &[Value] {
    let v = arr(g, "validators");
    if v.is_empty() {
        arr(g, "members")
    } else {
        v
    }
}

/// How many members a list row has (public summaries carry only a count).
pub fn member_count(g: &Value) -> u64 {
    match g.get("members").and_then(Value::as_array) {
        Some(m) => m.len() as u64,
        None => num(g, "memberCount"),
    }
}

/// Milliseconds since 1970 for `YYYY-MM-DDTHH:MM:SS[.sss]Z`.
pub fn iso_ms(t: &str) -> Option<i64> {
    let b = t.as_bytes();
    if b.len() < 20 || !t.is_ascii() || b[10] != b'T' || b[b.len() - 1] != b'Z' {
        return None;
    }
    let n = |a: usize, z: usize| t[a..z].parse::<i64>().ok();
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let secs = n(11, 13)? * 3600 + n(14, 16)? * 60 + n(17, 19)?;
    // Days from civil (Howard Hinnant).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some((days * 86_400 + secs) * 1000)
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// "just now", "5 min ago", "3 h ago", "2 days ago"; empty for a time that
/// cannot be read.
pub fn ago(t: &str, now: i64) -> String {
    let Some(ms) = iso_ms(t) else {
        return String::new();
    };
    match (now - ms).max(0) / 60_000 {
        0 => "just now".into(),
        m @ 1..=59 => format!("{m} min ago"),
        m @ 60..=1439 => format!("{} h ago", m / 60),
        m @ 1440..=2879 => format!("{} day ago", m / 1440),
        m => format!("{} days ago", m / 1440),
    }
}
