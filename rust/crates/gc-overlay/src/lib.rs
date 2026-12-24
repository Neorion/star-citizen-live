//! The in-game overlay window: small, transparent and click-through.
//!
//! * [`viewport_builder`] returns the `egui::ViewportBuilder` for the window (transparent,
//!   undecorated, always on top, click-through, off the taskbar).
//! * [`OverlayModel`] is filled from [`gc_model::BusMessage`]s with [`OverlayModel::apply`]; its
//!   lists are small and bounded.
//! * [`ui`] draws it with the gc-ui-kit overlay theme. [`show`] also draws the interactive-mode
//!   controls and reports [`OverlayAction`]s.
//! * [`OverlayView`] picks what it shows: the player's stats (default), the primary group
//!   ([`group`], the Electron overlay's content) or both stacked. [`show_view`] draws any of
//!   them; the host fetches the group and hands in a [`GroupOverlay`].
//! * Interactive mode (for repositioning) turns pass-through off: send
//!   [`passthrough_command`] to the overlay viewport when the user toggles it.
//!
//! Exclusive-fullscreen games hide any overlay; only borderless windowed is supported (same as
//! the Electron overlay).

pub mod group;

use std::collections::VecDeque;

use egui::{vec2, Color32, CornerRadius, Frame, Margin, RichText, Stroke, Ui, ViewportBuilder};
use gc_model::{BusMessage, Counts, ParsedLine};
use gc_ui_kit::names::friendly_entity;
use gc_ui_kit::theme;
use serde::{Deserialize, Deserializer, Serialize};

pub use group::{GroupMember, GroupOverlay, GroupState, VoiceLine};

/// Port spec this crate implements, relative to `rust/`.
pub const SPEC: &str = "docs/port-specs/overlay-capture.md";

/// Default overlay size in logical pixels.
pub const DEFAULT_SIZE: [f32; 2] = [300.0, 420.0];
/// Most lines kept per list.
pub const MAX_LINES: usize = 6;
/// Longest name shown in a list line before it is cut with an ellipsis.
pub const MAX_NAME_CHARS: usize = 24;
/// A corpse line this soon after the player was killed is the same death.
const SAME_DEATH_SECS: u32 = 15;

/// What the overlay shows. Saved as `"stats"`, `"group"` or `"both"`;
/// anything else reads as [`OverlayView::Stats`], so an unknown value never
/// costs the player their other settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OverlayView {
    /// The player's own kills, deaths and missions (the first Rust overlay).
    #[default]
    Stats,
    /// The primary group's roster and voice line (the Electron overlay).
    Group,
    /// Both, stacked: counters, the group, then the lists.
    Both,
}

impl<'de> Deserialize<'de> for OverlayView {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match serde_json::Value::deserialize(d)?.as_str() {
            Some("group") => OverlayView::Group,
            Some("both") => OverlayView::Both,
            _ => OverlayView::Stats,
        })
    }
}

impl OverlayView {
    pub const ALL: [OverlayView; 3] = [OverlayView::Stats, OverlayView::Group, OverlayView::Both];

    /// Label for the settings choice.
    pub fn label(self) -> &'static str {
        match self {
            OverlayView::Stats => "My stats",
            OverlayView::Group => "Primary group",
            OverlayView::Both => "Both",
        }
    }
    /// Draws the player's stats (so stats changes need a redraw).
    pub fn shows_stats(self) -> bool {
        self != OverlayView::Group
    }
    /// Draws the primary group (so the host polls the sidecar).
    pub fn shows_group(self) -> bool {
        self != OverlayView::Stats
    }
}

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
    /// The signed-in player's handle (`player:login`, or set by the host
    /// with [`OverlayModel::set_player`]). A kill whose victim is this
    /// player is a death, as the JS feed labels it (`involves: 'death'`).
    pub player: Option<String>,
    /// The contract the player tracks in game, set by the host. Local to
    /// this PC: the group view never shows it.
    pub tracked: Option<TrackedContract>,
    /// Clock seconds of the last death by a kill (to fold the corpse line
    /// that follows it into the same death).
    last_killed_at: Option<u32>,
}

/// The contract the player tracks, as the game reports it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrackedContract {
    pub title: String,
    pub objective: Option<String>,
    pub done: u32,
    pub total: u32,
    /// When it times out, UTC milliseconds since 1970.
    pub ends_at_ms: Option<i64>,
}

impl TrackedContract {
    /// `2 of 5 done, 1 h 4 min left`; `None` when there is nothing to say.
    pub fn progress(&self, now_ms: i64) -> Option<String> {
        let mut out = Vec::new();
        if self.total > 0 {
            out.push(format!("{} of {} done", self.done, self.total));
        }
        if let Some(end) = self.ends_at_ms {
            // Rounded up, so "1 min left" is the last minute.
            let min = (end - now_ms + 59_999).div_euclid(60_000);
            out.push(match min {
                i64::MIN..=0 => "time is up".to_string(),
                1..=59 => format!("{min} min left"),
                _ => format!("{} h {} min left", min / 60, min % 60),
            });
        }
        (!out.is_empty()).then(|| out.join(", "))
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn tracked_box(ui: &mut Ui, t: &TrackedContract) {
    ui.label(
        RichText::new("Tracked contract")
            .small()
            .color(theme::accent_ink()),
    );
    let line = |ui: &mut Ui, text: RichText| {
        ui.add(egui::Label::new(text.small()).truncate());
    };
    if !t.title.is_empty() {
        line(
            ui,
            RichText::new(&t.title).strong().color(theme::overlay_ink()),
        );
    }
    if let Some(o) = &t.objective {
        line(ui, RichText::new(o).color(theme::overlay_ink()));
    }
    if let Some(p) = t.progress(now_ms()) {
        line(ui, RichText::new(p).color(theme::overlay_muted()));
    }
    if t.ends_at_ms.is_some() {
        // The countdown shows minutes.
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(20));
    }
    ui.add_space(6.0);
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

/// Seconds into the day of a raw log stamp.
fn clock_secs(ts: Option<&str>) -> Option<u32> {
    let t = short_time(ts);
    let mut it = t.split(':').map(|x| x.parse::<u32>().ok());
    Some(it.next()?? * 3600 + it.next()?? * 60 + it.next()??)
}

/// A friendly, length-capped name for a list line: instance ids dropped
/// (`gc_ui_kit::names`), then cut at [`MAX_NAME_CHARS`] with an ellipsis.
pub fn short_name(raw: &str) -> String {
    let n = friendly_entity(raw);
    if n.chars().count() <= MAX_NAME_CHARS {
        return n;
    }
    let mut out: String = n.chars().take(MAX_NAME_CHARS - 1).collect();
    out.truncate(out.trim_end().len());
    out.push('\u{2026}');
    out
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

    /// Set the player's handle when the host knows it (the log's login line
    /// may have been read before the overlay started). Empty clears it.
    pub fn set_player(&mut self, handle: Option<&str>) {
        self.player = handle.filter(|h| !h.is_empty()).map(str::to_string);
    }

    fn apply_line(&mut self, l: &ParsedLine) {
        let ts = l.timestamp.as_deref();
        match l.kind.as_str() {
            "player:login" => self.set_player(l.str_field("handle")),
            "kill" => {
                let killer = l.str_field("killer").unwrap_or("?");
                let victim = l.str_field("victim").unwrap_or("?");
                if self.player.as_deref() == Some(victim) {
                    // The player was killed: a death, not a kill.
                    self.last_killed_at = clock_secs(ts);
                    push(
                        &mut self.deaths,
                        with_time(ts, format!("Killed by {}", short_name(killer))),
                    );
                } else {
                    self.live_kills += 1;
                    push(
                        &mut self.kills,
                        with_time(
                            ts,
                            format!("{} > {}", short_name(killer), short_name(victim)),
                        ),
                    );
                }
            }
            "player:death" => {
                // The corpse line right after a kill is that same death.
                let same = match (self.last_killed_at, clock_secs(ts)) {
                    (Some(a), Some(b)) => b >= a && b - a <= SAME_DEATH_SECS,
                    _ => false,
                };
                if !same {
                    push(&mut self.deaths, with_time(ts, "Died".to_string()));
                }
            }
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

/// Draws the stats view; with `interactive` it also draws Done/Close buttons and a drag handle.
pub fn show(root: &mut Ui, model: &OverlayModel, interactive: bool) -> Vec<OverlayAction> {
    show_view(
        root,
        model,
        &GroupOverlay::default(),
        OverlayView::Stats,
        interactive,
    )
}

/// Draws the chosen view. `group` is used by the group and both views.
pub fn show_view(
    root: &mut Ui,
    model: &OverlayModel,
    group: &GroupOverlay,
    view: OverlayView,
    interactive: bool,
) -> Vec<OverlayAction> {
    let ctx = root.ctx().clone();
    let mut actions = Vec::new();
    let frame = Frame::new()
        .fill(theme::overlay_bg())
        .stroke(Stroke::new(1.0, theme::overlay_line()))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(10));
    let title = match view {
        OverlayView::Group => group.title(),
        _ => "GoonCitizen".to_string(),
    };
    egui::CentralPanel::default()
        .frame(Frame::new())
        .show(root, |ui| {
            frame.show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                ui.horizontal(|ui| {
                    // Leave room for the buttons so a long title is cut, not pushed out.
                    let reserve = if interactive { 110.0 } else { 0.0 };
                    let w = (ui.available_width() - reserve).max(40.0);
                    let h = ui.spacing().interact_size.y;
                    ui.allocate_ui_with_layout(
                        vec2(w, h),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(title).strong().color(theme::overlay_ink()),
                                )
                                .truncate(),
                            );
                        },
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
                            .color(theme::overlay_muted()),
                    );
                    if r.contains_pointer() && ui.input(|i| i.pointer.primary_pressed()) {
                        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }
                }
                ui.add_space(4.0);
                if view == OverlayView::Group {
                    group_body(ui, group, false);
                    return;
                }
                ui.horizontal_wrapped(|ui| {
                    stat(ui, model.live_kills, "kills");
                    stat(ui, model.counts.deaths, "deaths");
                    stat(ui, model.counts.missions, "missions");
                    stat(ui, model.counts.sessions, "sessions");
                });
                ui.add_space(6.0);
                if let Some(t) = &model.tracked {
                    tracked_box(ui, t);
                }
                // Lists scroll above a footer that always stays in view.
                let footer_h = ui.text_style_height(&egui::TextStyle::Small) + 6.0;
                egui::ScrollArea::vertical()
                    .max_height((ui.available_height() - footer_h).max(40.0))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        if view == OverlayView::Both {
                            group_body(ui, group, true);
                            ui.add_space(4.0);
                        }
                        section(ui, "Kills", &model.kills, theme::friendly());
                        section(ui, "Deaths", &model.deaths, theme::hostile());
                        section(ui, "Missions", &model.missions, theme::accent_ink());
                    });
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    let color = if model.log_open {
                        theme::success()
                    } else {
                        theme::warning()
                    };
                    ui.label(RichText::new(model.status_line()).small().color(color));
                });
            });
        });
    actions
}

/// The group block: (in the stacked view) its title, then the online
/// count, the voice line, a note, and the member rows.
fn group_body(ui: &mut Ui, group: &GroupOverlay, with_title: bool) {
    if with_title {
        ui.add(
            egui::Label::new(
                RichText::new(group.title())
                    .small()
                    .strong()
                    .color(theme::accent_ink()),
            )
            .truncate(),
        );
    }
    if let Some(meta) = group.online_meta() {
        ui.label(RichText::new(meta).small().color(theme::overlay_muted()));
    }
    voice_box(ui, &group.voice);
    ui.add_space(4.0);
    match &group.state {
        GroupState::Message(text) => {
            ui.label(RichText::new(text).small().color(theme::overlay_muted()));
        }
        GroupState::NoGroup => {
            ui.label(
                RichText::new("Pick one in the Groups tab: Make primary group.")
                    .small()
                    .color(theme::overlay_muted()),
            );
        }
        GroupState::Group { members, note, .. } => {
            if let Some(n) = note {
                ui.label(RichText::new(n).small().color(theme::warning()));
            }
            if members.is_empty() && note.is_none() {
                ui.label(
                    RichText::new("No members yet.")
                        .small()
                        .color(theme::overlay_muted()),
                );
            }
            let body = |ui: &mut Ui| {
                for m in members.iter().take(group::MAX_MEMBERS) {
                    member_row(ui, m);
                }
                if members.len() > group::MAX_MEMBERS {
                    ui.label(
                        RichText::new(format!("+{} more", members.len() - group::MAX_MEMBERS))
                            .small()
                            .color(theme::overlay_muted()),
                    );
                }
            };
            if with_title {
                // Already inside the stacked view's scroll area.
                body(ui);
            } else {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .show(ui, body);
            }
        }
    }
}

fn voice_box(ui: &mut Ui, v: &VoiceLine) {
    let (fill, stroke, ink) = if v.joined {
        (
            theme::fade(theme::success(), 0.10),
            theme::fade(theme::success(), 0.28),
            theme::overlay_ink(),
        )
    } else {
        (
            Color32::from_white_alpha(8),
            theme::overlay_line(),
            theme::overlay_muted(),
        )
    };
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, stroke))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut t = RichText::new(&v.title).small().color(ink);
            if v.joined {
                t = t.strong();
            }
            ui.add(egui::Label::new(t).truncate());
            if let Some(d) = &v.detail {
                ui.add(
                    egui::Label::new(RichText::new(d).small().color(theme::overlay_muted()))
                        .truncate(),
                );
            }
        });
}

/// One member: a dot (green when online), the name, ship and location.
fn member_row(ui: &mut Ui, m: &GroupMember) {
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(8.0, 14.0), egui::Sense::hover());
        let color = if m.online {
            theme::success()
        } else {
            theme::overlay_muted()
        };
        ui.painter()
            .circle_filled(egui::pos2(rect.center().x, rect.top() + 7.0), 4.0, color);
        ui.vertical(|ui| {
            ui.add(
                egui::Label::new(RichText::new(&m.name).strong().color(theme::overlay_ink()))
                    .truncate(),
            );
            ui.add(
                egui::Label::new(RichText::new(&m.ship).small().color(theme::overlay_muted()))
                    .truncate(),
            );
            if let Some(l) = &m.location {
                ui.add(
                    egui::Label::new(RichText::new(l).small().color(theme::overlay_muted()))
                        .truncate(),
                );
            }
        });
    });
    ui.add_space(2.0);
}

fn stat(ui: &mut egui::Ui, value: u64, label: &str) {
    ui.vertical(|ui| {
        ui.label(
            RichText::new(value.to_string())
                .size(18.0)
                .color(theme::overlay_ink()),
        );
        ui.label(RichText::new(label).small().color(theme::overlay_muted()));
    });
    ui.add_space(6.0);
}

fn section(ui: &mut egui::Ui, title: &str, lines: &VecDeque<String>, accent: Color32) {
    ui.label(RichText::new(title).small().color(accent));
    if lines.is_empty() {
        ui.label(
            RichText::new("none yet")
                .small()
                .color(theme::overlay_muted()),
        );
    }
    for l in lines {
        ui.add(egui::Label::new(RichText::new(l).small().color(theme::overlay_ink())).truncate());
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
    fn view_serde_round_trip_and_unknown_values() {
        for v in OverlayView::ALL {
            let text = serde_json::to_string(&v).unwrap();
            assert_eq!(serde_json::from_str::<OverlayView>(&text).unwrap(), v);
        }
        assert_eq!(
            serde_json::to_string(&OverlayView::Group).unwrap(),
            r#""group""#
        );
        // Unknown or odd values read as the default, never an error.
        for odd in [r#""map""#, "3", "null", "{}"] {
            assert_eq!(
                serde_json::from_str::<OverlayView>(odd).unwrap(),
                OverlayView::Stats,
                "{odd}"
            );
        }
        assert!(OverlayView::Group.shows_group() && !OverlayView::Group.shows_stats());
        assert!(OverlayView::Both.shows_group() && OverlayView::Both.shows_stats());
        assert!(!OverlayView::Stats.shows_group());
    }

    fn group_harness(
        group: GroupOverlay,
        view: OverlayView,
    ) -> Harness<'static, (OverlayModel, GroupOverlay)> {
        let mut first = true;
        let mut h = Harness::builder()
            .with_size(vec2(300.0, 420.0))
            .build_ui_state(
                move |u, (m, g): &mut (OverlayModel, GroupOverlay)| {
                    if first {
                        theme::apply_overlay(u.ctx());
                        first = false;
                        return;
                    }
                    show_view(u, m, g, view, false);
                },
                (OverlayModel::default(), group),
            );
        h.run_steps(3);
        h
    }

    fn sample_group(n: usize) -> GroupOverlay {
        let members: Vec<Value> = (0..n)
            .map(|i| {
                json!({"pubkey": format!("02{i:02}aaaaaaaaaaaa"),
                       "nickname": if i == 0 { "TestPilot".to_string() } else { format!("TestPilotTwo{i}") },
                       "online": i % 2 == 0,
                       "ship": {"name": "Cutlass Black", "type": "Fighter"},
                       "location": {"name": "Port Olisar"}})
            })
            .collect();
        GroupOverlay::from_payload(&json!({"data": {"groupId": "g1", "name": "Demo Wing",
            "members": members, "voice": {"joined": false}}}))
    }

    #[test]
    fn group_view_shows_the_roster() {
        let h = group_harness(sample_group(3), OverlayView::Group);
        h.get_by_label("Demo Wing");
        h.get_by_label("2/3 online");
        h.get_by_label("Voice \u{b7} not joined");
        h.get_by_label("TestPilot");
        h.get_by_label("TestPilotTwo1");
        assert_eq!(
            h.query_all_by_label("Cutlass Black \u{b7} Fighter").count(),
            2
        );
        h.get_by_label("offline");
        assert_eq!(h.query_all_by_label("Port Olisar").count(), 2);
        // The stats lists are not part of the group view.
        assert!(h.query_by_label("Kills").is_none());
        // Online rows come first.
        let on = h.get_by_label("TestPilot").rect();
        let off = h.get_by_label("TestPilotTwo1").rect();
        assert!(on.top() < off.top());
    }

    #[test]
    fn group_view_without_a_group_gives_the_hint() {
        let g = GroupOverlay::from_payload(&json!({"groupId": null, "members": []}));
        let h = group_harness(g, OverlayView::Group);
        h.get_by_label("No primary group");
        h.get_by_label_contains("Groups tab");
        h.get_by_label("Voice \u{b7} not joined");
    }

    #[test]
    fn group_view_plain_message_when_sidecar_is_off() {
        let msg = "The group view needs the Fabric sidecar, which is not running.";
        let h = group_harness(GroupOverlay::message(msg), OverlayView::Group);
        h.get_by_label(msg);
        h.get_by_label("Primary group");
    }

    #[test]
    fn group_view_long_names_and_many_members_stay_inside() {
        let mut g = sample_group(MAX_NAME_CHARS + 30);
        if let GroupState::Group { members, .. } = &mut g.state {
            members[0].name = short_name("AVeryLongPlayerHandleThatGoesOnAndOn");
        }
        let h = group_harness(g, OverlayView::Group);
        let long = h.get_by_label_contains("AVeryLong").rect();
        assert!(long.right() <= 300.0, "{long:?}");
        h.get_by_label_contains("more");
    }

    #[test]
    fn both_view_stacks_stats_and_group_with_footer_in_view() {
        let h = group_harness(sample_group(8), OverlayView::Both);
        h.get_by_label("GoonCitizen");
        h.get_by_label("kills");
        h.get_by_label("Demo Wing");
        h.get_by_label("Voice \u{b7} not joined");
        h.get_by_label("TestPilot");
        let footer = h.get_by_label("Log not found").rect();
        assert!(footer.bottom() <= 420.0, "footer at {footer:?}");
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

    #[test]
    fn kills_of_the_player_are_deaths() {
        let mut m = OverlayModel::default();
        m.apply(&BusMessage::LiveEvent(line(
            "player:login",
            "2026-01-02T03:00:00.000Z",
            json!({"handle": "TestPilot"}),
        )));
        m.apply(&kill("Outlaw-Joe", "TestPilot"));
        m.apply(&kill(
            "TestPilot",
            "PU_Human-NineTails-Gunner-Male-Light_01_5616254923321",
        ));
        assert_eq!(m.live_kills, 1);
        assert_eq!(m.deaths.len(), 1);
        assert_eq!(m.deaths[0], "03:04:05  Killed by Outlaw-Joe");
        assert_eq!(m.kills[0], "03:04:05  TestPilot > Nine Tails Gunner (NPC)");
        // The corpse line seconds later is the same death.
        m.apply(&BusMessage::LiveEvent(line(
            "player:death",
            "2026-01-02T03:04:09.000Z",
            json!({}),
        )));
        assert_eq!(m.deaths.len(), 1);
        // A corpse line on its own is a death.
        m.apply(&BusMessage::LiveEvent(line(
            "player:death",
            "2026-01-02T04:00:00.000Z",
            json!({}),
        )));
        assert_eq!(m.deaths.len(), 2);
        // Without a known player, a kill stays a kill.
        let mut n = OverlayModel::default();
        n.apply(&kill("Outlaw-Joe", "TestPilot"));
        assert_eq!((n.kills.len(), n.deaths.len()), (1, 0));
        n.set_player(Some("TestPilot"));
        n.apply(&kill("Outlaw-Joe", "TestPilot"));
        assert_eq!(n.deaths.len(), 1);
    }

    #[test]
    fn short_names_are_capped() {
        assert_eq!(short_name("Outlaw-Joe"), "Outlaw-Joe");
        assert_eq!(
            short_name("BEHR_LaserCannon_S5_9796670561043"),
            "Laser Cannon S5"
        );
        assert!(short_name("AVeryLongPlayerHandleThatGoesOnAndOn").ends_with('\u{2026}'));
        assert_eq!(
            short_name("AVeryLongPlayerHandleThatGoesOnAndOn")
                .chars()
                .count(),
            MAX_NAME_CHARS
        );
    }

    #[test]
    fn full_lists_keep_the_footer_in_view() {
        let mut h = harness();
        for i in 0..MAX_LINES {
            h.state_mut().apply(&kill("Alpha", &format!("Bravo{i}")));
            h.state_mut().apply(&BusMessage::LiveEvent(line(
                "player:death",
                &format!("2026-01-02T0{i}:00:00.000Z"),
                json!({}),
            )));
            h.state_mut().apply(&BusMessage::LiveEvent(line(
                "mission:end",
                "2026-01-02T03:04:05.000Z",
                json!({"completionType": "Fail", "missionId": format!("m{i}")}),
            )));
        }
        h.run_steps(3);
        let footer = h.get_by_label("Log not found").rect();
        assert!(footer.bottom() <= 420.0, "footer at {footer:?}");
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

    #[test]
    fn the_tracked_contract_shows_with_the_stats_only() {
        let t = TrackedContract {
            title: "Placeholder haul".into(),
            objective: Some("Deliver to Placeholder Port".into()),
            done: 2,
            total: 5,
            ends_at_ms: Some(3_600_000 + 4 * 60_000),
        };
        assert_eq!(t.progress(0).unwrap(), "2 of 5 done, 1 h 4 min left");
        assert_eq!(
            t.progress(3_600_000 + 3 * 60_000 + 1).unwrap(),
            "2 of 5 done, 1 min left"
        );
        assert!(t.progress(9_000_000).unwrap().ends_with("time is up"));
        assert_eq!(TrackedContract::default().progress(0), None);
        for (view, shown) in [
            (OverlayView::Stats, true),
            (OverlayView::Both, true),
            (OverlayView::Group, false),
        ] {
            let model = OverlayModel {
                tracked: Some(TrackedContract {
                    ends_at_ms: None,
                    ..t.clone()
                }),
                ..Default::default()
            };
            let mut first = true;
            let mut h = Harness::builder()
                .with_size(vec2(300.0, 420.0))
                .build_ui(move |u| {
                    if first {
                        theme::apply_overlay(u.ctx());
                        first = false;
                        return;
                    }
                    show_view(u, &model, &GroupOverlay::default(), view, false);
                });
            h.run_steps(3);
            assert_eq!(
                h.query_by_label("Placeholder haul").is_some(),
                shown,
                "{view:?}"
            );
            assert_eq!(h.query_by_label("2 of 5 done").is_some(), shown);
        }
    }
}
