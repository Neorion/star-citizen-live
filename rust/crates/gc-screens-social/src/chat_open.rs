//! Opening the Chat tab on a given conversation from another screen.
//!
//! Convention: set the pref [`PREF_CHAT_OPEN`] (`"chat.open"`), then push
//! `Action::Navigate("chat")`. The Chat tab reads the pref the next time it
//! is drawn and sets it back to null. The value is one of
//!
//! - `{"person": "<public key>", "name": "<optional name>"}`: the direct
//!   conversation with that person (`"discord:<user id>"` works too),
//! - `{"channel": "<channel key>"}` (or just the string): `global`,
//!   `group:<group id>`, `dm:<key>:<key>`, `discord:<id>`,
//! - `{"people": "<text>"}`: the people search, filled in.
//!
//! Nothing is sent by opening a conversation. Screens in this crate can call
//! [`open_chat`]; other crates write the pref themselves.

use gc_screen::{Action, Cx, Prefs};
use serde_json::{json, Value};

pub const PREF_CHAT_OPEN: &str = "chat.open";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatTarget {
    Person { key: String, name: Option<String> },
    Channel(String),
    People(String),
}

/// Ask the shell to show the Chat tab on `target`.
pub fn open_chat(cx: &mut Cx<'_>, target: &ChatTarget) {
    let v = match target {
        ChatTarget::Person { key, name } => json!({ "person": key, "name": name }),
        ChatTarget::Channel(c) => json!({ "channel": c }),
        ChatTarget::People(q) => json!({ "people": q }),
    };
    cx.prefs.set(PREF_CHAT_OPEN, v);
    cx.actions
        .push(Action::Navigate(crate::CHAT_TAB.0.to_string()));
}

/// Read and clear the request.
pub(crate) fn take(prefs: &mut Prefs) -> Option<ChatTarget> {
    let v = prefs
        .get(PREF_CHAT_OPEN)
        .filter(|v| !v.is_null())
        .cloned()?;
    prefs.set(PREF_CHAT_OPEN, Value::Null);
    let field = |k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
    };
    if let Some(key) = field("person") {
        return Some(ChatTarget::Person {
            key,
            name: field("name"),
        });
    }
    if let Some(q) = field("people") {
        return Some(ChatTarget::People(q));
    }
    field("channel")
        .or_else(|| v.as_str().map(str::to_string))
        .filter(|c| !c.is_empty())
        .map(ChatTarget::Channel)
}
