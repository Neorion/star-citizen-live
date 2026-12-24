//! The header search box (port of `components/AppSearch.js`): searches
//! people, notes, Discord catalogs, groups, missions, fleets, files and
//! chat packs the sidecar holds, with `GET P/search?q=<q>&limit=24`.
//!
//! Typing waits [`DEBOUNCE`] after the last key and then sends one request;
//! at most one is in flight (a newer query waits for it and the stale
//! answer is dropped). Picking a hit navigates with [`Action::Navigate`].
//! Ctrl+K (Cmd+K) focuses the box, arrows move, Enter opens, Escape closes.

use crate::model::{self, hit_route, search_path};
use crate::util::{err_text, muted};
use egui::{Key, Modifiers, RichText, TextEdit, Ui};
use gc_screen::{Action, Cx, Pending, Screen, ScreenClass};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{panel_frame, pill};
use serde_json::Value;
use std::time::{Duration, Instant};

/// Screen id of the header widget.
pub const SEARCH_ID: &str = "chrome/search";
/// Wait after the last key before searching (JS: 160 ms).
pub const DEBOUNCE: Duration = Duration::from_millis(200);

pub const HINT_EMPTY: &str =
    "Search people, notes, Discord servers, Fabric groups, missions, fleets, and chat packs on this node.";
pub const HINT_NONE: &str =
    "No local matches. Notes, Discord catalogs, and group packs appear here once this node has them.";
pub const HINT_LOCKED: &str =
    "Unlock your identity to search people, groups, notes and files on this node.";

pub struct AppSearch {
    pub query: String,
    pub open: bool,
    pub hits: Vec<Value>,
    pub error: Option<String>,
    pub active: usize,
    /// The query to send once its time comes.
    due: Option<(Instant, String)>,
    /// The request in flight and the query it was for.
    inflight: Option<(String, Pending)>,
    /// The query the shown hits answer.
    answered: String,
    focus_next: bool,
}

impl Default for AppSearch {
    fn default() -> Self {
        Self::new()
    }
}

impl AppSearch {
    pub fn new() -> Self {
        AppSearch {
            query: String::new(),
            open: false,
            hits: Vec::new(),
            error: None,
            active: 0,
            due: None,
            inflight: None,
            answered: String::new(),
            focus_next: false,
        }
    }

    /// True while a query is waiting or in flight.
    pub fn loading(&self) -> bool {
        self.due.is_some() || self.inflight.is_some()
    }

    /// The text changed at `now`.
    pub fn changed(&mut self, now: Instant) {
        self.open = true;
        self.active = 0;
        self.error = None;
        let q = self.query.trim().to_string();
        if q.is_empty() {
            self.due = None;
            self.hits.clear();
            self.answered.clear();
        } else {
            self.due = Some((now + DEBOUNCE, q));
        }
    }

    /// Send a due query and collect an answer. Returns how long until the
    /// next due query, if one waits.
    pub fn pump(&mut self, remote: &gc_screen::Remote, now: Instant) -> Option<Duration> {
        if let Some(r) = self.inflight.as_mut().and_then(|(_, p)| p.take()) {
            let (q, _) = self.inflight.take().expect("in flight");
            // Drop an answer to a query the box no longer holds.
            if q == self.query.trim() {
                match r {
                    Ok(v) => {
                        let d = gc_screen::data(&v);
                        self.hits = model::arr(d, "hits").to_vec();
                        self.error = None;
                        self.open = true;
                    }
                    Err(e) => {
                        self.hits.clear();
                        self.error = Some(err_text(&e));
                    }
                }
                self.answered = q;
                self.active = 0;
            }
        }
        match &self.due {
            Some((at, q)) if now >= *at && self.inflight.is_none() => {
                let q = q.clone();
                self.due = None;
                let pending = remote.get(&search_path(&q));
                self.inflight = Some((q, pending));
                None
            }
            Some((at, _)) => Some(at.saturating_duration_since(now)),
            None => None,
        }
    }

    fn close(&mut self) {
        self.open = false;
    }

    fn open_hit(&mut self, i: usize, cx: &mut Cx<'_>) {
        let Some(hit) = self.hits.get(i).cloned() else {
            return;
        };
        if let Some(route) = hit_route(&hit) {
            cx.actions.push(Action::Navigate(route));
        }
        self.query.clear();
        self.hits.clear();
        self.answered.clear();
        self.due = None;
        self.open = false;
    }

    fn dropdown(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, below: egui::Rect) -> Option<egui::Rect> {
        if !self.open {
            return None;
        }
        let locked = !cx.gates.signed_in();
        let q = self.query.trim().to_string();
        let mut clicked: Option<usize> = None;
        let area = egui::Area::new(egui::Id::unique("gc-app-search-drop"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(
                (below.right() - 360.0).max(4.0),
                below.bottom() + 6.0,
            ))
            .show(ui.ctx(), |ui| {
                // The frame's own rect: the Area's response can still have
                // the size of an earlier, shorter list.
                panel_frame()
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.set_width(360.0);
                        if locked {
                            muted(ui, HINT_LOCKED);
                        } else if q.is_empty() {
                            muted(ui, HINT_EMPTY);
                        } else if self.hits.is_empty() && self.loading() {
                            muted(ui, "Searching local data…");
                        } else if let Some(e) = &self.error {
                            ui.label(RichText::new(e).color(theme::hostile()));
                        } else if self.hits.is_empty() {
                            muted(ui, HINT_NONE);
                        } else {
                            egui::ScrollArea::vertical()
                                .id_salt("gc-app-search-hits")
                                .max_height(420.0)
                                .min_scrolled_height(420.0)
                                .show(ui, |ui| {
                                    for (i, hit) in self.hits.iter().enumerate() {
                                        let label = model::text(hit, "label")
                                            .or_else(|| model::text(hit, "kind"))
                                            .unwrap_or_default();
                                        let title = model::text(hit, "title").unwrap_or_default();
                                        ui.horizontal(|ui| {
                                            pill(ui, &label, theme::neutral());
                                            let r = ui.selectable_label(i == self.active, &title);
                                            if r.hovered() {
                                                self.active = i;
                                            }
                                            if r.clicked() {
                                                clicked = Some(i);
                                            }
                                        });
                                        if let Some(s) = model::text(hit, "subtitle") {
                                            muted(ui, s);
                                        }
                                    }
                                });
                        }
                    })
                    .response
                    .rect
            });
        if let Some(i) = clicked {
            self.open_hit(i, cx);
        }
        Some(area.inner.union(area.response.rect))
    }
}

impl Screen for AppSearch {
    fn id(&self) -> &str {
        SEARCH_ID
    }
    fn title(&self) -> &str {
        "Search"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Sidecar
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if cx.gates.signed_in() {
            if let Some(wait) = self.pump(cx.remote, cx.now) {
                ui.ctx().request_repaint_after(wait);
            }
        } else {
            // Locked: nothing is sent; a waiting query is dropped.
            self.due = None;
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::K)) {
            self.focus_next = true;
            self.open = true;
        }
        let te = TextEdit::singleline(&mut self.query)
            .id(egui::Id::unique("gc-app-search-field"))
            .hint_text("Search local data…")
            .desired_width(220.0);
        let r = ui.add(te).on_hover_text("Search local data (Ctrl+K)");
        if self.focus_next {
            r.request_focus();
            self.focus_next = false;
        }
        if r.gained_focus() {
            self.open = true;
        }
        if r.changed() {
            self.changed(cx.now);
        }
        if r.has_focus() && !self.hits.is_empty() {
            let n = self.hits.len();
            if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown)) {
                self.active = (self.active + 1) % n;
                self.open = true;
            }
            if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp)) {
                self.active = (self.active + n - 1) % n;
                self.open = true;
            }
        }
        if ui.input(|i| i.key_pressed(Key::Escape)) && (r.has_focus() || r.lost_focus()) {
            self.close();
        }
        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !self.hits.is_empty() {
            let i = self.active.min(self.hits.len() - 1);
            self.open_hit(i, cx);
        }
        let drop = self.dropdown(ui, cx, r.rect);
        // A click anywhere else closes the list.
        if self.open && !r.has_focus() {
            let outside = ui.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer.interact_pos().is_some_and(|p| {
                        !r.rect.contains(p) && !drop.is_some_and(|d| d.contains(p))
                    })
            });
            if outside {
                self.close();
            }
        }
    }
}
