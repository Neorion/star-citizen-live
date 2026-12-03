//! The overlay's "Primary group" view, ported from the Electron overlay
//! (`assets/overlay.html`): the primary group's name, its members (online
//! first) with their ship and location when known, and a voice line.
//!
//! [`GroupOverlay::from_payload`] reads the sidecar's
//! `GET /services/star-citizen/overlay/primary-group` answer
//! (`LiveRelay.getPrimaryGroupOverlay`); [`GroupOverlay::message`] stands in
//! for it when the group cannot be fetched (sidecar off, no identity). The
//! host polls; this module only reads and draws.

use serde_json::Value;

/// Most member rows drawn; the rest are counted in one line.
pub const MAX_MEMBERS: usize = 24;

/// One member row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupMember {
    pub name: String,
    pub online: bool,
    /// Ship line (`"offline"` when offline, as the Electron overlay).
    pub ship: String,
    /// Location line, only when online and known.
    pub location: Option<String>,
}

/// The voice line under the title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceLine {
    pub joined: bool,
    pub title: String,
    pub detail: Option<String>,
}

impl Default for VoiceLine {
    fn default() -> Self {
        VoiceLine {
            joined: false,
            title: "Voice \u{b7} not joined".to_string(),
            detail: None,
        }
    }
}

/// What the group view shows instead of, or as, a roster.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupState {
    /// A short plain message (sidecar off, no identity, loading, waiting).
    Message(String),
    /// The player has not picked a primary group.
    NoGroup,
    Group {
        name: String,
        members: Vec<GroupMember>,
        /// A short note under the voice line (group not found, not listed).
        note: Option<String>,
    },
}

/// Everything the group view draws.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupOverlay {
    pub state: GroupState,
    pub voice: VoiceLine,
}

impl Default for GroupOverlay {
    fn default() -> Self {
        GroupOverlay::message("Loading\u{2026}")
    }
}

impl GroupOverlay {
    /// A plain message in place of the roster.
    pub fn message(text: impl Into<String>) -> Self {
        GroupOverlay {
            state: GroupState::Message(text.into()),
            voice: VoiceLine::default(),
        }
    }

    /// Read the sidecar's answer (`{type, data}` or the bare payload).
    pub fn from_payload(v: &Value) -> Self {
        let data = match v.get("data") {
            Some(d) if d.is_object() => d,
            _ => v,
        };
        if !data.is_object() {
            return GroupOverlay::message("Group not available right now.");
        }
        let voice = voice_line(data.get("voice"));
        let has_group = data
            .get("groupId")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty());
        if !has_group {
            return GroupOverlay {
                state: GroupState::NoGroup,
                voice,
            };
        }
        let name = text(data.get("name"))
            .unwrap_or("Primary group")
            .to_string();
        let list = data.get("members").and_then(Value::as_array);
        let empty = list.is_none_or(|l| l.is_empty());
        let error = text(data.get("error"));
        // The sidecar sends an error with an empty roster when the group is
        // gone; say so plainly instead of "No members yet".
        let note = match error {
            Some(e) if empty && e.contains("not found") => {
                Some("Primary group not found. Pick one in the Groups tab.".to_string())
            }
            Some(_) if empty => Some("Group not available right now.".to_string()),
            _ if data.get("warning").is_some_and(|w| !w.is_null()) => {
                Some("You are not listed on this group.".to_string())
            }
            _ => None,
        };
        let mut members: Vec<GroupMember> = list
            .map(|l| l.iter().filter(|m| m.is_object()).map(member).collect())
            .unwrap_or_default();
        members.sort_by(|a, b| {
            b.online
                .cmp(&a.online)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        GroupOverlay {
            state: GroupState::Group {
                name,
                members,
                note,
            },
            voice,
        }
    }

    /// Header title: the group's name, or what stands in for it.
    pub fn title(&self) -> String {
        match &self.state {
            GroupState::Group { name, .. } => ellipsize(name),
            GroupState::NoGroup => "No primary group".to_string(),
            GroupState::Message(_) => "Primary group".to_string(),
        }
    }

    /// `"2/5 online"` for a group, else `None`.
    pub fn online_meta(&self) -> Option<String> {
        match &self.state {
            GroupState::Group { members, .. } => {
                let on = members.iter().filter(|m| m.online).count();
                Some(format!("{on}/{} online", members.len()))
            }
            _ => None,
        }
    }
}

/// Cut at [`crate::MAX_NAME_CHARS`] with an ellipsis (names are shown as
/// typed; unlike [`crate::short_name`] nothing is rewritten).
pub fn ellipsize(raw: &str) -> String {
    let n = raw.trim();
    if n.chars().count() <= crate::MAX_NAME_CHARS {
        return n.to_string();
    }
    let mut out: String = n.chars().take(crate::MAX_NAME_CHARS - 1).collect();
    out.truncate(out.trim_end().len());
    out.push('\u{2026}');
    out
}

/// A non-empty string value.
fn text(v: Option<&Value>) -> Option<&str> {
    v.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// `name || slug` of a ship or place object.
fn name_or_slug(v: Option<&Value>) -> Option<&str> {
    let v = v?;
    text(v.get("name")).or_else(|| text(v.get("slug")))
}

/// One member, as the JS `shortName`, `shipLabel` and `locLabel`.
fn member(m: &Value) -> GroupMember {
    let online = m.get("online").and_then(Value::as_bool).unwrap_or(false);
    let name = match text(m.get("nickname")) {
        Some(n) => ellipsize(n),
        None => match text(m.get("pubkey")) {
            Some(pk) => format!("{}\u{2026}", pk.chars().take(8).collect::<String>()),
            None => "\u{2014}".to_string(),
        },
    };
    let ship_v = m.get("ship").filter(|s| s.is_object());
    let ship_name = name_or_slug(ship_v);
    let ship_type = ship_v
        .and_then(|s| text(s.get("type")))
        .or_else(|| text(m.get("shipType")));
    let ship = if !online {
        "offline".to_string()
    } else {
        match (ship_name, ship_type) {
            (Some(n), Some(t)) => format!("{n} \u{b7} {t}"),
            (Some(n), None) => n.to_string(),
            (None, Some(t)) => t.to_string(),
            (None, None) => text(m.get("statusText")).unwrap_or("online").to_string(),
        }
    };
    let location = if online {
        let loc = name_or_slug(m.get("location"));
        let dest = name_or_slug(m.get("destination"));
        match (loc, dest) {
            (Some(l), Some(d)) => Some(format!("{l} \u{2192} {d}")),
            (Some(l), None) => Some(l.to_string()),
            (None, Some(d)) => Some(format!("\u{2192} {d}")),
            (None, None) => None,
        }
    } else {
        None
    };
    GroupMember {
        name,
        online,
        ship,
        location,
    }
}

/// The JS `renderVoice`: "Voice · not joined" unless the sidecar says joined.
fn voice_line(v: Option<&Value>) -> VoiceLine {
    let Some(v) = v.filter(|v| v.get("joined").and_then(Value::as_bool) == Some(true)) else {
        return VoiceLine::default();
    };
    let count = v.get("memberCount").and_then(Value::as_u64).unwrap_or(0);
    let cap = v
        .get("cap")
        .and_then(Value::as_u64)
        .filter(|c| *c > 0)
        .unwrap_or(8);
    let group = text(v.get("groupName")).map(ellipsize);
    let title = format!(
        "In voice \u{b7} {} \u{b7} {count}/{cap}",
        group.as_deref().unwrap_or("group")
    );
    let mode = if text(v.get("mode")) == Some("vad") {
        "Voice activity".to_string()
    } else {
        format!("PTT {}", text(v.get("pttLabel")).unwrap_or("Shift+Tab"))
    };
    let talking: Vec<String> = v
        .get("talking")
        .and_then(Value::as_array)
        .map(|t| {
            t.iter()
                .filter_map(|x| text(Some(x)))
                .take(4)
                .map(ellipsize)
                .collect()
        })
        .unwrap_or_default();
    let detail = if talking.is_empty() {
        mode
    } else {
        format!("{mode} \u{b7} talking: {}", talking.join(", "))
    };
    VoiceLine {
        joined: true,
        title,
        detail: Some(detail),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn payload() -> Value {
        json!({"type": "PrimaryGroupOverlay", "data": {
            "groupId": "g1",
            "name": "Demo Wing",
            "members": [
                {"pubkey": "02aaaaaaaaaaaaaaaa", "nickname": "TestPilotTwo", "online": false,
                 "ship": null, "location": null},
                {"pubkey": "02bbbbbbbbbbbbbbbb", "nickname": null, "online": true,
                 "ship": {"name": "Cutlass Black", "type": "Fighter"},
                 "location": {"name": "Port Olisar"}, "destination": {"slug": "crusader"}},
                {"pubkey": "02cccccccccccccccc", "nickname": "TestPilot", "online": true,
                 "ship": null, "statusText": "In hangar", "location": null}
            ],
            "voice": {"joined": false}
        }})
    }

    #[test]
    fn reads_a_group_online_first() {
        let g = GroupOverlay::from_payload(&payload());
        assert_eq!(g.title(), "Demo Wing");
        assert_eq!(g.online_meta().as_deref(), Some("2/3 online"));
        let GroupState::Group { members, note, .. } = &g.state else {
            panic!("{g:?}")
        };
        assert_eq!(note, &None);
        let names: Vec<&str> = members.iter().map(|m| m.name.as_str()).collect();
        // Online first, then by name; no nickname falls back to the key.
        assert_eq!(names, ["02bbbbbb\u{2026}", "TestPilot", "TestPilotTwo"]);
        assert_eq!(members[0].ship, "Cutlass Black \u{b7} Fighter");
        assert_eq!(
            members[0].location.as_deref(),
            Some("Port Olisar \u{2192} crusader")
        );
        assert_eq!(members[1].ship, "In hangar");
        assert_eq!(members[1].location, None);
        assert_eq!(members[2].ship, "offline");
        assert!(!members[2].online);
        assert_eq!(g.voice, VoiceLine::default());
        assert_eq!(g.voice.title, "Voice \u{b7} not joined");
    }

    #[test]
    fn no_primary_group_and_not_found() {
        let g = GroupOverlay::from_payload(&json!({"groupId": null, "members": [],
            "voice": {"joined": false}}));
        assert_eq!(g.state, GroupState::NoGroup);
        assert_eq!(g.title(), "No primary group");
        assert_eq!(g.online_meta(), None);
        let g = GroupOverlay::from_payload(&json!({"data": {"groupId": "g1", "name": null,
            "members": [], "error": "primary group not found"}}));
        assert_eq!(g.title(), "Primary group");
        let GroupState::Group { members, note, .. } = &g.state else {
            panic!("{g:?}")
        };
        assert!(members.is_empty());
        assert!(note.as_deref().unwrap().contains("not found"));
        // Anything unreadable is a plain message, never a dump.
        let g = GroupOverlay::from_payload(&json!("<html>"));
        assert!(matches!(g.state, GroupState::Message(_)), "{g:?}");
    }

    #[test]
    fn voice_line_when_the_sidecar_reports_it() {
        let mut v = payload();
        v["data"]["voice"] = json!({"joined": true, "groupName": "Demo Wing",
            "memberCount": 3, "cap": 8, "mode": "ptt", "pttLabel": "Shift+Tab",
            "talking": ["TestPilot"]});
        let g = GroupOverlay::from_payload(&v);
        assert!(g.voice.joined);
        assert_eq!(g.voice.title, "In voice \u{b7} Demo Wing \u{b7} 3/8");
        assert_eq!(
            g.voice.detail.as_deref(),
            Some("PTT Shift+Tab \u{b7} talking: TestPilot")
        );
        v["data"]["voice"] = json!({"joined": true, "mode": "vad"});
        let g = GroupOverlay::from_payload(&v);
        assert_eq!(g.voice.title, "In voice \u{b7} group \u{b7} 0/8");
        assert_eq!(g.voice.detail.as_deref(), Some("Voice activity"));
        // No voice block at all: not joined.
        v["data"].as_object_mut().unwrap().remove("voice");
        assert_eq!(GroupOverlay::from_payload(&v).voice, VoiceLine::default());
    }

    #[test]
    fn long_names_are_capped() {
        let mut v = payload();
        v["data"]["name"] = json!("A Very Long Primary Group Name That Goes On");
        v["data"]["members"][0]["nickname"] = json!("AVeryLongPlayerHandleThatGoesOnAndOn");
        v["data"]["members"][0]["online"] = json!(true);
        let g = GroupOverlay::from_payload(&v);
        assert!(g.title().ends_with('\u{2026}'), "{}", g.title());
        assert_eq!(g.title().chars().count(), crate::MAX_NAME_CHARS);
        let GroupState::Group { members, .. } = &g.state else {
            panic!()
        };
        let long = members
            .iter()
            .find(|m| m.name.starts_with("AVery"))
            .unwrap();
        assert_eq!(long.name.chars().count(), crate::MAX_NAME_CHARS);
        assert!(long.name.ends_with('\u{2026}'));
    }
}
