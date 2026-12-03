//! The Fleets tab (JS `components/Fleet.js`): personal rosters, custom or
//! imported from a Starjump / FleetViewer export, edited against the ship
//! catalog, and shared to peers or groups through Fabric.
//!
//! Routes (screens.md section 2.1, server.md rows 31 and 36-42):
//! `GET P/fleets?scope=`, `GET P/fleets/samples`, `GET P/ships?q=&limit=30`,
//! `GET|PATCH|DELETE P/fleets/:id`, `POST P/fleets`, `POST
//! P/fleets/:id/ships`, `POST P/fleets/:id/share`; with a signed-in
//! identity also `GET P/groups` and the presence routes (`P/presence`,
//! `P/presence/roster`, every 30 s while shown).
//!
//! Lists load once and again after every change or on Refresh (no timer,
//! as in the JS). Import uses the shell's file picker
//! ([`Action::Pick`]); the file is read and checked off the UI thread
//! ([`crate::roster::preview_import`]) and sent as `{json, sourceFile}`,
//! the same fields the JS file input sends, so the sidecar names it and
//! takes the pilot from the file name as Electron's native import does.

use crate::model::{short_key, Fleet, Sample, Visibility};
use crate::roster::{
    filter_sort_ships, list_owners, preview_import, Consolidate, ImportPreview, RosterFilter,
    ShipLine, SortBy, OWNER_NONE,
};
use crate::ship_picker::{hit_row, ShipSearch};
use crate::util::{enc, err_text, is_offline, p, plural, s, Load};
use egui::{RichText, ScrollArea, Ui, Vec2};
use gc_screen::{
    data, Action, Cx, Pending, PickKind, Poller, Screen, ScreenClass, ShellEvent, Toast,
};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{
    button, empty_state, ghost_button, panel, pill, primary_button, ButtonKind,
};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

/// Tab id (the JS hash route `#fleet`).
pub const FLEET_TAB_ID: &str = "fleet";
/// Ship search: 30 hits, 180 ms typing delay (JS `searchShips`).
pub const SEARCH_LIMIT: usize = 30;
pub const SEARCH_DELAY: Duration = Duration::from_millis(180);
/// Presence refresh while shown (JS: 30 s).
pub const PRESENCE_EVERY: Duration = Duration::from_secs(30);
/// Largest export file the import reads.
pub const IMPORT_MAX_BYTES: u64 = 64 * 1024 * 1024;

static NEXT_PICK: AtomicU64 = AtomicU64::new(0x464c_5400_0000);

/// Which fleets the list shows (`?scope=`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scope {
    #[default]
    All,
    Mine,
    Shared,
    Public,
}

impl Scope {
    pub const ALL: [Scope; 4] = [Scope::All, Scope::Mine, Scope::Shared, Scope::Public];
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::All => "all",
            Scope::Mine => "mine",
            Scope::Shared => "shared",
            Scope::Public => "public",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Scope::All => "All",
            Scope::Mine => "Mine",
            Scope::Shared => "Shared",
            Scope::Public => "Public",
        }
    }
}

/// `P/fleets?scope=<scope>`.
pub fn list_path(scope: Scope) -> String {
    p(&format!("/fleets?scope={}", scope.as_str()))
}

/// `P/fleets/<id>` (+ `rest`).
pub fn fleet_path(id: &str, rest: &str) -> String {
    p(&format!("/fleets/{}{rest}", enc(id)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpKind {
    Import,
    Create,
    Ships,
    Save,
    SharePatch,
    Share,
    Delete,
}

struct Op {
    kind: OpKind,
    pending: Pending,
}

/// The roster filter controls (strings as typed for the quantity bounds).
#[derive(Default)]
struct RosterUi {
    q: String,
    owner: Option<String>,
    min: String,
    max: String,
    sort: SortBy,
    consolidate: Consolidate,
}

impl RosterUi {
    fn filter(&self) -> RosterFilter {
        let bound = |t: &str| t.trim().parse::<f64>().ok().map(|f| f.floor() as i64);
        RosterFilter {
            q: self.q.clone(),
            owner: self.owner.clone(),
            min_count: bound(&self.min),
            max_count: bound(&self.max),
            sort: self.sort,
            consolidate: self.consolidate,
        }
    }
}

pub struct FleetScreen {
    scope: Scope,
    list: Load,
    samples: Load,
    groups: Load,
    presence: Poller,
    presence_roster: Poller,
    search: ShipSearch,
    selected: Option<String>,
    detail: Option<Fleet>,
    detail_load: Option<Pending>,
    name: String,
    visibility: Visibility,
    group_ids: Vec<String>,
    roster: RosterUi,
    add_owner: String,
    new_fleet_name: String,
    op: Option<Op>,
    error: Option<String>,
    notice: Option<String>,
    browse_groups: Vec<String>,
    confirm_delete: bool,
    pick: Option<u64>,
    picked: Option<String>,
    reading: Option<Receiver<Result<ImportPreview, String>>>,
    ctx: Option<egui::Context>,
    started: bool,
}

impl Default for FleetScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl FleetScreen {
    pub fn new() -> Self {
        FleetScreen {
            scope: Scope::All,
            list: Load::default(),
            samples: Load::default(),
            groups: Load::default(),
            presence: Poller::new(p("/presence"), PRESENCE_EVERY),
            presence_roster: Poller::new(p("/presence/roster"), PRESENCE_EVERY),
            search: ShipSearch::new(SEARCH_LIMIT, SEARCH_DELAY),
            selected: None,
            detail: None,
            detail_load: None,
            name: String::new(),
            visibility: Visibility::Private,
            group_ids: Vec::new(),
            roster: RosterUi::default(),
            add_owner: String::new(),
            new_fleet_name: "My fleet".into(),
            op: None,
            error: None,
            notice: None,
            browse_groups: Vec::new(),
            confirm_delete: false,
            pick: None,
            picked: None,
            reading: None,
            ctx: None,
            started: false,
        }
    }

    fn busy(&self) -> bool {
        self.op.is_some() || self.reading.is_some()
    }

    fn reload(&mut self, cx: &Cx<'_>) {
        self.list.reload(cx.remote, &list_path(self.scope));
        self.samples.reload(cx.remote, &p("/fleets/samples"));
        if cx.gates.allows(ScreenClass::Fabric) {
            self.groups.reload(cx.remote, &p("/groups"));
        }
    }

    fn select(&mut self, cx: &Cx<'_>, id: &str) {
        self.selected = Some(id.to_string());
        self.error = None;
        self.confirm_delete = false;
        self.detail_load = Some(cx.remote.get(&fleet_path(id, "")));
    }

    fn start(&mut self, kind: OpKind, pending: Pending) {
        self.error = None;
        if kind != OpKind::Ships {
            self.notice = None;
        }
        self.op = Some(Op { kind, pending });
    }

    fn import(&mut self, cx: &Cx<'_>, body: Value) {
        let pending = cx.remote.post(&p("/fleets"), &body);
        self.start(OpKind::Import, pending);
    }

    fn create(&mut self, cx: &Cx<'_>) {
        let name = self.new_fleet_name.trim();
        let name = if name.is_empty() { "My fleet" } else { name };
        let body = json!({"custom": true, "name": name, "ships": [], "visibility": "private"});
        let pending = cx.remote.post(&p("/fleets"), &body);
        self.start(OpKind::Create, pending);
    }

    fn ship_op(&mut self, cx: &Cx<'_>, op: Value) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let pending = cx.remote.post(&fleet_path(&id, "/ships"), &op);
        self.start(OpKind::Ships, pending);
    }

    /// JS `addShip`: one more of this hull for the chosen owner.
    fn add_ship(&mut self, cx: &Cx<'_>, ship: &crate::model::CatalogShip) {
        let owner = Some(self.add_owner.trim()).filter(|o| !o.is_empty());
        let existing = self.detail.as_ref().and_then(|d| {
            d.ships
                .iter()
                .find(|l| l.slug == ship.slug && l.variant.is_none() && l.owner.as_deref() == owner)
        });
        let count = existing.map(|l| l.qty() + 1).unwrap_or(1);
        self.ship_op(
            cx,
            json!({
                "slug": ship.slug,
                "name": ship.name,
                "manufacturer": ship.manufacturer,
                "type": ship.kind,
                "size": ship.size,
                "owner": owner,
                "count": count,
            }),
        );
    }

    fn meta_body(&self) -> Value {
        json!({
            "name": self.name,
            "visibility": self.visibility.as_str(),
            "groupIds": self.group_ids,
        })
    }

    fn save(&mut self, cx: &Cx<'_>) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let pending = cx.remote.request(
            gc_screen::Method::Patch,
            &fleet_path(&id, ""),
            Some(&self.meta_body()),
        );
        self.start(OpKind::Save, pending);
    }

    /// JS `share`: save name, visibility and groups, then publish.
    fn share(&mut self, cx: &Cx<'_>) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        if self.visibility == Visibility::Groups && self.group_ids.is_empty() {
            self.error = Some("Select at least one group to share into".into());
            return;
        }
        self.browse_groups.clear();
        let pending = cx.remote.request(
            gc_screen::Method::Patch,
            &fleet_path(&id, ""),
            Some(&self.meta_body()),
        );
        self.start(OpKind::SharePatch, pending);
    }

    fn delete(&mut self, cx: &Cx<'_>) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        self.confirm_delete = false;
        let pending = cx.remote.delete(&fleet_path(&id, ""));
        self.start(OpKind::Delete, pending);
    }

    fn set_detail(&mut self, f: Fleet, reset_form: bool) {
        if reset_form {
            self.name = f.name.clone();
            self.visibility = f.visibility;
            self.group_ids = f.group_ids.clone();
            self.roster = RosterUi::default();
        }
        self.detail = Some(f);
    }

    fn poll_detail(&mut self) {
        let Some(p) = self.detail_load.as_mut() else {
            return;
        };
        let Some(r) = p.take() else { return };
        self.detail_load = None;
        match r {
            Ok(v) => match Fleet::from_value(data(&v)) {
                Some(f) => self.set_detail(f, true),
                None => self.error = Some("Fleet not found".into()),
            },
            Err(e) => {
                self.error = Some(err_text(&e));
                // Keep the list row so the panel is not blank (JS `detail: row`).
                let id = self.selected.clone().unwrap_or_default();
                if let Some(row) = self.list_rows().into_iter().find(|f| f.id == id) {
                    self.set_detail(row, true);
                }
            }
        }
    }

    fn poll_op(&mut self, cx: &mut Cx<'_>) {
        let Some(op) = self.op.as_mut() else { return };
        let Some(r) = op.pending.take() else { return };
        let kind = op.kind;
        self.op = None;
        let v = match r {
            Ok(v) => v,
            Err(e) => {
                self.error = Some(err_text(&e));
                return;
            }
        };
        let body = data(&v).clone();
        match kind {
            OpKind::Import | OpKind::Create => {
                let name = s(&body, "name").unwrap_or("fleet").to_string();
                self.notice = Some(if kind == OpKind::Import {
                    format!(
                        "Imported “{name}” · {}",
                        plural(body["shipCount"].as_u64().unwrap_or(0), "ship", "ships")
                    )
                } else {
                    format!("Created “{name}”: add ships from the catalog")
                });
                self.reload(cx);
                if let Some(id) = s(&body, "id").map(str::to_string) {
                    self.select(cx, &id);
                }
            }
            OpKind::Ships => {
                if let Some(f) = Fleet::from_value(&body) {
                    self.set_detail(f, false);
                }
                self.notice = None;
                self.reload(cx);
            }
            OpKind::Save => {
                self.notice = Some("Fleet updated".into());
                if let Some(f) = Fleet::from_value(&body) {
                    self.set_detail(f, false);
                }
                self.reload(cx);
            }
            OpKind::SharePatch => {
                if let Some(f) = Fleet::from_value(&body) {
                    self.set_detail(f, false);
                }
                let Some(id) = self.selected.clone() else {
                    return;
                };
                let req = json!({
                    "visibility": self.visibility.as_str(),
                    "groupIds": self.group_ids,
                    "includeExport": true,
                });
                let pending = cx.remote.post(&fleet_path(&id, "/share"), &req);
                self.op = Some(Op {
                    kind: OpKind::Share,
                    pending,
                });
            }
            OpKind::Share => {
                let published = &body["published"];
                let mut bits = Vec::new();
                if published["peers"].as_bool() == Some(true) {
                    bits.push("peers".to_string());
                }
                if published["public"].as_bool() == Some(true) {
                    bits.push("public".to_string());
                }
                let groups: Vec<String> = published["groups"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                if !groups.is_empty() {
                    bits.push(format!("{} group(s)", groups.len()));
                }
                self.notice = Some(if !bits.is_empty() {
                    format!("Shared to {}", bits.join(" · "))
                } else if self.visibility == Visibility::Private {
                    "Saved as private (not published)".into()
                } else {
                    "Share recorded".into()
                });
                self.browse_groups = groups;
                if let Some(f) = Fleet::from_value(&body["fleet"]) {
                    self.set_detail(f, false);
                }
                self.reload(cx);
            }
            OpKind::Delete => {
                self.selected = None;
                self.detail = None;
                self.notice = Some("Fleet deleted".into());
                cx.actions.push(Toast::ok("Fleet deleted"));
                self.reload(cx);
            }
        }
    }

    fn poll_reading(&mut self, cx: &Cx<'_>) {
        let Some(rx) = self.reading.as_ref() else {
            return;
        };
        let r = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Could not read the file".into()),
        };
        self.reading = None;
        match r {
            Ok(prev) => self.import(
                cx,
                json!({"json": prev.json, "sourceFile": prev.source_file}),
            ),
            Err(e) => self.error = Some(e),
        }
    }

    fn list_rows(&self) -> Vec<Fleet> {
        self.list.value().map(Fleet::list).unwrap_or_default()
    }

    fn group_rows(&self) -> Vec<(String, String)> {
        let Some(v) = self.groups.value() else {
            return Vec::new();
        };
        v.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|g| {
                        let id = s(g, "id")?.to_string();
                        let name = s(g, "name").unwrap_or(&id).to_string();
                        Some((id, name))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    // ----- drawing -----

    fn presence_block(&self, ui: &mut Ui) {
        let Some(pres) = self.presence.value().map(data) else {
            return;
        };
        if self.presence.error().is_some() || !pres.is_object() {
            return;
        }
        let online = pres["online"].as_bool() == Some(true);
        let ship = &pres["presence"]["ship"];
        let settings = &pres["settings"];
        egui::Frame::new()
            .fill(theme::SUNKEN)
            .stroke(theme::hairline())
            .corner_radius(theme::RADIUS)
            .inner_margin(8.0)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if online {
                        pill(ui, "you · online", theme::SUCCESS);
                    } else {
                        pill(ui, "you · offline", theme::MUTED);
                    }
                    match s(ship, "name").or_else(|| s(ship, "slug")) {
                        Some(name) => {
                            let how = if s(ship, "source") == Some("override") {
                                "(manual)"
                            } else {
                                "(autodetect)"
                            };
                            let kind = s(ship, "type")
                                .map(|t| format!(" · {t}"))
                                .unwrap_or_default();
                            ui.label(
                                RichText::new(format!("Flying {name}{kind} {how}"))
                                    .color(theme::INK),
                            );
                        }
                        None => {
                            ui.label(RichText::new("No ship published yet").color(theme::MUTED));
                        }
                    }
                    if settings["sharePresence"].as_bool() == Some(true) {
                        let to = s(settings, "presenceVisibility").unwrap_or("peers");
                        pill(ui, &format!("sharing → {to}"), theme::ACCENT_INK);
                    } else {
                        pill(ui, "presence private", theme::MUTED);
                    }
                });
                let roster = self.presence_roster.value().map(data);
                let others: Vec<(String, &Value)> = roster
                    .and_then(Value::as_object)
                    .map(|m| {
                        m.iter()
                            .filter(|(_, v)| v["online"].as_bool() == Some(true))
                            .map(|(k, v)| (k.clone(), v))
                            .collect()
                    })
                    .unwrap_or_default();
                if others.is_empty() {
                    ui.label(
                        RichText::new(
                            "Opt-in online status from Identity lets group and fleet mates see \
                             when you are in game.",
                        )
                        .small()
                        .color(theme::MUTED),
                    );
                } else {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(plural(
                                others.len() as u64,
                                "mesh peer online",
                                "mesh peers online",
                            ))
                            .color(theme::MUTED),
                        );
                        for (pk, v) in others.iter().take(6) {
                            let mut label = s(v, "nickname")
                                .map(str::to_string)
                                .unwrap_or_else(|| short_key(pk));
                            let ship = &v["ship"];
                            if let Some(n) = s(ship, "name").or_else(|| s(ship, "slug")) {
                                label.push_str(&format!(" · {n}"));
                            }
                            if let Some(t) = s(ship, "type") {
                                label.push_str(&format!(" · {t}"));
                            }
                            pill(ui, &label, theme::ACCENT_INK);
                        }
                    });
                }
            });
        ui.add_space(8.0);
    }

    fn toolbar(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let fabric = cx.gates.allows(ScreenClass::Fabric);
        panel(
            ui,
            "Fleet: custom rosters and Starjump / FleetViewer imports",
            |ui| {
                if fabric {
                    self.presence_block(ui);
                }
                if let Some(e) = &self.error {
                    ui.label(RichText::new(e).color(theme::HOSTILE));
                }
                if let Some(n) = self.notice.clone() {
                    ui.label(RichText::new(n).color(theme::SUCCESS));
                    if !self.browse_groups.is_empty() {
                        let groups = self.group_rows();
                        ui.horizontal_wrapped(|ui| {
                            for gid in self.browse_groups.iter().take(3) {
                                let name = groups
                                    .iter()
                                    .find(|(id, _)| id == gid)
                                    .map(|(_, n)| n.as_str())
                                    .unwrap_or("group");
                                if ghost_button(ui, &format!("Browse {name} fleets")).clicked() {
                                    cx.actions
                                        .push(Action::Navigate(format!("/groups/{}", enc(gid))));
                                }
                            }
                            if self.browse_groups.len() > 3 {
                                ui.label(
                                    RichText::new(format!(
                                        "+{} more",
                                        self.browse_groups.len() - 3
                                    ))
                                    .color(theme::MUTED),
                                );
                            }
                        });
                    }
                }
                let busy = self.busy();
                ui.horizontal_wrapped(|ui| {
                    // Named for screen readers even once it holds text
                    // (the hint is only a placeholder).
                    ui.add(
                        egui::TextEdit::singleline(&mut self.new_fleet_name)
                            .hint_text("New fleet name")
                            .desired_width(160.0),
                    )
                    .widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::TextEdit,
                            true,
                            "New fleet name",
                        )
                    });
                    ui.add_enabled_ui(!busy, |ui| {
                        if primary_button(ui, "New fleet").clicked() {
                            self.create(cx);
                        }
                        if button(ui, "Import JSON…", ButtonKind::Secondary).clicked() {
                            let id = NEXT_PICK.fetch_add(1, Ordering::Relaxed);
                            self.pick = Some(id);
                            cx.actions.push(Action::Pick {
                                id,
                                kind: PickKind::File,
                            });
                        }
                    });
                    ui.separator();
                    for sc in Scope::ALL {
                        if ui.selectable_label(self.scope == sc, sc.label()).clicked()
                            && self.scope != sc
                        {
                            self.scope = sc;
                            self.list.reload(cx.remote, &list_path(sc));
                        }
                    }
                    ui.separator();
                    if ui
                        .add_enabled_ui(!busy, |ui| ghost_button(ui, "Refresh"))
                        .inner
                        .clicked()
                    {
                        self.reload(cx);
                    }
                });
                if self.reading.is_some() {
                    ui.label(
                        RichText::new(format!(
                            "Reading {}…",
                            self.picked.as_deref().unwrap_or("the export")
                        ))
                        .color(theme::MUTED),
                    );
                }
                let samples = self.samples.value().map(Sample::list).unwrap_or_default();
                if !samples.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Samples:").small().color(theme::MUTED));
                        for smp in &samples {
                            let r = ui
                                .add_enabled_ui(!busy, |ui| ui.button(smp.label()))
                                .inner
                                .on_hover_text(format!(
                                    "{} unique / {} ships",
                                    smp.unique_ships, smp.ship_count
                                ));
                            if r.clicked() {
                                self.import(cx, json!({"sample": smp.name}));
                            }
                        }
                    });
                }
            },
        );
    }

    fn list_panel(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        panel(ui, "Your fleets", |ui| {
            if self.list.waiting() {
                ui.label(RichText::new("Loading…").color(theme::MUTED));
                return;
            }
            if let Some(e) = self.list.error() {
                ui.label(RichText::new(err_text(e)).color(theme::HOSTILE));
                return;
            }
            let rows = self.list_rows();
            if rows.is_empty() {
                ui.label(
                    RichText::new("No fleets yet. Create one or import a Starjump JSON.")
                        .italics()
                        .color(theme::MUTED),
                );
                return;
            }
            ScrollArea::vertical()
                .id_salt("gc-fleet-list")
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for f in &rows {
                        let on = self.selected.as_deref() == Some(f.id.as_str());
                        let mut meta = vec![plural(f.ship_count.max(0) as u64, "ship", "ships")];
                        if let Some(sf) = &f.source_file {
                            meta.push(sf.clone());
                        }
                        meta.push(f.visibility.as_str().to_string());
                        if f.is_custom() {
                            meta.push("custom".into());
                        }
                        if f.remote {
                            meta.push("peer".into());
                        }
                        let text = RichText::new(format!("{}\n{}", f.name, meta.join(" · ")))
                            .color(theme::INK);
                        let r = ui.add(
                            egui::Button::new(text)
                                .selected(on)
                                .fill(if on {
                                    theme::WASH_SELECTED
                                } else {
                                    theme::WASH
                                })
                                .min_size(Vec2::new(ui.available_width(), theme::ROW_H)),
                        );
                        let name = f.name.clone();
                        r.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name)
                        });
                        if r.clicked() {
                            self.select(cx, &f.id);
                        }
                    }
                });
        });
    }

    fn roster_tools(&mut self, ui: &mut Ui, all: &[ShipLine]) {
        let owners = list_owners(all);
        let has_unowned = all.iter().any(|l| l.owner.is_none());
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.roster.q)
                    .hint_text("Search roster: name, slug, owner…")
                    .desired_width(200.0),
            );
            egui::ComboBox::from_label("View")
                .selected_text(self.roster.consolidate.label())
                .show_ui(ui, |ui| {
                    for c in Consolidate::ALL {
                        ui.selectable_value(&mut self.roster.consolidate, c, c.label());
                    }
                });
            let owner_text = match self.roster.owner.as_deref() {
                None => "All owners".to_string(),
                Some(OWNER_NONE) => "Unassigned".to_string(),
                Some(o) => o.to_string(),
            };
            egui::ComboBox::from_label("Owner")
                .selected_text(owner_text)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.roster.owner, None, "All owners");
                    if has_unowned {
                        ui.selectable_value(
                            &mut self.roster.owner,
                            Some(OWNER_NONE.to_string()),
                            "Unassigned",
                        );
                    }
                    for o in &owners {
                        ui.selectable_value(&mut self.roster.owner, Some(o.clone()), o);
                    }
                });
            ui.label(RichText::new("Qty").small().color(theme::MUTED));
            ui.add(
                egui::TextEdit::singleline(&mut self.roster.min)
                    .hint_text("min")
                    .desired_width(44.0),
            );
            ui.add(
                egui::TextEdit::singleline(&mut self.roster.max)
                    .hint_text("max")
                    .desired_width(44.0),
            );
            egui::ComboBox::from_label("Sort")
                .selected_text(self.roster.sort.label())
                .show_ui(ui, |ui| {
                    for so in SortBy::ALL {
                        ui.selectable_value(&mut self.roster.sort, so, so.label());
                    }
                });
        });
    }

    fn ship_row(&mut self, ui: &mut Ui, cx: &Cx<'_>, l: &ShipLine, editable: bool) {
        egui::Frame::new()
            .fill(theme::SUNKEN)
            .stroke(theme::hairline())
            .corner_radius(theme::RADIUS)
            .inner_margin(6.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(l.label()).strong().color(theme::INK));
                            let by_type = l.consolidated.as_deref() == Some("type");
                            if let (Some(t), false) = (l.kind.as_deref(), by_type) {
                                pill(ui, t, theme::ACCENT_INK);
                            }
                            if let (Some(h), true) = (l.unique_hulls, by_type) {
                                pill(ui, &plural(h as u64, "hull", "hulls"), theme::ACCENT_INK);
                            }
                            if let Some(o) = &l.owner {
                                pill(ui, o, theme::CRIMESTAT);
                            }
                        });
                        let meta = if l.consolidated.as_deref() == Some("type") {
                            let mut m = vec![format!("{} ships", l.qty())];
                            if l.owner_count > 0 {
                                m.push(plural(l.owner_count as u64, "owner", "owners"));
                            }
                            m.join(" · ")
                        } else {
                            let slug = match &l.variant {
                                Some(v) => format!("{} ({v})", l.slug),
                                None => l.slug.clone(),
                            };
                            [Some(slug), l.size.clone(), l.manufacturer.clone()]
                                .into_iter()
                                .flatten()
                                .collect::<Vec<_>>()
                                .join(" · ")
                        };
                        ui.label(
                            RichText::new(meta)
                                .small()
                                .family(theme::mono())
                                .color(theme::MUTED),
                        );
                        if !l.owners.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                for o in &l.owners {
                                    let who = o.owner.as_deref().unwrap_or("unassigned");
                                    pill(ui, &format!("{who} ×{}", o.count), theme::CRIMESTAT);
                                }
                            });
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !editable {
                            pill(ui, &format!("×{}", l.qty()), theme::ACCENT_INK);
                            return;
                        }
                        let busy = self.busy();
                        ui.add_enabled_ui(!busy, |ui| {
                            if button(ui, "Remove", ButtonKind::Secondary).clicked() {
                                self.ship_op(
                                    cx,
                                    json!({
                                        "slug": l.slug,
                                        "variant": l.variant,
                                        "owner": l.owner,
                                        "remove": true,
                                    }),
                                );
                            }
                            let set = |n: i64| {
                                json!({
                                    "slug": l.slug,
                                    "variant": l.variant,
                                    "owner": l.owner,
                                    "name": l.name,
                                    "count": n,
                                })
                            };
                            // Named for screen readers: "+" alone says
                            // nothing about what it adds to.
                            let more = format!("One more {}", l.label());
                            let fewer = format!("One fewer {}", l.label());
                            let plus = ui.small_button("+");
                            plus.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &more)
                            });
                            if plus.on_hover_text("One more").clicked() {
                                self.ship_op(cx, set((l.qty() + 1).min(9999)));
                            }
                            ui.label(RichText::new(format!("×{}", l.qty())).color(theme::INK));
                            let can_drop = l.qty() > 1;
                            let minus = ui.add_enabled(can_drop, egui::Button::new("−").small());
                            minus.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::WidgetType::Button,
                                    can_drop,
                                    &fewer,
                                )
                            });
                            if minus.on_hover_text("One fewer").clicked() {
                                self.ship_op(cx, set(l.qty() - 1));
                            }
                        });
                    });
                });
            });
    }

    fn ship_editor(&mut self, ui: &mut Ui, cx: &Cx<'_>, d: &Fleet) {
        let read_only = d.remote;
        let consolidated = self.roster.consolidate != Consolidate::None;
        let all = &d.ships;
        let rows = filter_sort_ships(all, &self.roster.filter());
        ui.label(
            RichText::new(if read_only {
                "Peer roster: search, filter, consolidate by ship or class, or sort."
            } else {
                "Roster, tracked by pilot owner when known. Consolidate by ship or class to roll up quantities."
            })
            .small()
            .color(theme::MUTED),
        );
        self.roster_tools(ui, all);
        let mut line = if consolidated {
            format!(
                "Showing {} from {} owner lines",
                plural(rows.len() as u64, "consolidated row", "consolidated rows"),
                all.len()
            )
        } else {
            format!("Showing {} of {} lines", rows.len(), all.len())
        };
        if d.owner_count > 0 {
            line.push_str(&format!(
                " · {}",
                plural(d.owner_count as u64, "owner", "owners")
            ));
        }
        if consolidated {
            line.push_str(" · totals are read-only (switch to By owner to edit)");
        }
        ui.label(RichText::new(line).small().color(theme::MUTED));
        if all.is_empty() {
            ui.label(RichText::new("No ships yet").italics().color(theme::MUTED));
        } else if rows.is_empty() {
            ui.label(
                RichText::new("No ships match these filters")
                    .italics()
                    .color(theme::MUTED),
            );
        }
        let editable = !read_only && !consolidated;
        for l in &rows {
            ui.push_id(l.key(), |ui| self.ship_row(ui, cx, l, editable));
        }
        if read_only {
            return;
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Owner for new ships")
                    .small()
                    .color(theme::MUTED),
            );
            ui.add(
                egui::TextEdit::singleline(&mut self.add_owner)
                    .hint_text("optional pilot handle")
                    .desired_width(180.0),
            );
        });
        let known = self
            .search
            .catalog_count()
            .map(|n| format!(" ({n} known)"))
            .unwrap_or_default();
        ui.label(
            RichText::new(format!("Add ship{known}"))
                .small()
                .color(theme::MUTED),
        );
        let r = ui.add(
            egui::TextEdit::singleline(&mut self.search.query)
                .hint_text("Search catalog: polaris, cutlass, anvil…")
                .desired_width(f32::INFINITY),
        );
        if r.changed() {
            self.search.typed(cx.now);
        }
        let hits = self.search.hits();
        if hits.is_empty() {
            let t = if self.search.searching() {
                "Searching…"
            } else if self.search.query.trim().is_empty() {
                "Type to filter the catalog"
            } else {
                "No catalog matches"
            };
            ui.label(RichText::new(t).small().color(theme::MUTED));
            return;
        }
        let can_add = !self.busy() && self.selected.is_some();
        egui::Frame::new()
            .fill(theme::SUNKEN)
            .stroke(theme::hairline())
            .corner_radius(theme::RADIUS)
            .inner_margin(4.0)
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt("gc-fleet-hits")
                    .max_height(180.0)
                    .show(ui, |ui| {
                        ui.add_enabled_ui(can_add, |ui| {
                            for h in &hits {
                                if hit_row(ui, h, false)
                                    .on_hover_text("Add to roster")
                                    .clicked()
                                {
                                    self.add_ship(cx, h);
                                }
                            }
                        });
                    });
            });
    }

    fn detail_panel(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let fabric = cx.gates.allows(ScreenClass::Fabric);
        panel(ui, "Details", |ui| {
            let Some(d) = self.detail.clone() else {
                let t = if self.detail_load.is_some() {
                    "Loading fleet…"
                } else {
                    "Select a fleet, create a custom one, or import a Starjump export."
                };
                ui.label(RichText::new(t).italics().color(theme::MUTED));
                return;
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(&d.name)
                        .font(egui::FontId::new(16.0, theme::display()))
                        .color(theme::INK),
                );
                pill(ui, d.visibility.as_str(), theme::ACCENT_INK);
                if d.is_custom() {
                    pill(ui, "custom", theme::ACCENT_INK);
                }
                if d.remote {
                    pill(ui, "from peer", theme::CRIMESTAT);
                }
            });
            let mut meta = format!(
                "{} · {} unique",
                plural(d.ship_count.max(0) as u64, "ship", "ships"),
                d.unique_ships
            );
            if d.owner_count > 0 {
                meta.push_str(&format!(
                    " · {}",
                    plural(d.owner_count as u64, "owner", "owners")
                ));
            }
            if let Some(sf) = &d.source_file {
                meta.push_str(&format!(" · {sf}"));
            }
            if let Some(pk) = &d.owner_pubkey {
                meta.push_str(&format!(" · {}", short_key(pk)));
            }
            ui.label(RichText::new(meta).color(theme::MUTED));
            ui.separator();
            self.ship_editor(ui, cx, &d);
            ui.separator();
            if d.remote {
                ui.label(
                    RichText::new(
                        "This fleet arrived from a peer. Create your own to edit and share.",
                    )
                    .color(theme::MUTED),
                );
                return;
            }
            self.meta_form(ui, cx, fabric);
        });
    }

    fn meta_form(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, fabric: bool) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Name").small().color(theme::MUTED));
            ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(240.0));
        });
        if fabric {
            egui::ComboBox::from_label("Visibility")
                .selected_text(self.visibility.label())
                .show_ui(ui, |ui| {
                    for v in Visibility::ALL {
                        ui.selectable_value(&mut self.visibility, v, v.label());
                    }
                });
            if matches!(self.visibility, Visibility::Groups | Visibility::Public) {
                ui.label(
                    RichText::new(if self.visibility == Visibility::Groups {
                        "Pick one or more groups to journal this FleetShare (you must be a member)."
                    } else {
                        "Optional: also journal into these groups (you must be a member):"
                    })
                    .small()
                    .color(theme::MUTED),
                );
                let groups = self.group_rows();
                if groups.is_empty() {
                    ui.label(
                        RichText::new("No groups yet. Create one under Groups.")
                            .small()
                            .color(theme::MUTED),
                    );
                }
                ui.horizontal_wrapped(|ui| {
                    for (id, name) in &groups {
                        let mut on = self.group_ids.contains(id);
                        if ui.checkbox(&mut on, name).changed() {
                            if on {
                                self.group_ids.push(id.clone());
                            } else {
                                self.group_ids.retain(|g| g != id);
                            }
                        }
                    }
                });
            }
        } else if !cx.gates.offline {
            ui.label(
                RichText::new(
                    "Unlock your identity to share this fleet with peers or groups. \
                     Fleets stay private on this machine until then.",
                )
                .small()
                .color(theme::MUTED),
            );
        }
        let busy = self.busy();
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!busy, |ui| {
                if button(ui, "Save", ButtonKind::Secondary).clicked() {
                    self.save(cx);
                }
            });
            if fabric {
                let label = if self.visibility == Visibility::Private {
                    "Save private"
                } else {
                    "Share now"
                };
                let blocked = self.visibility == Visibility::Groups && self.group_ids.is_empty();
                if ui
                    .add_enabled_ui(!busy && !blocked, |ui| primary_button(ui, label))
                    .inner
                    .clicked()
                {
                    self.share(cx);
                }
            }
            ui.add_enabled_ui(!busy, |ui| {
                if self.confirm_delete {
                    ui.label(
                        RichText::new("Delete this fleet from local storage?")
                            .color(theme::HOSTILE),
                    );
                    if button(ui, "Yes, delete", ButtonKind::Secondary).clicked() {
                        self.delete(cx);
                    }
                    if ghost_button(ui, "Cancel").clicked() {
                        self.confirm_delete = false;
                    }
                } else if button(ui, "Delete", ButtonKind::Secondary).clicked() {
                    self.confirm_delete = true;
                }
            });
        });
    }
}

/// Read and check an export off the UI thread.
fn read_export(path: &str) -> Result<ImportPreview, String> {
    let p = Path::new(path);
    let file_name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "fleet.json".into());
    let meta = std::fs::metadata(p).map_err(|_| "file not found".to_string())?;
    if !meta.is_file() {
        return Err("file not found".into());
    }
    if meta.len() > IMPORT_MAX_BYTES {
        return Err(format!(
            "{file_name} is too large to be a fleet export ({} MB)",
            meta.len() / (1024 * 1024)
        ));
    }
    let text =
        std::fs::read_to_string(p).map_err(|e| format!("Could not read {file_name}: {e}"))?;
    preview_import(&text, &file_name)
}

impl Screen for FleetScreen {
    fn id(&self) -> &str {
        FLEET_TAB_ID
    }
    fn title(&self) -> &str {
        "Fleets"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Sidecar
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if self.ctx.is_none() {
            self.ctx = Some(ui.ctx().clone());
        }
        let offline = |ui: &mut Ui| {
            empty_state(
                ui,
                "Fleets need the sidecar",
                "Fleets, the ship catalog and sharing are kept by the sidecar, which is not running.",
                Some("Retry"),
            )
            .is_some_and(|r| r.clicked())
        };
        if cx.remote.is_offline() {
            offline(ui);
            return;
        }
        if !self.started {
            self.started = true;
            self.reload(cx);
            self.search.now(cx.now);
        }
        let fabric = cx.gates.allows(ScreenClass::Fabric);
        if fabric {
            self.groups.ensure(cx.remote, &p("/groups"));
            self.presence.tick(ui.ctx(), cx.remote, cx.now);
            self.presence_roster.tick(ui.ctx(), cx.remote, cx.now);
        }
        self.list.poll();
        self.samples.poll();
        self.groups.poll();
        self.search.tick(ui, cx.remote, cx.now);
        self.poll_detail();
        self.poll_op(cx);
        self.poll_reading(cx);

        if self.list.error().is_some_and(is_offline) && self.list_rows().is_empty() {
            if offline(ui) {
                self.reload(cx);
            }
            return;
        }

        ScrollArea::vertical()
            .id_salt("gc-fleet")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.toolbar(ui, cx);
                ui.add_space(10.0);
                let wide = ui.available_width() >= 760.0;
                if wide {
                    ui.horizontal_top(|ui| {
                        let h = ui.available_height().max(200.0);
                        // Top-down: allocate_ui alone inherits the row's
                        // left-to-right layout and put the panel body beside
                        // its title.
                        ui.allocate_ui_with_layout(
                            Vec2::new(320.0, h),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_width(320.0);
                                self.list_panel(ui, cx);
                            },
                        );
                        ui.vertical(|ui| self.detail_panel(ui, cx));
                    });
                } else {
                    self.list_panel(ui, cx);
                    ui.add_space(10.0);
                    self.detail_panel(ui, cx);
                }
            });
    }

    fn on_shell(&mut self, ev: &ShellEvent) {
        let ShellEvent::Picked { id, paths } = ev else {
            return;
        };
        if self.pick != Some(*id) {
            return;
        }
        self.pick = None;
        let Some(path) = paths.first().cloned() else {
            return;
        };
        self.picked = Path::new(&path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        let (tx, rx) = mpsc::channel();
        let ctx = self.ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("gc-fleet-import".into())
            .spawn(move || {
                let _ = tx.send(read_export(&path));
                if let Some(c) = ctx {
                    c.request_repaint();
                }
            });
        match spawned {
            Ok(_) => self.reading = Some(rx),
            Err(e) => self.error = Some(format!("Could not read the file: {e}")),
        }
    }
}
