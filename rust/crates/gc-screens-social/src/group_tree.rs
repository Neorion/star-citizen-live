//! Subgroups, and the order of the group list (JS `groupSidebarPins.js`,
//! and the nested groups of `Groups.js`).
//!
//! A subgroup is a group with a `parentId`. The parent is set when it is
//! created: no route moves a group afterwards.

use crate::group_data::member_count;
use crate::util::{self, err_text, opt, p, s, Busy, Flash};
use egui::Ui;
use gc_screen::{Cx, Prefs};
use gc_ui_kit::widgets::{ghost_button, panel, primary_button, secondary_button};
use serde_json::{json, Value};

/// Pref with the group ids pinned in the list on this PC.
pub const PINS: &str = "pinnedGroupIds";
const MAX_PINS: usize = 40;
const MAX_DEPTH: usize = 8;

pub fn pinned(prefs: &Prefs) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let list = prefs.get(PINS).and_then(Value::as_array);
    for id in list.into_iter().flatten().filter_map(Value::as_str) {
        if out.len() < MAX_PINS && !id.is_empty() && !out.iter().any(|x| x == id) {
            out.push(id.to_string());
        }
    }
    out
}

pub fn toggle_pin(prefs: &mut Prefs, id: &str) {
    let mut ids = pinned(prefs);
    if ids.iter().any(|x| x == id) {
        ids.retain(|x| x != id);
    } else if ids.len() < MAX_PINS {
        ids.push(id.to_string());
    }
    prefs.set(PINS, json!(ids));
}

pub struct Row<'a> {
    pub group: &'a Value,
    pub depth: usize,
    pub pinned: bool,
}

/// Pinned groups first in pin order, then the rest as sent, each subgroup
/// under its parent.
pub fn order<'a>(groups: &'a [Value], pins: &[String]) -> Vec<Row<'a>> {
    fn walk<'a>(g: &'a Value, depth: usize, rest: &[&'a Value], out: &mut Vec<Row<'a>>) {
        if out.iter().any(|r| std::ptr::eq(r.group, g)) {
            return;
        }
        out.push(Row {
            group: g,
            depth: depth.min(MAX_DEPTH),
            pinned: false,
        });
        for c in rest.iter().filter(|c| opt(c, "parentId") == opt(g, "id")) {
            walk(c, depth + 1, rest, out);
        }
    }
    let is_pinned = |g: &Value| pins.iter().any(|p| p == s(g, "id"));
    let mut out: Vec<Row<'a>> = pins
        .iter()
        .filter_map(|id| groups.iter().find(|g| s(g, "id") == id))
        .map(|group| Row {
            group,
            depth: 0,
            pinned: true,
        })
        .collect();
    let rest: Vec<&'a Value> = groups.iter().filter(|g| !is_pinned(g)).collect();
    let has_parent =
        |g: &Value| opt(g, "parentId").is_some_and(|id| rest.iter().any(|x| s(x, "id") == id));
    for g in rest.iter().filter(|g| !has_parent(g)) {
        walk(g, 0, &rest, &mut out);
    }
    // Only a loop of parents is left over.
    for g in &rest {
        walk(g, 0, &rest, &mut out);
    }
    out
}

pub fn children<'a>(groups: &'a [Value], id: &str) -> Vec<&'a Value> {
    groups
        .iter()
        .filter(|g| opt(g, "parentId") == Some(id))
        .collect()
}

/// The Subgroups panel of one group.
#[derive(Default)]
pub struct Subgroups {
    form: bool,
    pub(crate) name: String,
    public: bool,
    busy: Busy<()>,
    flash: Flash,
    /// A group the player asked to open, taken by the page or tab.
    pub open: Option<String>,
}

impl Subgroups {
    /// True when a subgroup was created (the list is re-read).
    pub fn poll(&mut self) -> bool {
        match self.busy.poll() {
            None => false,
            Some((_, Err(e))) => {
                self.flash.err(err_text(&e));
                false
            }
            Some((_, Ok(_))) => {
                self.flash.ok(format!(
                    "\"{}\" created. Open it to invite people.",
                    self.name.trim()
                ));
                self.form = false;
                self.public = false;
                self.name.clear();
                true
            }
        }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        cx: &mut Cx<'_>,
        g: &Value,
        groups: &[Value],
        member: bool,
    ) {
        let id = s(g, "id");
        let kids = children(groups, id);
        panel(ui, &format!("Subgroups ({})", kids.len()), |ui| {
            if let Some(parent) = opt(g, "parentId") {
                let row = groups.iter().find(|x| s(x, "id") == parent);
                ui.horizontal(|ui| match row {
                    Some(r) => {
                        ui.label(format!("Part of {}", opt(r, "name").unwrap_or(parent)));
                        if ghost_button(ui, "Open parent").clicked() {
                            self.open = Some(parent.to_string());
                        }
                    }
                    None => {
                        util::muted(ui, "Part of a group this app does not know.");
                    }
                });
            }
            if kids.is_empty() {
                util::muted(ui, "No subgroups.");
            }
            for k in kids {
                ui.horizontal(|ui| {
                    ui.label(opt(k, "name").unwrap_or(s(k, "id")));
                    util::muted(ui, format!("{} members", member_count(k)));
                    if ghost_button(ui, "Open").clicked() {
                        self.open = Some(s(k, "id").to_string());
                    }
                });
            }
            self.flash.show(ui);
            if !member {
                return;
            }
            if !self.form {
                if ghost_button(ui, "New subgroup").clicked() {
                    self.form = true;
                    self.flash.clear();
                }
                return;
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.name)
                    .hint_text("Subgroup name")
                    .desired_width(ui.available_width().min(360.0)),
            );
            ui.checkbox(&mut self.public, "Public (anyone can apply)");
            util::muted(
                ui,
                "It has its own members, chat and log, and starts with only you in it. Its \
                 parent cannot be changed later. Its name is sent to your connected peers, \
                 also when it is private.",
            );
            ui.horizontal(|ui| {
                let ok = !self.busy.is_busy() && !self.name.trim().is_empty();
                ui.add_enabled_ui(ok, |ui| {
                    if primary_button(ui, "Create subgroup").clicked() {
                        let body = json!({
                            "name": self.name.trim(),
                            "members": [],
                            "threshold": 1,
                            "parentId": id,
                            "visibility": if self.public { "public" } else { "private" },
                            "creator": util::me(cx),
                        });
                        self.flash.clear();
                        self.busy.start((), cx.remote.post(&p("/groups"), &body));
                    }
                });
                if secondary_button(ui, "Cancel").clicked() {
                    self.form = false;
                }
            });
        });
    }
}
