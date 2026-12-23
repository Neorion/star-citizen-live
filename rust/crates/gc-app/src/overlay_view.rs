//! The in-game overlay as a second, deferred egui viewport.
//!
//! Deferred on purpose: it repaints on its own when the bus thread changes
//! its model, without waking the main window (which is often minimized while
//! playing), and the main window's frames do not redraw it.
//!
//! The "Primary group" view fetches
//! [`GROUP_PATH`] from the sidecar with a [`Poller`] ticked from the
//! overlay's own frames, over the overlay's own [`Remote`] whose answers
//! wake only the overlay. It reaches the sidecar the way every Rust screen
//! does (gc-bridge, per-launch token), never through the local web port.
//! Nothing is fetched while the overlay is hidden, the group view is not
//! selected, or the group cannot be shown ([`GroupGate`]).

use gc_model::BusMessage;
use gc_overlay::{GroupOverlay, OverlayAction, OverlayModel, OverlayPlacement, OverlayView};
use gc_screen::{Poller, Remote};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The sidecar route the Electron overlay polls (`assets/overlay.html`).
pub const GROUP_PATH: &str = "/services/star-citizen/overlay/primary-group";
/// How often the group view refreshes (the Electron overlay: 2.5 s; never
/// under the 2 s floor of every other poller).
pub const GROUP_EVERY: Duration = Duration::from_millis(2500);

/// Viewport id of the overlay window.
pub fn overlay_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("gc-overlay")
}

/// Whether the group can be fetched now, decided by the shell from its
/// gates; anything but `Ready` shows one plain line instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GroupGate {
    /// No sidecar (switched off, no Node, or stopped).
    #[default]
    SidecarOff,
    /// Starting, or missing health checks.
    SidecarStarting,
    /// Offline Mode hides groups.
    OfflineMode,
    /// No identity unlocked.
    NoIdentity,
    Ready,
}

impl GroupGate {
    /// The line shown instead of the roster, `None` when ready.
    pub fn message(self) -> Option<&'static str> {
        match self {
            GroupGate::SidecarOff => {
                Some("The group view needs the Fabric sidecar, which is not running.")
            }
            GroupGate::SidecarStarting => Some("Waiting for the Fabric sidecar\u{2026}"),
            GroupGate::OfflineMode => Some("Offline Mode is on, so groups are hidden."),
            GroupGate::NoIdentity => Some("Unlock your identity to see your group."),
            GroupGate::Ready => None,
        }
    }
}

/// The group view's fetcher and what it shows.
pub struct GroupFeed {
    remote: Remote,
    poller: Poller,
    gate: GroupGate,
    /// What the overlay draws for the group, kept current by
    /// [`OverlayState::set_group_gate`] and [`OverlayState::poll_group`].
    pub shown: GroupOverlay,
}

impl GroupFeed {
    fn new(remote: Remote) -> Self {
        GroupFeed {
            remote,
            poller: Poller::new(GROUP_PATH, GROUP_EVERY),
            gate: GroupGate::default(),
            shown: GroupOverlay::message(GroupGate::default().message().unwrap_or_default()),
        }
    }
    pub fn gate(&self) -> GroupGate {
        self.gate
    }
}

impl Default for GroupFeed {
    fn default() -> Self {
        GroupFeed::new(Remote::offline())
    }
}

impl std::fmt::Debug for GroupFeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GroupFeed")
            .field("gate", &self.gate)
            .field("shown", &self.shown)
            .finish_non_exhaustive()
    }
}

/// State shared by the bus thread, the shell and the overlay viewport.
#[derive(Debug, Default)]
pub struct OverlayState {
    pub model: OverlayModel,
    /// Edit mode: mouse goes to the overlay so it can be moved.
    pub interactive: bool,
    pub opacity: f32,
    /// Shown right now (the bus thread skips repaints otherwise).
    pub visible: bool,
    /// Which view the overlay draws (from the settings).
    pub view: OverlayView,
    /// The primary group, for the group and both views.
    pub group: GroupFeed,
    /// The voice line from this app's own voice session while it is in a
    /// room (drawn instead of the sidecar's); `None` uses the sidecar's.
    pub voice: Option<gc_overlay::VoiceLine>,
    /// Done / Close pressed in the overlay, for the shell to handle.
    pub actions: Vec<OverlayAction>,
    /// Last known top-left of the window while in edit mode.
    pub outer_pos: Option<[f32; 2]>,
}

impl OverlayState {
    /// Set whether the group can be fetched; returns true when that
    /// changes what the overlay shows.
    pub fn set_group_gate(&mut self, gate: GroupGate) -> bool {
        let f = &mut self.group;
        if gate == f.gate {
            return false;
        }
        f.gate = gate;
        f.shown = match gate.message() {
            Some(m) => GroupOverlay::message(m),
            None => {
                // Freshly ready (sidecar back, identity unlocked): fetch at
                // once and never show the previous identity's group.
                f.poller = Poller::new(GROUP_PATH, GROUP_EVERY);
                GroupOverlay::default()
            }
        };
        true
    }

    /// Tick the group poller from an overlay frame. Fetches only while the
    /// overlay is visible, the view shows the group and the gate is ready.
    /// Returns true when a new answer changed what is shown.
    pub fn poll_group(&mut self, ctx: &egui::Context, now: Instant) -> bool {
        if !(self.visible && self.view.shows_group() && self.group.gate == GroupGate::Ready) {
            return false;
        }
        let f = &mut self.group;
        if !f.poller.tick(ctx, &f.remote, now) {
            return false;
        }
        // Keep the last good roster through a passing error.
        let next = match (f.poller.value(), f.poller.error()) {
            (Some(v), _) => GroupOverlay::from_payload(v),
            (None, Some(e)) if e.status == 401 || e.status == 403 => {
                GroupOverlay::message(GroupGate::NoIdentity.message().unwrap_or_default())
            }
            (None, Some(e)) if e.status == 503 => {
                GroupOverlay::message(GroupGate::SidecarStarting.message().unwrap_or_default())
            }
            (None, Some(_)) => GroupOverlay::message("Group not available right now."),
            (None, None) => return false,
        };
        if next == f.shown {
            return false;
        }
        f.shown = next;
        true
    }
}

#[derive(Clone, Default)]
pub struct SharedOverlay(Arc<Mutex<OverlayState>>);

impl SharedOverlay {
    /// An overlay whose group view cannot reach a sidecar.
    pub fn new(opacity: f32) -> Self {
        Self::with_remote(opacity, Remote::offline())
    }

    /// An overlay whose group view fetches over `remote` (give it its own
    /// [`Remote`] that wakes the overlay, not the main window).
    pub fn with_remote(opacity: f32, remote: Remote) -> Self {
        SharedOverlay(Arc::new(Mutex::new(OverlayState {
            opacity,
            group: GroupFeed::new(remote),
            ..Default::default()
        })))
    }

    pub fn lock(&self) -> MutexGuard<'_, OverlayState> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Set the contract the player tracks (this PC's own line, drawn with
    /// the stats, never in the group view); true when the overlay should
    /// repaint.
    pub fn set_tracked(&self, t: Option<gc_overlay::TrackedContract>) -> bool {
        let mut g = self.lock();
        if g.model.tracked == t {
            return false;
        }
        g.model.tracked = t;
        g.visible && g.view.shows_stats()
    }

    /// Feed a bus message; returns true when the overlay should repaint.
    pub fn apply(&self, msg: &BusMessage) -> bool {
        let mut g = self.lock();
        let before = g.model.clone();
        g.model.apply(msg);
        // The group view draws no stats, so their changes need no redraw.
        g.visible && g.view.shows_stats() && g.model != before
    }

    /// Declare the viewport for this frame (call every main-window frame
    /// while the overlay is on; egui closes it on the first frame without).
    pub fn show(&self, ctx: &egui::Context, placement: &OverlayPlacement) {
        let shared = self.clone();
        let builder = gc_overlay::viewport_builder(placement);
        ctx.show_viewport_deferred(overlay_id(), builder, move |ui, _class| {
            let mut g = shared.lock();
            let interactive = g.interactive;
            ui.multiply_opacity(g.opacity.clamp(0.2, 1.0));
            g.poll_group(ui.ctx(), Instant::now());
            let st = &*g;
            let live;
            let group = match &st.voice {
                Some(v) => {
                    live = gc_overlay::GroupOverlay {
                        voice: v.clone(),
                        ..st.group.shown.clone()
                    };
                    &live
                }
                None => &st.group.shown,
            };
            let acts = gc_overlay::show_view(ui, &st.model, group, st.view, interactive);
            if interactive {
                if let Some(r) = ui.ctx().input(|i| i.viewport().outer_rect) {
                    g.outer_pos = Some([r.min.x, r.min.y]);
                }
            }
            if !acts.is_empty() {
                g.actions.extend(acts);
                ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_model::Counts;
    use gc_overlay::GroupState;
    use gc_screen::testing::FakeTransport;
    use serde_json::json;

    #[test]
    fn apply_reports_change_only_when_visible() {
        let o = SharedOverlay::new(1.0);
        let msg = BusMessage::HistoryUpdated(Counts {
            deaths: 2,
            ..Default::default()
        });
        assert!(!o.apply(&msg));
        assert_eq!(o.lock().model.counts.deaths, 2);
        o.lock().visible = true;
        assert!(!o.apply(&msg), "same counts: nothing to redraw");
        let msg = BusMessage::HistoryUpdated(Counts {
            deaths: 3,
            ..Default::default()
        });
        assert!(o.apply(&msg));
    }

    #[test]
    fn stats_changes_do_not_redraw_the_group_view() {
        let o = SharedOverlay::new(1.0);
        {
            let mut g = o.lock();
            g.visible = true;
            g.view = OverlayView::Group;
        }
        let msg = BusMessage::HistoryUpdated(Counts {
            deaths: 5,
            ..Default::default()
        });
        assert!(!o.apply(&msg), "the group view draws no stats");
        assert_eq!(o.lock().model.counts.deaths, 5, "the model still updates");
        o.lock().view = OverlayView::Both;
        let msg = BusMessage::HistoryUpdated(Counts {
            deaths: 6,
            ..Default::default()
        });
        assert!(o.apply(&msg));
    }

    fn group_answer() -> serde_json::Value {
        json!({"type": "PrimaryGroupOverlay", "data": {"groupId": "g1", "name": "Demo Wing",
            "members": [{"pubkey": "02aa", "nickname": "TestPilot", "online": true}],
            "voice": {"joined": false}}})
    }

    /// Ticks until an answer arrives (the fake answers on a worker thread).
    fn tick_until_answer(st: &mut OverlayState, ctx: &egui::Context, now: Instant) {
        for _ in 0..200 {
            if st.poll_group(ctx, now) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("no answer");
    }

    #[test]
    fn group_polls_only_while_visible_selected_and_ready() {
        let fake = FakeTransport::new();
        fake.on(&format!("GET {GROUP_PATH}"), 200, group_answer());
        let o = SharedOverlay::with_remote(1.0, fake.remote());
        let ctx = egui::Context::default();
        let t0 = Instant::now();
        let mut g = o.lock();
        // Hidden: nothing is sent.
        g.view = OverlayView::Group;
        assert!(g.set_group_gate(GroupGate::Ready));
        assert!(!g.poll_group(&ctx, t0));
        // Visible, but the stats view: nothing is sent.
        g.visible = true;
        g.view = OverlayView::Stats;
        assert!(!g.poll_group(&ctx, t0));
        // Visible group view, but no identity: nothing is sent.
        g.view = OverlayView::Group;
        assert!(g.set_group_gate(GroupGate::NoIdentity));
        assert!(!g.poll_group(&ctx, t0));
        std::thread::sleep(Duration::from_millis(50));
        assert!(fake.requests().is_empty(), "{:?}", fake.requests());
        assert_eq!(
            g.group.shown,
            GroupOverlay::message("Unlock your identity to see your group.")
        );
        // Ready: one fetch, and the roster shows.
        assert!(g.set_group_gate(GroupGate::Ready));
        tick_until_answer(&mut g, &ctx, t0);
        assert_eq!(fake.requests().len(), 1);
        assert_eq!(fake.requests()[0].1, GROUP_PATH);
        assert!(matches!(g.group.shown.state, GroupState::Group { .. }));
        // Not again before the interval.
        g.poll_group(&ctx, t0 + Duration::from_secs(1));
        assert_eq!(fake.requests().len(), 1);
        // Due again while shown (same answer, so nothing new to draw).
        assert!(!g.poll_group(&ctx, t0 + GROUP_EVERY));
        for _ in 0..200 {
            g.poll_group(&ctx, t0 + GROUP_EVERY);
            if fake.requests().len() == 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(fake.requests().len(), 2);
        // Hidden: polling stops, however much time passes.
        g.visible = false;
        for i in 1..5 {
            g.poll_group(&ctx, t0 + GROUP_EVERY * (2 + i));
        }
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(fake.requests().len(), 2);
    }

    #[test]
    fn group_errors_are_plain_lines() {
        // No sidecar at all: Remote::offline answers 503.
        let o = SharedOverlay::new(1.0);
        let ctx = egui::Context::default();
        let mut g = o.lock();
        g.visible = true;
        g.view = OverlayView::Group;
        g.set_group_gate(GroupGate::Ready);
        tick_until_answer(&mut g, &ctx, Instant::now());
        assert_eq!(
            g.group.shown,
            GroupOverlay::message("Waiting for the Fabric sidecar\u{2026}")
        );
        // A refused request (no session) says what to do, not the error.
        let fake = FakeTransport::new();
        fake.on(
            &format!("GET {GROUP_PATH}"),
            401,
            json!({"error": "Authentication required"}),
        );
        let o = SharedOverlay::with_remote(1.0, fake.remote());
        let mut g = o.lock();
        g.visible = true;
        g.view = OverlayView::Both;
        g.set_group_gate(GroupGate::Ready);
        tick_until_answer(&mut g, &ctx, Instant::now());
        assert_eq!(
            g.group.shown,
            GroupOverlay::message("Unlock your identity to see your group.")
        );
    }

    #[test]
    fn gate_messages_replace_the_roster() {
        let mut st = OverlayState::default();
        assert!(!st.set_group_gate(GroupGate::SidecarOff), "already off");
        assert_eq!(
            st.group.shown,
            GroupOverlay::message("The group view needs the Fabric sidecar, which is not running.")
        );
        assert!(st.set_group_gate(GroupGate::OfflineMode));
        assert_eq!(
            st.group.shown,
            GroupOverlay::message("Offline Mode is on, so groups are hidden.")
        );
        assert!(st.set_group_gate(GroupGate::Ready));
        assert_eq!(st.group.shown, GroupOverlay::default(), "loading");
    }
}
