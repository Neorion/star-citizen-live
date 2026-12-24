//! The Safety net tab and the banner under the header.
//!
//! - The banner shows once per new disconnect, while the window is open,
//!   with "See what was at risk" and "Dismiss".
//! - The tab shows the newest disconnect (or one picked from the list):
//!   what was at risk, each value marked verified or inferred, and the
//!   recovery checklist with ticks kept on this PC.
//!
//! Every colour comes from the three helpers below, which read the
//! picked look (Settings > Appearance), so the tab follows all four.

use crate::checklist::{self, clock};
use crate::{Basis, Disconnect, SafetyHandle};
use egui::{Color32, RichText, Ui};
use gc_screen::{Action, Cx, Screen, ScreenClass};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{empty_state, ghost_button, panel, primary_button, stat_tile};

/// Tab order: right after Stability (18).
pub const SAFETY_TAB_ORDER: i32 = 19;
/// The tab's id, for [`Action::Navigate`].
pub const TAB_ID: &str = "safety";

fn ink() -> Color32 {
    theme::ink_strong()
}
fn muted() -> Color32 {
    theme::muted()
}
fn danger() -> Color32 {
    theme::hostile()
}

fn sub(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text.into()).size(12.0).color(muted()));
}

/// "Disconnected at 09:12 UTC: the connection ... (cause 30000)."
pub fn headline(d: &Disconnect) -> String {
    let when = clock(d.at.as_deref())
        .map(|c| format!(" at {c}"))
        .unwrap_or_default();
    format!("Disconnected{when}: {} (cause {}).", d.what, d.code)
}

/// One short line on what was at risk, for the banner.
pub fn risk_line(d: &Disconnect) -> String {
    let r = &d.risk;
    let mut parts = Vec::new();
    if let Some(s) = &r.ship {
        parts.push(format!("your {}", s.name));
    }
    match r.carrying_scu.unwrap_or(0) {
        0 => {}
        n => parts.push(format!("about {n} SCU of cargo")),
    }
    match r.contracts.len() {
        0 => {}
        1 => parts.push("1 open contract".into()),
        n => parts.push(format!("{n} open contracts")),
    }
    if parts.is_empty() {
        return "The app saw no ship, cargo or contract at risk.".into();
    }
    let last = parts.pop().unwrap_or_default();
    let list = if parts.is_empty() {
        last
    } else {
        format!("{} and {last}", parts.join(", "))
    };
    format!("At risk: {list}.")
}

fn basis_note(ui: &mut Ui, b: Basis) {
    ui.label(
        RichText::new(format!("({})", b.label()))
            .size(11.0)
            .color(muted()),
    );
}

fn row(ui: &mut Ui, label: &str, value: &str, b: Option<Basis>) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(format!("{label}:")).color(muted()));
        ui.label(RichText::new(value).color(ink()));
        if let Some(b) = b {
            basis_note(ui, b);
        }
    });
}

/// The banner under the header.
#[derive(Default)]
pub struct SafetyBanner {
    store: SafetyHandle,
    wake_set: bool,
}

impl SafetyBanner {
    pub fn new(store: SafetyHandle) -> Self {
        SafetyBanner {
            store,
            wake_set: false,
        }
    }
}

impl Screen for SafetyBanner {
    fn id(&self) -> &str {
        "safety-banner"
    }
    fn title(&self) -> &str {
        "Disconnect"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Local
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if !self.wake_set {
            let ctx = ui.ctx().clone();
            self.store.set_repaint(move || ctx.request_repaint());
            self.wake_set = true;
        }
        let Some(d) = self.store.unseen() else {
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(headline(&d)).strong().color(danger()));
            ui.label(RichText::new(risk_line(&d)).color(ink()));
            if primary_button(ui, "See what was at risk").clicked() {
                cx.actions.push(Action::Navigate(TAB_ID.into()));
            }
            if ghost_button(ui, "Dismiss").clicked() {
                self.store.mark_seen();
            }
        });
    }
}

/// The Safety net tab.
pub struct SafetyScreen {
    store: SafetyHandle,
    seen: Option<u64>,
    list: Vec<Disconnect>,
    /// The record shown (default: the newest).
    pick: Option<String>,
    wake_set: bool,
}

impl SafetyScreen {
    pub fn new(store: SafetyHandle) -> Self {
        SafetyScreen {
            store,
            seen: None,
            list: Vec::new(),
            pick: None,
            wake_set: false,
        }
    }

    fn refresh(&mut self, ui: &Ui) {
        if !self.wake_set {
            let ctx = ui.ctx().clone();
            self.store.set_repaint(move || ctx.request_repaint());
            self.wake_set = true;
        }
        let v = self.store.version();
        if self.seen != Some(v) {
            self.seen = Some(v);
            self.list = self.store.list();
        }
    }

    fn header(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Safety net").size(20.0).color(ink()));
        sub(
            ui,
            "When the game drops you from a server while GoonCitizen is running, this keeps what \
             was at risk at that moment and a checklist to get it back. Kept on this computer only.",
        );
        if let Some(e) = self.store.error() {
            ui.colored_label(danger(), e);
        }
        ui.add_space(8.0);
    }

    fn risk(&self, ui: &mut Ui, d: &Disconnect) {
        let r = &d.risk;
        ui.horizontal_wrapped(|ui| {
            let ship = r
                .ship
                .as_ref()
                .map(|s| s.name.as_str())
                .unwrap_or("None seen");
            stat_tile(ui, ship, "Ship", None);
            let scu = r
                .carrying_scu
                .map(|n| format!("{n} SCU"))
                .unwrap_or_else(|| "Unknown".into());
            stat_tile(ui, &scu, "Cargo aboard (inferred)", None);
            stat_tile(ui, &r.contracts.len().to_string(), "Open contracts", None);
        });
        ui.add_space(6.0);
        panel(ui, "What was at risk", |ui| {
            if r.is_empty() {
                sub(
                    ui,
                    "The app saw no ship, cargo or open contract at that moment. Cargo and \
                     contracts come from the Cargo tab; ship places need telemetry or the log.",
                );
                return;
            }
            if let Some(s) = &r.ship {
                let why = s.why.as_deref().unwrap_or("from your game log");
                row(ui, "Ship", &format!("{} ({why})", s.name), None);
                if let Some(p) = &s.left_at_place {
                    let when = clock(s.left_at_time.as_deref())
                        .map(|c| format!(", {c}"))
                        .unwrap_or_default();
                    row(ui, "Last left at", &format!("{p}{when}"), s.place_basis);
                }
                if let Some(f) = &s.fate {
                    row(ui, "Last heard", f, Some(Basis::Inferred));
                }
                if let Some(l) = &s.law {
                    row(ui, "Law there", l, Some(Basis::Verified));
                }
            }
            if let Some(p) = &r.place {
                let when = clock(r.place_time.as_deref())
                    .map(|c| format!(", {c}"))
                    .unwrap_or_default();
                row(
                    ui,
                    "Last place in the log",
                    &format!("{p}{when}"),
                    Some(Basis::Inferred),
                );
            }
            if let Some(t) = &r.tracked {
                row(ui, "Tracked objective", t, Some(Basis::Verified));
            }
            for c in &r.contracts {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&c.title).strong().color(ink()));
                    sub(ui, &c.stage);
                    if c.tracked {
                        sub(ui, "tracked");
                    }
                });
                let mut bits = Vec::new();
                if let Some(cargo) = &c.cargo {
                    bits.push(cargo.clone());
                }
                if c.scu_total > 0 {
                    bits.push(format!("{} of {} SCU delivered", c.scu_done, c.scu_total));
                }
                if !c.dropoffs.is_empty() {
                    bits.push(format!("to {}", c.dropoffs.join(", ")));
                }
                if let Some(rw) = &c.reward {
                    bits.push(format!("reward {rw}"));
                }
                if !bits.is_empty() {
                    sub(ui, bits.join(" \u{b7} "));
                }
            }
        });
    }

    fn checklist(&self, ui: &mut Ui, d: &Disconnect) {
        panel(ui, "Recovery checklist", |ui| {
            sub(
                ui,
                "General steps after a server disconnect, filled in with what the app saw. \
                 Nothing here acts in the game.",
            );
            ui.add_space(4.0);
            for s in checklist::steps(d) {
                let mut on = d.ticked.iter().any(|k| k == s.key);
                if ui.checkbox(&mut on, &s.text).changed() {
                    self.store.tick(&d.id, s.key, on);
                }
            }
        });
    }

    fn older(&mut self, ui: &mut Ui, shown: &str) {
        if self.list.len() < 2 {
            return;
        }
        panel(ui, "Earlier disconnects", |ui| {
            for d in &self.list {
                let mut line = headline(d);
                if d.id == shown {
                    line.push_str(" (shown)");
                }
                if ui.selectable_label(d.id == shown, line).clicked() {
                    self.pick = Some(d.id.clone());
                }
            }
        });
    }
}

impl Screen for SafetyScreen {
    fn id(&self) -> &str {
        TAB_ID
    }
    fn title(&self) -> &str {
        "Safety net"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Local
    }

    fn show(&mut self, ui: &mut Ui, _cx: &mut Cx<'_>) {
        self.refresh(ui);
        // Opening the tab counts as seeing the newest disconnect.
        if self.list.first().is_some_and(|d| !d.seen) {
            self.store.mark_seen();
        }
        egui::ScrollArea::vertical()
            .id_salt("safety-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.header(ui);
                let shown = self
                    .pick
                    .as_ref()
                    .and_then(|id| self.list.iter().find(|d| &d.id == id))
                    .or(self.list.first())
                    .cloned();
                let Some(d) = shown else {
                    empty_state(
                        ui,
                        "No disconnects yet",
                        "When the game drops you from a server (for example the 30000 error) \
                         while GoonCitizen is running, what was at risk shows here.",
                        None,
                    );
                    return;
                };
                ui.label(RichText::new(headline(&d)).strong().color(danger()));
                if let Some(u) = d.uptime_secs {
                    sub(
                        ui,
                        format!("The connection had been up {} minutes.", (u / 60.0).round()),
                    );
                }
                ui.add_space(6.0);
                self.risk(ui, &d);
                ui.add_space(6.0);
                self.checklist(ui, &d);
                ui.add_space(6.0);
                self.older(ui, &d.id);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ghost_button(ui, "Remove this one").clicked() {
                        self.store.remove(&d.id);
                        self.pick = None;
                    }
                    if ghost_button(ui, "Clear all").clicked() {
                        self.store.clear();
                        self.pick = None;
                    }
                });
            });
    }
}
