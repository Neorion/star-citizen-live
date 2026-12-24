//! The message box of the Chat tab: text, slash commands, a file to send, who
//! will see it; plus the file card and the pinned list (JS `Chat.js` `send`,
//! `applySlash`, `renderAttachmentCard`, `renderPinsDrawer`).

use crate::chat::{ChannelRow, ChatOp, ChatScreen};
use crate::chat_attach as files;
use crate::chat_audience::audience;
use crate::chat_keys::plain;
use crate::chat_slash::{self as slash, Slash};
use crate::util::{self, opt, p, s};
use egui::{Key, Modifiers, RichText, ScrollArea, Ui};
use gc_screen::Cx;
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{ghost_button, panel_frame, primary_button, section_label};
use serde_json::{json, Value};

const NO_DISCORD_FILES: &str = "Files can't be sent to Discord from here.";

fn fee_label(sats: u64) -> String {
    if sats == 0 {
        "free to download".into()
    } else {
        format!("download fee {}", util::sats(sats))
    }
}

impl ChatScreen {
    fn runtime(&self) -> Option<&Value> {
        self.settings.value().and_then(|v| v.get("runtime"))
    }

    /// The sidecar's default download fee for a file.
    fn default_fee(&self) -> u64 {
        self.runtime()
            .and_then(|r| r.pointer("/documents/defaultPriceSats"))
            .and_then(Value::as_u64)
            .unwrap_or(files::MIN_FEE_SATS)
    }

    /// The fee to send, or `None` while the typed text is not a number.
    fn fee_sats(&self) -> Option<u64> {
        match &self.fee {
            None => Some(self.default_fee()),
            Some(t) => t.trim().parse().ok(),
        }
    }

    pub(crate) fn send(&mut self, cx: &mut Cx<'_>) {
        let mut body = self.draft.trim().to_string();
        if (body.is_empty() && self.file.is_none()) || self.busy.is_busy() || self.too_long() {
            return;
        }
        let mut payload = json!({ "channel": self.channel });
        if let Some(f) = &self.file {
            let Some(fee) = self.fee_sats() else { return };
            if body.is_empty() {
                body = format!("📎 {}", f.name);
            }
            payload["file"] = f.to_json();
            payload["purchasePriceSats"] = json!(fee);
        }
        payload["body"] = json!(body);
        let pending = cx.remote.post(&p("/chat/messages"), &payload);
        let file = self.file.is_some();
        self.busy.start(ChatOp::Send { file }, pending);
        self.flash.clear();
    }

    fn too_long(&self) -> bool {
        let fee = self.fee_sats().unwrap_or(0);
        files::body_len(&self.draft, self.file.as_ref(), fee) > files::MAX_BODY
    }

    /// Enter or the Send button: run a slash command, or send the draft.
    fn submit(&mut self, cx: &mut Cx<'_>) {
        let draft = self.draft.clone();
        match slash::parse(&draft) {
            Some((Slash::Lookup, q)) if !q.is_empty() => {
                // The sidecar only knows the lowercase command.
                self.draft = format!("/lookup {q}");
                self.send(cx);
            }
            Some((action, rest)) => self.run_slash(cx, action, rest),
            None => match self.slash_menu().get(self.slash_at) {
                Some(c) => self.run_slash(cx, c.action, ""),
                None => self.send(cx),
            },
        }
    }

    fn slash_menu(&self) -> Vec<&'static slash::SlashCommand> {
        if self.slash_closed {
            vec![]
        } else {
            slash::menu(&self.draft)
        }
    }

    fn run_slash(&mut self, cx: &mut Cx<'_>, action: Slash, rest: &str) {
        self.slash_at = 0;
        match action {
            Slash::File => {
                self.draft.clear();
                if self.channel.starts_with("discord:") {
                    self.flash.err(NO_DISCORD_FILES);
                } else if !self.files.reading() {
                    self.files.choose(cx.actions);
                }
            }
            Slash::Help => {
                self.draft.clear();
                self.help_open = true;
            }
            Slash::Lookup => self.draft = "/lookup ".into(),
            Slash::Price => match rest.parse::<u64>() {
                Ok(n) => {
                    self.draft.clear();
                    self.fee = Some(n.to_string());
                    self.flash
                        .ok(format!("Files you attach: {}.", fee_label(n)));
                }
                Err(_) if rest.is_empty() => self.draft = "/price ".into(),
                Err(_) => self
                    .flash
                    .err("Type a whole number of sats after /price, for example /price 0."),
            },
        }
    }

    pub(crate) fn composer(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, row: Option<&ChannelRow>) {
        let sealed = self
            .runtime()
            .map(|r| r.get("groupChatSeal").and_then(Value::as_bool) == Some(true));
        let mut who_sees = audience(&self.channel, row, sealed);
        if matches!(slash::parse(&self.draft), Some((Slash::Lookup, _))) {
            who_sees = "A lookup goes to every peer on the network as readable text, whatever channel you are in.".into();
        }
        if self.help_open {
            section_label(ui, "Commands");
            for c in &slash::COMMANDS {
                util::muted(ui, format!("{}: {}", c.cmd, c.hint));
            }
            if ghost_button(ui, "Close help").clicked() {
                self.help_open = false;
            }
        }
        self.file_preview(ui, &who_sees);
        if self.file.is_none() {
            ui.label(RichText::new(&who_sees).small().color(theme::muted()));
        }

        let menu = self.slash_menu();
        let box_id = egui::Id::unique("chat-compose-box");
        let mut run = None;
        if !menu.is_empty() {
            if ui.memory(|m| m.has_focus(box_id)) {
                let key = |k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
                if key(Key::ArrowDown) {
                    self.slash_at = (self.slash_at + 1) % menu.len();
                }
                if key(Key::ArrowUp) {
                    self.slash_at = (self.slash_at + menu.len() - 1) % menu.len();
                }
            }
            self.slash_at = self.slash_at.min(menu.len() - 1);
            for (i, c) in menu.iter().enumerate() {
                let text = format!("{}  {}", c.cmd, c.hint);
                if ui.selectable_label(i == self.slash_at, text).clicked() {
                    run = Some(c.action);
                }
            }
        }

        let busy = self.busy.is_busy();
        ui.horizontal(|ui| {
            let discord = self.channel.starts_with("discord:");
            let can_attach = !busy && !discord && !self.files.reading();
            let mut r = ui
                .add_enabled_ui(can_attach, |ui| ghost_button(ui, "Attach file"))
                .inner;
            if discord {
                r = r.on_disabled_hover_text(NO_DISCORD_FILES);
            }
            if r.clicked() {
                self.files.choose(cx.actions);
            }
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.draft)
                    .id(box_id)
                    .hint_text("Message")
                    .desired_width(ui.available_width() - 110.0),
            );
            if r.changed() {
                self.slash_closed = false;
                self.slash_at = 0;
            }
            if r.lost_focus() && !menu.is_empty() && ui.input(|i| i.key_pressed(Key::Escape)) {
                self.slash_closed = true;
                r.request_focus();
            }
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            // egui drops focus on Enter; keep the cursor for the next message.
            if enter {
                r.request_focus();
            }
            let can = (!self.draft.trim().is_empty() || self.file.is_some())
                && !busy
                && !self.too_long()
                && (self.file.is_none() || self.fee_sats().is_some());
            let label = match (&self.file, busy) {
                (Some(_), true) => "Sending…",
                (Some(_), false) => "Send file",
                _ => "Send",
            };
            let clicked = ui
                .add_enabled_ui(can, |ui| primary_button(ui, label))
                .inner
                .clicked();
            if (clicked || enter) && can {
                self.submit(cx);
            }
            if let Some(a) = run {
                self.run_slash(cx, a, "");
                r.request_focus();
            }
        });
        if self.too_long() {
            ui.label(
                RichText::new("That message is too long to send.")
                    .small()
                    .color(theme::hostile()),
            );
        }
    }

    /// The file about to be sent, what it costs, and who will see it.
    fn file_preview(&mut self, ui: &mut Ui, who_sees: &str) {
        if self.files.reading() {
            util::muted(ui, "Reading the file…");
        }
        let Some(f) = &self.file else { return };
        let title = format!(
            "{} · {} · {}",
            files::safe_name(&f.name),
            files::size_label(f.size),
            f.mime
        );
        let mut fee = self
            .fee
            .clone()
            .unwrap_or_else(|| self.default_fee().to_string());
        let mut remove = false;
        panel_frame().inner_margin(8.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).strong());
                ui.add_enabled_ui(!self.busy.is_busy(), |ui| {
                    remove = ghost_button(ui, "Remove file").clicked();
                });
            });
            ui.horizontal(|ui| {
                ui.label("Download fee in sats");
                let r = ui.add(
                    egui::TextEdit::singleline(&mut fee)
                        .id_salt("chat-file-fee")
                        .hint_text("Fee")
                        .desired_width(80.0),
                );
                if r.changed() {
                    self.fee = Some(fee.clone());
                }
                match fee.trim().parse::<u64>() {
                    Err(_) => {
                        ui.label(RichText::new("Type a whole number.").color(theme::hostile()));
                    }
                    Ok(0) => util::muted(ui, "Free."),
                    Ok(n) if n < files::MIN_FEE_SATS => util::muted(
                        ui,
                        format!("Raised to {}.", util::sats(files::MIN_FEE_SATS)),
                    ),
                    Ok(_) => {}
                }
            });
            util::muted(
                ui,
                "The message carries the file's name, type, size and fee, not the file. A copy goes into this app's file list as published, where connected peers can see it listed. It can't be removed from the app afterwards.",
            );
            util::muted(ui, format!("Who sees the message: {who_sees}"));
        });
        if remove {
            self.file = None;
        }
    }

    /// A received or sent file: what the message says about it, and Save.
    pub(crate) fn file_card(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, a: &files::Attachment) {
        let name = files::safe_name(&a.name);
        panel_frame().inner_margin(8.0).show(ui, |ui| {
            ui.label(RichText::new(format!("📎 {name}")).strong());
            let mut line = vec![a.mime.clone()];
            line.extend(a.size.map(files::size_label));
            line.push(fee_label(a.fee));
            util::muted(ui, line.join(" · "));
            if files::can_run(&name) {
                ui.label(
                    RichText::new(
                        "This kind of file can run code. Open it only if you trust the sender.",
                    )
                    .small()
                    .color(theme::warning()),
                );
            }
            if !cx.gates.feature("documents") {
                util::muted(
                    ui,
                    "Document Exchange is off, so this file can't be saved from here.",
                );
                return;
            }
            let r = ui
                .add_enabled_ui(!self.files.saving(), |ui| {
                    ghost_button(ui, "Save to a folder…")
                })
                .inner
                .on_hover_text("Saves a copy if this computer has the file. It is not opened.");
            if r.clicked() {
                self.flash.clear();
                self.files.save(cx.remote, a);
            }
        });
    }

    /// Pinned messages of the open channel; a click scrolls to the message.
    pub(crate) fn pins(&mut self, ui: &mut Ui, pinned: &[&Value]) {
        section_label(ui, "Pinned in this channel");
        if pinned.is_empty() {
            util::muted(ui, "Nothing is pinned here. Use Pin next to a message.");
        }
        ScrollArea::vertical()
            .id_salt("chat-pins")
            .max_height(180.0)
            .show(ui, |ui| {
                for m in pinned {
                    let who = opt(m, "handle")
                        .map(plain)
                        .unwrap_or_else(|| util::short_key(s(m, "author")));
                    let text: String = plain(&files::preview(m)).chars().take(160).collect();
                    let r = ui.selectable_label(
                        false,
                        RichText::new(format!("{who}: {text}")).color(theme::muted()),
                    );
                    if r.on_hover_text("Go to this message").clicked() {
                        self.jump = Some(s(m, "id").to_string());
                        self.highlight = self.jump.clone();
                    }
                }
            });
        ui.separator();
    }
}
