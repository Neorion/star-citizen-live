//! The profile page at `/profiles/<id>` (JS `components/ProfilePage.js`):
//! a Fabric pubkey, `discord:<id>` or other `platform:id` actor, with
//! linked identities rolled up. Shows the profile, presence and ship, the
//! RSI citizen badge, pinned files, public notes and "When they fly".
//!
//! Routes: `GET P/profiles/:id` once per open (and after a change),
//! `GET P/rsi/citizens/:handle?pubkey=` when the profile names a Star
//! Citizen handle (on feature/passport served by `functions/rsiService.js`,
//! mounted at both `/services/rsi` and `P/rsi`, same `RsiCitizen` answer), and on the user's own profile `PUT
//! /settings/sharePlaytimes {value}`. The own heatmap reads the game log
//! in process ([`gc_model::LocalApi::analytics`]), the data the JS fetched
//! from `P/analytics`.
//!
//! Other crates link here with
//! `Action::Navigate(gc_screens_fleets::profile_route(pubkey))`, which is
//! `"/profiles/<encoded id>"` (the shell opens pages only for routes that
//! start with `/`).
//!
//! With a signed-in identity the page also shows the groups both people are
//! in (`GET P/groups`) and the user's private notes (`notes.rs`).
//!
//! Not ported: the Settings gear and Identity modal on the own profile
//! (both live in the header chrome here).

use crate::notes::{bare_key, groups_with, NotesPanel, NotesProps};
use crate::util::{dec, enc, err_text, is_offline, p, plural, s, Load};
use egui::{RichText, ScrollArea, Ui};
use gc_screen::{data, Action, Cx, PageFactory, Pending, Screen, ScreenClass};
use gc_screens_local::activity_heatmap;
use gc_screens_local::model::HeatCell;
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{empty_state, ghost_button, panel, pill};
use regex::Regex;
use serde_json::{json, Value};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Page route prefix (the JS path `/profiles/:id`).
pub const PROFILE_PREFIX: &str = "/profiles/";

/// The route that opens a profile page: `"/profiles/<encoded id>"`.
pub fn profile_route(id: &str) -> String {
    format!("{PROFILE_PREFIX}{}", enc(id))
}

/// Opens `/profiles/<id>`.
pub struct ProfilePageFactory;

impl PageFactory for ProfilePageFactory {
    fn prefix(&self) -> &str {
        PROFILE_PREFIX
    }
    fn open(&self, route: &str) -> Option<Box<dyn Screen>> {
        let rest = route.strip_prefix(PROFILE_PREFIX)?;
        let seg = rest.split(['?', '#']).next().unwrap_or("");
        if seg.is_empty() || seg.contains('/') {
            return None;
        }
        Some(Box::new(ProfilePage::new(&dec(seg), route)))
    }
}

/// JS ProfilePage `shortKey`: first 10, an ellipsis, last 6.
pub fn profile_short_key(pk: &str) -> String {
    let chars: Vec<char> = pk.chars().collect();
    if chars.is_empty() {
        return "—".into();
    }
    let head: String = chars.iter().take(10).collect();
    let tail: String = chars[chars.len().saturating_sub(6)..].iter().collect();
    format!("{head}…{tail}")
}

/// JS `formatBytes`.
pub fn format_bytes(v: &Value) -> String {
    let Some(n) = v.as_f64().filter(|n| n.is_finite() && *n >= 0.0) else {
        return String::new();
    };
    if n >= 1_048_576.0 {
        format!("{:.1} MB", n / 1_048_576.0)
    } else if n >= 1024.0 {
        format!("{} KB", (n / 1024.0).round())
    } else {
        format!("{n} B")
    }
}

/// JS `formatSats`.
pub fn format_sats(v: &Value) -> String {
    let n = v.as_f64().unwrap_or(0.0).floor().max(0.0) as u64;
    if n > 0 {
        format!("{n} sats")
    } else {
        "free".into()
    }
}

/// JS `classifyProfileFileKind`: installers and app bundles are
/// applications, everything else a file.
pub fn is_application(row: &Value) -> bool {
    static RE: OnceLock<(Regex, Regex)> = OnceLock::new();
    let (ext, zip) = RE.get_or_init(|| {
        (
            Regex::new(r"(?i)\.(dmg|pkg|exe|msi|appimage|deb|rpm|apk|aab)$").unwrap(),
            Regex::new(
                r"(?i)(setup|installer|desktop|gooncitizen|win64|macos|linux|arm64).*\.zip$",
            )
            .unwrap(),
        )
    });
    let name = s(row, "name").unwrap_or("file");
    if ext.is_match(name) || zip.is_match(name) {
        return true;
    }
    s(row, "kind").map(str::to_lowercase).as_deref() == Some("application")
}

/// Heat cells (`[{d, h, n}]`) from a JSON array.
pub fn heat_cells(v: &Value) -> Vec<HeatCell> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|c| {
                    Some(HeatCell {
                        d: c.get("d")?.as_i64()?,
                        h: c.get("h")?.as_i64()?,
                        n: c.get("n").and_then(Value::as_f64).unwrap_or(1.0),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn is_fabric_pubkey(pk: &str) -> bool {
    let b = pk.as_bytes();
    b.len() == 66
        && (pk.starts_with("02") || pk.starts_with("03"))
        && b.iter().all(u8::is_ascii_hexdigit)
}

/// The 64-hex form without the parity byte (chat authors use it).
fn is_bare_key(pk: &str) -> bool {
    pk.len() == 64 && pk.bytes().all(|b| b.is_ascii_hexdigit())
}

/// A Fabric key in either form.
pub(crate) fn is_key(pk: &str) -> bool {
    is_fabric_pubkey(pk) || is_bare_key(pk)
}

/// The answer holds something about the person (the sidecar answers 200
/// with an empty profile for any key).
fn knows_person(d: &Value) -> bool {
    d["peer"].is_object()
        || d["presence"].is_object()
        || ["nickname", "bio", "scHandle", "updatedAt"]
            .iter()
            .any(|k| s(&d["profile"], k).is_some())
}

pub struct ProfilePage {
    actor: String,
    route: String,
    load: Load,
    rsi: Load,
    heat: Option<Vec<HeatCell>>,
    share: Option<bool>,
    share_op: Option<(bool, Pending)>,
    error: Option<String>,
    copied_at: Option<Instant>,
    groups: Load,
    notes: NotesPanel,
    /// Lookups of the two full keys a 64-hex route can stand for.
    probe: Vec<(String, Load)>,
}

impl ProfilePage {
    pub fn new(id: &str, route: &str) -> Self {
        ProfilePage {
            actor: id.to_string(),
            route: route.to_string(),
            load: Load::default(),
            rsi: Load::default(),
            heat: None,
            share: None,
            share_op: None,
            error: None,
            copied_at: None,
            groups: Load::default(),
            notes: NotesPanel::default(),
            probe: Vec::new(),
        }
    }

    fn path(&self) -> String {
        p(&format!("/profiles/{}", enc(&self.actor)))
    }

    /// JS `displayName`.
    fn display_name(d: &Value) -> String {
        let discord = Self::discord(d);
        s(&d["profile"], "nickname")
            .or_else(|| s(d, "meshAlias"))
            .or_else(|| s(discord, "displayName"))
            .or_else(|| s(discord, "username"))
            .map(str::to_string)
            .unwrap_or_else(|| profile_short_key(s(d, "pubkey").unwrap_or("")))
    }

    fn discord(d: &Value) -> &Value {
        if d["discord"].is_object() {
            &d["discord"]
        } else {
            &d["actor"]["discord"]
        }
    }

    fn platforms(d: &Value) -> &[Value] {
        d["actor"]["platforms"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    fn has_fabric_platform(d: &Value) -> bool {
        Self::platforms(d)
            .iter()
            .any(|p| s(p, "platform") == Some("fabric"))
    }

    /// Discord-only actors skip the Fabric-only empty notes (JS).
    fn discord_only(d: &Value) -> bool {
        !Self::has_fabric_platform(d) && s(d, "pubkey").is_some_and(|pk| pk.starts_with("discord:"))
    }

    fn kv(ui: &mut Ui, key: &str, add: impl FnOnce(&mut Ui)) {
        egui::Frame::new()
            .fill(theme::sunken())
            .stroke(theme::hairline())
            .corner_radius(theme::radius())
            .inner_margin(8.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(key).small().strong().color(theme::muted()));
                add(ui);
            });
        ui.add_space(6.0);
    }

    fn hint(ui: &mut Ui, t: &str) {
        ui.label(RichText::new(t).small().color(theme::muted()));
    }

    fn rsi_block(&self, ui: &mut Ui, cx: &mut Cx<'_>, handle: Option<&str>) {
        if let Some(raw) = self.rsi.raw() {
            let c = data(raw);
            if !c.is_object() {
                return;
            }
            let own = &raw["ownership"];
            let verified = own["verified"].as_bool() == Some(true);
            Self::kv(ui, "RSI citizen", |ui| {
                ui.horizontal_wrapped(|ui| {
                    let mut line = s(c, "displayName")
                        .or_else(|| s(c, "handle"))
                        .unwrap_or("")
                        .to_string();
                    if let Some(l) = s(c, "citizenRecordLabel") {
                        line.push_str(&format!(" · {l}"));
                    }
                    if let Some(b) = s(c, "badge") {
                        line.push_str(&format!(" · {b}"));
                    }
                    ui.label(RichText::new(line).color(theme::ink()));
                    if verified {
                        pill(ui, "verified", theme::success())
                            .on_hover_text("RSI bio contains the g00n claim for this Fabric key");
                    }
                });
                if let Some(e) = s(c, "enlisted") {
                    ui.label(RichText::new(format!("enlisted {e}")).color(theme::ink()));
                }
                if let Some(sid) = s(c, "mainOrgSid") {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("org").color(theme::ink()));
                        let name = s(c, "mainOrgName").unwrap_or(sid);
                        if ui.link(name).clicked() {
                            cx.actions.push(Action::OpenUrl(format!(
                                "https://robertsspaceindustries.com/orgs/{}",
                                enc(sid)
                            )));
                        }
                    });
                }
                if let (false, Some(claim)) = (verified, s(own, "claim")) {
                    Self::hint(ui, &format!("Unverified: RSI bio does not contain {claim}"));
                }
            });
        } else if let (Some(e), Some(_)) = (self.rsi.error(), handle) {
            Self::hint(ui, &format!("RSI lookup: {}", err_text(e)));
        }
    }

    /// Groups that list both keys as members, as far as this app knows.
    fn common_groups(&self, ui: &mut Ui, cx: &mut Cx<'_>, me: &str, them: &str) {
        let known = self.groups.value();
        let shared = known.map(|g| groups_with(g, me, Some(them)));
        Self::kv(ui, "groups in common", |ui| {
            match (shared, self.groups.error()) {
                (Some(rows), _) if rows.is_empty() => {
                    Self::hint(ui, "None that this app knows of.")
                }
                (Some(rows), _) => {
                    ui.horizontal_wrapped(|ui| {
                        for (id, name) in rows {
                            if ui.link(name).clicked() {
                                cx.actions
                                    .push(Action::Navigate(format!("/groups/{}", enc(&id))));
                            }
                        }
                    });
                }
                (None, Some(e)) => Self::hint(ui, &format!("Not loaded: {}", err_text(e))),
                (None, None) => Self::hint(ui, "Loading…"),
            }
        });
    }

    fn shared_stats(d: &Value) -> Option<String> {
        let mut bits = Vec::new();
        if s(&d["peering"], "string").is_some() {
            bits.push("connection".to_string());
        }
        let play = &d["playtimes"];
        if let Some(cells) = play["cells"].as_array().filter(|c| !c.is_empty()) {
            let n = play["sampleCount"].as_f64().unwrap_or(cells.len() as f64);
            bits.push(if n > 0.0 {
                format!("play times ({n} samples)")
            } else {
                "play times".into()
            });
        }
        let files = d["files"]["files"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if !files.is_empty() {
            let apps = files.iter().filter(|f| is_application(f)).count();
            bits.push(plural(files.len() as u64, "pinned file", "pinned files"));
            if apps > 0 {
                bits.push(plural(apps as u64, "desktop app", "desktop apps"));
            }
        }
        let notes = Self::notes(d);
        if !notes.is_empty() {
            bits.push(plural(notes.len() as u64, "public note", "public notes"));
        }
        (!bits.is_empty()).then(|| bits.join(" · "))
    }

    fn notes(d: &Value) -> &[Value] {
        d["notes"]["notes"]
            .as_array()
            .or_else(|| d["notes"].as_array())
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    fn file_rows(ui: &mut Ui, cx: &mut Cx<'_>, rows: &[&Value]) {
        for f in rows {
            ui.horizontal_wrapped(|ui| {
                let name = s(f, "name").unwrap_or("file");
                let href = s(f, "href")
                    .filter(|h| h.starts_with('/'))
                    .map(str::to_string)
                    .or_else(|| s(f, "id").map(|id| format!("/files/{}", enc(id))));
                match href {
                    Some(h) => {
                        if ui.link(RichText::new(name).strong()).clicked() {
                            cx.actions.push(Action::Navigate(h));
                        }
                    }
                    None => {
                        ui.label(RichText::new(name).strong().color(theme::ink()));
                    }
                }
                let meta = [
                    format_bytes(&f["size"]),
                    format_sats(&f["purchasePriceSats"]),
                    s(f, "mime").unwrap_or("").to_string(),
                ]
                .into_iter()
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
                ui.label(
                    RichText::new(meta)
                        .small()
                        .family(theme::mono())
                        .color(theme::muted()),
                );
            });
        }
    }

    fn files(ui: &mut Ui, cx: &mut Cx<'_>, d: &Value, me: bool) {
        let files: Vec<&Value> = d["files"]["files"]
            .as_array()
            .map(|a| a.iter().collect())
            .unwrap_or_default();
        if files.is_empty() {
            if me {
                Self::hint(
                    ui,
                    "Nothing pinned yet. Open an installer (or any file) and pin it to your \
                     profile; Federation groups see those listings on this identity.",
                );
            } else if !Self::discord_only(d) {
                Self::hint(ui, "This player has not pinned files to their profile.");
            }
            return;
        }
        let (apps, other): (Vec<&Value>, Vec<&Value>) =
            files.into_iter().partition(|f| is_application(f));
        if !apps.is_empty() {
            ui.label(
                RichText::new("Desktop applications")
                    .strong()
                    .color(theme::ink()),
            );
            Self::hint(
                ui,
                if me {
                    "Installers you pinned so Federation groups can run this desktop from your identity."
                } else {
                    "Installers they pinned for Federation groups."
                },
            );
            Self::file_rows(ui, cx, &apps);
        }
        if !other.is_empty() {
            ui.label(RichText::new("Pinned files").strong().color(theme::ink()));
            Self::file_rows(ui, cx, &other);
        }
        if me {
            Self::hint(
                ui,
                "Listings are names, sizes and prices, not the file bytes.",
            );
        }
    }

    fn public_notes(ui: &mut Ui, d: &Value, me: bool) {
        let notes = Self::notes(d);
        if notes.is_empty() {
            if me {
                Self::hint(
                    ui,
                    "No public notes yet. Pin a note to publish a warning, note or comment on \
                     this profile for Federation groups.",
                );
            } else if !Self::discord_only(d) {
                Self::hint(ui, "No public notes on this profile.");
            }
            return;
        }
        ui.label(RichText::new("Public notes").strong().color(theme::ink()));
        if !me {
            Self::hint(ui, "Warnings, notes and comments pinned to this profile.");
        }
        for n in notes {
            egui::Frame::new()
                .fill(theme::sunken())
                .stroke(theme::hairline())
                .corner_radius(theme::radius())
                .inner_margin(8.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(s(n, "body").unwrap_or("")).color(theme::ink()));
                    if me {
                        let meta = [
                            s(n, "subjectHandle").map(str::to_string),
                            s(n, "author")
                                .map(|a| format!("{}…", a.chars().take(10).collect::<String>())),
                        ]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" · ");
                        if !meta.is_empty() {
                            Self::hint(ui, &meta);
                        }
                    }
                });
        }
        if me {
            Self::hint(
                ui,
                "Pinned notes gossip with groups you belong to, not the whole mesh.",
            );
        }
    }

    fn identities(ui: &mut Ui, cx: &mut Cx<'_>, d: &Value) {
        let platforms = Self::platforms(d);
        let discord = Self::discord(d);
        let cluster = &d["actor"]["cluster"];
        if platforms.is_empty() && !discord.is_object() && !cluster.is_object() {
            return;
        }
        ui.add_space(6.0);
        Self::hint(
            ui,
            "Identities across Fabric, Discord and other chat networks roll up here.",
        );
        if !platforms.is_empty() {
            ui.horizontal_wrapped(|ui| {
                for pl in platforms {
                    let key = s(pl, "key").unwrap_or("");
                    let platform = s(pl, "platform").unwrap_or("");
                    let native = s(pl, "nativeId").unwrap_or("");
                    let shown = s(pl, "handle").map(str::to_string).unwrap_or_else(|| {
                        if platform == "fabric" {
                            profile_short_key(native)
                        } else {
                            native.to_string()
                        }
                    });
                    let href = s(pl, "href")
                        .filter(|h| h.starts_with('/'))
                        .map(str::to_string)
                        .unwrap_or_else(|| profile_route(key));
                    let r = ui
                        .link(format!("{} {shown}", platform.to_uppercase()))
                        .on_hover_text(key);
                    if r.clicked() && !key.is_empty() {
                        cx.actions.push(Action::Navigate(href));
                    }
                }
            });
        }
        if let Some(guilds) = discord["guilds"].as_array().filter(|g| !g.is_empty()) {
            let names = guilds
                .iter()
                .filter_map(|g| s(g, "name").or_else(|| s(g, "id")))
                .collect::<Vec<_>>()
                .join(", ");
            Self::hint(ui, &format!("Discord servers: {names}"));
        }
        if let Some(members) = cluster["members"].as_array().filter(|m| m.len() > 1) {
            Self::hint(ui, &format!("Linked signers ({})", members.len()));
            Self::hint(ui, &Self::member_keys(members));
        }
    }

    fn member_keys(members: &[Value]) -> String {
        members
            .iter()
            .filter_map(Value::as_str)
            .map(|pk| format!("{}…", pk.chars().take(16).collect::<String>()))
            .collect::<Vec<_>>()
            .join(" · ")
    }

    fn presence(ui: &mut Ui, d: &Value, has_fabric: bool) {
        let pres = &d["presence"];
        if !pres.is_object() {
            if has_fabric {
                Self::hint(ui, "No online status shared (opt-in PeerPresence).");
            }
            return;
        }
        Self::kv(ui, "presence", |ui| {
            let mut line = if pres["online"].as_bool() == Some(true) {
                "online".to_string()
            } else {
                "offline".to_string()
            };
            if let Some(t) = s(pres, "statusText") {
                line.push_str(&format!(" · {t}"));
            }
            ui.label(RichText::new(line).color(theme::ink()));
            let ship = &pres["ship"];
            if let Some(n) = s(ship, "name").or_else(|| s(ship, "slug")) {
                let mut l = format!("ship {n}");
                if let Some(t) = s(ship, "type") {
                    l.push_str(&format!(" · {t}"));
                }
                if s(ship, "source") == Some("override") {
                    l.push_str(" (manual)");
                }
                ui.label(RichText::new(l).color(theme::ink()));
            }
            let loc = &pres["location"];
            if let Some(n) = s(loc, "name").or_else(|| s(loc, "slug")) {
                let mut l = format!("location {n}");
                if let Some(sys) = s(loc, "system") {
                    l.push_str(&format!(" · {sys}"));
                }
                ui.label(RichText::new(l).color(theme::ink()));
            }
            let dest = &pres["destination"];
            if let Some(n) = s(dest, "name").or_else(|| s(dest, "slug")) {
                ui.label(RichText::new(format!("destination {n}")).color(theme::ink()));
            }
        });
    }

    fn activity(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, d: &Value, me: bool) {
        if me {
            panel(ui, "When you fly", |ui| {
                Self::hint(
                    ui,
                    "Day and hour; brighter = busier. Publishing shares a weekday × hour grid \
                     with Federation groups, not missions or sessions.",
                );
                match &self.heat {
                    Some(cells) => {
                        activity_heatmap(ui, cells);
                    }
                    None => Self::hint(ui, "No game-log activity read yet."),
                }
                if cx.gates.offline {
                    return;
                }
                ui.add_space(6.0);
                let mut on = self.share.unwrap_or(false);
                let r = ui.add_enabled(
                    self.share_op.is_none(),
                    egui::Checkbox::new(
                        &mut on,
                        "Publish when I fly to Federation groups I belong to",
                    ),
                );
                if r.changed() {
                    let prev = self.share.unwrap_or(false);
                    self.share = Some(on);
                    self.error = None;
                    let pending = cx
                        .remote
                        .put("/settings/sharePlaytimes", &json!({ "value": on }));
                    self.share_op = Some((prev, pending));
                }
                Self::hint(
                    ui,
                    if self.share == Some(true) {
                        "Group members can see this schedule on this profile."
                    } else {
                        "Off: this heatmap stays on this machine."
                    },
                );
            });
            return;
        }
        let cells = heat_cells(&d["playtimes"]["cells"]);
        if cells.is_empty() {
            if Self::discord_only(d) {
                return;
            }
            panel(ui, "When they fly", |ui| {
                Self::hint(ui, "This player has not shared when they fly.");
            });
            return;
        }
        panel(ui, "When they fly", |ui| {
            Self::hint(
                ui,
                "Common fly times they opted to publish to a Federation group.",
            );
            activity_heatmap(ui, &cells);
        });
    }

    /// The sidecar files profiles and presence under the full key (02/03 +
    /// 64 hex), so a page opened with the 64-hex form finds little. Look up
    /// the full key and show that one instead.
    fn find_full_key(&mut self, cx: &mut Cx<'_>, d: &Value) {
        if !is_bare_key(&self.actor) || d["self"] == true {
            return;
        }
        if let Some(pk) = s(&d["peer"], "pubkey").filter(|k| is_fabric_pubkey(k)) {
            self.actor = pk.to_string();
            return;
        }
        for parity in ["02", "03"] {
            let key = format!("{parity}{}", self.actor);
            let mut load = Load::default();
            load.ensure(cx.remote, &p(&format!("/profiles/{}", enc(&key))));
            self.probe.push((key, load));
        }
    }

    fn poll(&mut self, cx: &mut Cx<'_>) {
        for (_, l) in &mut self.probe {
            l.poll();
        }
        if let Some((key, _)) = self
            .probe
            .iter()
            .find(|(_, l)| l.value().is_some_and(knows_person))
        {
            self.actor = key.clone();
        }
        if is_fabric_pubkey(&self.actor) || self.probe.iter().all(|(_, l)| !l.loading()) {
            self.probe.clear();
        }
        // A new key means a new path.
        let path = self.path();
        self.load.ensure(cx.remote, &path);
        if self.load.poll() {
            if let Some(d) = self.load.value().cloned() {
                self.find_full_key(cx, &d);
                self.share = Some(d["sharePlaytimes"].as_bool() == Some(true));
                let me = d["self"].as_bool() == Some(true);
                if me && self.heat.is_none() {
                    // The own heatmap comes from the local game log.
                    self.heat = cx
                        .local
                        .analytics()
                        .ok()
                        .map(|a| heat_cells(&data(&a)["heatcells"]));
                }
                match s(&d["profile"], "scHandle") {
                    Some(h) => {
                        let pk = s(&d, "pubkey").or_else(|| s(&d["profile"], "pubkey"));
                        let mut path = p(&format!("/rsi/citizens/{}", enc(h)));
                        if let Some(pk) = pk {
                            path.push_str(&format!("?pubkey={}", enc(pk)));
                        }
                        self.rsi.ensure(cx.remote, &path);
                    }
                    None => self.rsi.reset(),
                }
            }
        }
        self.rsi.poll();
        if let Some((prev, pend)) = self.share_op.as_mut() {
            if let Some(r) = pend.take() {
                let prev = *prev;
                self.share_op = None;
                match r {
                    Ok(_) => {
                        cx.actions.push(Action::SettingsChanged);
                        let path = self.path();
                        self.load.reload(cx.remote, &path);
                    }
                    Err(e) => {
                        self.share = Some(prev);
                        self.error = Some(err_text(&e));
                    }
                }
            }
        }
    }
}

impl Screen for ProfilePage {
    fn id(&self) -> &str {
        &self.route
    }
    fn title(&self) -> &str {
        &self.actor
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Sidecar
    }

    fn draws_back(&self) -> bool {
        true
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if ghost_button(ui, "← Back").clicked() {
            cx.actions.push(Action::Back);
        }
        let offline = |ui: &mut Ui| {
            empty_state(
                ui,
                "Profiles need the sidecar",
                "Profiles, presence and shared play times come from the sidecar, which is not running.",
                Some("Retry"),
            )
            .is_some_and(|r| r.clicked())
        };
        if cx.remote.is_offline() {
            offline(ui);
            return;
        }
        self.poll(cx);

        if let (Some(e), None) = (self.load.error(), self.load.value()) {
            if is_offline(e) {
                if offline(ui) {
                    self.load.reset();
                }
            } else {
                ui.label(RichText::new(err_text(e)).color(theme::hostile()));
            }
            return;
        }
        let Some(d) = self.load.value().cloned() else {
            ui.label(RichText::new("Loading profile…").color(theme::muted()));
            return;
        };
        let me = d["self"].as_bool() == Some(true)
            || (is_key(s(&d, "pubkey").unwrap_or(""))
                && cx.gates.identity.as_ref().is_some_and(|i| {
                    bare_key(&i.pubkey) == bare_key(s(&d, "pubkey").unwrap_or(""))
                }));
        let profile = &d["profile"];
        let discord = Self::discord(&d).clone();
        let fabric_plat = Self::has_fabric_platform(&d);
        let pubkey = s(&d, "pubkey").unwrap_or("").to_string();
        let has_fabric = fabric_plat || is_key(&pubkey) || me;
        let name = Self::display_name(&d);
        let identity_key = s(&d["actor"]["requested"], "key")
            .map(str::to_string)
            .unwrap_or_else(|| pubkey.clone());
        let handle = s(profile, "scHandle").map(str::to_string);

        // Groups and notes belong to the signed-in identity.
        let my_key = cx
            .gates
            .identity
            .as_ref()
            .filter(|_| cx.gates.allows(ScreenClass::Fabric))
            .map(|i| i.pubkey.clone());
        if my_key.is_some() {
            self.groups.ensure(cx.remote, &p("/groups"));
            self.groups.poll();
        }

        ScrollArea::vertical()
            .id_salt("gc-profile-page")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if let Some(e) = &self.error {
                    ui.label(RichText::new(e).color(theme::hostile()));
                }
                // Hero.
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(&name)
                            .font(egui::FontId::new(20.0, theme::display()))
                            .color(theme::ink()),
                    );
                    if me {
                        pill(ui, "you", theme::accent_ink());
                    }
                    if discord.is_object() && !fabric_plat {
                        pill(ui, "discord", theme::muted());
                    }
                    let pres = &d["presence"];
                    if pres.is_object() {
                        if pres["online"].as_bool() == Some(true) {
                            pill(ui, "online", theme::success());
                        } else {
                            pill(ui, "offline", theme::muted());
                        }
                    }
                });
                ui.label(
                    RichText::new(&identity_key)
                        .small()
                        .family(theme::mono())
                        .color(theme::muted()),
                );
                // The Chat tab opens this conversation (`chat.open`, read by
                // gc-screens-social); nothing is sent.
                if ghost_button(ui, "Message").clicked() {
                    cx.prefs.set("chat.open", json!({ "person": identity_key }));
                    cx.actions.push(Action::Navigate("chat".into()));
                }
                ui.add_space(10.0);

                panel(ui, "Profile", |ui| {
                    let nick = s(profile, "nickname")
                        .or_else(|| s(&d, "meshAlias"))
                        .or_else(|| s(&discord, "displayName"))
                        .unwrap_or("—")
                        .to_string();
                    Self::kv(ui, "nickname", |ui| {
                        ui.label(RichText::new(nick).color(theme::ink()));
                    });
                    if has_fabric {
                        Self::kv(ui, "Star Citizen handle", |ui| match &handle {
                            Some(h) => {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(h).color(theme::ink()));
                                    let checked = self
                                        .rsi
                                        .raw()
                                        .is_some_and(|r| r["ownership"]["verified"] == true);
                                    if !checked {
                                        pill(ui, "claimed", theme::warning()).on_hover_text(
                                            "This person says the handle is theirs. Their RSI \
                                             page has not confirmed it.",
                                        );
                                    }
                                    if ui.link("RSI ↗").clicked() {
                                        cx.actions.push(Action::OpenUrl(format!(
                                            "https://robertsspaceindustries.com/citizens/{}",
                                            enc(h)
                                        )));
                                    }
                                });
                            }
                            None => {
                                ui.label(RichText::new("—").color(theme::ink()));
                            }
                        });
                    }
                    self.rsi_block(ui, cx, handle.as_deref());
                    if let Some(k) = my_key.as_deref().filter(|_| !me && has_fabric) {
                        self.common_groups(ui, cx, k, &pubkey);
                    }
                    if let Some(stats) = Self::shared_stats(&d) {
                        Self::kv(ui, "shared", |ui| {
                            ui.label(RichText::new(stats).color(theme::ink()));
                        });
                    }
                    let peering = s(&d["peering"], "string").map(str::to_string);
                    match peering {
                        Some(ps) => {
                            let signaling = d["peering"]["signaling"].as_bool() == Some(true);
                            let copied = self
                                .copied_at
                                .is_some_and(|t| cx.now.saturating_duration_since(t) < Duration::from_millis(1500));
                            let mut clicked = false;
                            Self::kv(ui, "connection", |ui| {
                                ui.label(
                                    RichText::new(&ps)
                                        .small()
                                        .family(theme::mono())
                                        .color(theme::ink()),
                                );
                                let label = if copied { "Copied" } else { "Copy peering string" };
                                clicked = ui
                                    .button(label)
                                    .on_hover_text("Copy pubkey@host:port for a native Fabric dial")
                                    .clicked();
                                Self::hint(
                                    ui,
                                    if signaling {
                                        "Shared connection string for browsers (WebRTC on this site). Native nodes dial Fabric TCP when advertised."
                                    } else {
                                        "Shared connection string for a native Fabric dial (pubkey@host:port)."
                                    },
                                );
                            });
                            if clicked {
                                ui.ctx().copy_text(ps.clone());
                                self.copied_at = Some(cx.now);
                                ui.ctx().request_repaint_after(Duration::from_millis(1500));
                            }
                        }
                        None if me => Self::hint(
                            ui,
                            "No dialable peering string yet. Enter a public host to advertise under \
                             Network, Peers so others can dial you as pubkey@host:port.",
                        ),
                        None if has_fabric => Self::hint(ui, "No connection string shared."),
                        None => {}
                    }
                    match s(profile, "bio") {
                        Some(bio) => {
                            Self::hint(ui, "Bio");
                            ui.label(RichText::new(bio).color(theme::ink()));
                        }
                        None if has_fabric => Self::hint(ui, "No bio published yet."),
                        None => {}
                    }
                    Self::presence(ui, &d, has_fabric);
                    Self::identities(ui, cx, &d);
                    let linked = &d["linkedDevice"];
                    if linked.is_object() {
                        let members = linked["members"].as_array().filter(|m| !m.is_empty());
                        let what = match members {
                            Some(m) => format!("{} apps", m.len()),
                            None => s(linked, "label")
                                .or_else(|| s(linked, "peerFabricId"))
                                .unwrap_or("")
                                .to_string(),
                        };
                        Self::hint(ui, &format!("Identity cluster: {what}"));
                        if let Some(m) = members {
                            Self::hint(ui, &Self::member_keys(m));
                        }
                    }
                    ui.add_space(8.0);
                    Self::files(ui, cx, &d, me);
                    ui.add_space(8.0);
                    Self::public_notes(ui, &d, me);
                });
                ui.add_space(10.0);
                if let Some(k) = my_key.as_deref() {
                    let mine = self
                        .groups
                        .value()
                        .map(|g| groups_with(g, k, None))
                        .unwrap_or_default();
                    self.notes.show(
                        ui,
                        cx,
                        &NotesProps {
                            subject: &identity_key,
                            name: &name,
                            mine: me,
                            me: k,
                            groups: &mine,
                        },
                    );
                    ui.add_space(10.0);
                }
                self.activity(ui, cx, &d, me);
            });
    }
}
