//! Small UI helpers shared by this crate's screens.

use egui::{RichText, Ui};
use gc_model::{ApiError, ApiResult};
use gc_screen::{Cx, Pending, P};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{empty_state, ghost_button, primary_button, secondary_button};
use serde_json::Value;

/// `P` + `rest` (rest starts with `/`).
pub fn p(rest: &str) -> String {
    format!("{P}{rest}")
}

/// The `error` string of a failed answer, else `HTTP <status>`.
pub fn err_text(e: &ApiError) -> String {
    e.body
        .get("error")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("HTTP {}", e.status))
}

/// Inline notice / error line (`.dx-ok`, `.dx-err`).
#[derive(Default)]
pub struct Flash {
    pub notice: Option<String>,
    pub error: Option<String>,
}

impl Flash {
    pub fn ok(&mut self, t: impl Into<String>) {
        self.notice = Some(t.into());
        self.error = None;
    }
    pub fn err(&mut self, t: impl Into<String>) {
        self.error = Some(t.into());
        self.notice = None;
    }
    pub fn clear(&mut self) {
        self.notice = None;
        self.error = None;
    }
    pub fn show(&self, ui: &mut Ui) {
        if let Some(e) = &self.error {
            ui.label(RichText::new(e).color(theme::hostile()));
        }
        if let Some(n) = &self.notice {
            ui.label(RichText::new(n).color(theme::success()));
        }
    }
}

/// One write in flight, tagged with what to do when it answers.
pub struct Busy<T> {
    op: Option<(T, Pending)>,
}

impl<T> Default for Busy<T> {
    fn default() -> Self {
        Busy { op: None }
    }
}

impl<T> Busy<T> {
    pub fn is_busy(&self) -> bool {
        self.op.is_some()
    }
    /// Start a request unless one is in flight; false (and nothing sent)
    /// when busy. The caller builds the request only after checking.
    pub fn start(&mut self, tag: T, pending: Pending) {
        if self.op.is_none() {
            self.op = Some((tag, pending));
        }
    }
    /// The finished request, once.
    pub fn poll(&mut self) -> Option<(T, ApiResult)> {
        let done = self.op.as_mut().and_then(|(_, p)| p.take());
        done.and_then(|r| self.op.take().map(|(t, _)| (t, r)))
    }
}

/// Detects a screen shown again after it was hidden, so it fetches on
/// open. Any egui pass that did not draw the screen means it was hidden.
#[derive(Default)]
pub struct Reopen {
    last: Option<u64>,
}

impl Reopen {
    pub fn check(&mut self, ctx: &egui::Context) -> bool {
        let pass = ctx.cumulative_pass_nr();
        let gap = self.last.is_none_or(|l| pass > l + 1);
        self.last = Some(pass);
        gap
    }
}

pub fn muted(ui: &mut Ui, t: impl Into<String>) {
    ui.label(RichText::new(t.into()).color(theme::muted()));
}

pub fn mono(ui: &mut Ui, t: impl Into<String>) {
    ui.label(
        RichText::new(t.into())
            .font(egui::FontId::new(11.5, theme::mono()))
            .color(theme::ink()),
    );
}

pub fn heading(ui: &mut Ui, t: &str) {
    ui.label(
        RichText::new(t)
            .font(egui::FontId::new(18.0, theme::display()))
            .color(theme::ink()),
    );
}

/// A button that is greyed out unless `enabled`.
pub fn btn(ui: &mut Ui, label: &str, primary: bool, enabled: bool) -> bool {
    ui.add_enabled_ui(enabled, |ui| {
        if primary {
            primary_button(ui, label)
        } else {
            secondary_button(ui, label)
        }
    })
    .inner
    .clicked()
}

pub fn ghost(ui: &mut Ui, label: &str, enabled: bool) -> bool {
    ui.add_enabled_ui(enabled, |ui| ghost_button(ui, label))
        .inner
        .clicked()
}

/// Why a Fabric-backed view cannot work right now, if it cannot: Offline
/// Mode (only when `offline_blocks`), or no unlocked identity. Drawn as an
/// empty state; the screen then sends nothing.
pub fn blocked(ui: &mut Ui, cx: &Cx<'_>, what: &str, offline_blocks: bool) -> bool {
    if offline_blocks && cx.gates.offline {
        empty_state(
            ui,
            "Offline Mode is on",
            &format!("{what} reaches Fabric peers. Turn Offline Mode off in Settings to use it."),
            None,
        );
        return true;
    }
    if !cx.gates.signed_in() {
        empty_state(
            ui,
            "Identity locked",
            &format!("Unlock your identity to use {what}."),
            None,
        );
        return true;
    }
    false
}
