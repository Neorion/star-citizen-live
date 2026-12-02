//! The in-game overlay as a second, deferred egui viewport.
//!
//! Deferred on purpose: it repaints on its own when the bus thread changes
//! its model, without waking the main window (which is often minimized while
//! playing), and the main window's frames do not redraw it.

use gc_model::BusMessage;
use gc_overlay::{OverlayAction, OverlayModel, OverlayPlacement};
use std::sync::{Arc, Mutex, MutexGuard};

/// Viewport id of the overlay window.
pub fn overlay_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("gc-overlay")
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
    /// Done / Close pressed in the overlay, for the shell to handle.
    pub actions: Vec<OverlayAction>,
    /// Last known top-left of the window while in edit mode.
    pub outer_pos: Option<[f32; 2]>,
}

#[derive(Clone, Default)]
pub struct SharedOverlay(Arc<Mutex<OverlayState>>);

impl SharedOverlay {
    pub fn new(opacity: f32) -> Self {
        SharedOverlay(Arc::new(Mutex::new(OverlayState {
            opacity,
            ..Default::default()
        })))
    }

    pub fn lock(&self) -> MutexGuard<'_, OverlayState> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Feed a bus message; returns true when the overlay should repaint.
    pub fn apply(&self, msg: &BusMessage) -> bool {
        let mut g = self.lock();
        let before = g.model.clone();
        g.model.apply(msg);
        g.visible && g.model != before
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
            let acts = gc_overlay::show(ui, &g.model, interactive);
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
}
