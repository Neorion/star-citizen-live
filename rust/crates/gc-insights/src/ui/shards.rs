//! The Shards tab: the shard-capture switch, what was captured (shards,
//! handoffs, authority losses, top places), "Rescan logs" and the CSV
//! export. The JS had no screen (routes and CSV only); this tab shows in
//! Advanced mode or while capture is on.

use super::{local, pick_id, sub, write_export};
use crate::shards::observer::NAME;
use crate::shards::store::Summary;
use crate::shards::tracker::Current;
use crate::shards::SharedShards;
use egui::{RichText, Ui};
use gc_screen::{Action, Cx, Gates, PickKind, Screen, ScreenClass, ShellEvent, Toast};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{empty_state, panel, primary_button, secondary_button, stat_tile};

pub struct ShardsScreen {
    shared: SharedShards,
    seen: Option<u64>,
    enabled: bool,
    summary: Summary,
    current: Option<Current>,
    replaying: bool,
    scan_note: Option<String>,
    export: Option<u64>,
    note: Option<String>,
    out: Vec<Action>,
}

impl ShardsScreen {
    pub fn new(shared: SharedShards) -> Self {
        let enabled = shared.lock().map(|s| s.enabled).unwrap_or(false);
        ShardsScreen {
            shared,
            seen: None,
            enabled,
            summary: Summary::default(),
            current: None,
            replaying: false,
            scan_note: None,
            export: None,
            note: None,
            out: Vec::new(),
        }
    }

    fn refresh(&mut self, ctx: &egui::Context) {
        let Ok(mut sh) = self.shared.lock() else {
            return;
        };
        sh.repaint.set(ctx);
        if self.seen == Some(sh.version) {
            return;
        }
        self.seen = Some(sh.version);
        self.enabled = sh.enabled;
        self.summary = sh.store.summary();
        self.current = sh.current.clone();
        self.replaying = sh.replaying;
        self.scan_note = if sh.replaying {
            Some(format!(
                "Rescanning\u{2026} {} files, {} lines read so far.",
                sh.scan.files, sh.scan.lines
            ))
        } else {
            sh.last_scan.as_ref().map(|s| {
                format!(
                    "Read {} files and {} lines: {} new records, {} already known.",
                    s.files, s.lines, s.added, s.skipped
                )
            })
        };
    }

    fn toggle(&mut self, on: bool, cx: &mut Cx<'_>) {
        let res = self.shared.lock().map(|mut sh| sh.set_enabled(on));
        match res {
            Ok(Ok(())) => {
                self.enabled = on;
                self.note = None;
            }
            Ok(Err(e)) => cx
                .actions
                .push(Toast::error(format!("Could not save the switch: {e}"))),
            Err(_) => {}
        }
    }

    fn finish_export(&mut self, folder: &str) {
        let csv = self
            .shared
            .lock()
            .map(|sh| sh.store.to_csv())
            .unwrap_or_default();
        let name = format!("shard-capture-{}.csv", crate::time::file_stamp());
        match write_export(folder, &name, csv.as_bytes()) {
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

fn places(ui: &mut Ui, title: &str, rows: &[(String, usize)]) {
    panel(ui, title, |ui| {
        if rows.is_empty() {
            sub(ui, "None yet.");
        }
        for (p, n) in rows {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(n.to_string())
                        .monospace()
                        .color(theme::muted()),
                );
                ui.label(p);
            });
        }
    });
}

impl Screen for ShardsScreen {
    fn id(&self) -> &str {
        "shards"
    }
    fn title(&self) -> &str {
        "Shards"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Local
    }
    /// A data-capture tool for developers: Advanced mode, or while on.
    fn visible(&self, gates: &Gates) -> bool {
        gates.advanced || self.shared.lock().map(|s| s.enabled).unwrap_or(false)
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        self.refresh(ui.ctx());
        cx.actions.append(&mut self.out);
        panel(ui, "Shard capture", |ui| {
            sub(
                ui,
                "Records which shard your client joined and where your pilot was handed between servers. \
                 Joins are read straight from the log; handoffs and authority losses are inferred boundary \
                 evidence. Compare shard ids, not addresses.",
            );
            let mut on = self.enabled;
            if ui
                .checkbox(&mut on, "Capture shard data from Game.log")
                .changed()
            {
                self.toggle(on, cx);
            }
            sub(
                ui,
                "Off by default. The file holds server addresses: it stays on this machine; do not share it.",
            );
        });
        ui.add_space(8.0);
        if !self.enabled {
            empty_state(
                ui,
                "Capture is off",
                "Turn it on above, then play or press Rescan logs to read your saved logs.",
                None,
            );
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!self.replaying, |ui| {
                if primary_button(ui, "Rescan logs").clicked() {
                    cx.actions.push(Action::Replay(NAME.into()));
                    self.note = Some("Rescan started.".into());
                }
            });
            if secondary_button(ui, "Export CSV\u{2026}").clicked() {
                let id = pick_id();
                self.export = Some(id);
                cx.actions.push(Action::Pick {
                    id,
                    kind: PickKind::Folder,
                });
                self.note = Some("Choose a folder for the CSV\u{2026}".into());
            }
            if let Some(n) = self.scan_note.as_deref().or(self.note.as_deref()) {
                sub(ui, n);
            }
        });
        ui.add_space(8.0);
        match self
            .current
            .as_ref()
            .and_then(|c| c.shard.as_ref().map(|s| (c, s)))
        {
            Some((c, s)) => {
                let mut line = format!(
                    "Current shard {} \u{b7} region {}",
                    s.id,
                    s.region.as_deref().unwrap_or("?")
                );
                if let Some(r) = &c.replicant {
                    line.push_str(&format!(" \u{b7} endpoint {}:{}", r.address, r.port));
                }
                if let Some(p) = &c.place {
                    line.push_str(&format!(" \u{b7} last place {} ({})", p.token, p.kind));
                }
                sub(ui, line);
            }
            None => {
                sub(ui, "No shard joined in the live log yet.");
            }
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            stat_tile(ui, &self.summary.joins.to_string(), "Joins", None);
            stat_tile(ui, &self.summary.handoffs.to_string(), "Handoffs", None);
            stat_tile(
                ui,
                &self.summary.authority.to_string(),
                "Authority losses",
                None,
            );
            stat_tile(ui, &self.summary.shards.len().to_string(), "Shards", None);
        });
        ui.add_space(8.0);
        egui::ScrollArea::vertical()
            .auto_shrink([false, true])
            .show(ui, |ui| {
                panel(ui, "Shards seen", |ui| {
                    if self.summary.shards.is_empty() {
                        sub(ui, "No shard records yet.");
                        return;
                    }
                    egui::Grid::new("shards-seen")
                        .num_columns(8)
                        .striped(true)
                        .spacing([14.0, 4.0])
                        .show(ui, |ui| {
                            for h in [
                                "Shard",
                                "Region",
                                "Build",
                                "Joins",
                                "Handoffs",
                                "Authority",
                                "Endpoints",
                                "Last seen",
                            ] {
                                ui.label(RichText::new(h).size(11.0).color(theme::faint()));
                            }
                            ui.end_row();
                            for s in self.summary.shards.iter().take(500) {
                                ui.label(RichText::new(&s.shard_id).monospace());
                                ui.label(s.region.as_deref().unwrap_or("-"));
                                ui.label(s.build.as_deref().unwrap_or("-"));
                                ui.label(s.joins.to_string());
                                ui.label(s.handoffs.to_string());
                                ui.label(s.authority.to_string());
                                ui.label(s.endpoints.to_string());
                                ui.label(local(s.last_seen.as_deref()));
                                ui.end_row();
                            }
                        });
                    if self.summary.shards.len() > 500 {
                        sub(ui, "Showing the 500 most recent; the CSV has every record.");
                    }
                });
                ui.add_space(8.0);
                let regions = self
                    .summary
                    .regions
                    .iter()
                    .map(|(r, n)| format!("{r}: {n}"))
                    .collect::<Vec<_>>()
                    .join(" \u{b7} ");
                if !regions.is_empty() {
                    sub(ui, format!("Shards per region: {regions}"));
                    ui.add_space(8.0);
                }
                places(ui, "Handoffs by place", &self.summary.handoffs_by_place);
                ui.add_space(8.0);
                places(
                    ui,
                    "Authority losses by place",
                    &self.summary.authority_by_place,
                );
            });
    }

    fn on_shell(&mut self, ev: &ShellEvent) {
        if let ShellEvent::Picked { id, paths } = ev {
            if self.export == Some(*id) {
                self.export = None;
                match paths.first() {
                    Some(dir) => self.finish_export(dir),
                    None => self.note = None,
                }
            }
        }
    }
}
