//! Who can read what is posted in a channel, said plainly above the message
//! box and next to a file before it is sent.
//!
//! What the sidecar does (`LiveRelay._publishChat`): public chat and direct
//! messages go out signed but as readable text, passed along by every peer;
//! an app that is not one of the two people drops a direct message, but
//! nothing stops a peer from reading it. Group messages are the same unless
//! the "seal group chat" setting is on, which encrypts the text (not the
//! file listing) for the members, and falls back to readable text if that
//! fails.

use crate::chat::ChannelRow;

/// `sealed`: the group chat seal setting, `None` until settings are loaded.
pub fn audience(channel: &str, row: Option<&ChannelRow>, sealed: Option<bool>) -> String {
    if channel.starts_with("dm:") {
        return "Not encrypted. The app shows this only to the two of you, but peers that pass it along can read it. There are no delivery receipts here.".into();
    }
    if channel.starts_with("discord:dm:") {
        return "Sent as a Discord direct message by this app's Discord bot.".into();
    }
    if channel.starts_with("discord:") {
        return "Posted on Discord by this app's bot. Everyone in that Discord channel can read it."
            .into();
    }
    if channel.starts_with("group:") {
        let mut t = String::from(match sealed {
            None => "Shown to group members.",
            Some(false) => "Shown to group members, but not encrypted: peers that pass it along can read it.",
            Some(true) => "Text is encrypted for group members; if that fails it is sent readable. File names are never encrypted.",
        });
        if row.is_some_and(|r| r.bridged) {
            t.push_str(" Also posted on Discord.");
        }
        return t;
    }
    "Public and not encrypted: everyone on the network can read this.".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_of_channel_is_described_truthfully() {
        assert!(audience("dm:a:b", None, Some(true)).starts_with("Not encrypted"));
        assert!(audience("global", None, None).starts_with("Public"));
        assert!(audience("group:g", None, Some(false)).contains("not encrypted"));
        assert!(audience("group:g", None, Some(true)).contains("is encrypted"));
        assert!(!audience("group:g", None, None).contains("encrypted"));
        assert!(audience("discord:1", None, None).contains("Discord channel"));
    }
}
