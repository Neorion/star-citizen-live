//! Global chat dock (JS `components/GlobalChatDock.js`): the public
//! shoutbox in a corner widget. Collapsed by default with an unread badge;
//! expanding shows the global channel and a composer.
//!
//! Polls `P/chat/messages?channel=global&limit=80` every 10 s while
//! collapsed and every 3 s while open (the JS polls 3 s always). Unread
//! counts only messages that arrived after the dock first loaded, as in the
//! JS. A shared file shows as its name here; sending and saving files is in
//! the Chat tab. Desktop notifications cover the global channel only (the JS watcher
//! also fetched every group channel each tick; the Chat tab covers groups).
//!
//! While the Chat tab is the active tab ([`Cx::active_tab`]) the dock stands
//! down: it is not drawn, does not poll and does not notify (the JS dock kept
//! polling under the Chat tab). Messages that arrive meanwhile count as read.

use crate::chat_attach::preview;
use crate::chat_keys::{plain, same_key};
use crate::util::{self, err_text, list, opt, p, s, Busy, Flash};
use egui::{RichText, ScrollArea, Ui};
use gc_screen::{Action, Cx, Gates, Poller, Screen, ScreenClass};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{ghost_button, pill, primary_button, secondary_button};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

pub const DOCK_COLLAPSED_EVERY: Duration = Duration::from_secs(10);
pub const DOCK_OPEN_EVERY: Duration = Duration::from_secs(3);
const SETTINGS_EVERY: Duration = Duration::from_secs(300);
const PREF_OPEN: &str = "chatDock.open";

pub struct GlobalChatDock {
    pub(crate) open: Option<bool>,
    slow: Poller,
    fast: Poller,
    settings: Poller,
    /// Last good message list and when it arrived.
    messages: Vec<Value>,
    pub(crate) got: Option<Instant>,
    acked: BTreeSet<String>,
    notified: BTreeSet<String>,
    pub(crate) bootstrapped: bool,
    pub(crate) unread: usize,
    pub(crate) draft: String,
    /// Stood down last frame because the Chat tab was on screen.
    pub(crate) standing_down: bool,
    busy: Busy<()>,
    flash: Flash,
}

impl Default for GlobalChatDock {
    fn default() -> Self {
        Self::new()
    }
}

fn global_path() -> String {
    p("/chat/messages?channel=global&limit=80")
}

impl GlobalChatDock {
    pub fn new() -> Self {
        GlobalChatDock {
            open: None,
            slow: Poller::new(global_path(), DOCK_COLLAPSED_EVERY),
            fast: Poller::new(global_path(), DOCK_OPEN_EVERY),
            settings: Poller::new("/settings", SETTINGS_EVERY),
            messages: Vec::new(),
            got: None,
            acked: BTreeSet::new(),
            notified: BTreeSet::new(),
            bootstrapped: false,
            unread: 0,
            draft: String::new(),
            standing_down: false,
            busy: Busy::default(),
            flash: Flash::default(),
        }
    }

    fn set_open(&mut self, cx: &mut Cx<'_>, open: bool) {
        self.open = Some(open);
        cx.prefs.set(PREF_OPEN, Value::Bool(open));
        if open {
            self.ack_all();
        }
    }

    fn ack_all(&mut self) {
        for m in &self.messages {
            self.acked.insert(s(m, "id").to_string());
        }
        self.unread = 0;
    }

    fn notify_enabled(&self) -> bool {
        let st = self.settings.value().and_then(|v| v.get("settings"));
        let flag = |k: &str| {
            st.and_then(|x| x.get(k))
                .and_then(Value::as_bool)
                .unwrap_or(true)
        };
        // Until settings load, stay quiet rather than guess.
        st.is_some() && flag("notifyDesktop") && flag("notifyChatGlobal")
    }

    /// New answer: update unread and raise desktop notifications.
    fn take(&mut self, cx: &mut Cx<'_>, v: &Value, open: bool) {
        self.messages = list(Some(v)).to_vec();
        let me = util::me(cx);
        if !self.bootstrapped || open {
            self.ack_all();
        }
        let mine = |m: &Value| me.as_deref().is_some_and(|k| same_key(k, s(m, "author")));
        self.unread = if open {
            0
        } else {
            self.messages
                .iter()
                .filter(|m| !self.acked.contains(s(m, "id")) && !mine(m))
                .count()
        };
        let fresh: Vec<&Value> = self
            .messages
            .iter()
            .filter(|m| !self.notified.contains(s(m, "id")) && !mine(m))
            .collect();
        if self.bootstrapped && !open && self.notify_enabled() {
            for m in fresh.iter().rev().take(3).rev() {
                let who = opt(m, "handle")
                    .map(str::to_string)
                    .unwrap_or_else(|| util::short_key(s(m, "author")));
                let body: String = plain(&preview(m)).chars().take(180).collect();
                cx.actions.push(Action::Notify {
                    title: format!("Public shoutbox · {who}"),
                    body,
                });
            }
        }
        for m in &self.messages {
            self.notified.insert(s(m, "id").to_string());
        }
        self.bootstrapped = true;
    }

    fn send(&mut self, cx: &mut Cx<'_>) {
        let body = self.draft.trim().to_string();
        if body.is_empty() || self.busy.is_busy() {
            return;
        }
        let pending = cx.remote.post(
            &p("/chat/messages"),
            &json!({ "channel": "global", "body": body }),
        );
        self.busy.start((), pending);
    }
}

impl Screen for GlobalChatDock {
    fn id(&self) -> &str {
        "chat-dock"
    }
    fn title(&self) -> &str {
        "Global chat"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Fabric
    }
    fn visible(&self, gates: &Gates) -> bool {
        !gates.offline
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if cx.active_tab == crate::CHAT_TAB.0 {
            // The Chat tab shows the same channel: draw nothing, poll
            // nothing, raise no notifications. What arrives meanwhile counts
            // as read, so the next answer after leaving is a fresh baseline.
            self.standing_down = true;
            self.unread = 0;
            self.bootstrapped = false;
            return;
        }
        if std::mem::take(&mut self.standing_down) {
            self.slow.refresh();
            self.fast.refresh();
        }
        let open = *self.open.get_or_insert_with(|| cx.prefs.bool(PREF_OPEN));
        let now = cx.now;
        let poller = if open { &mut self.fast } else { &mut self.slow };
        let changed = util::tick(ui, poller, cx.remote, now);
        let answer = if changed {
            poller.value().cloned().filter(|_| poller.error().is_none())
        } else {
            None
        };
        if let Some(v) = answer {
            self.got = Some(now);
            self.take(cx, &v, open);
        }
        if !open {
            self.settings.tick(ui.ctx(), cx.remote, now);
        }
        if let Some((_, r)) = self.busy.poll() {
            match r {
                Ok(_) => {
                    self.draft.clear();
                    self.fast.refresh();
                    self.flash.clear();
                }
                Err(e) => self.flash.err(err_text(&e)),
            }
        }

        if !open {
            ui.horizontal(|ui| {
                let label = if self.unread > 0 {
                    format!("Global chat ({})", self.unread)
                } else {
                    "Global chat".to_string()
                };
                if secondary_button(ui, &label).clicked() {
                    self.set_open(cx, true);
                }
                if self.unread > 0 {
                    pill(ui, &format!("{} unread", self.unread), theme::ACCENT);
                }
            });
            return;
        }

        gc_ui_kit::widgets::panel(ui, "Public shoutbox", |ui| {
            ui.horizontal(|ui| {
                if ghost_button(ui, "Collapse").clicked() {
                    self.set_open(cx, false);
                }
                if ghost_button(ui, "Open chat").clicked() {
                    cx.actions.push(Action::Navigate(crate::CHAT_TAB.0.into()));
                }
            });
            self.flash.show(ui);
            ScrollArea::vertical()
                .id_salt("dock-messages")
                .max_height(220.0)
                .stick_to_bottom(true)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if self.got.is_none() {
                        util::muted(ui, "Loading…");
                    } else if self.messages.is_empty() {
                        util::muted(ui, "No messages yet.");
                    }
                    for m in &self.messages {
                        let who = opt(m, "handle")
                            .map(str::to_string)
                            .unwrap_or_else(|| util::short_key(s(m, "author")));
                        ui.label(
                            RichText::new(format!("{who} · {}", util::short_time(&m["ts"])))
                                .small()
                                .color(theme::MUTED),
                        );
                        ui.label(RichText::new(preview(m)).color(theme::INK));
                    }
                });
            ui.horizontal(|ui| {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.draft)
                        .hint_text("Message everyone")
                        .desired_width(ui.available_width() - 100.0),
                );
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                // egui drops focus on Enter; keep the cursor for the next message.
                if enter {
                    r.request_focus();
                }
                let can = !self.draft.trim().is_empty() && !self.busy.is_busy();
                let clicked = ui
                    .add_enabled_ui(can, |ui| primary_button(ui, "Send"))
                    .inner
                    .clicked();
                if (clicked || enter) && can {
                    self.send(cx);
                }
            });
        });
    }
}
