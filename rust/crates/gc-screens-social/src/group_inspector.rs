//! Fabric inspector (JS `GroupFabricInspector.js`), Advanced mode only and
//! read only: publishing the activity tree is left out. Nothing is fetched
//! until a view is opened, and nothing polls.

use crate::group_data::ago;
use crate::util::{self, arr, enc, err_text, list, num, opt, p, s, short_key};
use egui::{RichText, Ui};
use gc_screen::{Cx, Pending};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{ghost_button, panel, secondary_button, tab_bar};
use serde_json::{json, Value};

/// Longest raw entry shown; a published tree can hold 50,000 digests.
const RAW_MAX: usize = 4000;
const ROWS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Messages,
    Journal,
    Audit,
    Tree,
    Decode,
}

pub struct Inspector {
    open: bool,
    view: View,
    pending: Option<Pending>,
    found: Option<Result<Value, String>>,
    raw: Option<usize>,
    pub(crate) paste: String,
}

impl Default for Inspector {
    fn default() -> Self {
        Inspector {
            open: false,
            view: View::Messages,
            pending: None,
            found: None,
            raw: None,
            paste: String::new(),
        }
    }
}

fn short(v: &Value, key: &str) -> String {
    let t: String = s(v, key).chars().take(20).collect();
    match t.len() {
        0 => "none".into(),
        20 => format!("{t}…"),
        _ => t,
    }
}

impl Inspector {
    fn fetch(&mut self, cx: &Cx<'_>, g: &Value) {
        self.found = None;
        self.raw = None;
        self.pending = None;
        let path = match self.view {
            View::Messages => match opt(g, "contractId") {
                Some(c) => format!("/fabric/messages?contract={}&limit={ROWS}", enc(c)),
                None => return,
            },
            View::Journal => format!("/groups/{}/statechain?limit={ROWS}", enc(s(g, "id"))),
            View::Audit => "/groupaudit".into(),
            View::Tree => "/activity-tree".into(),
            View::Decode => return,
        };
        self.pending = Some(cx.remote.get(&p(&path)));
    }

    pub fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, g: &Value, now: i64) {
        if let Some(r) = self.pending.as_mut().and_then(Pending::take) {
            self.pending = None;
            self.found = Some(r.map_err(|e| err_text(&e)));
        }
        panel(ui, "Fabric inspector (advanced)", |ui| {
            if !self.open {
                if ghost_button(ui, "Open inspector").clicked() {
                    self.open = true;
                    self.fetch(cx, g);
                }
                return;
            }
            let before = self.view;
            tab_bar(
                ui,
                &mut self.view,
                &[
                    (View::Messages, "Messages"),
                    (View::Journal, "Journal"),
                    (View::Audit, "Audit log"),
                    (View::Tree, "Activity tree"),
                    (View::Decode, "Decode"),
                ],
            );
            if self.view != before {
                self.fetch(cx, g);
            }
            ui.horizontal(|ui| {
                if self.view != View::Decode && ghost_button(ui, "Refresh").clicked() {
                    self.fetch(cx, g);
                }
                if ghost_button(ui, "Close inspector").clicked() {
                    self.open = false;
                }
            });
            if self.view == View::Decode {
                self.decode_ui(ui, cx);
            }
            if self.view == View::Messages && opt(g, "contractId").is_none() {
                util::muted(ui, "This group has no Fabric contract yet.");
            }
            if self.pending.is_some() {
                util::muted(ui, "Loading…");
            }
            match &self.found {
                None => {}
                Some(Err(e)) => {
                    ui.label(RichText::new(e).color(theme::hostile()));
                    if self.view == View::Journal && s(g, "visibility") != "public" {
                        util::muted(
                            ui,
                            "A private group's journal is only given to a signed-in web \
                             session. The audit log has this app's own record.",
                        );
                    }
                }
                Some(Ok(v)) => view_ui(ui, self.view, v, g, &mut self.raw, now),
            }
        });
    }

    fn decode_ui(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        util::muted(
            ui,
            "Shows what a fabric: link holds. It is read on this PC and not imported.",
        );
        ui.add(
            egui::TextEdit::multiline(&mut self.paste)
                .hint_text("fabric:…")
                .desired_rows(2)
                .desired_width(f32::INFINITY),
        );
        let link: String = self.paste.split_whitespace().collect();
        ui.add_enabled_ui(self.pending.is_none() && !link.is_empty(), |ui| {
            if secondary_button(ui, "Decode link").clicked() {
                self.found = None;
                self.pending = Some(cx.remote.post(
                    &p("/fabric/messages/decode"),
                    &json!({ "protocolUrl": link }),
                ));
            }
        });
    }
}

fn view_ui(ui: &mut Ui, view: View, v: &Value, g: &Value, raw: &mut Option<usize>, now: i64) {
    match view {
        View::Messages => rows_ui(ui, list(Some(v)), raw, |m| {
            let kind = opt(m, "appType").unwrap_or(s(m, "type"));
            format!("{} · {kind} · {}", s(m, "direction"), ago(s(m, "ts"), now))
        }),
        View::Journal => {
            let d = gc_screen::data(v);
            util::muted(
                ui,
                format!(
                    "Clock {} · digest {} · contract {}",
                    num(d, "clock"),
                    short(d, "stateDigest"),
                    short(d, "contractId")
                ),
            );
            let entries = crate::group_activity::journal_entries(d);
            rows_ui(ui, entries, raw, |e| {
                let when = ago(s(e, "acceptedAt"), now);
                format!("{} · clock {} · {when}", s(e, "type"), num(e, "clock"))
            });
        }
        View::Audit => {
            // One hash chain covers every group on this PC.
            let mine: Vec<Value> = list(Some(v))
                .iter()
                .rev()
                .filter(|e| s(e, "entityId") == s(g, "id"))
                .take(ROWS)
                .cloned()
                .collect();
            rows_ui(ui, &mine, raw, |e| {
                format!(
                    "#{} · {} · {} · {}",
                    num(e, "seq"),
                    s(e, "action"),
                    short_key(s(e, "actor")),
                    ago(s(e, "ts"), now)
                )
            });
        }
        View::Tree => {
            let v = gc_screen::data(v);
            util::muted(
                ui,
                "A digest of your own history on this PC. Looking at it shares nothing.",
            );
            ui.label(format!("{} entries", num(v, "leafCount")));
            ui.label(format!("Root: {}", short(v, "root")));
            for l in arr(v, "leaves").iter().take(ROWS) {
                util::muted(ui, format!("{} · {}", s(l, "kind"), ago(s(l, "ts"), now)));
            }
        }
        View::Decode => {
            let d = gc_screen::data(v);
            for (label, key) in [
                ("Type", "type"),
                ("Kind", "kind"),
                ("Author", "author"),
                ("Contract", "contractId"),
                ("Group", "groupId"),
                ("Hash", "hash"),
            ] {
                if let Some(t) = opt(d, key) {
                    ui.label(format!("{label}: {t}"));
                }
            }
            let signed = d.get("signed").and_then(Value::as_bool) == Some(true);
            ui.label(format!(
                "{} · {} bytes",
                if signed { "Signed" } else { "Not signed" },
                num(d, "bytes")
            ));
        }
    }
}

/// One line per entry; a click shows the entry itself.
fn rows_ui(ui: &mut Ui, rows: &[Value], raw: &mut Option<usize>, text: impl Fn(&Value) -> String) {
    if rows.is_empty() {
        util::muted(ui, "Nothing here yet.");
    }
    for (i, r) in rows.iter().take(ROWS).enumerate() {
        let open = *raw == Some(i);
        ui.push_id(i, |ui| {
            if ui.selectable_label(open, text(r)).clicked() {
                *raw = (!open).then_some(i);
            }
        });
        if open {
            let full = serde_json::to_string_pretty(r).unwrap_or_default();
            let cut: String = full.chars().take(RAW_MAX).collect();
            let more = cut.len() < full.len();
            ui.label(RichText::new(cut).monospace().small());
            if more {
                util::muted(ui, "Cut here: the entry is longer.");
            }
        }
    }
}
