//! Chat, groups and contracts board screens (through the Fabric sidecar).
//!
//! Built in Wave 2b. Contract: the `gc-screen` crate. Spec:
//! `rust/docs/port-specs/screens.md` section 2.2; routes in
//! `rust/docs/port-specs/server.md` rows 72-95.
//!
//! Every request goes through [`gc_screen::Remote`]; nothing polls unless
//! its screen is being shown (pollers tick from `show` only, and each screen
//! asks egui for one repaint after its poll interval so an idle window keeps
//! polling at that rate and no faster).

pub mod chat;
mod chat_attach;
mod chat_audience;
mod chat_compose;
mod chat_keys;
pub mod chat_open;
pub use chat_attach::preview as chat_preview;
mod chat_people;
mod chat_search;
mod chat_side;
mod chat_slash;
pub mod contracts;
pub mod discord;
mod discord_people;
pub mod dock;
mod group_activity;
mod group_data;
pub mod group_detail;
mod group_fleets;
mod group_inspector;
mod group_presence;
mod group_settings;
mod group_tree;
pub mod group_wallet;
pub mod groups;
pub mod local_groups;
mod util;

#[cfg(test)]
mod tests;

use gc_screen::{Registry, Slot};

/// Tab ids and orders (screens.md section 1; DECISIONS Wave 2b contract).
pub const CHAT_TAB: (&str, i32) = ("chat", 60);
pub const GROUPS_TAB: (&str, i32) = ("groups", 40);
pub const CONTRACTS_TAB: (&str, i32) = ("missions", 10);
/// Settings section for the Discord bridge.
pub const DISCORD_SETTINGS: (&str, i32) = ("settings/discord", 60);

/// Adds this crate's tabs, settings sections, header widgets and pages.
pub fn register(r: &mut Registry) {
    r.tab(CONTRACTS_TAB.1, contracts::ContractsScreen::new());
    r.tab(GROUPS_TAB.1, groups::GroupsScreen::new());
    r.tab(CHAT_TAB.1, chat::ChatScreen::new());
    r.chrome(Slot::Dock, dock::GlobalChatDock::new());
    r.settings(DISCORD_SETTINGS.1, discord::DiscordSettings::new());
    r.page(groups::GroupPageFactory);
    r.page(contracts::ContractPageFactory);
}
