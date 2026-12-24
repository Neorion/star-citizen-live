//! A searchable location picker other screens can embed (JS
//! `LocationPicker`, used for presence on the identity screens).
//!
//! It only searches the catalog (`GET P/locations?q=&limit=24[&system=]`)
//! and reports what the user chose; saving the choice is the caller's job.
//!
//! ```ignore
//! let mut picker = LocationPicker::new("presence-location");
//! // in show():
//! let props = PickerProps { overridden: my_override.as_ref(), detected: auto.as_ref(), ..Default::default() };
//! match picker.show(ui, cx.remote, cx.now, &props) {
//!     Some(PickerEvent::Picked(loc)) => save(Some(&loc.slug)),
//!     Some(PickerEvent::Cleared) => save(Some(PLACE_NONE_SLUG)),
//!     Some(PickerEvent::Autodetect) => save(None),
//!     None => {}
//! }
//! ```

use crate::map_page::catalog_path;
use crate::model::{self, Location};
use crate::util::Load;
use egui::{Id, RichText, ScrollArea, Ui, Vec2};
use gc_screen::Remote;
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{button, ButtonKind};
use std::time::{Duration, Instant};

/// Slug that means "publish no location" (must match the sidecar's
/// `locationCatalog.NONE_SLUG` / `presence.PLACE_NONE_SLUG`).
pub const PLACE_NONE_SLUG: &str = "__none__";
/// Typing delay before the catalog is asked (JS: 160 ms).
pub const PICKER_DELAY: Duration = Duration::from_millis(160);

/// A place as the caller knows it (the override or the detected one).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Place {
    pub slug: String,
    pub name: Option<String>,
    pub cleared: bool,
}

impl Place {
    pub fn label(&self) -> &str {
        self.name
            .as_deref()
            .filter(|n| !n.is_empty())
            .unwrap_or(&self.slug)
    }
}

/// JS `isClearedOverride`.
pub fn is_cleared(place: Option<&Place>) -> bool {
    let Some(p) = place else { return false };
    if p.cleared {
        return true;
    }
    let s = p.slug.trim().to_ascii_lowercase();
    s == PLACE_NONE_SLUG || s == "none" || s == "clear"
}

/// What the picker shows and filters by.
#[derive(Debug, Clone)]
pub struct PickerProps<'a> {
    /// Field label; `None` hides it.
    pub label: Option<&'a str>,
    /// What is being picked ("Location", "Destination").
    pub noun: &'a str,
    /// The user's manual choice, if any (a cleared one counts).
    pub overridden: Option<&'a Place>,
    /// What the game log detected.
    pub detected: Option<&'a Place>,
    /// Limit the search to one system.
    pub system: Option<&'a str>,
    /// One-line form (no current-value line, no warnings).
    pub compact: bool,
    pub disabled: bool,
}

impl Default for PickerProps<'_> {
    fn default() -> Self {
        PickerProps {
            label: Some("Location"),
            noun: "Location",
            overridden: None,
            detected: None,
            system: None,
            compact: false,
            disabled: false,
        }
    }
}

/// What the user chose.
#[derive(Debug, Clone, PartialEq)]
pub enum PickerEvent {
    /// A catalog row.
    Picked(Location),
    /// Go back to Game.log autodetection (JS `onSelect(null, null)`).
    Autodetect,
    /// Publish no location (JS `onSelect(PLACE_NONE_SLUG, …)`).
    Cleared,
}

/// The picker's own state; keep one per place it is shown.
pub struct LocationPicker {
    id: Id,
    query: String,
    open: bool,
    typed_at: Option<Instant>,
    load: Load,
}

impl LocationPicker {
    pub fn new(id_salt: impl std::hash::Hash + std::fmt::Debug) -> Self {
        LocationPicker {
            id: Id::unique(("gc-location-picker", id_salt)),
            query: String::new(),
            open: false,
            typed_at: None,
            load: Load::default(),
        }
    }

    /// True while the hit list is open.
    pub fn is_open(&self) -> bool {
        self.open
    }

    fn close(&mut self) {
        self.query.clear();
        self.open = false;
        self.typed_at = None;
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        remote: &Remote,
        now: Instant,
        props: &PickerProps<'_>,
    ) -> Option<PickerEvent> {
        let mut event = None;
        let cleared = is_cleared(props.overridden);
        let published = if cleared {
            None
        } else {
            props.overridden.or(props.detected)
        };
        let published_label = published.map(Place::label).filter(|l| !l.is_empty());
        let has_manual = props.overridden.is_some();
        let can_clear = !cleared && (published_label.is_some() || props.detected.is_some());
        let noun_lc = props.noun.to_lowercase();

        let inner = ui.push_id(self.id, |ui| {
            if let Some(l) = props.label {
                ui.label(RichText::new(l).small().color(theme::muted()));
            }
            if !props.compact {
                let line = if cleared {
                    RichText::new("None · cleared").color(theme::muted())
                } else if has_manual {
                    RichText::new(format!("{} · manual", published_label.unwrap_or("?")))
                        .color(theme::ink())
                } else if let Some(l) = published_label {
                    RichText::new(format!("Autodetect · {l}")).color(theme::ink())
                } else {
                    RichText::new("No location yet. Search to set one.").color(theme::muted())
                };
                ui.label(line);
            }
            let hint = if props.compact {
                match published_label {
                    Some(l) if !cleared => {
                        format!("{l} · {}", if has_manual { "manual" } else { "auto" })
                    }
                    _ if cleared => format!("No {noun_lc}. Search…"),
                    _ => format!("{}. Search…", props.noun),
                }
            } else {
                "Search: crusader, area18, pyro…".to_string()
            };
            ui.horizontal(|ui| {
                // Room for both buttons.
                let w = (ui.available_width() - 210.0).max(120.0);
                let resp = ui.add_enabled(
                    !props.disabled,
                    egui::TextEdit::singleline(&mut self.query)
                        .hint_text(hint)
                        .desired_width(w),
                );
                if resp.gained_focus() || (resp.clicked() && !self.open) {
                    self.open = true;
                    if self.load.path().is_none() {
                        self.typed_at = Some(now.checked_sub(PICKER_DELAY).unwrap_or(now));
                    }
                }
                if resp.changed() {
                    self.open = true;
                    self.typed_at = Some(now);
                }
                if can_clear
                    && ui
                        .add_enabled_ui(!props.disabled, |ui| {
                            button(ui, "Clear", ButtonKind::Secondary)
                        })
                        .inner
                        .on_hover_text(format!("Clear published {noun_lc}"))
                        .clicked()
                {
                    self.close();
                    event = Some(PickerEvent::Cleared);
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
                    event = Some(PickerEvent::Autodetect);
                }
            });

            if let Some(t) = self.typed_at {
                let waited = now.saturating_duration_since(t);
                if waited >= PICKER_DELAY {
                    self.typed_at = None;
                    self.load
                        .ensure(remote, &catalog_path(24, &self.query, props.system));
                } else {
                    ui.ctx().request_repaint_after(PICKER_DELAY.saturating_sub(waited));
                }
            }
            self.load.poll();

            if self.open && !props.disabled && event.is_none() {
                let hits = self.load.value().map(model::locations).unwrap_or_default();
                egui::Frame::new()
                    .fill(theme::sunken())
                    .stroke(theme::hairline())
                    .corner_radius(theme::radius())
                    .inner_margin(4.0)
                    .show(ui, |ui| {
                        let searching = self.load.loading() || self.typed_at.is_some();
                        if hits.is_empty() {
                            let t = if searching {
                                "Searching…"
                            } else if self.load.error().is_some() {
                                "Catalog unavailable (is the sidecar running?)"
                            } else if self.query.trim().is_empty() {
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
                                    let tag = if h.hotspot {
                                        "hotspot"
                                    } else {
                                        h.kind.as_deref().unwrap_or("")
                                    };
                                    let meta = [Some(h.slug.as_str()), h.system.as_deref(), h.parent.as_deref()]
                                        .into_iter()
                                        .flatten()
                                        .collect::<Vec<_>>()
                                        .join(" · ");
                                    let text = RichText::new(format!("{}  {tag}\n{meta}", h.label()))
                                        .color(theme::ink());
                                    let b = egui::Button::new(text)
                                        .selected(on)
                                        .fill(if on { theme::wash_selected() } else { theme::wash() })
                                        .min_size(Vec2::new(ui.available_width(), theme::ROW_H));
                                    let r = ui.add(b);
                                    let name = h.label().to_string();
                                    r.widget_info(|| {
                                        egui::WidgetInfo::labeled(egui::Role::Button, true, &name)
                                    });
                                    if r.clicked() {
                                        event = Some(PickerEvent::Picked(h.clone()));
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
                        RichText::new(format!(
                            "{} cleared: peers see none until you pick one or switch back to Autodetect.",
                            props.noun
                        ))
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
        if matches!(event, Some(PickerEvent::Picked(_))) {
            self.close();
        }
        event
    }
}
