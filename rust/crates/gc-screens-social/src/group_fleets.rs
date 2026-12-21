//! Fleets shared into a group, read only (JS `renderFleets` in
//! `GroupPage.js`): `GET P/groups/:id/fleets`. Creating and sharing them
//! stays on the Fleets tab.

use crate::group_data::ago;
use crate::group_presence::who;
use crate::util::{self, num, opt, s};
use egui::Ui;
use gc_screen::{Action, Cx};
use gc_ui_kit::widgets::{ghost_button, panel};
use serde_json::Value;

/// Tab id of the Fleets screen (`gc-screens-fleets`).
const FLEETS_TAB: &str = "fleet";

pub fn show(
    ui: &mut Ui,
    cx: &mut Cx<'_>,
    fleets: &[Value],
    error: Option<String>,
    roster: Option<&Value>,
    now: i64,
) {
    let me = util::me(cx);
    panel(ui, &format!("Fleets ({})", fleets.len()), |ui| {
        if let Some(e) = error {
            util::muted(ui, format!("The group's fleets could not be read: {e}"));
        } else if fleets.is_empty() {
            util::muted(ui, "No fleets shared with this group.");
        }
        for f in fleets {
            let id = opt(f, "fleetId").unwrap_or(s(f, "id"));
            ui.horizontal_wrapped(|ui| {
                ui.label(opt(f, "name").unwrap_or(id));
                let mut bits = vec![format!("{} ships", num(f, "shipCount"))];
                if num(f, "uniqueShips") > 0 {
                    bits.push(format!("{} types", num(f, "uniqueShips")));
                }
                if let Some(o) = opt(f, "ownerPubkey") {
                    bits.push(format!("from {}", who(o, roster, me.as_deref())));
                }
                if let Some(t) = opt(f, "sharedAt") {
                    bits.push(format!("shared {}", ago(t, now)));
                }
                util::muted(ui, bits.join(" · "));
            });
        }
        if ghost_button(ui, "Open the Fleets tab").clicked() {
            cx.actions.push(Action::Navigate(FLEETS_TAB.into()));
        }
    });
}
