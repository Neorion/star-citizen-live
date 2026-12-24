//! The Game contracts tab: every contract of this game launch, in two
//! sections, "Active" and "Done this session".
//!
//! Cards are compact by default, as on the Cargo tab's Plan view: two
//! lines with the status shape, the title, the family, how many
//! objectives are done, the objective in progress, difficulty and system,
//! and the reputation the title offers. A card opens (click its top line
//! or the caret) to every objective with its state and time, when it was
//! accepted and ended, and the game's contract name. "Compact | Full"
//! opens them all and is remembered; Done contracts are one-line rows.
//! Family chips filter the list, remembered too.
//!
//! The status shapes are the Cargo tab's: hollow grey (Accepted, no
//! objective done yet), a third filled blue (In progress), filled green
//! with a check (Complete), hollow with a cross (Failed, Abandoned,
//! Ended). Every shape is also a word on hover and for screen readers.
//!
//! Fix by hand: Mark done, Mark abandoned, Reopen, Remove (and Restore),
//! each undone by Undo. The log's own end line wins over a hand mark.
//!
//! Resync, Full resync, Clear carried over, Clear finished and the
//! quiet-log warning are the Cargo tab's. The clears take every family,
//! also those the filter hides; Undo puts them back.

use super::board::{Contract, ContractBoard, End, ObjState, Objective};
use super::{ContractsHandle, OBSERVER};
use crate::board::{log_secs, Manual, Outcome};
use crate::card::{self, LINE_H};
use crate::route::Stage;
use crate::{CargoHandle, Health, QUIET_CARD_MINUTES};
use egui::{vec2, Align, Layout, Margin, Rect, RichText, Sense, Ui};
use gc_screen::{Action, Cx, Screen, ScreenClass};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{empty_state, ghost_button, panel, panel_frame, secondary_button};
use serde_json::json;
use std::collections::HashSet;
use std::time::{Duration, Instant};

/// Preference: how the Active cards are drawn, `compact` (or missing) or
/// `full`.
pub const PREF_DENSITY: &str = "contracts.density";
/// Preference: the family shown, `all` (or missing) or a family name
/// such as `Bounty`.
pub const PREF_FILTER: &str = "contracts.filter";
/// The tab's title. Not "Contracts": the player-posted contracts tab has
/// that title already.
pub const TITLE: &str = "Game contracts";
const ALL: &str = "All";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Density {
    Compact,
    Full,
}

enum Click {
    Mark(String, Option<Manual>),
    Remove(String),
    Restore(String),
}

pub struct ContractsScreen {
    h: ContractsHandle,
    cargo: CargoHandle,
    wake_set: bool,
    loaded: bool,
    density: Density,
    /// The family shown, or `All`.
    filter: String,
    built_for: Option<(u64, u64)>,
    board: ContractBoard,
    /// Contracts the Cargo board lists too.
    on_cargo: HashSet<String>,
    /// Families on the board, in name order.
    families: Vec<String>,
    undo: Option<&'static str>,
    message: Option<String>,
    /// Cards the player opened.
    open: HashSet<String>,
    /// This machine's offset from UTC, for clock times.
    offset: i32,
}

impl ContractsScreen {
    /// The tab over `h`; `cargo` says which contracts the Cargo board
    /// lists too.
    pub fn new(h: ContractsHandle, cargo: CargoHandle) -> Self {
        ContractsScreen {
            h,
            cargo,
            wake_set: false,
            loaded: false,
            density: Density::Compact,
            filter: ALL.into(),
            built_for: None,
            board: ContractBoard::default(),
            on_cargo: HashSet::new(),
            families: Vec::new(),
            undo: None,
            message: None,
            open: HashSet::new(),
            offset: gc_core::local_utc_offset_minutes(),
        }
    }

    fn refresh(&mut self, ui: &Ui, cx: &Cx<'_>) {
        if !self.wake_set {
            let ctx = ui.ctx().clone();
            self.h.set_repaint(move || ctx.request_repaint());
            self.wake_set = true;
        }
        if !self.loaded {
            self.loaded = true;
            self.density = match cx.prefs.str(PREF_DENSITY) {
                Some("full") => Density::Full,
                _ => Density::Compact,
            };
            self.filter = match cx.prefs.str(PREF_FILTER) {
                Some(f) if !f.is_empty() && f != "all" => f.to_string(),
                _ => ALL.into(),
            };
        }
        let v = (self.h.version(), self.cargo.version());
        if self.built_for != Some(v) {
            self.board = self.h.board();
            self.on_cargo = self
                .board
                .contracts
                .keys()
                .filter(|id| self.cargo.has_contract(id))
                .cloned()
                .collect();
            let mut fams: Vec<String> = self
                .board
                .contracts
                .values()
                .map(|c| c.family().0)
                .collect();
            fams.sort();
            fams.dedup();
            self.families = fams;
            self.undo = self.h.undo_label();
            self.built_for = Some(v);
        }
    }

    /// The family shown: the saved one while it is on the board, else All.
    fn shown_family(&self) -> Option<&str> {
        self.families
            .iter()
            .find(|f| **f == self.filter)
            .map(String::as_str)
    }

    fn toolbar(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        ui.horizontal_wrapped(|ui| {
            let changed = card::segmented(
                ui,
                &mut self.density,
                &[(Density::Compact, "Compact"), (Density::Full, "Full")],
            );
            if changed {
                let key = match self.density {
                    Density::Compact => "compact",
                    Density::Full => "full",
                };
                cx.prefs.set(PREF_DENSITY, json!(key));
            }
            ui.add_space(16.0);
            let board = &self.board;
            let carried = board
                .contracts
                .values()
                .filter(|c| board.carried_over(c))
                .count();
            let finished = board
                .contracts
                .values()
                .filter(|c| c.outcome().is_some())
                .count();
            if carried > 0 {
                let r = secondary_button(ui, "Clear carried over").on_hover_text(format!(
                    "Takes {carried} contract(s) from an earlier game launch off this list, of \
                     every type. Nothing changes in game; one the game names again comes back."
                ));
                if r.clicked() {
                    let n = self.h.clear_carried_over();
                    self.message = Some(format!("Cleared {n} carried-over contract(s)."));
                }
            }
            if finished > 0 {
                let r = secondary_button(ui, "Clear finished").on_hover_text(format!(
                    "Takes {finished} finished contract(s) off this list, of every type. They \
                     also leave by themselves at the next game launch."
                ));
                if r.clicked() {
                    let n = self.h.clear_finished();
                    self.message = Some(format!("Cleared {n} finished contract(s)."));
                }
            }
            let resync = ghost_button(ui, "Resync").on_hover_text(
                "Re-read today's log, and older logs back to your oldest open contract, to catch \
                 contracts that ended while the app was not watching.",
            );
            if resync.clicked() {
                self.resync(cx, false);
            }
            ui.menu_button(RichText::new("More").size(12.0), |ui| {
                let full = ui.button("Full resync").on_hover_text(
                    "Re-read every saved game log. Slow; use it if the list still looks wrong \
                     after a Resync.",
                );
                if full.clicked() {
                    self.resync(cx, true);
                }
            });
            if let Some(what) = self.undo {
                ui.add_space(16.0);
                if secondary_button(ui, &format!("Undo {what}")).clicked() {
                    if let Some(w) = self.h.undo() {
                        self.message = Some(format!("Undid {w}."));
                    }
                }
            }
        });
    }

    fn resync(&mut self, cx: &mut Cx<'_>, full: bool) {
        if full {
            self.h.full_resync_next();
        }
        cx.actions.push(Action::Replay(OBSERVER.into()));
        self.message = Some(
            if full {
                "Full resync started: re-reading every saved game log."
            } else {
                "Resync started: reading the logs since your oldest open contract."
            }
            .into(),
        );
    }

    /// Says when the list may be out of step with the game.
    fn banner(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, h: Health) {
        if h.resyncing {
            match h.resync_files {
                Some((done, total)) if total > 0 => {
                    sub(
                        ui,
                        if done == 0 {
                            "Resync running: reading today's log first.".to_string()
                        } else {
                            format!("Resync running. Log files: {done} of {total}.")
                        },
                    );
                    ui.add(
                        egui::ProgressBar::new(done as f32 / total as f32)
                            .desired_width(320.0)
                            .show_percentage(),
                    );
                }
                _ => sub(ui, "Resync running: re-reading the game logs."),
            }
            return;
        }
        if h.open > 0 {
            // The quiet time grows with no new line to wake the screen.
            ui.ctx().request_repaint_after(Duration::from_secs(60));
        }
        if !h.log_quiet() {
            return;
        }
        panel_frame().inner_margin(Margin::same(10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mins = h.quiet.as_secs() / 60;
            let open = h.open;
            let what = if h.heard_live {
                format!("No new lines from Game.log for {mins} min, and {open} contract(s) are open.")
            } else {
                format!("No lines from Game.log since the app started ({mins} min), and {open} contract(s) are open.")
            };
            ui.label(RichText::new(what).color(theme::warning()));
            sub(
                ui,
                "Is the game running? Settings > Game log shows which file is followed. If you \
                 finished or dropped contracts while the app was closed, Resync reads the logs \
                 again.",
            );
            if secondary_button(ui, "Resync now").clicked() {
                self.resync(cx, false);
            }
        });
        ui.add_space(6.0);
    }

    /// The family chips: All, then each family on the board.
    fn chips(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let mut sel = self
            .shown_family()
            .and_then(|f| self.families.iter().position(|x| x == f))
            .map_or(0, |i| i + 1);
        let mut options: Vec<(usize, &str)> = vec![(0, ALL)];
        options.extend(
            self.families
                .iter()
                .enumerate()
                .map(|(i, f)| (i + 1, f.as_str())),
        );
        if card::segmented(ui, &mut sel, &options) {
            let (name, key) = match sel {
                0 => (ALL.to_string(), "all".to_string()),
                i => (self.families[i - 1].clone(), self.families[i - 1].clone()),
            };
            self.filter = name;
            cx.prefs.set(PREF_FILTER, json!(key));
        }
    }

    fn apply(&mut self, c: Click) {
        let msg = match c {
            Click::Mark(id, how) => {
                self.h.mark(&id, how);
                match how {
                    Some(Manual::Done) => {
                        "Marked done by hand. A later end line in the log still wins."
                    }
                    Some(Manual::Abandoned) => {
                        "Marked abandoned by hand. A later end line in the log still wins."
                    }
                    None => "Hand mark cleared.",
                }
            }
            Click::Remove(id) => {
                self.h.remove(&id);
                "Removed. Later log lines for it are ignored; Restore brings it back."
            }
            Click::Restore(id) => {
                self.h.restore(&id);
                "Restored."
            }
        };
        self.message = Some(msg.to_string());
    }

    fn list(&mut self, ui: &mut Ui) -> Option<Click> {
        let mut click = None;
        let fam = self.shown_family().map(str::to_string);
        let board = &self.board;
        let picked: Vec<&Contract> = board
            .newest_first()
            .into_iter()
            .filter(|c| fam.as_ref().is_none_or(|f| c.family().0 == *f))
            .collect();
        let (active, done): (Vec<&Contract>, Vec<&Contract>) =
            picked.into_iter().partition(|c| c.outcome().is_none());
        let mut cx = CardCx {
            board,
            on_cargo: &self.on_cargo,
            open: &mut self.open,
            full: self.density == Density::Full,
            offset: self.offset,
        };
        section(ui, &format!("Active ({})", active.len()));
        if active.is_empty() {
            sub(ui, "None");
        }
        for c in &active {
            ui.push_id(&c.mission_id, |ui| {
                if let Some(k) = contract_card(ui, c, &mut cx) {
                    click = Some(k);
                }
            });
            ui.add_space(4.0);
        }
        ui.add_space(8.0);
        section(ui, &format!("Done this session ({})", done.len()));
        if done.is_empty() {
            sub(ui, "None");
        }
        for c in &done {
            ui.push_id(&c.mission_id, |ui| {
                if let Some(k) = contract_card(ui, c, &mut cx) {
                    click = Some(k);
                }
            });
            ui.add_space(4.0);
        }
        if !board.removed.is_empty() {
            ui.add_space(8.0);
            panel(ui, &format!("Removed ({})", board.removed.len()), |ui| {
                for c in board.removed.values() {
                    ui.push_id(&c.mission_id, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(c.title_or_default());
                            if ghost_button(ui, "Restore").clicked() {
                                click = Some(Click::Restore(c.mission_id.clone()));
                            }
                        });
                    });
                }
            });
        }
        click
    }
}

fn section(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).strong().color(theme::ink_strong()));
}

fn sub(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text.into()).size(12.0).color(theme::muted()));
}

/// What the cards share while they are drawn.
struct CardCx<'a> {
    board: &'a ContractBoard,
    on_cargo: &'a HashSet<String>,
    open: &'a mut HashSet<String>,
    full: bool,
    offset: i32,
}

/// The status shape's stage and outcome for a contract, and its words.
fn status(c: &Contract) -> (Stage, Option<Outcome>, String) {
    match c.outcome() {
        Some(End::Complete) => (
            Stage::Done,
            Some(Outcome::Completed),
            "Done, complete".into(),
        ),
        Some(End::Failed) => (Stage::Done, Some(Outcome::Failed), "Done, failed".into()),
        Some(e) => (
            Stage::Done,
            Some(Outcome::Abandoned),
            format!("Done, {}", e.label().to_lowercase()),
        ),
        None if c.progress().done > 0 => (Stage::Carrying, None, "In progress".into()),
        None => (Stage::Accepted, None, "Accepted".into()),
    }
}

/// "Complete", "Abandoned, set by you".
fn outcome_text(c: &Contract) -> String {
    match c.outcome() {
        Some(o) if c.set_by_hand() => format!("{}, set by you", o.label()),
        Some(o) => o.label().to_string(),
        None => String::new(),
    }
}

/// `10:42` in this machine's local time, from a log time.
fn clock(ts: Option<&str>, offset: i32) -> Option<String> {
    let s = log_secs(ts?)? + i64::from(offset) * 60;
    let d = s.rem_euclid(86_400);
    Some(format!("{:02}:{:02}", d / 3_600, d % 3_600 / 60))
}

/// `24 min`, `1 h 5 min`.
fn minutes_text(m: i64) -> String {
    if m < 60 {
        format!("{m} min")
    } else {
        format!("{} h {} min", m / 60, m % 60)
    }
}

/// The second line of an open contract: the objective in progress, or
/// what the log lacks, then difficulty and system.
fn second_line(c: &Contract) -> String {
    let mut parts: Vec<String> = Vec::new();
    match c.current() {
        Some(o) => parts.push(o.text.clone().unwrap_or_default()),
        None if c.objectives.is_empty() => parts.push("No objectives in the log yet".into()),
        None => parts.push("No objective in progress".into()),
    }
    if let Some(d) = c.difficulty() {
        parts.push(d);
    }
    if let Some(s) = c.system() {
        parts.push(s.to_string());
    }
    parts.join(" \u{b7} ")
}

/// One contract. Closed, an active contract is two lines and a Done one
/// is one line; open, it shows every objective and the times.
fn contract_card(ui: &mut Ui, c: &Contract, cx: &mut CardCx<'_>) -> Option<Click> {
    let mut click = None;
    let done = c.outcome().is_some();
    let held = cx.full && !done;
    let open = held || cx.open.contains(&c.mission_id);
    let (stage, outcome, words) = status(c);
    let title = c.title_or_default();
    let (family, inferred) = c.family();
    let p = c.progress();
    let on_cargo = cx.on_cargo.contains(&c.mission_id);
    let mut toggle = false;
    panel_frame()
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 2.0;
            let w = ui.available_width();
            let line = ui.allocate_ui_with_layout(
                vec2(w, LINE_H),
                Layout::right_to_left(Align::Center),
                |ui| {
                    if !held && card::caret_button(ui, open).clicked() {
                        toggle = true;
                    }
                    let menu = card::dots_button(ui, "Fix by hand").on_hover_text(
                        "Fix by hand: when the game and the log disagree, mark it done or \
                         abandoned, or remove it.",
                    );
                    if let Some(k) = fix_menu(&menu, c) {
                        click = Some(k);
                    }
                    if done {
                        if let Some(m) = c.minutes(None) {
                            card::tag(ui, &minutes_text(m), theme::muted());
                        }
                        card::tag(ui, &outcome_text(c), theme::muted());
                    } else {
                        if p.total > 0 {
                            ui.label(
                                RichText::new(format!("{} of {} objectives", p.done, p.total))
                                    .size(13.0)
                                    .color(theme::ink()),
                            );
                        } else {
                            card::tag(ui, "objectives not in the log yet", theme::muted());
                        }
                        let tag = card::tag(ui, &family, theme::accent_ink());
                        if inferred {
                            tag.on_hover_text("Read from the contract name (inferred)");
                        }
                    }
                    let left = menu.rect.left();
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        card::status_shape_as(ui, stage, outcome, words.clone());
                        if done {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!("{title} \u{b7} {family}"))
                                        .color(theme::muted()),
                                )
                                .truncate(),
                            );
                        } else {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&title).strong().color(theme::ink_strong()),
                                )
                                .truncate(),
                            );
                        }
                    });
                    left
                },
            );
            // The top line, up to the menu, opens and closes the card too.
            if !held {
                let r = line.response.rect;
                let hit = Rect::from_min_max(r.min, egui::pos2(line.inner - 4.0, r.max.y));
                let head = ui
                    .interact(hit, ui.scope_id().with("head"), Sense::CLICK)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(format!("{title} \u{b7} {words}"));
                if head.clicked() {
                    toggle = true;
                }
            }
            if !done {
                ui.allocate_ui_with_layout(
                    vec2(w, LINE_H),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        if let Some(r) = &c.rep {
                            card::tag(ui, &format!("{r} offered"), theme::muted()).on_hover_text(
                                "The reputation the contract offers, from its title. What you \
                                 earned is not in the game log.",
                            );
                        }
                        if c.bp {
                            card::tag(ui, "BP offered", theme::muted())
                                .on_hover_text("The contract title has a [BP] tag.");
                        }
                        if on_cargo {
                            card::tag(ui, "On the Cargo board", theme::muted())
                                .on_hover_text("Its cargo detail is on the Cargo tab.");
                        }
                        if cx.board.carried_over(c) {
                            card::needs_you(ui, "carried over").on_hover_text(
                                "From an earlier game launch: check your contract manager and \
                                 remove it if it is gone.",
                            );
                        } else if cx
                            .board
                            .quiet_minutes(c)
                            .is_some_and(|q| q >= QUIET_CARD_MINUTES)
                        {
                            card::needs_you(ui, "check in game")
                                .on_hover_text("No news for a while: check in game.");
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add_space(18.0);
                            let text = second_line(c);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&text).size(12.0).color(theme::muted()),
                                )
                                .truncate(),
                            );
                        });
                    },
                );
            }
            if open {
                ui.add_space(4.0);
                details(ui, c, cx, on_cargo);
            }
        });
    if toggle && !cx.open.remove(&c.mission_id) {
        cx.open.insert(c.mission_id.clone());
    }
    click
}

/// The colour of an objective's state word.
fn state_color(s: ObjState) -> egui::Color32 {
    match s {
        ObjState::Completed => theme::success(),
        ObjState::InProgress => theme::accent_ink(),
        _ => theme::muted(),
    }
}

fn objective_row(ui: &mut Ui, o: &Objective, offset: i32) {
    ui.horizontal(|ui| {
        card::tag(ui, o.state.label(), state_color(o.state));
        let text = o
            .text
            .clone()
            .unwrap_or_else(|| "Objective (text not in the log)".into());
        let when = clock(o.at.as_deref().or(o.seen.as_deref()), offset)
            .map_or_else(String::new, |t| format!(" \u{b7} {t}"));
        ui.add(
            egui::Label::new(
                RichText::new(format!("{text}{when}"))
                    .size(12.0)
                    .color(theme::ink()),
            )
            .wrap(),
        );
    });
}

/// Everything on an open card under its top lines.
fn details(ui: &mut Ui, c: &Contract, cx: &CardCx<'_>, on_cargo: bool) {
    if c.objectives.is_empty() {
        sub(ui, "No objectives in the log for this contract.");
    }
    for o in &c.objectives {
        ui.push_id(&o.id, |ui| objective_row(ui, o, cx.offset));
    }
    ui.add_space(2.0);
    if let Some(t) = clock(c.accepted.as_deref(), cx.offset) {
        sub(ui, format!("Accepted at {t}"));
    } else if let Some(t) = clock(c.first_seen.as_deref(), cx.offset) {
        sub(
            ui,
            format!("First seen at {t} (accept line not in the log)"),
        );
    }
    match c.outcome() {
        Some(o) => {
            let by = if c.set_by_hand() {
                "set by you"
            } else {
                "from game log"
            };
            let at = clock(c.ended_at.as_deref(), cx.offset)
                .map_or_else(String::new, |t| format!(" at {t}"));
            let took = c
                .minutes(None)
                .map_or_else(String::new, |m| format!(", took {}", minutes_text(m)));
            sub(ui, format!("{}, {by}{at}{took}", o.label()));
            if let Some(r) = c
                .end_reason
                .as_deref()
                .filter(|r| !r.eq_ignore_ascii_case("Mission Ended"))
            {
                sub(ui, format!("Reason in the log: {r}"));
            }
        }
        None => {
            if let Some(m) = c.minutes(cx.board.latest.as_deref()) {
                sub(ui, format!("Open for {} (log time)", minutes_text(m)));
            }
        }
    }
    let (family, inferred) = c.family();
    if inferred {
        sub(
            ui,
            format!("Type: {family} (read from the contract name, inferred)"),
        );
    } else {
        sub(ui, format!("Type: {family}"));
    }
    if let Some(client) = c.client() {
        sub(
            ui,
            format!("Client: {client} (from the generator name, inferred)"),
        );
    }
    let place: Vec<String> = c
        .difficulty()
        .into_iter()
        .chain(c.system().map(str::to_string))
        .collect();
    if !place.is_empty() {
        sub(
            ui,
            format!("{} (from the contract name, inferred)", place.join(", ")),
        );
    }
    if let Some(r) = &c.rep {
        sub(
            ui,
            format!("{r} offered (from the title; reputation earned is not in the log)"),
        );
    }
    if c.bp {
        sub(ui, "The title has a [BP] tag");
    }
    if on_cargo {
        card::tag(ui, "On the Cargo board", theme::muted());
        sub(ui, "Its cargo detail is on the Cargo tab.");
    }
    if cx.board.carried_over(c) {
        sub(ui, "Carried over from an earlier game launch");
    }
    sub(ui, "Payout is not in the game log.");
    if let Some(name) = &c.contract {
        ui.label(RichText::new(name).size(11.0).color(theme::muted()));
    }
}

/// The "Fix by hand" menu under `button`.
fn fix_menu(button: &egui::Response, c: &Contract) -> Option<Click> {
    egui::Popup::menu(button)
        .show(|ui| {
            let mut click = None;
            if c.outcome().is_none() {
                if ui.button("Mark done").clicked() {
                    click = Some(Click::Mark(c.mission_id.clone(), Some(Manual::Done)));
                }
                if ui.button("Mark abandoned").clicked() {
                    click = Some(Click::Mark(c.mission_id.clone(), Some(Manual::Abandoned)));
                }
            } else if c.set_by_hand() && ui.button("Reopen").clicked() {
                click = Some(Click::Mark(c.mission_id.clone(), None));
            }
            if ui.button("Remove").clicked() {
                click = Some(Click::Remove(c.mission_id.clone()));
            }
            sub(
                ui,
                "Undo takes a fix back. The log's own end line still wins.",
            );
            click
        })
        .and_then(|r| r.inner)
}

impl Screen for ContractsScreen {
    fn id(&self) -> &str {
        "game-contracts"
    }
    fn title(&self) -> &str {
        TITLE
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Local
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        self.refresh(ui, cx);
        ui.label(RichText::new(TITLE).size(20.0).color(theme::ink_strong()));
        sub(
            ui,
            "Every contract from this game launch's log: bounty, salvage, delivery, mining, \
             hauling and the rest, with its objectives and how it ended. Payout and reputation \
             earned are not in the log. Stays on this PC.",
        );
        ui.add_space(6.0);
        // After a clear the toolbar stays, for its Undo.
        if self.board.contracts.is_empty() && self.board.removed.is_empty() && self.undo.is_none() {
            empty_state(
                ui,
                "No contracts yet",
                "Accept any contract in game. It shows here as the game log records it, with its \
                 objectives and outcome. Payout is not in the game log, so it is not shown.",
                None,
            );
            return;
        }
        self.banner(ui, cx, self.h.health(Instant::now()));
        self.toolbar(ui, cx);
        if let Some(m) = &self.message {
            sub(ui, m.clone());
        }
        if let Some(e) = self.h.last_error() {
            ui.label(RichText::new(format!("Storage: {e}")).color(theme::warning()));
        }
        ui.add_space(4.0);
        self.chips(ui, cx);
        // The toolbar can change the board this frame.
        self.refresh(ui, cx);
        ui.add_space(8.0);
        let click = egui::ScrollArea::vertical()
            .id_salt("contracts-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| self.list(ui))
            .inner;
        if let Some(c) = click {
            self.apply(c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_and_minutes() {
        assert_eq!(
            clock(Some("2026-06-28T18:05:00.000Z"), 0).as_deref(),
            Some("18:05")
        );
        assert_eq!(
            clock(Some("2026-06-28T02:05:00.000Z"), -480).as_deref(),
            Some("18:05")
        );
        assert_eq!(clock(Some("bad"), 0), None);
        assert_eq!(minutes_text(24), "24 min");
        assert_eq!(minutes_text(65), "1 h 5 min");
    }
}
