//! The group's history in plain words (JS `journalEntryLabel` in
//! `Groups.js`, `RegisterEventLog.js`): from the group's journal
//! (`P/groups/:id/statechain`), or from this app's own record of the group
//! (`P/inbox?groupId=`) when the journal is refused.

use crate::group_data::ago;
use crate::util::{self, arr, is_pubkey, opt, s};
use egui::Ui;
use gc_ui_kit::widgets::{ghost_button, panel};
use serde_json::Value;

const SHORT: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub ts: String,
    pub text: String,
}

/// What a group change does, as an instruction ("add TestPilot", "set the
/// page address to ops-wing").
pub fn describe(change: &Value, name: &dyn Fn(&str) -> String) -> String {
    let member = || {
        opt(change, "member")
            .map(name)
            .unwrap_or_else(|| "a member".into())
    };
    match s(change, "action") {
        "member.add" | "add" => return format!("add {}", member()),
        "member.remove" | "remove" => return format!("remove {}", member()),
        "cosigner.set" => return format!("set the wallet key of {}", member()),
        _ => {}
    }
    let Some(patch) = change.get("patch").and_then(Value::as_object) else {
        return "change the group's settings".into();
    };
    let text = |what: &str, v: &Value| match v {
        Value::String(t) if !t.is_empty() => format!("set the {what} to {t}"),
        Value::Number(n) => format!("set the {what} to {n}"),
        _ => format!("clear the {what}"),
    };
    let parts: Vec<String> = patch
        .iter()
        .filter_map(|(k, v)| {
            let n = v.as_array().map_or(0, Vec::len);
            Some(match k.as_str() {
                "name" => text("name", v),
                "threshold" => text("number of signatures needed", v),
                "visibility" => format!("make the group {}", v.as_str().unwrap_or("private")),
                "slug" => text("page address", v),
                "primaryColor" => text("group colour", v),
                "rsiTag" => text("RSI org tag", v),
                "pinnedChannels" if n == 0 => "clear the pinned channels".into(),
                "pinnedChannels" => format!("set the pinned channels ({n})"),
                "pinnedMessages" if n == 0 => "clear the pinned messages".into(),
                "pinnedMessages" => format!("set the pinned messages ({n})"),
                _ => return None,
            })
        })
        .collect();
    if parts.is_empty() {
        "change the group's settings".into()
    } else {
        parts.join(", ")
    }
}

/// Journal entries (newest first, as sent) in words. A visitor of a public
/// group gets entries without contents.
pub fn from_journal(entries: &[Value], name: &dyn Fn(&str) -> String) -> Vec<Line> {
    entries
        .iter()
        .map(|e| {
            let null = Value::Null;
            let m = e.get("message").unwrap_or(&null);
            let by = |keys: &[&str]| keys.iter().find_map(|k| opt(m, k)).map(name);
            let said = |keys: &[&str], known: &str, unknown: &str| match by(keys) {
                Some(w) => format!("{w} {known}"),
                None => unknown.to_string(),
            };
            let text = match s(e, "type") {
                "GroupChange" => match by(&["actor"]) {
                    Some(w) => format!("{w}: {}", describe(m, name)),
                    None => "The group was changed".into(),
                },
                "GroupChangeProposal" => match by(&["proposedBy"]) {
                    Some(w) => format!("{w} proposed: {}", describe(m, name)),
                    None => "A change was proposed".into(),
                },
                "GroupChangeVote" => said(&["voter"], "signed a proposal", "A proposal was signed"),
                "GroupApplication" => said(
                    &["applicantId", "applicant"],
                    "asked to join",
                    "Someone asked to join",
                ),
                "GroupApplicationDecision" => match s(m, "decision") {
                    "accept" => "A join request was accepted".into(),
                    "reject" => "A join request was declined".into(),
                    _ => "A join request was answered".into(),
                },
                "FederationContractInviteResponse" => said(
                    &["responderPubkey"],
                    "answered an invite",
                    "An invite was answered",
                ),
                "GroupActivityTree" => said(
                    &["ownerPubkey"],
                    "published their activity tree",
                    "An activity tree was published",
                ),
                "FleetShare" => {
                    let fleet = opt(m, "name").unwrap_or("a fleet");
                    said(
                        &["ownerPubkey"],
                        &format!("shared the fleet {fleet}"),
                        "A fleet was shared",
                    )
                }
                "" => "Event".into(),
                other => other.to_string(),
            };
            Line {
                ts: s(e, "acceptedAt").to_string(),
                text,
            }
        })
        .collect()
}

/// This app's own record of the group (newest first, as sent) in words.
pub fn from_inbox(rows: &[Value], name: &dyn Fn(&str) -> String) -> Vec<Line> {
    // The sidecar records one signature more than once.
    let mut votes: Vec<(&str, &str)> = Vec::new();
    rows.iter()
        .filter_map(|r| {
            if s(r, "kind") == "GroupChangeVote" {
                let of = r.get("refs").map_or("", |x| s(x, "proposalId"));
                let vote = (of, s(r, "source"));
                if votes.contains(&vote) {
                    return None;
                }
                votes.push(vote);
            }
            let by = opt(r, "source")
                .map(name)
                .unwrap_or_else(|| "Someone".into());
            let action = r.get("refs").map_or("", |x| s(x, "action"));
            let title = s(r, "title");
            let body = s(r, "body");
            let text = match s(r, "kind") {
                "GroupCreated" => format!("{by} created the group"),
                "GroupIngest" => "The group reached this app".into(),
                "GroupChange" => {
                    let change = serde_json::json!({
                        "action": action.trim_start_matches("group.change."),
                        "member": title.rsplit_once(": ").map(|(_, m)| m).filter(|m| is_pubkey(m)),
                    });
                    format!("{by}: {}", describe(&change, name))
                }
                // The audit log's copy of a proposal; the one with the
                // details is a row of its own.
                "GroupChangeProposal" if !s(r, "id").starts_with("inbox-gcp-") => return None,
                "GroupChangeProposal" => {
                    let patch: Option<Value> = serde_json::from_str(body).ok();
                    let change = serde_json::json!({
                        "action": action, "patch": patch,
                        "member": Some(body).filter(|m| is_pubkey(m)),
                    });
                    let end = if s(r, "status") == "accepted" {
                        " (adopted)"
                    } else {
                        " (waiting for signatures)"
                    };
                    format!("{by} proposed: {}{end}", describe(&change, name))
                }
                "GroupChangeVote" => format!("{by} signed a proposal"),
                "GroupApplication" => format!("{by} asked to join"),
                "GroupApplicationDecision" => match s(r, "status") {
                    "accepted" => "A join request was accepted".into(),
                    _ => "A join request was declined".into(),
                },
                _ => title.to_string(),
            };
            Some(Line {
                ts: s(r, "ts").to_string(),
                text,
            })
        })
        .collect()
}

pub fn journal_entries(statechain: &Value) -> &[Value] {
    statechain
        .get("journal")
        .map(|j| arr(j, "entries"))
        .unwrap_or(&[])
}

pub fn show(ui: &mut Ui, lines: &[Line], error: Option<String>, all: &mut bool, now: i64) {
    panel(ui, "Activity", |ui| {
        if let Some(e) = error {
            util::muted(ui, format!("The activity log could not be read: {e}"));
        } else if lines.is_empty() {
            util::muted(ui, "Nothing recorded yet.");
        }
        let n = if *all { lines.len() } else { SHORT };
        for l in lines.iter().take(n) {
            ui.horizontal_wrapped(|ui| {
                ui.label(&l.text);
                let when = ago(&l.ts, now);
                if !when.is_empty() {
                    util::muted(ui, when);
                }
            });
        }
        if lines.len() > SHORT {
            let label = if *all {
                "Show fewer".to_string()
            } else {
                format!("Show all {}", lines.len())
            };
            if ghost_button(ui, &label).clicked() {
                *all = !*all;
            }
        }
    });
}
