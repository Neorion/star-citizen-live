//! Network ▸ Messages (port of `FabricMessages.js`): the log of messages
//! this node sent and received (advanced mode).
//!
//! Everything in a row comes from other people's nodes. It is drawn as
//! plain text only: no links, no markup, control and text-direction
//! characters removed, long values cut ([`plain`]).
//!
//! Pausing is the sidecar's state (`meta.paused`), not this view's: a
//! paused log records nothing, whoever paused it.
//!
//! Not ported: "View tree" (the Discord bridge view).

use crate::common::{self, arr, enc, err_text, ghost, muted, p, primary, s, warn, Writes};
use egui::{RichText, Ui};
use gc_screen::{Cx, Gates, Poller, Screen, ScreenClass};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::pill;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(2);
/// Type chips shown (JS shows the first 12).
const CHIPS: usize = 12;
/// Longest value drawn, in characters.
const VALUE_MAX: usize = 4000;

/// Untrusted text made safe to draw: no control, zero-width or
/// text-direction characters, at most `max` characters.
pub(crate) fn plain(text: &str, max: usize) -> String {
    let ok = |c: &char| {
        *c == '\n'
            || !(c.is_control()
                || matches!(*c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{feff}'
                    | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                    | '\u{2060}'..='\u{206f}' | '\u{e0000}'..='\u{e007f}'))
    };
    let mut it = text.chars().filter(ok);
    let mut out: String = it.by_ref().take(max).collect();
    if it.next().is_some() {
        out.push_str("… (cut)");
    }
    out
}

/// The body as `(field, value)` lines; `None` when it is not a JSON object.
pub(crate) fn decoded(body: &Value) -> Option<Vec<(String, String)>> {
    let parsed;
    let v = match body {
        Value::String(t) => {
            parsed = serde_json::from_str::<Value>(t).ok()?;
            &parsed
        }
        v => v,
    };
    let o = v.as_object().filter(|o| !o.is_empty())?;
    Some(
        o.iter()
            .map(|(k, v)| {
                let text = match v {
                    Value::String(t) => t.clone(),
                    v => v.to_string(),
                };
                (plain(k, 60).replace('\n', " "), plain(&text, VALUE_MAX))
            })
            .collect(),
    )
}

pub struct MessagesView {
    poll: Poller,
    /// The last `meta` (kept while a new filter loads).
    meta: Value,
    dir: &'static str,
    kind: String,
    query: String,
    keepalive: bool,
    open: HashSet<String>,
    writes: Writes<()>,
    error: Option<String>,
    confirm_clear: bool,
}

impl Default for MessagesView {
    fn default() -> Self {
        Self::new()
    }
}

impl MessagesView {
    pub fn new() -> Self {
        MessagesView {
            poll: Poller::new(p("/fabric/messages?limit=200"), EVERY),
            meta: Value::Null,
            dir: "",
            kind: String::new(),
            query: String::new(),
            keepalive: false,
            open: HashSet::new(),
            writes: Writes::default(),
            error: None,
            confirm_clear: false,
        }
    }

    fn path(&self) -> String {
        let mut q = String::from("limit=200");
        if !self.dir.is_empty() {
            q.push_str(&format!("&dir={}", self.dir));
        }
        if !self.kind.is_empty() {
            q.push_str(&format!("&type={}", enc(&self.kind)));
        }
        if !self.query.trim().is_empty() {
            q.push_str(&format!("&q={}", enc(self.query.trim())));
        }
        if self.keepalive {
            q.push_str("&keepalive=1");
        }
        p(&format!("/fabric/messages?{q}"))
    }

    fn type_chips(&mut self, ui: &mut Ui) {
        let mut types: Vec<(String, u64)> = arr(&self.meta["types"])
            .iter()
            .filter(|t| !s(t, "type").is_empty())
            .take(CHIPS)
            .map(|t| (s(t, "type").to_string(), t["n"].as_u64().unwrap_or(0)))
            .collect();
        // The chosen type stays, so it can be switched off again.
        if !self.kind.is_empty() && !types.iter().any(|t| t.0 == self.kind) {
            types.push((self.kind.clone(), 0));
        }
        if types.is_empty() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            for (t, n) in types {
                let on = self.kind == t;
                let label = format!("{} ({n})", plain(&t, 40).replace('\n', " "));
                if ui.selectable_label(on, label).clicked() {
                    self.kind = if on { String::new() } else { t };
                }
            }
        });
    }

    fn row(&mut self, ui: &mut Ui, m: &Value) {
        let id = s(m, "id").to_string();
        let line = |k: &str, max| plain(s(m, k), max).replace('\n', " ");
        let open = self.open.contains(&id);
        ui.horizontal(|ui| {
            muted(ui, &line("ts", 40));
            let (label, color) = match s(m, "direction") {
                "in" => ("in", theme::friendly()),
                "out" => ("out", theme::accent()),
                _ => ("?", theme::neutral()),
            };
            pill(ui, label, color);
            let t = ["appType", "friendlyType", "type"]
                .iter()
                .map(|k| line(k, 40))
                .find(|t| !t.is_empty())
                .unwrap_or_default();
            ui.label(RichText::new(t).monospace());
            muted(ui, &common::short_key(&line("peer", 80)));
            if let Some(b) = m["bodyBytes"].as_u64() {
                muted(ui, &format!("{b} B"));
            }
            if !id.is_empty() && ghost(ui, if open { "Hide" } else { "Details" }, true) {
                if open {
                    self.open.remove(&id);
                } else {
                    self.open.insert(id.clone());
                }
            }
        });
        if !open {
            return;
        }
        egui::Frame::new()
            .fill(theme::sunken())
            .corner_radius(theme::radius())
            .inner_margin(8.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let text = |ui: &mut Ui, t: &str| {
                    ui.add(
                        egui::Label::new(RichText::new(t).monospace().color(theme::ink())).wrap(),
                    );
                };
                for (k, name) in [
                    ("type", "Type"),
                    ("contract", "Contract"),
                    ("actor", "Author"),
                    ("peer", "Peer"),
                    ("via", "Relayed by"),
                    ("hash", "Hash"),
                    ("parent", "Parent"),
                ] {
                    let v = line(k, 200);
                    if !v.is_empty() {
                        text(ui, &format!("{name}: {v}"));
                    }
                }
                ui.separator();
                let raw = [s(m, "body"), s(m, "bodyPreview")]
                    .into_iter()
                    .find(|t| !t.is_empty());
                match (decoded(&m["body"]), raw) {
                    (None, None) => muted(ui, "No readable content."),
                    (fields, raw) => {
                        muted(ui, "Content, exactly as the sender wrote it (not checked)");
                        match fields {
                            Some(f) => {
                                for (k, v) in f {
                                    text(ui, &format!("{k}: {v}"));
                                }
                            }
                            None => text(ui, &plain(raw.unwrap_or(""), VALUE_MAX)),
                        }
                    }
                }
                let hash = line("hash", 200);
                if !hash.is_empty() && ghost(ui, "Copy hash", true) {
                    ui.ctx().copy_text(hash);
                }
            });
    }
}

impl Screen for MessagesView {
    fn id(&self) -> &str {
        "network/messages"
    }
    fn title(&self) -> &str {
        "Messages"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Fabric
    }
    fn visible(&self, g: &Gates) -> bool {
        g.advanced && !g.offline
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let path = self.path();
        self.poll.set_path(path);
        let fresh = self.poll.tick(ui.ctx(), cx.remote, cx.now);
        for (_, r) in self.writes.drain() {
            match r {
                Ok(v) => {
                    self.error = None;
                    if v["meta"].is_object() {
                        self.meta = v["meta"].clone();
                    }
                    self.poll.refresh();
                }
                Err(e) => self.error = Some(err_text(&e)),
            }
        }
        let busy = self.writes.busy();
        if fresh && !busy {
            if let Some(m) = self
                .poll
                .value()
                .map(|v| &v["meta"])
                .filter(|m| m.is_object())
            {
                self.meta = m.clone();
            }
        }
        let paused = self.meta["paused"] == true;
        ui.horizontal_wrapped(|ui| {
            for (d, l) in [("", "All"), ("in", "In"), ("out", "Out")] {
                if ui.selectable_label(self.dir == d, l).clicked() {
                    self.dir = d;
                }
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("Filter")
                    .desired_width(160.0),
            );
            ui.checkbox(&mut self.keepalive, "Show keepalives");
            let known = self.meta.is_object();
            if ghost(ui, if paused { "Resume" } else { "Pause" }, !busy && known) {
                let route = if paused { "resume" } else { "pause" };
                let pd = cx
                    .remote
                    .post(&p(&format!("/fabric/messages/{route}")), &json!({}));
                self.writes.push(pd, ());
            }
            if ghost(ui, "Clear", !busy) {
                self.confirm_clear = true;
            }
        });
        self.type_chips(ui);
        if paused {
            warn(
                ui,
                "Paused: new messages are not recorded until you resume.",
            );
        }
        if self.confirm_clear {
            ui.horizontal(|ui| {
                warn(ui, "Clear the in-memory Fabric message log?");
                if primary(ui, "Clear log", !busy) {
                    let pd = cx.remote.post(&p("/fabric/messages/clear"), &json!({}));
                    self.writes.push(pd, ());
                    self.confirm_clear = false;
                }
                if ghost(ui, "Keep", true) {
                    self.confirm_clear = false;
                }
            });
        }
        if let Some(e) = self
            .error
            .clone()
            .or_else(|| self.poll.error().map(err_text))
        {
            common::error(ui, &e);
        }
        let failed = self.poll.error().is_some();
        let rows: Option<Vec<Value>> = self.poll.value().map(|v| arr(gc_screen::data(v)).to_vec());
        egui::ScrollArea::vertical()
            .stick_to_bottom(true)
            .show(ui, |ui| match rows {
                None if failed => {}
                None => muted(ui, "Loading…"),
                Some(rows) if rows.is_empty() => {
                    let all =
                        self.dir.is_empty() && self.kind.is_empty() && self.query.trim().is_empty();
                    muted(
                        ui,
                        if all {
                            "No Fabric messages yet."
                        } else {
                            "No messages match this filter."
                        },
                    );
                }
                Some(rows) => {
                    for m in &rows {
                        self.row(ui, m);
                    }
                }
            });
    }
}
