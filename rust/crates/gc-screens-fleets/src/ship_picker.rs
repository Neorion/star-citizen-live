//! A searchable ship catalog picker other screens can embed (JS
//! `ShipPicker`, used for the presence ship on the identity screens), and
//! the debounced catalog search it shares with the Fleets tab.
//!
//! The picker only searches the catalog (`GET P/ships?q=&limit=24`) and
//! reports what the user chose; saving the choice is the caller's job
//! (for presence: `PUT P/presence/ship`).
//!
//! ```ignore
//! let mut picker = ShipPicker::new("presence-ship");
//! // in show():
//! let props = ShipPickerProps { overridden: my_override.as_ref(), detected: auto.as_ref(), ..Default::default() };
//! match picker.show(ui, cx.remote, cx.now, &props) {
//!     Some(ShipEvent::Picked(ship)) => save(Some(&ship.slug)),
//!     Some(ShipEvent::Cleared) => save(Some(SHIP_NONE_SLUG)),
//!     Some(ShipEvent::Autodetect) => save(None),
//!     None => {}
//! }
//! ```

use crate::model::CatalogShip;
use crate::util::{enc, p, Load};
use egui::{Id, RichText, ScrollArea, Ui, Vec2};
use gc_screen::Remote;
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{button, ButtonKind};
use std::time::{Duration, Instant};

/// Slug that means "publish no ship" (must match the sidecar's
/// `presence.SHIP_NONE_SLUG`).
pub const SHIP_NONE_SLUG: &str = "__none__";
/// Typing delay before the picker asks the catalog (JS: 160 ms).
pub const PICKER_DELAY: Duration = Duration::from_millis(160);
/// Hits the picker asks for (JS: 24).
pub const PICKER_LIMIT: usize = 24;

/// `P/ships?q=<q>&limit=<n>` (no `q` when the query is blank).
pub fn ships_path(query: &str, limit: usize) -> String {
    let q = query.trim();
    if q.is_empty() {
        p(&format!("/ships?limit={limit}"))
    } else {
        p(&format!("/ships?q={}&limit={limit}", enc(q)))
    }
}

/// A catalog typeahead: the query, a typing delay, the last answer.
pub struct ShipSearch {
    pub query: String,
    typed_at: Option<Instant>,
    load: Load,
    limit: usize,
    delay: Duration,
}

impl ShipSearch {
    pub fn new(limit: usize, delay: Duration) -> Self {
        ShipSearch {
            query: String::new(),
            typed_at: None,
            load: Load::default(),
            limit,
            delay,
        }
    }

    /// The query changed: search once the typing delay has passed.
    pub fn typed(&mut self, now: Instant) {
        self.typed_at = Some(now);
    }

    /// Search now (first focus, first show).
    pub fn now(&mut self, now: Instant) {
        self.typed_at = Some(now.checked_sub(self.delay).unwrap_or(now));
    }

    /// True once a search has been sent or is waiting to be.
    pub fn started(&self) -> bool {
        self.typed_at.is_some() || self.load.path().is_some()
    }

    /// Send when the delay has passed, collect the answer. Returns true
    /// when an answer arrived.
    pub fn tick(&mut self, ui: &Ui, remote: &Remote, now: Instant) -> bool {
        if let Some(t) = self.typed_at {
            let waited = now.saturating_duration_since(t);
            if waited >= self.delay {
                self.typed_at = None;
                self.load
                    .ensure(remote, &ships_path(&self.query, self.limit));
            } else {
                ui.ctx()
                    .request_repaint_after(self.delay.saturating_sub(waited));
            }
        }
        self.load.poll()
    }

    pub fn hits(&self) -> Vec<CatalogShip> {
        self.load.value().map(CatalogShip::list).unwrap_or_default()
    }

    /// Catalog size from the answer's `meta.count`.
    pub fn catalog_count(&self) -> Option<u64> {
        self.load.raw()?.get("meta")?.get("count")?.as_u64()
    }

    pub fn searching(&self) -> bool {
        self.load.loading() || self.typed_at.is_some()
    }

    pub fn failed(&self) -> bool {
        self.load.error().is_some()
    }

    /// Forget the query and the hits.
    pub fn clear(&mut self) {
        self.query.clear();
        self.typed_at = None;
        self.load.reset();
    }
}

/// A ship as the caller knows it (the override or the detected one).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShipRef {
    pub slug: String,
    pub name: Option<String>,
    pub cleared: bool,
}

impl ShipRef {
    pub fn label(&self) -> &str {
        self.name
            .as_deref()
            .filter(|n| !n.is_empty())
            .unwrap_or(&self.slug)
    }
}

/// JS `isClearedOverride`.
pub fn is_cleared(ship: Option<&ShipRef>) -> bool {
    let Some(s) = ship else { return false };
    if s.cleared {
        return true;
    }
    let slug = s.slug.trim().to_ascii_lowercase();
    slug == SHIP_NONE_SLUG || slug == "none" || slug == "clear"
}

/// What the picker shows.
#[derive(Debug, Clone)]
pub struct ShipPickerProps<'a> {
    /// Field label; `None` hides it.
    pub label: Option<&'a str>,
    /// The user's manual choice, if any (a cleared one counts).
    pub overridden: Option<&'a ShipRef>,
    /// What the game log detected.
    pub detected: Option<&'a ShipRef>,
    /// One-line form (no current-value line, no warnings).
    pub compact: bool,
    pub disabled: bool,
}

impl Default for ShipPickerProps<'_> {
    fn default() -> Self {
        ShipPickerProps {
            label: Some("Ship"),
            overridden: None,
            detected: None,
            compact: false,
            disabled: false,
        }
    }
}

/// What the user chose.
#[derive(Debug, Clone, PartialEq)]
pub enum ShipEvent {
    /// A catalog row (JS `onSelect(slug, ship)`).
    Picked(CatalogShip),
    /// Go back to Game.log autodetection (JS `onSelect(null, null)`).
    Autodetect,
    /// Publish no ship (JS `onSelect(SHIP_NONE_SLUG, …)`).
    Cleared,
}

/// The picker's own state; keep one per place it is shown.
pub struct ShipPicker {
    id: Id,
    open: bool,
    search: ShipSearch,
}

impl ShipPicker {
    pub fn new(id_salt: impl std::hash::Hash + std::fmt::Debug) -> Self {
        ShipPicker {
            id: Id::unique(("gc-ship-picker", id_salt)),
            open: false,
            search: ShipSearch::new(PICKER_LIMIT, PICKER_DELAY),
        }
    }

    /// True while the hit list is open.
    pub fn is_open(&self) -> bool {
        self.open
    }

    fn close(&mut self) {
        self.search.query.clear();
        self.open = false;
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        remote: &Remote,
        now: Instant,
        props: &ShipPickerProps<'_>,
    ) -> Option<ShipEvent> {
        let mut event = None;
        let cleared = is_cleared(props.overridden);
        let published = if cleared {
            None
        } else {
            props.overridden.or(props.detected)
        };
        let published_label = published.map(ShipRef::label).filter(|l| !l.is_empty());
        let has_manual = props.overridden.is_some();
        let can_clear = !cleared && (published_label.is_some() || props.detected.is_some());

        let inner = ui.push_id(self.id, |ui| {
            if let Some(l) = props.label {
                ui.label(RichText::new(l).small().color(theme::muted()));
            }
            if !props.compact {
                let line = if cleared {
                    RichText::new("No ship · cleared").color(theme::muted())
                } else if has_manual {
                    RichText::new(format!("{} · manual", published_label.unwrap_or("?")))
                        .color(theme::ink())
                } else if let Some(l) = published_label {
                    RichText::new(format!("Autodetect · {l}")).color(theme::ink())
                } else {
                    RichText::new("No ship yet. Search to set one.").color(theme::muted())
                };
                ui.label(line);
            }
            let hint = if props.compact {
                match published_label {
                    Some(l) if !cleared => {
                        format!("{l} · {}", if has_manual { "manual" } else { "auto" })
                    }
                    _ if cleared => "No ship. Search…".to_string(),
                    _ => "Ship. Search…".to_string(),
                }
            } else {
                "Search: polaris, cutlass, anvil…".to_string()
            };
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 210.0).max(120.0);
                let resp = ui.add_enabled(
                    !props.disabled,
                    egui::TextEdit::singleline(&mut self.search.query)
                        .hint_text(hint)
                        .desired_width(w),
                );
                if resp.gained_focus() || (resp.clicked() && !self.open) {
                    self.open = true;
                    if !self.search.started() {
                        self.search.now(now);
                    }
                }
                if resp.changed() {
                    self.open = true;
                    self.search.typed(now);
                }
                if can_clear
                    && ui
                        .add_enabled_ui(!props.disabled, |ui| {
                            button(ui, "Clear", ButtonKind::Secondary)
                        })
                        .inner
                        .on_hover_text(
                            "Clear published ship (peers see none until you set or autodetect again)",
                        )
                        .clicked()
                {
                    self.close();
                    event = Some(ShipEvent::Cleared);
                }
                let auto = if props.compact { "Auto" } else { "Autodetect" };
                if has_manual
                    && ui
                        .add_enabled_ui(!props.disabled, |ui| button(ui, auto, ButtonKind::Ghost))
                        .inner
                        .on_hover_text("Use Game.log autodetection")
                        .clicked()
                {
                    self.close();
                    event = Some(ShipEvent::Autodetect);
                }
            });

            self.search.tick(ui, remote, now);

            if self.open && !props.disabled && event.is_none() {
                let hits = self.search.hits();
                egui::Frame::new()
                    .fill(theme::sunken())
                    .stroke(theme::hairline())
                    .corner_radius(theme::radius())
                    .inner_margin(4.0)
                    .show(ui, |ui| {
                        if hits.is_empty() {
                            let t = if self.search.searching() {
                                "Searching…"
                            } else if self.search.failed() {
                                "Catalog unavailable (is the sidecar running?)"
                            } else if self.search.query.trim().is_empty() {
                                "Type to filter the catalog"
                            } else {
                                "No catalog matches"
                            };
                            ui.label(RichText::new(t).small().color(theme::muted()));
                            return;
                        }
                        ScrollArea::vertical()
                            .id_salt("hits")
                            .max_height(168.0)
                            .show(ui, |ui| {
                                for h in &hits {
                                    let on = props
                                        .overridden
                                        .is_some_and(|o| !cleared && o.slug == h.slug);
                                    if hit_row(ui, h, on).clicked() {
                                        event = Some(ShipEvent::Picked(h.clone()));
                                    }
                                }
                            });
                    });
            }
            if !props.compact {
                if let (Some(o), false) = (props.overridden, cleared) {
                    ui.label(
                        RichText::new(format!(
                            "Override active: peers see {} instead of autodetect.",
                            o.label()
                        ))
                        .small()
                        .color(theme::warning()),
                    );
                }
                if cleared {
                    ui.label(
                        RichText::new(
                            "Ship cleared: peers see no ship until you pick one or switch back to Autodetect.",
                        )
                        .small()
                        .color(theme::warning()),
                    );
                }
            }
        });
        // A press outside the picker closes the list (JS document mousedown).
        let rect = inner.response.rect;
        let outside = ui.input(|i| {
            i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rect.contains(p))
        });
        if self.open && outside {
            self.open = false;
        }
        if matches!(event, Some(ShipEvent::Picked(_))) {
            self.close();
        }
        event
    }
}

/// One catalog row: name and class on top, `slug · size · maker` below.
/// Its accessible label is the ship name.
pub(crate) fn hit_row(ui: &mut Ui, h: &CatalogShip, on: bool) -> egui::Response {
    let tag = h.kind.as_deref().unwrap_or("");
    let text = RichText::new(format!("{}  {tag}\n{}", h.name, h.meta())).color(theme::ink());
    let b = egui::Button::new(text)
        .selected(on)
        .fill(if on {
            theme::wash_selected()
        } else {
            theme::wash()
        })
        .min_size(Vec2::new(ui.available_width(), theme::ROW_H));
    let r = ui.add(b);
    let name = h.name.clone();
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
    r
}
