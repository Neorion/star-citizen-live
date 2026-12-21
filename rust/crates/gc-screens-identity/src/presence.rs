//! The user's own online status (port of the presence part of
//! `Identity.js`, `ShipPicker.js` and `LocationPicker.js`): what is shared
//! and with whom, availability, status text, and ship, location and
//! destination set by hand or left to the game log.
//!
//! Routes: `GET|PUT P/presence`, `PUT P/presence/ship`, `GET P/groups`.
//!
//! In the sidecar an empty `presenceGroupIds` means *all* groups, so this
//! panel never clears the last ticked group: that would widen the audience.

use crate::common::{self, arr, err_text, field, muted, p, s, secondary, short_key, warn, Writes};
use egui::Ui;
use gc_screen::{Cx, Poller};
use gc_screens_fleets::{groups_with, ShipEvent, ShipPicker, ShipPickerProps, ShipRef};
use gc_screens_places::{LocationPicker, PickerEvent, PickerProps, Place, PLACE_NONE_SLUG};
use gc_ui_kit::widgets::panel;
use serde_json::{json, Value};
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(5);
const GROUPS_EVERY: Duration = Duration::from_secs(60);
/// JS `presenceStatusText` limit.
const STATUS_MAX: usize = 64;

#[derive(Clone, Copy, PartialEq)]
enum W {
    Status,
    Other,
}

pub(crate) struct PresencePanel {
    poll: Poller,
    groups: Poller,
    writes: Writes<W>,
    /// `None` until the saved text is known; then the user's own.
    status: Option<String>,
    /// "Only some groups" chosen, before the first group is ticked.
    choosing: bool,
    ship: ShipPicker,
    location: LocationPicker,
    destination: LocationPicker,
    error: Option<String>,
}

fn place(v: &Value) -> Option<Place> {
    v.is_object().then(|| Place {
        slug: s(v, "slug").to_string(),
        name: v["name"].as_str().map(str::to_string),
        cleared: v["cleared"] == true,
    })
}

fn ship(v: &Value) -> Option<ShipRef> {
    place(v).map(|p| ShipRef {
        slug: p.slug,
        name: p.name,
        cleared: p.cleared,
    })
}

/// `online · Test Hauler · Area18 · busy`, what the published status says.
fn summary(pres: &Value) -> String {
    let on = pres["online"] == true;
    let mut bits = vec![if on { "online" } else { "offline" }.to_string()];
    for k in ["ship", "location"] {
        if !s(&pres[k], "name").is_empty() {
            bits.push(s(&pres[k], "name").to_string());
        }
    }
    if !s(&pres["destination"], "name").is_empty() {
        bits.push(format!("to {}", s(&pres["destination"], "name")));
    }
    if !s(pres, "statusText").is_empty() {
        bits.push(s(pres, "statusText").to_string());
    }
    bits.join(" · ")
}

impl PresencePanel {
    pub fn new() -> Self {
        PresencePanel {
            poll: Poller::new(p("/presence"), EVERY),
            groups: Poller::new(p("/groups"), GROUPS_EVERY),
            writes: Writes::default(),
            status: None,
            choosing: false,
            ship: ShipPicker::new("presence"),
            location: LocationPicker::new("presence-location"),
            destination: LocationPicker::new("presence-destination"),
            error: None,
        }
    }

    fn put(&mut self, cx: &mut Cx<'_>, patch: Value) {
        let pd = cx.remote.put(&p("/presence"), &patch);
        self.writes.push(pd, W::Other);
    }

    pub fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        self.poll.tick(ui.ctx(), cx.remote, cx.now);
        for (tag, r) in self.writes.drain() {
            match r {
                Ok(_) => {
                    self.error = None;
                    if tag == W::Status {
                        // Show what was saved (it may have been cut).
                        self.status = None;
                    }
                    self.poll.refresh();
                }
                Err(e) => self.error = Some(err_text(&e)),
            }
        }
        panel(ui, "Online status", |ui| {
            if let Some(e) = &self.error {
                common::error(ui, e);
            }
            let Some(d) = self.poll.value().map(gc_screen::data).cloned() else {
                match self.poll.error() {
                    Some(e) => common::error(ui, &err_text(e)),
                    None => muted(ui, "Loading…"),
                }
                return;
            };
            self.sharing(ui, cx, &d);
            ui.separator();
            self.details(ui, cx, &d);
        });
    }

    fn sharing(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, d: &Value) {
        let busy = self.writes.busy();
        let st = &d["settings"];
        let mut share = st["sharePresence"] == true;
        let vis = match s(st, "presenceVisibility") {
            "" => "private",
            v => v,
        };
        let now = summary(&d["presence"]);
        if !share || vis == "private" {
            muted(ui, "Nobody else sees your status.");
        } else if cx.gates.offline || !cx.gates.signed_in() {
            muted(
                ui,
                "Nothing is sent while you are signed out or in Offline Mode.",
            );
        } else {
            muted(ui, &format!("Others see: {now}"));
        }
        if ui
            .add_enabled(
                !busy,
                egui::Checkbox::new(&mut share, "Share my online status"),
            )
            .changed()
        {
            self.put(cx, json!({ "sharePresence": share }));
        }
        muted(ui, "Who can see it");
        for (v, l) in [
            ("private", "Nobody"),
            ("groups", "My groups"),
            ("peers", "Every peer this app is connected to"),
            ("public", "Everyone on the network"),
        ] {
            if ui
                .add_enabled(!busy, egui::RadioButton::new(vis == v, l))
                .clicked()
                && vis != v
            {
                self.put(cx, json!({ "presenceVisibility": v }));
            }
        }
        if vis == "groups" {
            self.group_choice(ui, cx, st);
        }
        muted(
            ui,
            "Your status is not encrypted: hubs and peers that pass it on can read it. When you stop sharing, others may keep the last status they got.",
        );
    }

    fn group_choice(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, st: &Value) {
        let Some(me) = cx.gates.identity.as_ref().map(|i| i.pubkey.clone()) else {
            muted(ui, "Sign in to choose groups.");
            return;
        };
        self.groups.tick(ui.ctx(), cx.remote, cx.now);
        let busy = self.writes.busy();
        let ids: Vec<String> = arr(&st["presenceGroupIds"])
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        if !ids.is_empty() {
            self.choosing = false;
        }
        let some = self.choosing || !ids.is_empty();
        ui.indent("presence-groups", |ui| {
            if ui
                .add_enabled(!busy, egui::RadioButton::new(!some, "All my groups"))
                .clicked()
                && some
            {
                self.choosing = false;
                if !ids.is_empty() {
                    self.put(cx, json!({ "presenceGroupIds": [] }));
                }
            }
            if ui
                .add_enabled(!busy, egui::RadioButton::new(some, "Only these groups"))
                .clicked()
            {
                self.choosing = !some || self.choosing;
            }
            if !some {
                return;
            }
            let mut rows = match self.groups.value() {
                Some(v) => groups_with(gc_screen::data(v), &me, None),
                None => {
                    match self.groups.error() {
                        Some(e) => common::error(ui, &err_text(e)),
                        None => muted(ui, "Loading groups…"),
                    }
                    return;
                }
            };
            // A chosen group we no longer know stays visible.
            for id in &ids {
                if !rows.iter().any(|r| r.0 == *id) {
                    rows.push((id.clone(), format!("Unknown group {}", short_key(id))));
                }
            }
            if rows.is_empty() {
                muted(ui, "You are not in any group.");
            }
            for (id, name) in rows {
                let mut on = ids.contains(&id);
                let last = on && ids.len() == 1;
                let r = ui
                    .add_enabled(!busy && !last, egui::Checkbox::new(&mut on, name))
                    .on_disabled_hover_text(
                        "At least one group. To share with nobody, choose Nobody.",
                    );
                if r.changed() {
                    let mut next: Vec<String> = ids.iter().filter(|x| **x != id).cloned().collect();
                    if on {
                        next.push(id);
                    }
                    self.put(cx, json!({ "presenceGroupIds": next }));
                }
            }
            if ids.is_empty() {
                warn(ui, "Until you tick a group, all your groups see it.");
            }
        });
    }

    fn details(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, d: &Value) {
        let busy = self.writes.busy();
        let st = &d["settings"];
        let avail = match s(st, "presenceAvailability") {
            "" => "auto",
            v => v,
        };
        ui.horizontal_wrapped(|ui| {
            ui.label("Availability");
            for (v, l) in [
                ("auto", "Auto (Game.log activity)"),
                ("online", "Online"),
                ("offline", "Offline"),
            ] {
                if ui
                    .add_enabled(!busy, egui::RadioButton::new(avail == v, l))
                    .clicked()
                    && avail != v
                {
                    self.put(cx, json!({ "presenceAvailability": v }));
                }
            }
        });
        let saved = s(st, "presenceStatusText");
        let draft = self.status.get_or_insert_with(|| saved.to_string());
        field(ui, "Status message", draft, false);
        let text = draft.trim().to_string();
        let n = text.chars().count();
        if n > STATUS_MAX {
            warn(ui, &format!("{n} of {STATUS_MAX} characters"));
        }
        if secondary(ui, "Save status", !busy && n <= STATUS_MAX && text != saved) {
            let pd = cx
                .remote
                .put(&p("/presence"), &json!({ "presenceStatusText": text }));
            self.writes.push(pd, W::Status);
        }
        ui.add_space(6.0);
        let over = ship(&d["shipOverride"]);
        let found = ship(&d["detectedShip"]);
        let ev = self.ship.show(
            ui,
            cx.remote,
            cx.now,
            &ShipPickerProps {
                label: Some("Ship"),
                overridden: over.as_ref(),
                detected: found.as_ref(),
                compact: false,
                disabled: busy,
            },
        );
        if let Some(ev) = ev {
            let body = match ev {
                ShipEvent::Picked(c) => json!({ "slug": c.slug }),
                ShipEvent::Autodetect => json!({ "autodetect": true }),
                ShipEvent::Cleared => json!({ "clear": true }),
            };
            let pd = cx.remote.put(&p("/presence/ship"), &body);
            self.writes.push(pd, W::Other);
        }
        for (noun, over, found, key) in [
            (
                "Location",
                "locationOverride",
                "detectedLocation",
                "locationOverrideSlug",
            ),
            (
                "Destination",
                "destinationOverride",
                "detectedDestination",
                "destinationOverrideSlug",
            ),
        ] {
            ui.add_space(6.0);
            let (over, found) = (place(&d[over]), place(&d[found]));
            let picker = if noun == "Location" {
                &mut self.location
            } else {
                &mut self.destination
            };
            let ev = picker.show(
                ui,
                cx.remote,
                cx.now,
                &PickerProps {
                    label: Some(noun),
                    noun,
                    overridden: over.as_ref(),
                    detected: found.as_ref(),
                    system: None,
                    compact: false,
                    disabled: busy,
                },
            );
            if let Some(ev) = ev {
                let slug = match ev {
                    PickerEvent::Picked(l) => json!(l.slug),
                    PickerEvent::Autodetect => Value::Null,
                    PickerEvent::Cleared => json!(PLACE_NONE_SLUG),
                };
                self.put(cx, json!({ key: slug }));
            }
        }
    }
}
