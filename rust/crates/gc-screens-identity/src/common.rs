//! Small shared pieces: form fields, messages, request bookkeeping and the
//! background task used for key crypto.

use egui::{Response, RichText, Ui};
use gc_model::{ApiError, ApiResult};
use gc_screen::{Action, Pending, Remote, P};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{button, ButtonKind};
use serde_json::Value;
use std::sync::mpsc::{self, Receiver, TryRecvError};

/// A labelled one-line text field. The label is the field's accessible name.
pub(crate) fn field(ui: &mut Ui, label: &str, value: &mut String, password: bool) -> Response {
    let l = ui.label(RichText::new(label).color(theme::muted()).size(12.0));
    let r = ui.add(
        egui::TextEdit::singleline(value)
            .password(password)
            .desired_width(f32::INFINITY),
    );
    r.labelled_by(l.id)
}

/// A labelled multi-line text field (seed phrases, bios).
pub(crate) fn area(ui: &mut Ui, label: &str, value: &mut String) -> Response {
    let l = ui.label(RichText::new(label).color(theme::muted()).size(12.0));
    let r = ui.add(
        egui::TextEdit::multiline(value)
            .desired_rows(3)
            .font(egui::TextStyle::Monospace)
            .desired_width(f32::INFINITY),
    );
    r.labelled_by(l.id)
}

/// A kit button that can be disabled; true when clicked.
pub(crate) fn btn(ui: &mut Ui, text: &str, kind: ButtonKind, enabled: bool) -> bool {
    ui.add_enabled_ui(enabled, |ui| button(ui, text, kind))
        .inner
        .clicked()
}

pub(crate) fn primary(ui: &mut Ui, text: &str, enabled: bool) -> bool {
    btn(ui, text, ButtonKind::Primary, enabled)
}

pub(crate) fn secondary(ui: &mut Ui, text: &str, enabled: bool) -> bool {
    btn(ui, text, ButtonKind::Secondary, enabled)
}

pub(crate) fn ghost(ui: &mut Ui, text: &str, enabled: bool) -> bool {
    btn(ui, text, ButtonKind::Ghost, enabled)
}

pub(crate) fn error(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).color(theme::hostile())).wrap());
}

/// A wrapped warning line (a service is down, not a mistake of the user's).
pub(crate) fn warning(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).color(theme::warning())).wrap());
}

pub(crate) fn notice(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).color(theme::success()));
}

pub(crate) fn warn(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).color(theme::warning()));
}

pub(crate) fn muted(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).color(theme::muted()));
}

pub(crate) fn mono(ui: &mut Ui, text: &str) -> Response {
    ui.label(RichText::new(text).monospace().color(theme::ink()))
}

/// `02df008d…8574`.
pub(crate) fn short_key(pk: &str) -> String {
    let n = pk.chars().count();
    if n <= 16 {
        return pk.to_string();
    }
    let head: String = pk.chars().take(8).collect();
    let tail: String = pk.chars().skip(n - 4).collect();
    format!("{head}…{tail}")
}

/// The `error` text of a failed answer, else `HTTP <status>`.
pub(crate) fn err_text(e: &ApiError) -> String {
    e.body
        .get("error")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("HTTP {}", e.status))
}

/// Percent-encode one path segment or query value.
pub(crate) fn enc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

/// `1,234,567 sats`.
pub(crate) fn sats(n: i64) -> String {
    let s = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    format!("{}{out} sats", if n < 0 { "-" } else { "" })
}

pub(crate) fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

pub(crate) fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// Overwrite every string in an answer that carried key material, so the
/// copy the request left behind does not linger in memory.
pub(crate) fn wipe(v: &mut Value) {
    use zeroize::Zeroize;
    match v {
        Value::String(s) => s.zeroize(),
        Value::Array(a) => a.iter_mut().for_each(wipe),
        Value::Object(o) => o.iter_mut().for_each(|(_, x)| wipe(x)),
        _ => {}
    }
}

/// Route under the game API prefix.
pub(crate) fn p(path: &str) -> String {
    format!("{P}{path}")
}

/// One write in flight, tagged with what it was for.
pub(crate) struct Inflight<T> {
    pending: Pending,
    pub tag: T,
}

/// A small queue of writes: answers are collected each frame.
pub(crate) struct Writes<T> {
    list: Vec<Inflight<T>>,
}

impl<T> Default for Writes<T> {
    fn default() -> Self {
        Writes { list: Vec::new() }
    }
}

impl<T> Writes<T> {
    pub fn push(&mut self, pending: Pending, tag: T) {
        self.list.push(Inflight { pending, tag });
    }
    pub fn busy(&self) -> bool {
        !self.list.is_empty()
    }
    /// Answers that arrived since the last call.
    pub fn drain(&mut self) -> Vec<(T, ApiResult)> {
        let mut done = Vec::new();
        let mut keep = Vec::new();
        for mut f in self.list.drain(..) {
            match f.pending.take() {
                Some(r) => done.push((f.tag, r)),
                None => keep.push(f),
            }
        }
        self.list = keep;
        done
    }
}

/// PUT `/settings/:name {value}`.
pub(crate) fn put_setting(remote: &Remote, name: &str, value: Value) -> Pending {
    remote.put(
        &format!("/settings/{}", enc(name)),
        &serde_json::json!({ "value": value }),
    )
}

/// After a settings write: tell the shell, or show the error.
pub(crate) fn settings_result(
    r: &ApiResult,
    actions: &mut Vec<Action>,
    error: &mut Option<String>,
) {
    match r {
        Ok(_) => {
            actions.push(Action::SettingsChanged);
            *error = None;
        }
        Err(e) => *error = Some(err_text(e)),
    }
}

/// Work on a background thread (key crypto); wakes the UI when done.
pub struct Task<T> {
    rx: Receiver<T>,
}

impl<T: Send + 'static> Task<T> {
    pub fn spawn(ctx: &egui::Context, f: impl FnOnce() -> T + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("gc-identity-key".into())
            .spawn(move || {
                let _ = tx.send(f());
                ctx.request_repaint();
            });
        if spawned.is_err() {
            // The receiver reports a dropped task; callers show an error.
        }
        Task { rx }
    }

    /// The result once ready; `Err(())` if the thread died.
    pub fn poll(&mut self) -> Option<Result<T, ()>> {
        match self.rx.try_recv() {
            Ok(v) => Some(Ok(v)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert_eq!(
            short_key("02df008d546bf3138f3a4e6bf73f262bb167"),
            "02df008d…b167"
        );
        assert_eq!(short_key("abc"), "abc");
        assert_eq!(enc("a b/c"), "a%20b%2Fc");
        assert_eq!(sats(1234567), "1,234,567 sats");
        assert_eq!(sats(-12), "-12 sats");
        assert_eq!(sats(0), "0 sats");
    }
}
