//! The in-game overlay window: small, transparent and click-through.
//!
//! * [`viewport_builder`] returns the `egui::ViewportBuilder` for the window (transparent,
//!   undecorated, always on top, click-through, off the taskbar).
//! * [`OverlayModel`] is filled from [`gc_model::BusMessage`]s with [`OverlayModel::apply`]; its
//!   lists are small and bounded.
//! * [`ui`] draws it with the gc-ui-kit overlay theme. [`show`] also draws the interactive-mode
//!   controls and reports [`OverlayAction`]s.
//! * Interactive mode (for repositioning) turns pass-through off: send
//!   [`passthrough_command`] to the overlay viewport when the user toggles it.
//!
//! Exclusive-fullscreen games hide any overlay; only borderless windowed is supported (same as
//! the Electron overlay).

use std::collections::VecDeque;

use egui::{vec2, Color32, CornerRadius, Frame, Margin, RichText, Stroke, Ui, ViewportBuilder};
use gc_model::{BusMessage, Counts, ParsedLine};
use gc_ui_kit::theme;
use serde::{Deserialize, Serialize};

/// Port spec this crate implements, relative to `rust/`.
pub const SPEC: &str = "docs/port-specs/overlay-capture.md";

/// Default overlay size in logical pixels.
pub const DEFAULT_SIZE: [f32; 2] = [300.0, 420.0];
/// Most lines kept per list.
pub const MAX_LINES: usize = 6;

/// Where the overlay window sits; persist it as JSON between runs.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OverlayPlacement {
    /// Top-left in logical screen pixels; `None` lets the OS choose.
    pub pos: Option<[f32; 2]>,
    pub size: [f32; 2],
}

impl Default for OverlayPlacement {
    fn default() -> Self {
        Self {
            pos: None,
            size: DEFAULT_SIZE,
        }
    }
}

impl OverlayPlacement {
    /// Top-right of a work area, `margin` logical pixels in (the JS used 16).
    pub fn top_right(work_pos: [f32; 2], work_size: [f32; 2], margin: f32) -> Self {
        let size = DEFAULT_SIZE;
        let x = (work_pos[0] + work_size[0] - size[0] - margin).max(work_pos[0]);
        Self {
            pos: Some([x, work_pos[1] + margin]),
            size,
        }
    }

    /// Reads placement from JSON; falls back to the default for anything unusable
    /// (bad JSON, non-finite numbers, a size under 120 px).
    pub fn from_json(text: &str) -> Self {
        let ok = |v: [f32; 2]| v.iter().all(|n| n.is_finite());
        match serde_json::from_str::<Self>(text) {
            Ok(p)
                if ok(p.size)
                    && p.size[0] >= 120.0
                    && p.size[1] >= 120.0
                    && p.pos.is_none_or(ok) =>
            {
                p
            }
            _ => Self::default(),
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// The overlay's viewport: transparent, undecorated, always on top, mouse pass-through, not in
/// the taskbar, not resizable, never takes focus.
pub fn viewport_builder(placement: &OverlayPlacement) -> ViewportBuilder {
    let mut b = ViewportBuilder::default()
        .with_title("GoonCitizen overlay")
        .with_app_id("gooncitizen-overlay")
        .with_transparent(true)
        .with_decorations(false)
        .with_has_shadow(false)
        .with_always_on_top()
        .with_mouse_passthrough(true)
        .with_taskbar(false)
        .with_resizable(false)
        .with_active(false)
        .with_inner_size(placement.size);
    if let Some(p) = placement.pos {
        b = b.with_position(p);
    }
    b
}

/// The command to send to the overlay viewport when interactive mode changes.
pub fn passthrough_command(interactive: bool) -> egui::ViewportCommand {
    egui::ViewportCommand::MousePassthrough(!interactive)
}

/// What the overlay shows. Fill it with [`OverlayModel::apply`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OverlayModel {
    pub counts: Counts,
    /// Kills seen live since the app started.
    pub live_kills: u64,
    pub kills: VecDeque<String>,
    pub deaths: VecDeque<String>,
    pub missions: VecDeque<String>,
    pub log_open: bool,
    pub log_path: Option<String>,
    pub sidecar_running: bool,
    /// Archive sync progress while it runs.
    pub archive: Option<(u32, u32)>,
    /// Raw timestamp of the latest `session:start`.
    pub session_started: Option<String>,
}

fn push(list: &mut VecDeque<String>, line: String) {
    list.push_front(line);
    list.truncate(MAX_LINES);
}

fn short_time(ts: Option<&str>) -> String {
    // Raw log stamps look like `2026-01-02T03:04:05.000Z`; keep the clock part.
    ts.and_then(|t| t.split('T').nth(1))
        .map(|t| t.chars().take(8).collect())
        .unwrap_or_default()
}

fn with_time(ts: Option<&str>, text: String) -> String {
    let t = short_time(ts);
    if t.is_empty() {
        text
    } else {
        format!("{t}  {text}")
    }
}

impl OverlayModel {
    pub fn apply(&mut self, msg: &BusMessage) {
        match msg {
            BusMessage::LiveEvent(line) => self.apply_line(line),
            BusMessage::ArchiveProgress { done, total } => {
                self.archive = (done < total).then_some((*done, *total));
            }
            BusMessage::HistoryUpdated(c) => self.counts = c.clone(),
            BusMessage::LogStatus { path, open } => {
                self.log_open = *open;
                self.log_path = path.clone();
            }
            BusMessage::SidecarStatus { running, .. } => self.sidecar_running = *running,
        }
    }

    fn apply_line(&mut self, l: &ParsedLine) {
        let ts = l.timestamp.as_deref();
        match l.kind.as_str() {
            "kill" => {
                self.live_kills += 1;
                let killer = l.str_field("killer").unwrap_or("?");
                let victim = l.str_field("victim").unwrap_or("?");
                push(
                    &mut self.kills,
                    with_time(ts, format!("{killer} > {victim}")),
                );
            }
            "player:death" => push(&mut self.deaths, with_time(ts, "Death".to_string())),
            "mission:end" => {
                let outcome = l.str_field("completionType").unwrap_or("?");
                let id: String = l
                    .str_field("missionId")
                    .unwrap_or("")
                    .chars()
                    .take(8)
                    .collect();
                push(
                    &mut self.missions,
                    with_time(ts, format!("{outcome} {id}").trim().to_string()),
                );
            }
            "session:start" => self.session_started = l.timestamp.clone(),
            _ => {}
        }
    }

    /// One-line session status for the footer.
    pub fn status_line(&self) -> String {
        if let Some((d, t)) = self.archive {
            return format!("Syncing history {d}/{t}");
        }
        let log = if self.log_open {
            "Log live"
        } else {
            "Log not found"
        };
        match (&self.session_started, self.sidecar_running) {
            (Some(s), true) => format!("{log} - session {} - sidecar on", short_time(Some(s))),
            (Some(s), false) => format!("{log} - session {}", short_time(Some(s))),
            (None, true) => format!("{log} - sidecar on"),
            (None, false) => log.to_string(),
        }
    }
}

/// Something the user asked for in interactive mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayAction {
    /// Leave interactive mode (restore pass-through).
    Done,
    /// Hide the overlay.
    Close,
}

/// Draws the overlay (pass-through mode) into the root `Ui` (eframe 0.36 `App::ui`). Install the theme once with
/// `gc_ui_kit::theme::apply_overlay(ctx)` first.
pub fn ui(root: &mut Ui, model: &OverlayModel) {
    show(root, model, false);
}

/// Draws the overlay; with `interactive` it also draws Done/Close buttons and a drag handle.
pub fn show(root: &mut Ui, model: &OverlayModel, interactive: bool) -> Vec<OverlayAction> {
    let ctx = root.ctx().clone();
    let mut actions = Vec::new();
    let frame = Frame::new()
        .fill(theme::OVERLAY_BG)
        .stroke(Stroke::new(1.0, theme::OVERLAY_LINE))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(10));
    egui::CentralPanel::default()
        .frame(Frame::new())
        .show(root, |ui| {
            frame.show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("GoonCitizen")
                            .strong()
                            .color(theme::OVERLAY_INK),
                    );
                    if interactive {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Close").clicked() {
                                actions.push(OverlayAction::Close);
                            }
                            if ui.small_button("Done").clicked() {
                                actions.push(OverlayAction::Done);
                            }
                        });
                    }
                });
                if interactive {
                    let r = ui.label(
                        RichText::new("Drag to move")
                            .small()
                            .color(theme::OVERLAY_MUTED),
                    );
                    if r.contains_pointer() && ui.input(|i| i.pointer.primary_pressed()) {
                        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }
                }
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    stat(ui, model.live_kills, "kills");
                    stat(ui, model.counts.deaths, "deaths");
                    stat(ui, model.counts.missions, "missions");
                    stat(ui, model.counts.sessions, "sessions");
                });
                ui.add_space(6.0);
                section(ui, "Kills", &model.kills, theme::FRIENDLY);
                section(ui, "Deaths", &model.deaths, theme::HOSTILE);
                section(ui, "Missions", &model.missions, theme::ACCENT_INK);
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    let color = if model.log_open {
                        theme::SUCCESS
                    } else {
                        theme::WARNING
                    };
                    ui.label(RichText::new(model.status_line()).small().color(color));
                });
            });
        });
    actions
}

fn stat(ui: &mut egui::Ui, value: u64, label: &str) {
    ui.vertical(|ui| {
        ui.label(
            RichText::new(value.to_string())
                .size(18.0)
                .color(theme::OVERLAY_INK),
        );
        ui.label(RichText::new(label).small().color(theme::OVERLAY_MUTED));
    });
    ui.add_space(6.0);
}

fn section(ui: &mut egui::Ui, title: &str, lines: &VecDeque<String>, accent: Color32) {
    ui.label(RichText::new(title).small().color(accent));
    if lines.is_empty() {
        ui.label(
            RichText::new("none yet")
                .small()
                .color(theme::OVERLAY_MUTED),
        );
    }
    for l in lines {
        ui.add(egui::Label::new(RichText::new(l).small().color(theme::OVERLAY_INK)).truncate());
    }
    ui.add_space(4.0);
}

/// A size hint for hosts that want to fit the window to the content.
pub fn min_size() -> egui::Vec2 {
    vec2(200.0, 200.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::WindowLevel;
    use egui_kittest::kittest::Queryable;
    use egui_kittest::Harness;
    use serde_json::{json, Map, Value};

    fn line(kind: &str, ts: &str, fields: Value) -> ParsedLine {
        let map = match fields {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        ParsedLine {
            line: None,
            kind: kind.into(),
            channel: None,
            tag: None,
            timestamp: Some(ts.into()),
            raw: String::new(),
            rest: String::new(),
            verified: true,
            fields: map,
        }
    }

    fn kill(killer: &str, victim: &str) -> BusMessage {
        BusMessage::LiveEvent(line(
            "kill",
            "2026-01-02T03:04:05.000Z",
            json!({"killer": killer, "victim": victim}),
        ))
    }

    #[test]
    fn builder_flags() {
        let b = viewport_builder(&OverlayPlacement {
            pos: Some([10.0, 20.0]),
            size: [300.0, 420.0],
        });
        assert_eq!(b.transparent, Some(true));
        assert_eq!(b.decorations, Some(false));
        assert_eq!(b.window_level, Some(WindowLevel::AlwaysOnTop));
        assert_eq!(b.mouse_passthrough, Some(true));
        assert_eq!(b.taskbar, Some(false));
        assert_eq!(b.resizable, Some(false));
        assert_eq!(b.active, Some(false));
        assert_eq!(b.inner_size, Some(vec2(300.0, 420.0)));
        assert_eq!(b.position, Some(egui::pos2(10.0, 20.0)));
        assert_eq!(
            viewport_builder(&OverlayPlacement::default()).position,
            None
        );
        assert_eq!(
            passthrough_command(true),
            egui::ViewportCommand::MousePassthrough(false)
        );
    }

    #[test]
    fn placement_roundtrip_and_bad_input() {
        let p = OverlayPlacement::top_right([0.0, 0.0], [1920.0, 1080.0], 16.0);
        assert_eq!(p.pos, Some([1604.0, 16.0]));
        assert_eq!(OverlayPlacement::from_json(&p.to_json()), p);
        assert_eq!(
            OverlayPlacement::from_json("nope"),
            OverlayPlacement::default()
        );
        assert_eq!(
            OverlayPlacement::from_json(r#"{"pos":null,"size":[1,1]}"#),
            OverlayPlacement::default()
        );
    }

    #[test]
    fn model_is_bounded_and_fills() {
        let mut m = OverlayModel::default();
        for i in 0..20 {
            m.apply(&kill("A", &format!("V{i}")));
        }
        assert_eq!(m.kills.len(), MAX_LINES);
        assert_eq!(m.live_kills, 20);
        assert!(m.kills[0].ends_with("V19"));
        assert!(m.kills[0].starts_with("03:04:05"));
        m.apply(&BusMessage::HistoryUpdated(Counts {
            deaths: 3,
            missions: 4,
            ..Counts::default()
        }));
        m.apply(&BusMessage::LogStatus {
            path: None,
            open: true,
        });
        m.apply(&BusMessage::ArchiveProgress { done: 1, total: 4 });
        assert_eq!(m.status_line(), "Syncing history 1/4");
        m.apply(&BusMessage::ArchiveProgress { done: 4, total: 4 });
        assert_eq!(m.status_line(), "Log live");
    }

    fn harness() -> Harness<'static, OverlayModel> {
        let mut first = true;
        let mut h = Harness::builder()
            .with_size(vec2(300.0, 420.0))
            .build_ui_state(
                move |u, m: &mut OverlayModel| {
                    if first {
                        theme::apply_overlay(u.ctx());
                        first = false;
                        return;
                    }
                    ui(u, m);
                },
                OverlayModel::default(),
            );
        h.run_steps(2);
        h
    }

    #[test]
    fn renders_and_updates_on_messages() {
        let mut h = harness();
        h.get_by_label("Kills");
        h.get_by_label("Log not found");
        h.state_mut().apply(&kill("Alpha", "Bravo"));
        h.state_mut().apply(&BusMessage::HistoryUpdated(Counts {
            deaths: 7,
            missions: 12,
            ..Counts::default()
        }));
        h.state_mut().apply(&BusMessage::LogStatus {
            path: None,
            open: true,
        });
        h.run_steps(2);
        h.get_by_label("03:04:05  Alpha > Bravo");
        h.get_by_label("7");
        h.get_by_label("12");
        h.get_by_label("Log live");
    }

    #[test]
    fn interactive_controls_report_actions() {
        let mut h = Harness::builder()
            .with_size(vec2(300.0, 420.0))
            .build_ui_state(
                |u, acts: &mut Vec<OverlayAction>| {
                    acts.extend(show(u, &OverlayModel::default(), true));
                },
                Vec::new(),
            );
        h.run_steps(2);
        h.get_by_label("Done").click();
        h.run_steps(2);
        assert_eq!(h.state().as_slice(), &[OverlayAction::Done]);
    }
}
