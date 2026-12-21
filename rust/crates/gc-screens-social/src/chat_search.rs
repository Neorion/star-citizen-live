//! Channel search (JS `functions/chatChannelSearch.js`): a text filter and
//! type chips over the channel list. The open channel always stays visible.

use crate::chat::ChannelRow;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KindFilter {
    #[default]
    All,
    Global,
    Groups,
    Direct,
    Discord,
}

pub const KIND_FILTERS: [(KindFilter, &str); 5] = [
    (KindFilter::All, "All"),
    (KindFilter::Global, "Public"),
    (KindFilter::Groups, "Groups"),
    (KindFilter::Direct, "Direct"),
    (KindFilter::Discord, "Discord"),
];

/// Lowercase, trimmed, single spaces.
pub fn normalize(q: &str) -> String {
    q.to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn matches_kind(row: &ChannelRow, kind: KindFilter) -> bool {
    let discord = row.kind.starts_with("discord");
    match kind {
        KindFilter::All => true,
        KindFilter::Global => row.kind == "global",
        KindFilter::Groups => row.kind == "group" || row.bridged,
        KindFilter::Direct => row.kind == "dm" || row.kind == "discord-dm",
        KindFilter::Discord => discord || row.bridged,
    }
}

fn haystack(row: &ChannelRow) -> String {
    let mut parts = vec![row.label.as_str(), row.key.as_str(), row.kind.as_str()];
    parts.extend(row.guild_name.as_deref());
    parts.extend(row.group_id.as_deref());
    parts.extend(row.peer.as_deref());
    parts.extend(row.discord_keys.iter().map(String::as_str));
    parts.join(" ").to_lowercase()
}

pub fn filter_channels(
    rows: &[ChannelRow],
    query: &str,
    kind: KindFilter,
    open: &str,
) -> Vec<ChannelRow> {
    let q = normalize(query);
    rows.iter()
        .filter(|r| {
            r.matches(open) || (matches_kind(r, kind) && (q.is_empty() || haystack(r).contains(&q)))
        })
        .cloned()
        .collect()
}
