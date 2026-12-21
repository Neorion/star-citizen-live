//! Slash commands of the message box (JS `functions/chatAttachment.js`
//! `SLASH_COMMANDS`, `Chat.js` `applySlash`).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slash {
    File,
    Price,
    Lookup,
    Help,
}

pub struct SlashCommand {
    pub cmd: &'static str,
    pub hint: &'static str,
    pub action: Slash,
}

pub const COMMANDS: [SlashCommand; 4] = [
    SlashCommand {
        cmd: "/file",
        hint: "Attach a file",
        action: Slash::File,
    },
    SlashCommand {
        cmd: "/price",
        hint: "Set the download fee in sats for files you attach, e.g. /price 0",
        action: Slash::Price,
    },
    SlashCommand {
        cmd: "/lookup",
        hint: "Ask the network about a player, group, fleet or ship. Every peer sees the question",
        action: Slash::Lookup,
    },
    SlashCommand {
        cmd: "/help",
        hint: "List these commands",
        action: Slash::Help,
    },
];

/// Commands to offer while the first word of a `/` draft is being typed.
pub fn menu(draft: &str) -> Vec<&'static SlashCommand> {
    if !draft.starts_with('/') || draft.contains(char::is_whitespace) {
        return vec![];
    }
    let t = draft.to_lowercase();
    COMMANDS.iter().filter(|c| c.cmd.starts_with(&t)).collect()
}

/// A complete command and what follows it. `None` for ordinary text (which
/// includes an unknown `/word`, as in the JS).
pub fn parse(draft: &str) -> Option<(Slash, &str)> {
    let t = draft.trim();
    let (word, rest) = t.split_once(char::is_whitespace).unwrap_or((t, ""));
    let word = word.to_lowercase();
    COMMANDS
        .iter()
        .find(|c| c.cmd == word)
        .map(|c| (c.action, rest.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_filters_by_the_first_word() {
        let names = |d: &str| menu(d).iter().map(|c| c.cmd).collect::<Vec<_>>();
        assert_eq!(names("/").len(), 4);
        assert_eq!(names("/L"), vec!["/lookup"]);
        assert!(names("/lookup x").is_empty(), "closed once typing the rest");
        assert!(names("hello").is_empty());
        assert!(names("/zzz").is_empty());
    }

    #[test]
    fn parse_splits_command_and_rest() {
        assert_eq!(parse("/price  50 "), Some((Slash::Price, "50")));
        assert_eq!(parse("/help"), Some((Slash::Help, "")));
        assert_eq!(parse("/lookupfoo"), None);
        assert_eq!(parse("see /help"), None);
    }
}
