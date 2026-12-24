//! Toasts: brief notes stacked at the top right.
//!
//! Derived from ArtCraft Native's `ui/toast.rs` (MIT OR Apache-2.0, see `licenses/`), reworked to
//! use the status colours and text labels that assistive tools can read.

use std::time::Duration;

use egui::{pos2, vec2, Align2, Frame, Id, Margin, Order, Rect, RichText, Sense, Stroke};

use crate::theme::{self, Status};
use crate::widgets::icons;

const DEFAULT_DURATION: Duration = Duration::from_secs(4);
const MAX_WIDTH: f32 = 420.0;
const TOP_OFFSET: f32 = 56.0;
const RIGHT_OFFSET: f32 = 16.0;

/// Kind of a toast, which sets its colour and glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Success,
    Info,
    Warning,
    Error,
}

impl ToastKind {
    fn color(self) -> egui::Color32 {
        match self {
            ToastKind::Success => Status::Success.color(),
            ToastKind::Info => Status::Neutral.color(),
            ToastKind::Warning => Status::Warning.color(),
            ToastKind::Error => Status::Hostile.color(),
        }
    }
}

struct Toast {
    id: u64,
    kind: ToastKind,
    message: String,
    expires_at: f64,
}

/// A stack of toasts. Keep one in your app, push to it, and call [`Toasts::show`] every frame.
#[derive(Default)]
pub struct Toasts {
    next_id: u64,
    items: Vec<Toast>,
    pending: Vec<(ToastKind, String)>,
}

impl Toasts {
    /// Queues a toast of `kind`.
    pub fn push(&mut self, kind: ToastKind, message: impl Into<String>) {
        self.pending.push((kind, message.into()));
    }

    /// Queues a success toast.
    pub fn success(&mut self, message: impl Into<String>) {
        self.push(ToastKind::Success, message);
    }

    /// Queues an info toast.
    pub fn info(&mut self, message: impl Into<String>) {
        self.push(ToastKind::Info, message);
    }

    /// Queues a warning toast.
    pub fn warning(&mut self, message: impl Into<String>) {
        self.push(ToastKind::Warning, message);
    }

    /// Queues an error toast.
    pub fn error(&mut self, message: impl Into<String>) {
        self.push(ToastKind::Error, message);
    }

    /// Number of toasts currently showing or queued.
    pub fn len(&self) -> usize {
        self.items.len() + self.pending.len()
    }

    /// True when nothing is showing or queued.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Draws the stack over everything else and drops expired toasts.
    pub fn show(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        for (kind, message) in self.pending.drain(..) {
            // The same message twice in a row shows once, with a fresh timer.
            self.items
                .retain(|t| !(t.kind == kind && t.message == message));
            self.next_id += 1;
            self.items.push(Toast {
                id: self.next_id,
                kind,
                message,
                expires_at: now + DEFAULT_DURATION.as_secs_f64(),
            });
        }
        self.items.retain(|t| t.expires_at > now);
        if self.items.is_empty() {
            return;
        }
        let screen = ctx.content_rect();
        let mut y = screen.top() + TOP_OFFSET;
        let mut dismissed = None;
        for toast in &self.items {
            let color = toast.kind.color();
            let area = Area::new(toast.id, pos2(screen.right() - RIGHT_OFFSET, y));
            let inner = area.show(ctx, |ui| {
                let frame = Frame::new()
                    .fill(theme::fade(theme::controls(), 0.97))
                    .stroke(Stroke::new(1.0, theme::fade(color, 0.5)))
                    .corner_radius(theme::radius())
                    .shadow(theme::shadow())
                    .inner_margin(Margin::symmetric(12, 10));
                frame
                    .show(ui, |ui| {
                        ui.set_max_width(MAX_WIDTH);
                        ui.horizontal(|ui| {
                            let (g, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                            ui.painter().rect_filled(g, 2.0, color);
                            let ink = theme::bg();
                            match toast.kind {
                                ToastKind::Success => {
                                    icons::check(ui.painter(), g.shrink(4.0), ink)
                                }
                                ToastKind::Error => icons::cross(ui.painter(), g.shrink(4.0), ink),
                                ToastKind::Warning | ToastKind::Info => {
                                    icons::exclaim(ui.painter(), g.shrink(4.0), ink)
                                }
                            }
                            ui.label(RichText::new(&toast.message).color(theme::ink_strong()));
                            let (c, resp) =
                                ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                            let tint = if resp.hovered() {
                                theme::ink()
                            } else {
                                theme::dim()
                            };
                            icons::cross(
                                ui.painter(),
                                Rect::from_center_size(c.center(), vec2(12.0, 12.0)),
                                tint,
                            );
                            resp.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::Button, true, "Dismiss")
                            });
                            resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                        })
                        .inner
                    })
                    .inner
            });
            if inner.inner {
                dismissed = Some(toast.id);
            }
            y += inner.response.rect.height() + 8.0;
        }
        if let Some(id) = dismissed {
            self.items.retain(|t| t.id != id);
        }
        if let Some(next) = self.items.iter().map(|t| t.expires_at).reduce(f64::min) {
            ctx.request_repaint_after(Duration::from_secs_f64((next - now).max(0.0)));
        }
    }
}

struct Area(egui::Area);

impl Area {
    fn new(id: u64, anchor: egui::Pos2) -> Self {
        Self(
            egui::Area::new(Id::unique(("gc-toast", id)))
                .order(Order::Tooltip)
                .pivot(Align2::RIGHT_TOP)
                .fixed_pos(anchor)
                .interactable(true),
        )
    }

    fn show<R>(
        self,
        ctx: &egui::Context,
        add: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::InnerResponse<R> {
        self.0.show(ctx, add)
    }
}
