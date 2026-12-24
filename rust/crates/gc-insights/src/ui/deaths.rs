//! The Deaths tab (`components/DeathReports.js`): a list of your own
//! deaths, newest first, with cause chips, and a detail view per report.
//! "Rescan logs" re-reads every known log for the `deaths` observer.

use super::{chip, local, local_clock, pick_id, sub, write_export};
use crate::deaths::observer::NAME;
use crate::deaths::report::{
    cause_label, fmt_speed, group_items, list_row, to_markdown, ListRow, Report, CAUSES,
    LAG_SPIKE_MS,
};
use crate::deaths::SharedDeaths;
use egui::{RichText, Sense, Ui};
use gc_screen::{Action, Cx, Gates, PickKind, Screen, ScreenClass, ShellEvent, Toast};
use gc_ui_kit::theme::{self, Status};
use gc_ui_kit::widgets::{badge, empty_state, panel, primary_button, secondary_button};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Markdown,
    Json,
}

pub struct DeathsScreen {
    shared: SharedDeaths,
    seen: Option<u64>,
    rows: Vec<ListRow>,
    replaying: bool,
    scan_note: Option<String>,
    fresh: bool,
    asked_replay: bool,
    filter: Option<String>,
    selected: Option<String>,
    detail: Option<Report>,
    export: Option<(u64, String, Format)>,
    note: Option<String>,
    out: Vec<Action>,
}

impl DeathsScreen {
    pub fn new(shared: SharedDeaths) -> Self {
        DeathsScreen {
            shared,
            seen: None,
            rows: Vec::new(),
            replaying: false,
            scan_note: None,
            fresh: false,
            asked_replay: false,
            filter: None,
            selected: None,
            detail: None,
            export: None,
            note: None,
            out: Vec::new(),
        }
    }

    /// Re-read the shared state when the observer changed it.
    fn refresh(&mut self, ctx: &egui::Context) {
        let Ok(mut sh) = self.shared.lock() else {
            return;
        };
        sh.repaint.set(ctx);
        if self.seen == Some(sh.version) {
            return;
        }
        self.seen = Some(sh.version);
        self.rows = sh
            .store
            .filtered(&Default::default())
            .into_iter()
            .map(list_row)
            .collect();
        self.replaying = sh.replaying;
        self.fresh = sh.fresh;
        self.scan_note = if sh.replaying {
            Some(format!(
                "Rescanning\u{2026} {} files, {} lines read so far.",
                sh.scan.files, sh.scan.lines
            ))
        } else {
            sh.last_scan.as_ref().map(|s| {
                format!(
                    "Read {} files and {} lines: {} new, {} updated, {} already known.",
                    s.files, s.lines, s.created, s.updated, s.skipped
                )
            })
        };
        if let Some(id) = &self.selected {
            self.detail = sh.store.get(id).cloned();
            if self.detail.is_none() {
                self.selected = None;
            }
        }
    }

    fn open(&mut self, id: &str) {
        self.selected = Some(id.to_string());
        self.detail = self
            .shared
            .lock()
            .ok()
            .and_then(|sh| sh.store.get(id).cloned());
        self.note = None;
    }

    fn rescan(&mut self, cx: &mut Cx<'_>) {
        cx.actions.push(Action::Replay(NAME.into()));
        self.note = Some("Rescan started.".into());
    }

    fn show_list(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!self.replaying, |ui| {
                if primary_button(ui, "Rescan logs").clicked() {
                    self.rescan(cx);
                }
            });
            if let Some(n) = self.scan_note.as_deref().or(self.note.as_deref()) {
                sub(ui, n);
            }
        });
        ui.add_space(6.0);
        // Cause chips with counts.
        let mut counts: Vec<(&str, usize)> = Vec::new();
        for c in CAUSES {
            let n = self.rows.iter().filter(|r| r.cause == c).count();
            if n > 0 {
                counts.push((c, n));
            }
        }
        ui.horizontal_wrapped(|ui| {
            if chip(
                ui,
                &format!("All ({})", self.rows.len()),
                self.filter.is_none(),
            )
            .clicked()
            {
                self.filter = None;
            }
            for (c, n) in &counts {
                let on = self.filter.as_deref() == Some(*c);
                if chip(ui, &format!("{} ({n})", cause_label(c)), on).clicked() {
                    self.filter = if on { None } else { Some(c.to_string()) };
                }
            }
        });
        ui.add_space(6.0);
        let rows: Vec<&ListRow> = self
            .rows
            .iter()
            .filter(|r| self.filter.as_ref().is_none_or(|f| &r.cause == f))
            .collect();
        if rows.is_empty() {
            let body = if self.rows.is_empty() {
                "No deaths on record yet. New deaths appear as the live log is read; press Rescan logs to read your saved logs."
            } else {
                "No deaths with this cause."
            };
            empty_state(ui, "No deaths", body, None);
            return;
        }
        const W: [f32; 7] = [150.0, 110.0, 0.0, 110.0, 130.0, 70.0, 100.0];
        let fixed: f32 = W.iter().sum::<f32>() + 7.0 * 8.0;
        let summary_w = (ui.available_width() - fixed).max(200.0);
        let col = |ui: &mut Ui, w: f32, text: RichText| {
            ui.add_sized([w, theme::ROW_H], egui::Label::new(text).truncate());
        };
        ui.horizontal(|ui| {
            for (i, h) in [
                "When",
                "Pilot",
                "What happened",
                "Where",
                "Ship",
                "Lost items",
                "Status",
            ]
            .iter()
            .enumerate()
            {
                let w = if i == 2 { summary_w } else { W[i] };
                col(ui, w, RichText::new(*h).size(11.0).color(theme::faint()));
            }
        });
        ui.separator();
        let mut open = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, true])
            .show_rows(ui, theme::ROW_H + 4.0, rows.len(), |ui, range| {
                for r in &rows[range] {
                    ui.horizontal(|ui| {
                        col(ui, W[0], RichText::new(local(r.at.as_deref())).size(12.0));
                        col(ui, W[1], RichText::new(&r.player).size(12.0));
                        let resp = ui
                            .add_sized(
                                [summary_w, theme::ROW_H],
                                egui::Label::new(
                                    RichText::new(&r.summary)
                                        .size(12.0)
                                        .color(theme::accent_ink()),
                                )
                                .truncate()
                                .sense(Sense::click()),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if resp.clicked() {
                            open = Some(r.id.clone());
                        }
                        let dash = |s: &Option<String>| s.clone().unwrap_or_else(|| "-".into());
                        col(ui, W[3], RichText::new(dash(&r.zone_name)).size(12.0));
                        col(ui, W[4], RichText::new(dash(&r.vehicle_name)).size(12.0));
                        col(ui, W[5], RichText::new(r.items_lost.to_string()).size(12.0));
                        status_badge(ui, &r.status);
                    });
                }
            });
        if let Some(id) = open {
            self.open(&id);
        }
    }

    fn show_detail(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let Some(r) = self.detail.clone() else {
            self.selected = None;
            return;
        };
        ui.horizontal_wrapped(|ui| {
            if secondary_button(ui, "\u{2190} All deaths").clicked() {
                self.selected = None;
                self.detail = None;
            }
            if secondary_button(ui, "Export Markdown").clicked() {
                self.ask_export(cx, &r.id, Format::Markdown);
            }
            if secondary_button(ui, "Export JSON").clicked() {
                self.ask_export(cx, &r.id, Format::Json);
            }
            if secondary_button(ui, "Remove").clicked() {
                let removed = self
                    .shared
                    .lock()
                    .map(|mut sh| {
                        let ok = sh.store.remove_saved(&r.id);
                        if ok {
                            sh.version += 1;
                        }
                        ok
                    })
                    .unwrap_or(false);
                if removed {
                    cx.actions.push(Toast::ok("Death report removed"));
                }
                self.selected = None;
                self.detail = None;
            }
            if let Some(n) = &self.note {
                sub(ui, n);
            }
        });
        if self.selected.is_none() {
            return;
        }
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            status_badge(ui, &r.status);
            ui.label(
                RichText::new(&r.summary)
                    .size(16.0)
                    .color(theme::ink_strong()),
            );
        });
        sub(
            ui,
            "Inferred from your own Game.log; not officer-validated.",
        );
        ui.add_space(8.0);
        egui::ScrollArea::vertical()
            .auto_shrink([false, true])
            .show(ui, |ui| {
                panel(ui, "Facts", |ui| facts(ui, &r));
                ui.add_space(8.0);
                panel(ui, "Where and when", |ui| where_when(ui, &r));
                ui.add_space(8.0);
                panel(ui, "Timeline (local time)", |ui| {
                    if r.timeline.is_empty() {
                        sub(ui, "No timed events.");
                    }
                    for t in &r.timeline {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(local_clock(&t.at))
                                    .monospace()
                                    .color(theme::muted()),
                            );
                            ui.label(RichText::new(&t.kind).strong());
                            ui.label(&t.label);
                        });
                    }
                });
                ui.add_space(8.0);
                panel(
                    ui,
                    &format!("Gear left on corpse ({})", r.items_lost),
                    |ui| {
                        let groups = group_items(&r.items);
                        if groups.is_empty() {
                            sub(ui, "No corpse manifest in the log.");
                        }
                        for g in groups {
                            let names = g
                                .items
                                .iter()
                                .map(|(c, n)| {
                                    if *n > 1 {
                                        format!("{c} \u{d7}{n}")
                                    } else {
                                        c.clone()
                                    }
                                })
                                .collect::<Vec<_>>()
                                .join(", ");
                            ui.horizontal_wrapped(|ui| {
                                let head = if g.kept {
                                    format!("Character-bound, not lost ({})", g.count)
                                } else {
                                    format!("{} ({})", g.label, g.count)
                                };
                                ui.label(RichText::new(head).strong());
                                ui.label(RichText::new(names).color(theme::muted()));
                            });
                        }
                    },
                );
                ui.add_space(8.0);
                egui::CollapsingHeader::new(format!("Evidence ({} lines)", r.evidence.len()))
                    .id_salt("death-evidence")
                    .show(ui, |ui| {
                        if r.truncated {
                            sub(ui, "Truncated: a runaway log hit the evidence or item cap.");
                        }
                        for e in &r.evidence {
                            sub(
                                ui,
                                format!(
                                    "line {} \u{b7} {} \u{b7} {}",
                                    e.line,
                                    e.signal,
                                    local(e.at.as_deref())
                                ),
                            );
                        }
                    });
            });
    }

    fn ask_export(&mut self, cx: &mut Cx<'_>, id: &str, f: Format) {
        let pick = pick_id();
        self.export = Some((pick, id.to_string(), f));
        cx.actions.push(Action::Pick {
            id: pick,
            kind: PickKind::Folder,
        });
        self.note = Some("Choose a folder for the export\u{2026}".into());
    }

    fn finish_export(&mut self, folder: &str, id: &str, f: Format) {
        let report = self
            .shared
            .lock()
            .ok()
            .and_then(|sh| sh.store.get(id).cloned());
        let Some(r) = report else {
            self.note = Some("That report is gone.".into());
            return;
        };
        let short: String = r.id.chars().take(12).collect();
        let (name, body) = match f {
            Format::Markdown => (
                format!("death-report-{short}.md"),
                to_markdown(&r).into_bytes(),
            ),
            Format::Json => (
                format!("death-report-{short}.json"),
                serde_json::to_vec_pretty(&r).unwrap_or_default(),
            ),
        };
        match write_export(folder, &name, &body) {
            Ok(n) => {
                self.out.push(Toast::ok(n.clone()));
                self.note = Some(n);
            }
            Err(e) => {
                self.out.push(Toast::error(e.clone()));
                self.note = Some(e);
            }
        }
    }
}

fn status_badge(ui: &mut Ui, status: &str) {
    let s = match status {
        "confirmed" => Status::Hostile,
        "unconfirmed" => Status::Warning,
        _ => Status::Neutral,
    };
    badge(ui, status, s);
}

fn row(ui: &mut Ui, k: &str, v: Option<String>) {
    if let Some(v) = v.filter(|v| !v.is_empty()) {
        ui.label(RichText::new(k).size(12.0).color(theme::faint()));
        ui.label(v);
        ui.end_row();
    }
}

fn facts(ui: &mut Ui, r: &Report) {
    egui::Grid::new("death-facts")
        .num_columns(2)
        .spacing([16.0, 4.0])
        .show(ui, |ui| {
            row(ui, "Pilot", Some(r.player.clone()));
            row(ui, "Cause", Some(cause_label(&r.cause).to_string()));
            row(ui, "Modifiers", Some(r.modifiers.join(", ")));
            row(ui, "Ship", r.vehicle_name.clone());
            row(
                ui,
                "Seat",
                r.was_pilot
                    .map(|p| if p { "pilot" } else { "not the pilot" }.to_string()),
            );
            row(ui, "Impact part", r.impact_part.clone());
            row(ui, "Impact speed", fmt_speed(r.impact_speed));
            row(ui, "What was hit", r.collider.clone());
            row(
                ui,
                "Frame time",
                r.last_frame_ms.map(|f| {
                    if f > LAG_SPIKE_MS {
                        format!("{f:.1} ms \u{2014} possible lag spike")
                    } else {
                        format!("{f:.1} ms")
                    }
                }),
            );
            row(ui, "Killer", r.killer.clone());
            row(ui, "Weapon", r.weapon_class.clone());
            row(ui, "Damage", r.damage_type.clone());
        });
}

fn where_when(ui: &mut Ui, r: &Report) {
    egui::Grid::new("death-where")
        .num_columns(2)
        .spacing([16.0, 4.0])
        .show(ui, |ui| {
            row(
                ui,
                "Zone",
                r.zone.as_ref().map(|z| match &r.zone_name {
                    Some(n) if n != z => format!("{n} ({z})"),
                    _ => z.clone(),
                }),
            );
            if let Some(p) = r.pos {
                ui.label(RichText::new("Position").size(12.0).color(theme::faint()));
                ui.horizontal(|ui| {
                    let text = format!("x {:.2} \u{b7} y {:.2} \u{b7} z {:.2}", p.x, p.y, p.z);
                    ui.label(&text);
                    if secondary_button(ui, "Copy").clicked() {
                        ui.ctx().copy_text(text);
                    }
                });
                ui.end_row();
            }
            row(
                ui,
                "Triggered",
                r.trigger_at.as_deref().map(|t| local(Some(t))),
            );
            row(
                ui,
                "Downed",
                r.incapacitated_at.as_deref().map(|t| {
                    if r.incap_source.as_deref() == Some("preceding-notice") {
                        format!("{} (inferred from an earlier notice)", local(Some(t)))
                    } else {
                        local(Some(t))
                    }
                }),
            );
            row(
                ui,
                "Died",
                r.confirmed_at.as_deref().map(|t| local(Some(t))),
            );
            row(
                ui,
                "Respawned",
                r.respawned_at.as_deref().map(|t| local(Some(t))),
            );
            row(ui, "Game build", r.build.clone());
            row(ui, "Log file", r.log_file.clone());
        });
}

impl Screen for DeathsScreen {
    fn id(&self) -> &str {
        "deaths"
    }
    fn title(&self) -> &str {
        "Deaths"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Local
    }
    /// On unless the `deaths` feature flag is explicitly off (JS
    /// `FEATURES.deaths`, default true).
    fn visible(&self, gates: &Gates) -> bool {
        gates.features.get("deaths") != Some(&false)
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        self.refresh(ui.ctx());
        cx.actions.append(&mut self.out);
        if self.fresh && !self.asked_replay {
            // A new store: read the saved logs once so older deaths show.
            self.asked_replay = true;
            if let Ok(mut sh) = self.shared.lock() {
                sh.fresh = false;
            }
            cx.actions.push(Action::Replay(NAME.into()));
        }
        if self.selected.is_some() {
            self.show_detail(ui, cx);
        } else {
            self.show_list(ui, cx);
        }
    }

    fn on_shell(&mut self, ev: &ShellEvent) {
        if let ShellEvent::Picked { id, paths } = ev {
            if let Some((pick, rid, f)) = self.export.clone() {
                if pick == *id {
                    self.export = None;
                    match paths.first() {
                        Some(dir) => self.finish_export(dir, &rid, f),
                        None => self.note = None,
                    }
                }
            }
        }
    }
}
