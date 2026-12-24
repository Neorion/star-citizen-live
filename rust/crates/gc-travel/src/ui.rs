//! The read-only "Travel times" page (route [`crate::ROUTE`]), opened from
//! the Cargo tab's More menu.

use crate::names::Sureness;
use crate::store::{fmt_secs, Pair};
use crate::{ScanStats, TravelHandle, NAME, ROUTE};
use egui::{RichText, Ui};
use gc_screen::{Action, Cx, PageFactory, Screen};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{empty_state, secondary_button, section_label};
use std::time::Duration;

/// Opens [`TravelPage`] for [`ROUTE`].
pub struct TravelPages {
    h: TravelHandle,
}

impl TravelPages {
    pub fn new(h: TravelHandle) -> Self {
        TravelPages { h }
    }
}

impl PageFactory for TravelPages {
    fn prefix(&self) -> &str {
        ROUTE
    }

    fn open(&self, route: &str) -> Option<Box<dyn Screen>> {
        (route == ROUTE).then(|| Box::new(TravelPage::new(self.h.clone())) as Box<dyn Screen>)
    }
}

/// Learned pairs with trips, middle time and source.
pub struct TravelPage {
    h: TravelHandle,
    /// The first read of the saved logs was asked for (once per page).
    asked: bool,
    version: u64,
    pairs: Vec<Pair>,
    seed: usize,
}

impl TravelPage {
    pub fn new(h: TravelHandle) -> Self {
        TravelPage {
            h,
            asked: false,
            version: u64::MAX,
            pairs: Vec::new(),
            seed: 0,
        }
    }
}

fn scan_note(s: &ScanStats) -> String {
    format!(
        "Last read: {} log files, {} trips timed ({} new). Left out: {} to party members, nav points, \
         mission beacons or rest stops in general; {} with no start named; {} under 5 s or over 30 min; \
         {} to the place they started at.",
        s.files,
        s.found,
        s.added,
        s.not_a_place,
        s.no_start,
        s.implausible,
        s.same_place
    )
}

fn sure_hover(s: Option<Sureness>, id: &str) -> String {
    match s {
        Some(Sureness::FromId) => format!("Game id: {id}. The name is in the id."),
        Some(Sureness::Known) => {
            format!("Game id: {id}. Name from public game lists, not checked in game.")
        }
        Some(Sureness::FromLogs) => {
            format!("Game id: {id}. Name inferred from your logs, not checked in game.")
        }
        Some(Sureness::GameText) => format!(
            "Game id: {id}. Name from the game's own contract text, which gives the same \
             Lagrange point or orbit as the id."
        ),
        None => format!("Game id: {id}. Not in the built-in name table yet."),
    }
}

impl Screen for TravelPage {
    fn id(&self) -> &str {
        ROUTE
    }

    fn title(&self) -> &str {
        "Travel times"
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let (replaying, progress, last, error, is_new, version, trips) = {
            let sh = self.h.lock();
            (
                sh.replaying,
                sh.progress,
                sh.last_scan.clone(),
                sh.store.error.clone(),
                sh.store.is_new,
                sh.version,
                sh.store.len(),
            )
        };
        if version != self.version {
            let sh = self.h.lock();
            self.pairs = sh.store.pairs();
            self.seed = sh.store.seed.len();
            self.version = version;
        }
        if is_new && !replaying && !self.asked {
            self.asked = true;
            cx.actions.push(Action::Replay(NAME.into()));
        }
        // Live trips and the read's progress arrive off screen.
        ui.ctx()
            .request_repaint_after(Duration::from_secs(if replaying { 1 } else { 5 }));

        ui.heading("Travel times");
        ui.label(
            RichText::new(
                "Quantum trips timed from your game log, from picking the target to arriving, so \
                 they include spool and lining up. The middle time of your trips is shown, so one \
                 slow start does not move it. Nothing leaves this PC.",
            )
            .color(theme::muted()),
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!replaying, |ui| {
                if secondary_button(ui, "Re-read saved logs")
                    .on_hover_text("Reads every saved game log again. Trips already learned are not counted twice.")
                    .clicked()
                {
                    cx.actions.push(Action::Replay(NAME.into()));
                }
            });
            let status = match (replaying, progress) {
                (true, Some((d, t))) => format!("Reading saved logs: {d} of {t} files…"),
                (true, None) => "Reading saved logs…".to_string(),
                _ => format!("{trips} trips, {} start-and-destination pairs.", self.pairs.len()),
            };
            ui.label(RichText::new(status).color(theme::muted()));
        });
        if let Some(s) = last.as_ref().filter(|_| !replaying) {
            ui.label(RichText::new(scan_note(s)).small().color(theme::dim()));
        }
        if let Some(e) = error {
            ui.label(RichText::new(e).color(theme::warning()));
        }
        ui.add_space(8.0);

        if self.pairs.is_empty() {
            let body = if replaying || (is_new && self.asked) {
                "Reading your saved logs for quantum trips. This can take a minute."
            } else {
                "No timed quantum trips yet. Each trip from a station, city or planet to another \
                 fixed place is learned as you fly."
            };
            empty_state(ui, "No travel times yet", body, None);
        } else {
            section_label(ui, "Your trips");
            egui::ScrollArea::vertical()
                .auto_shrink([false, true])
                .max_height(ui.available_height() - 60.0)
                .show(ui, |ui| {
                    egui::Grid::new("travel-pairs")
                        .striped(true)
                        .num_columns(6)
                        .spacing([18.0, 6.0])
                        .show(ui, |ui| {
                            for h in ["From", "To", "Trips", "Middle time", "Fastest", "Source"] {
                                ui.label(RichText::new(h).strong());
                            }
                            ui.end_row();
                            for p in &self.pairs {
                                ui.label(&p.origin);
                                let to = if p.name.unnamed() {
                                    RichText::new(format!("{} (unnamed)", p.name.text))
                                        .color(theme::muted())
                                } else {
                                    RichText::new(&p.name.text)
                                };
                                ui.label(to).on_hover_text(sure_hover(p.name.sure, &p.dest));
                                ui.label(p.trips.to_string());
                                ui.label(fmt_secs(p.median));
                                ui.label(RichText::new(fmt_secs(p.fastest)).color(theme::muted()));
                                ui.label(RichText::new("yours").color(theme::success()))
                                    .on_hover_text(format!(
                                        "Your own trips; newest arrived {}.",
                                        p.last_at
                                    ));
                                ui.end_row();
                            }
                        });
                });
        }
        ui.add_space(8.0);
        let est = if self.seed == 0 {
            "Estimates: none built in yet. No source we may use gives quantum travel times, so \
             pairs you have not flown show no time rather than a made-up one."
                .to_string()
        } else {
            format!(
                "Estimates: {} rough times are used for pairs you have not flown; they are labelled \"estimate\".",
                self.seed
            )
        };
        ui.label(RichText::new(est).small().color(theme::dim()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::learn::Trip;
    use crate::TravelHandle;
    use egui_kittest::kittest::Queryable;
    use egui_kittest::Harness;
    use gc_screen::testing::{FakeLocal, TestEnv};
    use gc_screen::Remote;

    struct St {
        page: TravelPage,
        env: TestEnv,
        themed: bool,
    }

    fn harness(h: TravelHandle) -> Harness<'static, St> {
        let env = TestEnv::new(FakeLocal::new(), Remote::offline());
        let mut hs = Harness::builder()
            .with_size(egui::vec2(1000.0, 700.0))
            .build_ui_state(
                |ui, s: &mut St| {
                    if !s.themed {
                        // Fonts load on the next frame.
                        gc_ui_kit::theme::apply(ui.ctx());
                        s.themed = true;
                        return;
                    }
                    let mut cx = s.env.cx();
                    s.page.show(ui, &mut cx);
                },
                St {
                    page: TravelPage::new(h),
                    env,
                    themed: false,
                },
            );
        hs.run();
        hs
    }

    #[test]
    fn first_open_reads_saved_logs_once() {
        let h = TravelHandle::memory();
        let mut hs = harness(h);
        hs.run();
        let asked = hs
            .state()
            .env
            .actions
            .iter()
            .filter(|a| matches!(a, Action::Replay(n) if n == NAME))
            .count();
        assert_eq!(asked, 1);
        hs.get_by_label_contains("No travel times yet");
    }

    #[test]
    fn lists_pairs_with_names_and_source() {
        let h = TravelHandle::memory();
        {
            let mut sh = h.lock();
            for (at, d, s) in [
                ("2030-01-01T10:00:00.000Z", "rs_ext_pyro3_leo", 100.0),
                ("2030-01-01T11:00:00.000Z", "rs_ext_pyro3_leo", 140.0),
                ("2030-01-01T12:00:00.000Z", "rs_ext_pyro4_l1", 60.0),
            ] {
                sh.store.add(Trip {
                    at: at.into(),
                    origin: "Checkmate".into(),
                    dest: d.into(),
                    secs: s,
                    model: "DRAK_Ironclad".into(),
                });
            }
            sh.store.is_new = false;
            sh.version += 1;
        }
        let hs = harness(h);
        hs.get_by_label("Orbituary");
        hs.get_by_label("2 min 00 s");
        hs.get_by_label("PYR4 L1 station (unnamed)");
        assert_eq!(hs.get_all_by_label("yours").count(), 2);
        assert!(hs.state().env.actions.is_empty());
    }
}
