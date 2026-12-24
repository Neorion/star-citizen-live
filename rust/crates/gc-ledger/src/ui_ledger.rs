//! The Ledger tab (port of `components/Ledger.js`): totals, a filterable
//! list, CSV export, place naming and a Rescan button.
//!
//! Reads the shared [`LedgerHandle`] in process. It refreshes its copy only
//! when the ledger's revision changes, and the observer asks for a repaint
//! only when rows change, so the tab idles at zero CPU.

use crate::ledger::{to_csv, Query, Row, Stats, Summary};
use crate::store::{LedgerHandle, OBSERVER};
use crate::widgets::{
    badge, cell, chip, fmt_auec, fmt_num, heading, kpi_tiles, note, short_date_time, Kpi,
};
use egui::{RichText, Ui};
use gc_screen::{Action, Cx, PickKind, Screen, ShellEvent, Toast};
use gc_ui_kit::theme;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

/// Request ids for the export folder picker.
const PICK_BASE: u64 = 0x1ed6_e000;

/// What the `What` column says for a kind.
pub fn kind_label(kind: &str) -> &str {
    match kind {
        "buy_item_kiosk" => "Bought item (kiosk)",
        "buy_item_standard" => "Bought item",
        "buy_commodity" => "Bought commodity",
        "sell_commodity" => "Sold commodity",
        "refinery_order" => "Refinery order",
        other => other,
    }
}

/// Best name of what was bought or sold, raw id last (`whatOf`).
pub fn what_of(r: &Row) -> String {
    if let Some(d) = r.resource_display.as_ref().or(r.item_display.as_ref()) {
        return d.clone();
    }
    if let Some(c) = &r.item_class {
        return c.clone();
    }
    if let Some(g) = &r.resource_guid {
        return format!(
            "commodity {}\u{2026}",
            g.chars().take(8).collect::<String>()
        );
    }
    if r.kind == "refinery_order" {
        "refinery work order".into()
    } else {
        "\u{2014}".into()
    }
}

/// Quantity with its unit (`qtyOf`).
pub fn qty_of(r: &Row) -> String {
    let Some(q) = r.quantity else {
        return String::new();
    };
    match r.quantity_unit.as_deref() {
        Some("cSCU") => format!("{} cSCU ({} SCU)", fmt_num(q, 3), fmt_num(q / 100.0, 3)),
        Some(u) if u != "each" => format!("{} {u}", fmt_num(q, 3)),
        _ => fmt_num(q, 3),
    }
}

fn confidence_color(c: &str) -> egui::Color32 {
    match c {
        "exact" => theme::success(),
        "inferred" => theme::warning(),
        _ => theme::faint(),
    }
}

/// Write `csv` into `dir` as `ledger.csv` (or `ledger-2.csv`, ... when it
/// exists); never overwrites. Returns the file name.
pub fn export_to(dir: &Path, csv: &str) -> std::io::Result<String> {
    use std::io::Write;
    for n in 1..1000 {
        let name = if n == 1 {
            "ledger.csv".to_string()
        } else {
            format!("ledger-{n}.csv")
        };
        let path: PathBuf = dir.join(&name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                f.write_all(csv.as_bytes())?;
                return Ok(name);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other(
        "too many ledger exports in that folder",
    ))
}

pub struct LedgerScreen {
    h: LedgerHandle,
    /// Revision and filter the copy below was made at.
    seen: Option<(u64, bool, bool)>,
    rows: Vec<Row>,
    summary: Summary,
    stats: Stats,
    replaying: bool,
    error: Option<String>,
    direction: Option<&'static str>,
    include_failed: bool,
    search: String,
    /// Location id being named, and the text typed so far.
    naming: Option<(String, String)>,
    pick_seq: u64,
    pick_id: Option<u64>,
    export_rx: Option<mpsc::Receiver<Result<String, String>>>,
    egui_ctx: Option<egui::Context>,
    asked_replay: bool,
}

impl LedgerScreen {
    pub fn new(h: LedgerHandle) -> Self {
        LedgerScreen {
            h,
            seen: None,
            rows: Vec::new(),
            summary: Summary::default(),
            stats: Stats::default(),
            replaying: false,
            error: None,
            direction: None,
            include_failed: false,
            search: String::new(),
            naming: None,
            pick_seq: 0,
            pick_id: None,
            export_rx: None,
            egui_ctx: None,
            asked_replay: false,
        }
    }

    /// Re-read the ledger when it changed; ask for the one first replay
    /// when its store is new and the core is not already backfilling.
    fn refresh(&mut self, cx: &mut Cx<'_>) {
        let mut st = self.h.lock();
        if st.new_store
            && !self.asked_replay
            && !st.backfill_seen
            && !st.replaying
            && st.ledger.transactions.is_empty()
        {
            self.asked_replay = true;
            cx.actions.push(Action::Replay(OBSERVER.into()));
        }
        st.maybe_save(false);
        let key = (st.ledger.rev(), self.include_failed, st.replaying);
        if self.seen == Some(key) {
            return;
        }
        let (rows, summary) = st.view(self.include_failed);
        self.rows = rows;
        self.summary = summary;
        self.stats = st.stats();
        self.replaying = st.replaying;
        self.error = st.last_error.clone();
        self.seen = Some(key);
    }

    fn matches(&self, r: &Row) -> bool {
        if self.direction.is_some_and(|d| r.direction != d) {
            return false;
        }
        let q = self.search.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        [
            what_of(r),
            kind_label(&r.kind).to_string(),
            r.location_display.clone().unwrap_or_default(),
            r.location_id.clone().unwrap_or_default(),
            r.system.clone().unwrap_or_default(),
            r.result.clone(),
        ]
        .iter()
        .any(|s| s.to_lowercase().contains(&q))
    }

    fn csv(&self) -> String {
        let st = self.h.lock();
        let q = Query {
            include_non_success: self.include_failed,
            ..Query::default()
        };
        to_csv(st.ledger.query(&q))
    }

    fn kpis(&self, ui: &mut Ui) {
        let s = &self.summary;
        let systems: Vec<String> = s
            .by_system
            .iter()
            .map(|(k, v)| format!("{k} {}", fmt_num(v.round(), 0)))
            .collect();
        let note = (!systems.is_empty()).then(|| format!("net: {}", systems.join(" \u{b7} ")));
        kpi_tiles(
            ui,
            &[
                Kpi::new("Spent", &fmt_auec(Some(s.spend)), theme::hostile(), None),
                Kpi::new("Earned", &fmt_auec(Some(s.income)), theme::success(), None),
                Kpi::new("Net", &fmt_auec(Some(s.net)), theme::ink_strong(), None),
                Kpi::new(
                    "Transactions",
                    &s.count.to_string(),
                    theme::ink_strong(),
                    note.as_deref(),
                ),
            ],
        );
    }

    fn toolbar(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let count = |d: Option<&str>| {
            self.rows
                .iter()
                .filter(|r| d.is_none_or(|d| r.direction == d))
                .count()
        };
        let counts = [count(None), count(Some("spend")), count(Some("income"))];
        ui.horizontal_wrapped(|ui| {
            for (i, (key, label)) in [
                (None, "All"),
                (Some("spend"), "Spend"),
                (Some("income"), "Income"),
            ]
            .into_iter()
            .enumerate()
            {
                if chip(
                    ui,
                    &format!("{label} ({})", counts[i]),
                    self.direction == key,
                )
                .clicked()
                {
                    self.direction = key;
                }
            }
            if chip(ui, "Include failed", self.include_failed)
                .on_hover_text("Also show requests the shop rejected or never answered")
                .clicked()
            {
                self.include_failed = !self.include_failed;
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Filter")
                    .desired_width(160.0),
            );
            ui.separator();
            if ui
                .button("Copy CSV")
                .on_hover_text("Copy the listed rows' CSV to the clipboard")
                .clicked()
            {
                ui.ctx().copy_text(self.csv());
                cx.actions.push(Toast::ok("Ledger CSV copied"));
            }
            if ui
                .button("Export CSV\u{2026}")
                .on_hover_text("Save ledger.csv into a folder you pick")
                .clicked()
            {
                self.pick_seq += 1;
                let id = PICK_BASE + self.pick_seq;
                self.pick_id = Some(id);
                cx.actions.push(Action::Pick {
                    id,
                    kind: PickKind::Folder,
                });
            }
            let label = if self.replaying {
                "Rescanning\u{2026}"
            } else {
                "Rescan"
            };
            if ui
                .add_enabled(!self.replaying, egui::Button::new(label))
                .on_hover_text(
                    "Read every known log again for transactions (rows already on record are kept)",
                )
                .clicked()
            {
                cx.actions.push(Action::Replay(OBSERVER.into()));
                self.asked_replay = true;
            }
        });
    }

    fn naming_panel(&mut self, ui: &mut Ui) {
        let Some((id, text)) = self.naming.as_mut() else {
            return;
        };
        let mut done = None;
        egui::Frame::new()
            .fill(theme::wash())
            .stroke(theme::hairline())
            .corner_radius(theme::radius())
            .inner_margin(8)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Name for").color(theme::muted()));
                    ui.label(RichText::new(id.as_str()).family(theme::mono()).size(11.5));
                    let r = ui.add(
                        egui::TextEdit::singleline(text)
                            .hint_text("Place name")
                            .desired_width(220.0)
                            .char_limit(crate::http::MAX_DISPLAY_LEN),
                    );
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if ui.button("Save name").clicked() || enter {
                        done = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        done = Some(false);
                    }
                });
            });
        match done {
            Some(true) => {
                let (id, text) = self.naming.take().unwrap_or_default();
                let body =
                    serde_json::json!({"action": "learnLocation", "id": id, "display": text});
                if let Ok(crate::http::Correction::Location { id, display }) =
                    crate::http::parse_action(&body)
                {
                    self.h.learn_location(&id, &display);
                }
            }
            Some(false) => self.naming = None,
            None => {}
        }
    }

    fn table(&mut self, ui: &mut Ui) {
        let rows: Vec<&Row> = self.rows.iter().filter(|r| self.matches(r)).collect();
        if rows.is_empty() {
            ui.add_space(12.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(if self.rows.is_empty() {
                        "No transactions on record yet. They appear as you shop; Rescan reads your saved logs."
                    } else {
                        "No transactions match this filter."
                    })
                    .italics()
                    .color(theme::muted()),
                );
            });
            return;
        }
        const W: [f32; 7] = [120.0, 170.0, 200.0, 150.0, 130.0, 330.0, 80.0];
        const HEAD: [&str; 7] = [
            "When (UTC)",
            "What",
            "Item / commodity",
            "Quantity",
            "Amount",
            "Where",
            "Result",
        ];
        let h = theme::ROW_H;
        egui::ScrollArea::horizontal()
            .id_salt("ledger-h")
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        for (w, t) in W.iter().zip(HEAD) {
                            cell(ui, *w, h, |ui| {
                                ui.label(
                                    RichText::new(t.to_uppercase())
                                        .size(theme::HUD_SIZE)
                                        .color(theme::muted()),
                                );
                            });
                        }
                    });
                    ui.separator();
                    let mut name_it = None;
                    egui::ScrollArea::vertical()
                        .id_salt("ledger-rows")
                        .auto_shrink([false, true])
                        .show_rows(ui, h, rows.len(), |ui, range| {
                            for r in &rows[range] {
                                ui.horizontal(|ui| {
                                    cell(ui, W[0], h, |ui| {
                                        ui.label(short_date_time(r.utc_ts.as_deref().unwrap_or("")))
                                            .on_hover_text(r.utc_ts.as_deref().unwrap_or(""));
                                    });
                                    cell(ui, W[1], h, |ui| {
                                        ui.label(kind_label(&r.kind));
                                        if !r.verified {
                                            badge(ui, "unverified shape", theme::faint()).on_hover_text(
                                                "This log line shape has not been confirmed against a real log yet",
                                            );
                                        }
                                    });
                                    cell(ui, W[2], h, |ui| {
                                        ui.add(egui::Label::new(what_of(r)).truncate());
                                    });
                                    cell(ui, W[3], h, |ui| {
                                        ui.label(qty_of(r));
                                    });
                                    cell(ui, W[4], h, |ui| {
                                        let (sign, color) = if r.is_income() {
                                            ("+", theme::success())
                                        } else {
                                            ("\u{2212}", theme::hostile())
                                        };
                                        ui.label(
                                            RichText::new(format!("{sign}{}", fmt_auec(r.amount_auec)))
                                                .color(color),
                                        );
                                    });
                                    cell(ui, W[5], h, |ui| {
                                        let conf = r.location_confidence.as_deref().unwrap_or("unresolved");
                                        match (&r.location_display, &r.location_id) {
                                            (Some(d), _) => {
                                                ui.add(egui::Label::new(d.as_str()).truncate());
                                            }
                                            (None, Some(id)) => {
                                                ui.label(RichText::new(id.as_str()).family(theme::mono()).size(11.5))
                                                    .on_hover_text("No friendly name on record for this location id");
                                            }
                                            (None, None) => {
                                                ui.label(RichText::new("unknown \u{2014} no kiosk opened before this").color(theme::muted()));
                                            }
                                        }
                                        if let Some(id) = &r.location_id {
                                            badge(ui, conf, confidence_color(conf));
                                            if conf != "exact" && chip(ui, "name it", false).clicked() {
                                                name_it = Some((id.clone(), r.location_display.clone().unwrap_or_default()));
                                            }
                                        }
                                    });
                                    cell(ui, W[6], h, |ui| {
                                        let c = if r.is_success() { theme::success() } else { theme::muted() };
                                        badge(ui, &r.result, c);
                                    });
                                });
                            }
                        });
                    if let Some(n) = name_it {
                        self.naming = Some(n);
                    }
                });
            });
    }
}

impl Screen for LedgerScreen {
    fn id(&self) -> &str {
        "ledger"
    }
    fn title(&self) -> &str {
        "Ledger"
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if self.egui_ctx.is_none() {
            self.egui_ctx = Some(ui.ctx().clone());
            self.h.set_repaint(ui.ctx());
        }
        self.refresh(cx);
        if let Some(rx) = &self.export_rx {
            if let Ok(res) = rx.try_recv() {
                cx.actions.push(match res {
                    Ok(name) => Toast::ok(format!("Saved {name} in the folder you picked")),
                    Err(e) => Toast::error(format!("Could not save the CSV: {e}")),
                });
                self.export_rx = None;
            }
        }

        heading(
            ui,
            "Ledger",
            "\u{2014} kiosk & terminal spend and income, rebuilt from Game.log \u{b7} inferred, local only",
        );
        ui.add_space(6.0);
        if let Some(e) = &self.error {
            ui.label(RichText::new(e.as_str()).color(theme::hostile()));
        }
        self.kpis(ui);
        ui.add_space(6.0);
        self.toolbar(ui, cx);
        if self.replaying {
            note(ui, "Reading your saved logs for transactions\u{2026}");
        } else if self.stats.pending_unpaired > 0 {
            note(
                ui,
                format!(
                    "{} request{} waiting for the shop's answer.",
                    self.stats.pending_unpaired,
                    if self.stats.pending_unpaired == 1 {
                        ""
                    } else {
                        "s"
                    }
                ),
            );
        }
        self.naming_panel(ui);
        ui.add_space(6.0);
        self.table(ui);
        ui.add_space(8.0);
        note(
            ui,
            "Inferred from this client's Game.log, not officer-validated. The shop name in the log is a reusable \
             archetype, not a place: \"Where\" is the kiosk you opened just before the purchase, named only when the \
             dictionary knows it (exact), listed with candidates when it does not pin one (inferred), or left as the \
             raw id (unresolved). Amounts are what the shop was asked for; failed or unanswered requests are hidden \
             unless you include them. Totals count successful rows only.",
        );
    }

    fn on_shell(&mut self, ev: &ShellEvent) {
        let ShellEvent::Picked { id, paths } = ev else {
            return;
        };
        if Some(*id) != self.pick_id {
            return;
        }
        self.pick_id = None;
        let Some(dir) = paths.first().map(PathBuf::from) else {
            return; // cancelled
        };
        let csv = self.csv();
        let (tx, rx) = mpsc::channel();
        self.export_rx = Some(rx);
        let repaint = self.egui_ctx.clone();
        let _ = std::thread::Builder::new()
            .name("gc-ledger-export".into())
            .spawn(move || {
                let _ = tx.send(export_to(&dir, &csv).map_err(|e| e.to_string()));
                if let Some(c) = repaint {
                    c.request_repaint();
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_and_quantity_labels() {
        let mut r = Row {
            kind: "buy_commodity".into(),
            resource_guid: Some("7f72bf18-3334-4e60-837d-d51d9fa745cd".into()),
            quantity: Some(25600.0),
            quantity_unit: Some("cSCU".into()),
            ..Row::default()
        };
        assert_eq!(what_of(&r), "commodity 7f72bf18\u{2026}");
        assert_eq!(qty_of(&r), "25,600 cSCU (256 SCU)");
        r.resource_display = Some("Agricium".into());
        assert_eq!(what_of(&r), "Agricium");
        let refinery = Row {
            kind: "refinery_order".into(),
            ..Row::default()
        };
        assert_eq!(what_of(&refinery), "refinery work order");
        assert_eq!(qty_of(&refinery), "");
        assert_eq!(kind_label("sell_commodity"), "Sold commodity");
    }

    #[test]
    fn export_never_overwrites() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(export_to(d.path(), "a").unwrap(), "ledger.csv");
        assert_eq!(export_to(d.path(), "b").unwrap(), "ledger-2.csv");
        assert_eq!(
            std::fs::read_to_string(d.path().join("ledger.csv")).unwrap(),
            "a"
        );
    }
}
