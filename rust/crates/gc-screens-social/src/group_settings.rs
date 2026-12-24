//! Group settings (JS `renderCreatorSettings` and `renderPinnedChannelsEditor`
//! in `GroupPage.js`): visibility, page address, colour, RSI tag and pinned
//! channels, each saved with `PUT P/groups/:id`.
//!
//! Only the creator may change them. The sidecar turns every change into a
//! proposal: it applies at once when one signature is enough, else when the
//! signers have signed it. The answer is the group as it now is either way,
//! so [`GroupSettings`] compares it with what was asked.

use crate::group_data::{proposal_changes, signers};
use crate::util::{self, arr, enc, err_text, num, opt, p, s, Busy, Flash};
use egui::{Color32, RichText, Ui};
use gc_screen::{Action, Cx, Pending};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{ghost_button, panel, secondary_button};
use serde_json::{json, Value};

/// JS `MAX_PINNED_CHANNELS`.
pub const MAX_PINS: usize = 20;
const DEFAULT_COLOR: &str = "#3b82f6";

/// JS `Group.normalizeSlug`; empty clears the address.
pub fn slug(input: &str) -> Result<Option<String>, &'static str> {
    let mut out = String::new();
    for c in input.trim().to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out: String = out.trim_end_matches('-').chars().take(48).collect();
    if out.is_empty() {
        return if input.trim().is_empty() {
            Ok(None)
        } else {
            Err("Use letters, digits and hyphens.")
        };
    }
    if out.ends_with('-') {
        return Err("Too long: 48 characters at most.");
    }
    if out.starts_with("group-") {
        return Err("The address cannot start with \"group-\".");
    }
    Ok(Some(out))
}

/// JS `sanitizePrimaryColor`: `#rrggbb` in lower case; empty clears it.
pub fn color(input: &str) -> Result<Option<String>, &'static str> {
    let t = input.trim();
    if t.is_empty() {
        return Ok(None);
    }
    let h = t.strip_prefix('#').unwrap_or(t);
    if h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(Some(format!("#{}", h.to_lowercase())))
    } else {
        Err("Use six hex digits, like #3b82f6.")
    }
}

/// `#rrggbb` as a colour to draw with.
pub fn color32(hex: &str) -> Option<Color32> {
    let c = color(hex).ok()??;
    let n = u32::from_str_radix(&c[1..], 16).ok()?;
    Some(Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8))
}

/// JS `sanitizeRsiTag`: an RSI organisation SID in capitals; empty clears it.
pub fn rsi_tag(input: &str) -> Result<Option<String>, &'static str> {
    let t = input.trim().trim_matches('/');
    if t.is_empty() {
        return Ok(None);
    }
    let ok = t.len() <= 32
        && t.as_bytes()[0].is_ascii_alphanumeric()
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if ok {
        Ok(Some(t.to_uppercase()))
    } else {
        Err("Letters, digits, - and _ only, 32 at most.")
    }
}

/// The organisation's public page.
pub fn rsi_url(tag: &str) -> String {
    format!("https://robertsspaceindustries.com/en/orgs/{}", enc(tag))
}

pub fn pins(g: &Value) -> Vec<String> {
    arr(g, "pinnedChannels")
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// `(key, label)` of the Discord text channels the bot can read (JS
/// `chatChannelsFromCatalog`).
pub fn discord_channels(catalog: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for guild in arr(catalog, "guilds") {
        for ch in arr(guild, "channels") {
            if ch.get("chatInsight").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            let label = format!("{} · #{}", s(guild, "name"), s(ch, "name"));
            out.push((format!("discord:{}", s(ch, "id")), label));
        }
    }
    out
}

struct Save {
    field: &'static str,
    wanted: Value,
}

/// The creator's settings panel. A typed value stays until it is saved.
#[derive(Default)]
pub struct GroupSettings {
    pub(crate) slug: Option<String>,
    pub(crate) color: Option<String>,
    pub(crate) tag: Option<String>,
    pub(crate) pins: Option<Vec<String>>,
    busy: Busy<Save>,
    flash: Flash,
    /// The RSI page asked for, and what came back.
    org: Option<(String, Pending)>,
    org_found: Option<(String, Result<Value, String>)>,
    channels: Option<Pending>,
    channels_found: Option<Result<Value, String>>,
}

impl GroupSettings {
    /// Collect answers. True when a save came back (the page re-reads).
    pub fn poll(&mut self) -> bool {
        if let Some(r) = self.org.as_mut().and_then(|(_, p)| p.take()) {
            let tag = self.org.take().map(|(t, _)| t).unwrap_or_default();
            let r = r
                .map(|v| gc_screen::data(&v).clone())
                .map_err(|e| err_text(&e));
            self.org_found = Some((tag, r));
        }
        if let Some(r) = self.channels.as_mut().and_then(Pending::take) {
            self.channels = None;
            self.channels_found = Some(
                r.map(|v| gc_screen::data(&v).clone())
                    .map_err(|e| err_text(&e)),
            );
        }
        let Some((save, r)) = self.busy.poll() else {
            return false;
        };
        let v = match r {
            Err(e) => {
                self.flash.err(err_text(&e));
                return false;
            }
            Ok(v) => v,
        };
        let g = gc_screen::data(&v);
        match save.field {
            "slug" => self.slug = None,
            "primaryColor" => self.color = None,
            "rsiTag" => self.tag = None,
            "pinnedChannels" => self.pins = None,
            _ => {}
        }
        if g.get(save.field).unwrap_or(&Value::Null) == &save.wanted {
            self.flash.ok("Saved.");
        } else {
            self.flash.ok(format!(
                "Proposed. It applies once {} of {} signers have signed it under Proposals.",
                num(g, "threshold").max(1),
                signers(g).len()
            ));
        }
        true
    }

    fn save(&mut self, cx: &mut Cx<'_>, g: &Value, field: &'static str, wanted: Value) {
        if self.busy.is_busy() {
            return;
        }
        let mut body = json!({ "actor": util::me(cx) });
        body[field] = wanted.clone();
        let pending = cx
            .remote
            .put(&p(&format!("/groups/{}", enc(s(g, "id")))), &body);
        self.flash.clear();
        self.busy.start(Save { field, wanted }, pending);
    }

    /// `subgroups` are `(id, name)`: their chats can be pinned too.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        cx: &mut Cx<'_>,
        g: &Value,
        proposals: &[Value],
        subgroups: &[(String, String)],
    ) {
        panel(ui, "Group settings", |ui| {
            let need = num(g, "threshold").max(1);
            util::muted(
                ui,
                if need > 1 {
                    format!(
                        "Only you, the creator, can change these, and {need} of {} signers must \
                         sign each change.",
                        signers(g).len()
                    )
                } else {
                    "Only you, the creator, can change these.".into()
                },
            );
            util::muted(
                ui,
                "Changes go to the members through your connected peers. They are signed but \
                 not encrypted, so a peer that passes them on can read them.",
            );
            self.flash.show(ui);
            self.visibility(ui, cx, g, proposals);
            self.text_row(ui, cx, g, proposals, "slug");
            self.text_row(ui, cx, g, proposals, "primaryColor");
            self.text_row(ui, cx, g, proposals, "rsiTag");
            self.org_ui(ui);
            self.pins_ui(ui, cx, g, proposals, subgroups);
        });
    }

    fn waiting(ui: &mut Ui, proposals: &[Value], field: &str) {
        if proposal_changes(proposals, field) {
            ui.label(
                RichText::new("A change to this is waiting for signatures under Proposals.")
                    .small()
                    .color(theme::warning()),
            );
        }
    }

    fn visibility(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, g: &Value, proposals: &[Value]) {
        ui.add_space(6.0);
        let public = s(g, "visibility") == "public";
        util::muted(
            ui,
            if public {
                "Public: anyone on the network can see the group's name, its signers' public \
                 keys and these settings, and apply to join."
            } else {
                "Private: people join by invite. Making it public shows its name, its signers' \
                 public keys and these settings to anyone on the network."
            },
        );
        ui.add_enabled_ui(!self.busy.is_busy(), |ui| {
            let (label, next) = if public {
                ("Make private", "private")
            } else {
                ("Make public", "public")
            };
            if secondary_button(ui, label).clicked() {
                self.save(cx, g, "visibility", next.into());
            }
        });
        Self::waiting(ui, proposals, "visibility");
    }

    fn text_row(
        &mut self,
        ui: &mut Ui,
        cx: &mut Cx<'_>,
        g: &Value,
        proposals: &[Value],
        field: &'static str,
    ) {
        type Clean = fn(&str) -> Result<Option<String>, &'static str>;
        let (label, hint, help, button, clean): (_, _, _, _, Clean) = match field {
            "slug" => (
                "Page address",
                "ops-wing",
                "A short name for the group's page, in place of its id.",
                "Save address",
                slug,
            ),
            "primaryColor" => (
                "Colour",
                DEFAULT_COLOR,
                "Shown next to the group's name. The original app also uses it as the accent \
                 for members who made this their primary group.",
                "Save colour",
                color,
            ),
            _ => (
                "RSI org tag",
                "TESTORG",
                "The organisation's SID on robertsspaceindustries.com.",
                "Save tag",
                rsi_tag,
            ),
        };
        let now = opt(g, field).unwrap_or("").to_string();
        let draft = match field {
            "slug" => &mut self.slug,
            "primaryColor" => &mut self.color,
            _ => &mut self.tag,
        };
        let mut text = draft.clone().unwrap_or_else(|| now.clone());
        let before = text.clone();
        ui.add_space(8.0);
        ui.label(label);
        let mut send = None;
        let mut look = None;
        let busy = self.busy.is_busy();
        ui.horizontal(|ui| {
            if field == "primaryColor" {
                let c = color32(&text).or_else(|| color32(DEFAULT_COLOR));
                let mut rgb = c.map_or([59, 130, 246], |c| [c.r(), c.g(), c.b()]);
                if ui.color_edit_button_srgb(&mut rgb).changed() {
                    text = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
                }
            }
            ui.add(
                egui::TextEdit::singleline(&mut text)
                    .hint_text(hint)
                    .desired_width(220.0),
            );
            let want = clean(&text);
            let changed = want
                .as_ref()
                .is_ok_and(|w| w.as_deref().unwrap_or("") != now);
            ui.add_enabled_ui(!busy && changed, |ui| {
                if secondary_button(ui, button).clicked() {
                    send = want.clone().ok();
                }
            });
            if field == "rsiTag" {
                if let Ok(Some(tag)) = &want {
                    if ghost_button(ui, "Look up on RSI").clicked() {
                        look = Some(tag.clone());
                    }
                }
            }
        });
        if text != before {
            *draft = Some(text.clone());
        }
        match clean(&text) {
            Err(e) => {
                ui.label(RichText::new(e).small().color(theme::hostile()));
            }
            Ok(Some(w)) if field == "slug" && w != text => {
                util::muted(ui, format!("Will be saved as {w}."));
            }
            Ok(None) if !now.is_empty() => {
                util::muted(ui, "Saving it empty clears it.");
            }
            Ok(_) => {
                util::muted(ui, help);
            }
        }
        Self::waiting(ui, proposals, field);
        if let Some(w) = send {
            self.save(cx, g, field, w.map_or(Value::Null, Value::String));
        }
        if let Some(tag) = look {
            // A public page on RSI's site, so only when asked for.
            let pending = cx.remote.get(&p(&format!("/rsi/orgs/{}", enc(&tag))));
            self.org_found = None;
            self.org = Some((tag, pending));
        }
    }

    fn org_ui(&mut self, ui: &mut Ui) {
        if let Some((tag, _)) = &self.org {
            util::muted(ui, format!("Looking up {tag}…"));
        }
        match &self.org_found {
            None => {}
            Some((tag, Err(e))) => {
                ui.label(RichText::new(format!("{tag}: {e}")).color(theme::hostile()));
            }
            Some((tag, Ok(org))) => {
                let mut t = format!("{} [{tag}]", opt(org, "name").unwrap_or(tag));
                if let Some(n) = org.get("memberCount").and_then(Value::as_u64) {
                    t.push_str(&format!(" · {n} members"));
                }
                ui.label(t);
            }
        }
    }

    fn pins_ui(
        &mut self,
        ui: &mut Ui,
        cx: &mut Cx<'_>,
        g: &Value,
        proposals: &[Value],
        subgroups: &[(String, String)],
    ) {
        let now = pins(g);
        let mut draft = self.pins.clone().unwrap_or_else(|| now.clone());
        ui.add_space(8.0);
        ui.label("Pinned channels");
        util::muted(
            ui,
            format!("Pinned in Chat for every member, {MAX_PINS} at most."),
        );
        let mut rows = vec![(
            format!("group:{}", s(g, "id")),
            "This group's chat".to_string(),
        )];
        rows.extend(
            subgroups
                .iter()
                .map(|(id, name)| (format!("group:{id}"), format!("Subgroup: {name}"))),
        );
        if let Some(Ok(cat)) = &self.channels_found {
            rows.extend(discord_channels(cat));
        }
        // Pins this app has no name for can still be seen and removed.
        for k in now.iter().chain(&draft) {
            if !rows.iter().any(|(key, _)| key == k) {
                rows.push((k.clone(), k.clone()));
            }
        }
        for (key, label) in &rows {
            let mut on = draft.contains(key);
            let room = on || draft.len() < MAX_PINS;
            ui.add_enabled_ui(room && !self.busy.is_busy(), |ui| {
                if ui.checkbox(&mut on, label.as_str()).changed() {
                    if on {
                        draft.push(key.clone());
                    } else {
                        draft.retain(|k| k != key);
                    }
                }
            });
        }
        match (&self.channels, &self.channels_found) {
            (Some(_), _) => {
                util::muted(ui, "Reading the Discord channels…");
            }
            (None, Some(Err(e))) => {
                ui.label(RichText::new(e).color(theme::hostile()));
            }
            (None, Some(Ok(cat))) if discord_channels(cat).is_empty() => {
                util::muted(
                    ui,
                    "No Discord channels: the bot is not connected, or can read none.",
                );
            }
            _ => {}
        }
        if draft.iter().any(|k| k.starts_with("discord:")) {
            ui.label(
                RichText::new(
                    "A pinned Discord channel is linked to this group's chat: what a member \
                     writes here is also posted in that channel when their app runs the Discord \
                     bot, so people outside the group can read it.",
                )
                .color(theme::warning()),
            );
        }
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!self.busy.is_busy() && draft != now, |ui| {
                if secondary_button(ui, "Save pinned channels").clicked() {
                    self.save(cx, g, "pinnedChannels", json!(draft));
                }
            });
            ui.add_enabled_ui(self.channels.is_none(), |ui| {
                if ghost_button(ui, "List Discord channels").clicked() {
                    self.channels = Some(cx.remote.get(&p("/discord/guilds")));
                }
            });
        });
        Self::waiting(ui, proposals, "pinnedChannels");
        self.pins = (draft != now).then_some(draft);
    }
}

/// Address, RSI organisation and pins, for everyone who sees the group.
pub fn facts_ui(ui: &mut Ui, cx: &mut Cx<'_>, g: &Value) {
    let pinned = pins(g).len();
    let tag = opt(g, "rsiTag").and_then(|t| rsi_tag(t).ok().flatten());
    if opt(g, "slug").is_none() && tag.is_none() && pinned == 0 {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        if let Some(a) = opt(g, "slug") {
            util::muted(ui, format!("Page address: {a}"));
        }
        if pinned > 0 {
            util::muted(ui, format!("Pinned channels: {pinned}"));
        }
        if let Some(t) = tag {
            if ghost_button(ui, &format!("RSI org {t}"))
                .on_hover_text("Opens the organisation's page in your browser.")
                .clicked()
            {
                cx.actions.push(Action::OpenUrl(rsi_url(&t)));
            }
        }
    });
}
