//! Local tags (JS `LocalGroups.js`): operator-only groups of actors
//! (Fabric keys or Discord ids) kept on this machine, `P/local-groups*`.
//! Fetched on open, after each change and every 15 s while shown.

use crate::util::{self, arr, enc, err_text, list, opt, p, s, Busy, Flash, Reopen};
use egui::{RichText, Ui};
use gc_screen::{Cx, Method, Poller};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{ghost_button, panel, pill, secondary_button, section_label};
use serde_json::{json, Value};
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(15);

pub(crate) enum TagOp {
    Create,
    Add,
    Remove,
    Delete,
}

pub struct LocalGroups {
    list: Poller,
    selected: Option<String>,
    name: String,
    add_actor: String,
    add_handle: String,
    confirm_delete: bool,
    busy: Busy<TagOp>,
    flash: Flash,
    reopen: Reopen,
}

impl Default for LocalGroups {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalGroups {
    pub fn new() -> Self {
        LocalGroups {
            list: Poller::new(p("/local-groups"), EVERY),
            selected: None,
            name: String::new(),
            add_actor: String::new(),
            add_handle: String::new(),
            confirm_delete: false,
            busy: Busy::default(),
            flash: Flash::default(),
            reopen: Reopen::default(),
        }
    }

    fn send(&mut self, cx: &mut Cx<'_>, op: TagOp, m: Method, path: &str, body: Option<Value>) {
        if self.busy.is_busy() {
            return;
        }
        let pending = cx.remote.request(m, &p(path), body.as_ref());
        self.flash.clear();
        self.busy.start(op, pending);
    }

    pub fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if self.reopen.check(ui.ctx()) {
            self.list.refresh();
        }
        util::tick(ui, &mut self.list, cx.remote, cx.now, EVERY);
        if let Some((op, res)) = self.busy.poll() {
            match res {
                Err(e) => self.flash.err(err_text(&e)),
                Ok(v) => {
                    let msg = match op {
                        TagOp::Create => {
                            self.name.clear();
                            self.selected = opt(gc_screen::data(&v), "id").map(str::to_string);
                            "Tag created"
                        }
                        TagOp::Add => {
                            self.add_actor.clear();
                            self.add_handle.clear();
                            "Member added"
                        }
                        TagOp::Remove => "Member removed",
                        TagOp::Delete => {
                            self.selected = None;
                            "Tag deleted"
                        }
                    };
                    self.flash.ok(msg);
                    self.list.refresh();
                }
            }
        }
        let tags = list(self.list.value()).to_vec();
        if self
            .selected
            .as_ref()
            .is_none_or(|id| !tags.iter().any(|g| s(g, "id") == id))
        {
            self.selected = tags.first().map(|g| s(g, "id").to_string());
        }
        let busy = self.busy.is_busy();
        self.flash.show(ui);
        util::muted(
            ui,
            "Private tags on this machine only — never shared with the network.",
        );
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.name).hint_text("New tag name"));
            ui.add_enabled_ui(!busy && !self.name.trim().is_empty(), |ui| {
                if secondary_button(ui, "Create tag").clicked() {
                    let body = json!({ "name": self.name.trim() });
                    self.send(cx, TagOp::Create, Method::Post, "/local-groups", Some(body));
                }
            });
        });
        if let Some(e) = self.list.error() {
            ui.label(RichText::new(err_text(e)).color(theme::HOSTILE));
        }
        ui.horizontal_wrapped(|ui| {
            for g in &tags {
                let id = s(g, "id");
                let active = self.selected.as_deref() == Some(id);
                let label = format!(
                    "{} ({})",
                    opt(g, "name").unwrap_or(id),
                    arr(g, "members").len()
                );
                if ui.selectable_label(active, label).clicked() {
                    self.selected = Some(id.to_string());
                    self.confirm_delete = false;
                }
            }
        });
        let Some(g) = self
            .selected
            .as_ref()
            .and_then(|id| tags.iter().find(|g| s(g, "id") == id))
            .cloned()
        else {
            if tags.is_empty() && !self.list.loading() {
                util::muted(ui, "No tags yet.");
            }
            return;
        };
        let gid = s(&g, "id").to_string();
        ui.add_space(8.0);
        panel(ui, opt(&g, "name").unwrap_or(&gid), |ui| {
            section_label(ui, "Members");
            for m in arr(&g, "members") {
                let actor = s(m, "actor").to_string();
                ui.horizontal(|ui| {
                    ui.monospace(util::short_key(&actor)).on_hover_text(&actor);
                    if let Some(h) = opt(m, "handle") {
                        ui.label(h);
                    }
                    if let Some(k) = opt(m, "kind") {
                        pill(ui, k, theme::NEUTRAL);
                    }
                    ui.add_enabled_ui(!busy, |ui| {
                        if ghost_button(ui, "Remove").clicked() {
                            let path =
                                format!("/local-groups/{}/members/{}", enc(&gid), enc(&actor));
                            self.send(cx, TagOp::Remove, Method::Delete, &path, None);
                        }
                    });
                });
            }
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.add_actor)
                        .hint_text("Public key or discord:<id>")
                        .desired_width(260.0),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut self.add_handle)
                        .hint_text("Handle (optional)")
                        .desired_width(140.0),
                );
                ui.add_enabled_ui(!busy && !self.add_actor.trim().is_empty(), |ui| {
                    if secondary_button(ui, "Add").clicked() {
                        let handle = self.add_handle.trim();
                        let body = json!({
                            "actor": self.add_actor.trim(),
                            "handle": if handle.is_empty() { Value::Null } else { json!(handle) },
                        });
                        let path = format!("/local-groups/{}/members", enc(&gid));
                        self.send(cx, TagOp::Add, Method::Post, &path, Some(body));
                    }
                });
            });
            ui.add_space(6.0);
            ui.add_enabled_ui(!busy, |ui| {
                if !self.confirm_delete {
                    if ghost_button(ui, "Delete tag").clicked() {
                        self.confirm_delete = true;
                    }
                } else {
                    ui.horizontal(|ui| {
                        if secondary_button(ui, "Confirm delete").clicked() {
                            self.confirm_delete = false;
                            let path = format!("/local-groups/{}", enc(&gid));
                            self.send(cx, TagOp::Delete, Method::Delete, &path, None);
                        }
                        if ghost_button(ui, "Keep").clicked() {
                            self.confirm_delete = false;
                        }
                    });
                }
            });
        });
    }
}
