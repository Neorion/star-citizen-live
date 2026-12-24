//! The Files tab: this node's document catalog plus peer listings
//! (port of `components/DocumentExchange.js`).
//!
//! Requests (screens.md 2.2, server.md row 96):
//! - `GET P/documents` when the tab opens, on Refresh and after a write;
//! - `GET P/documents/<id>` for the selected file's detail and offers;
//! - `POST P/documents` (New file), `POST P/documents/<id>/publish`,
//!   `POST P/documents/inventory` (Query peers), `POST P/files/<id>/pin`
//!   and `POST P/files/<id>/cluster-sync`, each only on a button press;
//! - for a detail with a blob tree, `GET P/documents/market/chunks` and, on
//!   its button, `POST P/documents/market/agent/wants` ([`crate::sealed`]).
//!
//! The JS re-read the catalog with `setTimeout` (800 ms, then 3 more at
//! 1000 ms) after Query peers. Here the same four re-reads run from `show`,
//! so they stop as soon as the tab is hidden.

use crate::model::{
    self, b64_encode, b64_text, doc_id, file_name, filter, is_peer, mime_for_name, parse_price,
    pick_documents, price_label, short_id, source_label, thousands, truthy, type_counts, type_key,
    type_label, Criteria, MAX_UPLOAD_BYTES, MIME_OPTIONS, STATUS_FILTERS, TYPE_FILTERS,
};
use crate::sealed;
use crate::util::{blocked, btn, err_text, ghost, heading, mono, muted, p, Busy, Flash, Reopen};
use egui::{Grid, RichText, ScrollArea, TextEdit, Ui};
use gc_model::ApiResult;
use gc_screen::{
    Action, Cx, Gates, Method, Pending, PickKind, Poller, Screen, ScreenClass, ShellEvent,
};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{panel_frame, pill, section_label};
use serde_json::{json, Value};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// Tab id (the SPA hash `#documents`).
pub const FILES_TAB_ID: &str = "documents";
/// Request id for the "Choose from disk" picker.
pub const PICK_FILE: u64 = 0x0f11_e501;
/// The catalog is read on open and on demand; this only bounds how stale
/// a tab left open for a long time can get.
pub const LIST_EVERY: Duration = Duration::from_secs(3600);
/// First re-read after Query peers (JS: 800 ms), then every second.
pub const FOLLOW_FIRST: Duration = Duration::from_millis(800);
pub const FOLLOW_EVERY: Duration = Duration::from_millis(1000);
/// Re-reads after Query peers (JS: 4).
pub const FOLLOW_POLLS: u8 = 4;

/// A write in flight.
enum Op {
    Create,
    Publish { id: String, price: u64 },
    Pin { id: String, on: bool },
    Cluster { id: String, on: bool },
    Want { blobs: u64 },
}

/// A file read from disk for the New file form.
struct ReadFile {
    name: String,
    size: u64,
    b64: String,
}

fn read_for_upload(path: &str) -> Result<ReadFile, String> {
    let meta = std::fs::metadata(path).map_err(|_| "Could not read that file".to_string())?;
    if !meta.is_file() {
        return Err("Could not read that file".into());
    }
    let too_big = "File is larger than 32 MiB — choose a smaller file.".to_string();
    if meta.len() > MAX_UPLOAD_BYTES {
        return Err(too_big);
    }
    let bytes = std::fs::read(path).map_err(|_| "Could not read that file".to_string())?;
    if bytes.len() as u64 > MAX_UPLOAD_BYTES {
        return Err(too_big);
    }
    Ok(ReadFile {
        name: file_name(path).to_string(),
        size: bytes.len() as u64,
        b64: b64_encode(&bytes),
    })
}

/// The New file form.
pub struct CreateForm {
    pub open: bool,
    pub name: String,
    pub mime: String,
    pub text: String,
    pub file_b64: Option<String>,
    pub file_label: String,
    pub cluster_sync: bool,
}

impl Default for CreateForm {
    fn default() -> Self {
        CreateForm {
            open: false,
            name: String::new(),
            mime: "text/plain".into(),
            text: String::new(),
            file_b64: None,
            file_label: String::new(),
            cluster_sync: false,
        }
    }
}

impl CreateForm {
    fn can_create(&self) -> bool {
        !self.text.is_empty() || self.file_b64.is_some()
    }
    fn reset(&mut self) {
        let mime = std::mem::take(&mut self.mime);
        *self = CreateForm {
            mime,
            ..CreateForm::default()
        };
    }
    /// The `POST P/documents` body (`createDoc`).
    pub fn body(&self) -> Value {
        let name = match self.name.trim() {
            "" => "note.txt",
            n => n,
        };
        let mime = match self.mime.trim() {
            "" => "text/plain",
            m => m,
        };
        let content = self
            .file_b64
            .clone()
            .unwrap_or_else(|| b64_encode(self.text.as_bytes()));
        let mut b = json!({ "name": name, "mime": mime, "contentBase64": content });
        if self.cluster_sync {
            b["clusterSync"] = Value::Bool(true);
        }
        b
    }
}

pub struct FilesScreen {
    list: Poller,
    list_waiting: bool,
    pub docs: Vec<Value>,
    reopen: Reopen,
    follow: Option<(Instant, u8)>,
    pub flash: Flash,
    busy: Busy<Op>,
    inventory: Option<Pending>,
    pub selected: Option<String>,
    pub detail: Option<Value>,
    detail_req: Option<Pending>,
    /// Chunk providers for the selected detail's blob tree.
    pub chunk_offers: Vec<Value>,
    chunk_req: Option<Pending>,
    pub publish_price: String,
    pub criteria: Criteria,
    pub create: CreateForm,
    picked: Option<String>,
    reading: Option<Receiver<Result<ReadFile, String>>>,
}

impl Default for FilesScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl FilesScreen {
    pub fn new() -> Self {
        FilesScreen {
            list: Poller::new(p("/documents"), LIST_EVERY),
            list_waiting: false,
            docs: Vec::new(),
            reopen: Reopen::default(),
            follow: None,
            flash: Flash::default(),
            busy: Busy::default(),
            inventory: None,
            selected: None,
            detail: None,
            detail_req: None,
            chunk_offers: Vec::new(),
            chunk_req: None,
            publish_price: "25".into(),
            criteria: Criteria::default(),
            create: CreateForm::default(),
            picked: None,
            reading: None,
        }
    }

    /// The Query peers button: ask connected peers for their inventories
    /// (`POST P/documents/inventory`). Nothing else sends this.
    pub fn query_peers(&mut self, remote: &gc_screen::Remote) {
        if self.inventory.is_some() {
            return;
        }
        self.flash.clear();
        self.inventory = Some(remote.request(Method::Post, &p("/documents/inventory"), None));
    }

    fn refresh(&mut self) {
        self.list.refresh();
        self.list_waiting = true;
    }

    fn select(&mut self, cx: &Cx<'_>, id: &str) {
        self.selected = Some(id.to_string());
        self.detail_req = Some(cx.remote.get(&p(&format!("/documents/{}", model::enc(id)))));
    }

    fn reselect(&mut self, cx: &Cx<'_>) {
        if let Some(id) = self.selected.clone() {
            self.select(cx, &id);
        }
    }

    fn post(cx: &Cx<'_>, path: &str, body: &Value) -> Pending {
        cx.remote.post(&p(path), body)
    }

    fn start(&mut self, cx: &Cx<'_>, op: Op) {
        if self.busy.is_busy() {
            return;
        }
        self.flash.clear();
        let pending = match &op {
            Op::Create => Self::post(cx, "/documents", &self.create.body()),
            Op::Publish { id, price } => Self::post(
                cx,
                &format!("/documents/{}/publish", model::enc(id)),
                &json!({ "purchasePriceSats": price }),
            ),
            Op::Pin { id, on } => Self::post(
                cx,
                &format!("/files/{}/pin", model::enc(id)),
                &json!({ "pinned": on }),
            ),
            Op::Cluster { id, on } => Self::post(
                cx,
                &format!("/files/{}/cluster-sync", model::enc(id)),
                &json!({ "clusterSync": on }),
            ),
            Op::Want { .. } => match self
                .detail
                .as_ref()
                .and_then(|d| sealed::record_for(d, self.selected.as_deref()))
            {
                Some(r) => Self::post(cx, "/documents/market/agent/wants", &sealed::want_body(&r)),
                None => return,
            },
        };
        self.busy.start(op, pending);
    }

    fn finish(&mut self, cx: &Cx<'_>, op: Op, r: ApiResult) {
        let v = match r {
            Ok(v) => v,
            Err(e) => {
                self.flash.err(match op {
                    Op::Want { .. } if e.status == 503 => {
                        "Budget agent is disabled (settings.market.agent.enable, regtest/signet only)."
                            .to_string()
                    }
                    Op::Want { .. } if e.body.get("error").is_none() => {
                        "Budget agent refused the want".to_string()
                    }
                    _ => err_text(&e),
                });
                return;
            }
        };
        match op {
            Op::Create => {
                let d = gc_screen::data(&v);
                let doc = d.get("document").unwrap_or(d);
                let id = doc_id(doc);
                self.flash.ok(match &id {
                    Some(id) => format!("Created {}", short_id(id)),
                    None => "Created".into(),
                });
                self.create.reset();
                self.refresh();
                if let Some(id) = id {
                    self.select(cx, &id);
                }
            }
            Op::Publish { id, price } => {
                self.flash.ok(if price > 0 {
                    format!("Published at {} sats", thousands(price))
                } else {
                    "Published (free)".into()
                });
                self.refresh();
                self.select(cx, &id);
            }
            Op::Pin { on, .. } => {
                self.flash.ok(if on {
                    "Pinned to your profile"
                } else {
                    "Unpinned from your profile"
                });
                self.refresh();
            }
            Op::Cluster { id, on } => {
                self.flash.ok(if on {
                    "This file will copy to your linked signers over Fabric"
                } else {
                    "Stopped syncing this file to your linked signers"
                });
                self.refresh();
                if self.selected.as_deref() == Some(id.as_str()) {
                    self.select(cx, &id);
                }
            }
            Op::Want { blobs } => {
                self.flash.ok(format!(
                    "Budget agent will acquire {blobs} blob(s) when a plan fits its cap."
                ));
            }
        }
    }

    /// Collect answers that arrived since the last frame.
    fn pump(&mut self, ui: &Ui, cx: &mut Cx<'_>) {
        if self.list.tick(ui.ctx(), cx.remote, cx.now) {
            self.list_waiting = false;
            if let Some(e) = self.list.error() {
                self.flash.err(err_text(e));
                self.docs.clear();
            } else if let Some(v) = self.list.value() {
                self.docs = pick_documents(gc_screen::data(v));
            }
        }
        if let Some(r) = self.detail_req.as_mut().and_then(Pending::take) {
            self.detail_req = None;
            match r {
                Ok(v) => {
                    let d = gc_screen::data(&v).clone();
                    // JS `loadChunkOffers`: providers for this blob tree.
                    self.chunk_offers.clear();
                    self.chunk_req = sealed::record_for(&d, self.selected.as_deref()).map(|r| {
                        cx.remote.get(&p(&format!(
                            "/documents/market/chunks?merkleRootHex={}",
                            model::enc(&r.merkle_root)
                        )))
                    });
                    self.detail = Some(d);
                }
                Err(e) => {
                    self.detail = None;
                    self.flash.err(err_text(&e));
                }
            }
        }
        if let Some(r) = self.chunk_req.as_mut().and_then(Pending::take) {
            self.chunk_req = None;
            // The market index may be off (503); the tree shows without it.
            self.chunk_offers = r.map(|v| sealed::chunk_rows(&v)).unwrap_or_default();
        }
        if let Some(r) = self.inventory.as_mut().and_then(Pending::take) {
            self.inventory = None;
            match r {
                Ok(v) => {
                    let d = gc_screen::data(&v);
                    let requested = model::count(d, "requested");
                    self.flash.ok(if requested > 0 {
                        format!(
                            "Asked {requested} peer{} for inventories…",
                            if requested == 1 { "" } else { "s" }
                        )
                    } else if d.get("ready") == Some(&Value::Bool(false)) {
                        "Fabric peer is not up — showing cached offers".to_string()
                    } else {
                        "No connected peers — showing cached offers".to_string()
                    });
                    self.refresh();
                    if requested > 0 {
                        self.follow = Some((cx.now + FOLLOW_FIRST, FOLLOW_POLLS));
                    }
                }
                Err(e) => self.flash.err(err_text(&e)),
            }
        }
        if let Some((op, r)) = self.busy.poll() {
            self.finish(cx, op, r);
        }
        // Follow-up re-reads after Query peers, only while shown.
        if let Some((at, left)) = self.follow {
            if cx.now >= at {
                self.refresh();
                self.reselect(cx);
                self.follow = (left > 1).then(|| (cx.now + FOLLOW_EVERY, left - 1));
            }
            if let Some((at, _)) = self.follow {
                ui.ctx()
                    .request_repaint_after(at.saturating_duration_since(cx.now));
            }
        }
        // A file picked from disk: read it off the UI thread.
        if let Some(path) = self.picked.take() {
            let (tx, rx) = mpsc::channel();
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let _ = tx.send(read_for_upload(&path));
                ctx.request_repaint();
            });
            self.reading = Some(rx);
        }
        if let Some(rx) = &self.reading {
            match rx.try_recv() {
                Ok(Ok(f)) => {
                    self.reading = None;
                    if self.create.name.is_empty() {
                        self.create.name = f.name.clone();
                    }
                    if let Some(m) = mime_for_name(&f.name) {
                        self.create.mime = m.to_string();
                    }
                    self.create.file_label = format!("{} ({} bytes)", f.name, thousands(f.size));
                    self.create.file_b64 = Some(f.b64);
                    self.flash.error = None;
                }
                Ok(Err(e)) => {
                    self.reading = None;
                    self.create.file_b64 = None;
                    self.create.file_label.clear();
                    self.flash.err(e);
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.reading = None;
                    self.flash.err("Could not read that file");
                }
            }
        }
    }

    fn header(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let busy = self.busy.is_busy();
        ui.horizontal(|ui| {
            heading(ui, "Files");
            let n = self.docs.len();
            muted(ui, format!("{n} listing{}", if n == 1 { "" } else { "s" }));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if self.create.open {
                    "Close"
                } else {
                    "New file"
                };
                if btn(ui, label, self.create.open, true) {
                    self.create.open = !self.create.open;
                }
                let querying = self.inventory.is_some();
                let label = if querying {
                    "Querying…"
                } else {
                    "Query peers"
                };
                if btn(ui, label, false, !querying && !busy) {
                    self.query_peers(cx.remote);
                }
                let loading = self.list_waiting || self.list.loading();
                let label = if loading { "Loading…" } else { "Refresh" };
                if btn(ui, label, false, !loading && !busy) {
                    self.flash.clear();
                    self.refresh();
                }
            });
        });
        muted(
            ui,
            "This node's catalog plus published listings from connected Fabric peers. \
             Publish marks a local file listed (optional sats on the fabric-doc: chat wire). \
             Pin a file to your profile so Federation groups see the listing (metadata only). \
             Sync to my linked signers copies opted-in files to phones and desktops in your identity \
             cluster over Fabric — not a public listing.",
        );
        self.flash.show(ui);
    }

    fn create_form(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if !self.create.open {
            return;
        }
        let busy = self.busy.is_busy();
        panel_frame().inner_margin(12.0).show(ui, |ui| {
            ui.set_width(ui.available_width().min(640.0));
            muted(ui, "Name");
            ui.add(TextEdit::singleline(&mut self.create.name).hint_text("note.txt"));
            muted(ui, "MIME");
            let mut options: Vec<String> = MIME_OPTIONS.iter().map(|m| m.to_string()).collect();
            if !options.contains(&self.create.mime) {
                options.push(self.create.mime.clone());
            }
            egui::ComboBox::from_id_salt("files-create-mime")
                .selected_text(self.create.mime.clone())
                .show_ui(ui, |ui| {
                    for m in options {
                        ui.selectable_value(&mut self.create.mime, m.clone(), m);
                    }
                });
            muted(ui, "Choose from disk");
            ui.horizontal(|ui| {
                let reading = self.reading.is_some();
                if btn(ui, "Choose file…", false, !reading) {
                    cx.actions.push(Action::Pick {
                        id: PICK_FILE,
                        kind: PickKind::File,
                    });
                }
                if self.create.file_b64.is_some() && ghost(ui, "Remove file", true) {
                    self.create.file_b64 = None;
                    self.create.file_label.clear();
                }
            });
            muted(
                ui,
                if self.reading.is_some() {
                    "Reading file…".to_string()
                } else if self.create.file_label.is_empty() {
                    "Images, PDFs, and other binaries — up to 32 MiB. Name and MIME fill from the file."
                        .to_string()
                } else {
                    format!("Selected: {}", self.create.file_label)
                },
            );
            muted(ui, "Or paste UTF-8 text");
            ui.add_enabled(
                self.create.file_b64.is_none(),
                TextEdit::multiline(&mut self.create.text)
                    .hint_text("Paste text to publish…")
                    .font(egui::FontId::new(12.0, theme::mono()))
                    .desired_rows(5)
                    .desired_width(f32::INFINITY),
            );
            ui.checkbox(
                &mut self.create.cluster_sync,
                "Sync to my linked signers (same player)",
            );
            ui.horizontal(|ui| {
                let ok = !busy && self.create.can_create();
                if btn(ui, "Create on this node", true, ok) {
                    self.start(cx, Op::Create);
                }
                if btn(ui, "Cancel", false, true) {
                    self.create.open = false;
                }
            });
        });
        ui.add_space(8.0);
    }

    fn search_controls(&mut self, ui: &mut Ui, shown: usize) {
        let total = self.docs.len();
        if total == 0 && !self.criteria.active() {
            return;
        }
        let counts = type_counts(&self.docs);
        ui.horizontal(|ui| {
            ui.add(
                TextEdit::singleline(&mut self.criteria.query)
                    .hint_text("Search name, id, MIME, sha…")
                    .desired_width(320.0),
            );
            if self.criteria.active() && ghost(ui, "Clear search", true) {
                self.criteria = Criteria::default();
            }
            muted(
                ui,
                if shown != total {
                    format!("{shown} shown / {total}")
                } else {
                    format!("{shown} shown")
                },
            );
        });
        ui.horizontal_wrapped(|ui| {
            for (key, label) in TYPE_FILTERS {
                let n = counts
                    .iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, n)| *n)
                    .unwrap_or(0);
                if key != "all" && n == 0 && self.criteria.kind != key {
                    continue;
                }
                let on = self.criteria.kind == key;
                if ui.selectable_label(on, format!("{label} {n}")).clicked() {
                    self.criteria.kind = key.to_string();
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (key, label) in STATUS_FILTERS {
                let on = self.criteria.status == key;
                if ui.selectable_label(on, label).clicked() {
                    self.criteria.status = key.to_string();
                }
            }
        });
        ui.add_space(6.0);
    }

    fn table(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, rows: &[Value]) {
        if self.docs.is_empty() {
            muted(
                ui,
                if self.list.loading() || self.list_waiting {
                    "Loading…"
                } else {
                    "No files yet — New file, or Query peers for listings on the mesh."
                },
            );
            return;
        }
        if rows.is_empty() {
            muted(
                ui,
                "No documents match these search criteria — clear filters or try another type.",
            );
            return;
        }
        let busy = self.busy.is_busy();
        let mut go: Option<Op> = None;
        let mut select: Option<String> = None;
        Grid::new("files-table")
            .striped(true)
            .num_columns(5)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                for h in ["Name", "Type", "From", "Price", ""] {
                    ui.label(RichText::new(h).color(theme::muted()).strong());
                }
                ui.end_row();
                for d in rows {
                    let Some(id) = doc_id(d) else { continue };
                    let peer = is_peer(d);
                    ui.horizontal(|ui| {
                        ui.label(model::text(d, "name").unwrap_or_else(|| "—".into()));
                        if peer {
                            pill(ui, "peer", theme::accent());
                        } else if truthy(d, "published") {
                            pill(ui, "pub", theme::success());
                        } else {
                            pill(ui, "local", theme::neutral());
                        }
                        if !peer && truthy(d, "clusterSync") {
                            let t = if truthy(d, "clusterPending") {
                                "sync…"
                            } else {
                                "sync"
                            };
                            pill(ui, t, theme::accent());
                        }
                    });
                    let tk = type_key(d);
                    pill(ui, type_label(tk), theme::neutral()).on_hover_text(
                        model::text(d, "mime").unwrap_or_else(|| "application/octet-stream".into()),
                    );
                    ui.label(source_label(d));
                    ui.label(price_label(d));
                    ui.horizontal(|ui| {
                        if ghost(ui, "Open", true) {
                            cx.actions
                                .push(Action::Navigate(format!("/files/{}", model::enc(&id))));
                        }
                        if ghost(ui, "Details", self.detail_req.is_none()) {
                            select = Some(id.clone());
                        }
                        if !peer {
                            let pinned = truthy(d, "profilePinned");
                            let r = ui.add_enabled_ui(!busy, |ui| {
                                gc_ui_kit::widgets::secondary_button(
                                    ui,
                                    if pinned { "Unpin" } else { "Pin" },
                                )
                            });
                            let r = r.inner.on_hover_text(if pinned {
                                "Unpin from profile"
                            } else {
                                "Pin to profile"
                            });
                            if r.clicked() {
                                go = Some(Op::Pin {
                                    id: id.clone(),
                                    on: !pinned,
                                });
                            }
                            let synced = truthy(d, "clusterSync");
                            let r = ui.add_enabled_ui(!busy, |ui| {
                                gc_ui_kit::widgets::secondary_button(
                                    ui,
                                    if synced { "Synced" } else { "Sync" },
                                )
                            });
                            let r = r.inner.on_hover_text(if synced {
                                "Stop copying this file to your linked signers"
                            } else {
                                "Copy this file to the apps linked as this player"
                            });
                            if r.clicked() {
                                go = Some(Op::Cluster {
                                    id: id.clone(),
                                    on: !synced,
                                });
                            }
                        }
                    });
                    ui.end_row();
                }
            });
        if let Some(id) = select {
            self.select(cx, &id);
        }
        if let Some(op) = go {
            self.start(cx, op);
        }
    }

    fn detail_view(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let Some(detail) = self.detail.clone() else {
            return;
        };
        let doc = detail
            .get("document")
            .filter(|d| d.is_object())
            .unwrap_or(&detail);
        let id = doc_id(doc)
            .or_else(|| self.selected.clone())
            .unwrap_or_default();
        let published = truthy(doc, "published") || truthy(&detail, "published");
        let price = model::count(doc, "purchasePriceSats");
        let content = model::text(doc, "contentBase64");
        let preview = content.as_deref().and_then(b64_text);
        let local = doc.get("local") != Some(&Value::Bool(false))
            && detail.get("local") != Some(&Value::Bool(false));
        let busy = self.busy.is_busy() || self.detail_req.is_some();
        let mut go: Option<Op> = None;
        ui.add_space(10.0);
        panel_frame().inner_margin(12.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(model::text(doc, "name").unwrap_or_else(|| "document".into()))
                        .strong(),
                );
                if published {
                    pill(ui, "published", theme::success());
                } else {
                    pill(ui, "local", theme::neutral());
                }
                if price > 0 {
                    pill(
                        ui,
                        &format!("{} sats", thousands(price)),
                        theme::crimestat(),
                    );
                }
            });
            mono(ui, &id);
            let mime =
                model::text(doc, "mime").unwrap_or_else(|| "application/octet-stream".into());
            let size = match doc.get("size") {
                None | Some(Value::Null) => String::new(),
                Some(_) => format!(" · {} bytes", thousands(model::count(doc, "size"))),
            };
            muted(ui, format!("{mime}{size}"));
            match (&preview, &content) {
                (Some(text), _) => {
                    let t: String = text.chars().take(4000).collect();
                    ScrollArea::vertical()
                        .id_salt("files-preview")
                        .max_height(180.0)
                        .show(ui, |ui| mono(ui, t));
                }
                (None, Some(_)) => muted(ui, "Binary content (base64 present)."),
                (None, None) => muted(
                    ui,
                    if local {
                        "No content on this node."
                    } else {
                        "Content lives on the offering peer — this listing is metadata only."
                    },
                ),
            }
            if let Some(rec) = sealed::record_for(&detail, self.selected.as_deref()) {
                if sealed_tree(ui, &rec, &self.chunk_offers, !busy) {
                    go = Some(Op::Want {
                        blobs: rec.blob_total,
                    });
                }
            }
            offers(ui, model::arr(&detail, "offers"));
            ui.horizontal(|ui| {
                if btn(ui, "Open page", false, true) {
                    cx.actions
                        .push(Action::Navigate(format!("/files/{}", model::enc(&id))));
                }
                if local {
                    let pinned = truthy(doc, "profilePinned");
                    let label = if pinned { "Unpin" } else { "Pin to profile" };
                    if btn(ui, label, pinned, !busy) {
                        go = Some(Op::Pin {
                            id: id.clone(),
                            on: !pinned,
                        });
                    }
                    let synced = truthy(doc, "clusterSync");
                    let label = if synced {
                        "Stop signer sync"
                    } else {
                        "Sync to my linked signers"
                    };
                    if btn(ui, label, synced, !busy) {
                        go = Some(Op::Cluster {
                            id: id.clone(),
                            on: !synced,
                        });
                    }
                }
            });
            if local {
                muted(ui, "Publish price (sats, 0 = free)");
                ui.add(TextEdit::singleline(&mut self.publish_price).desired_width(120.0));
            }
            ui.horizontal(|ui| {
                if local && btn(ui, "Publish", true, !busy) {
                    go = Some(Op::Publish {
                        id: id.clone(),
                        price: parse_price(&self.publish_price),
                    });
                }
                if btn(ui, "Reload", false, !busy) {
                    self.flash.clear();
                    self.select(cx, &id);
                }
            });
        });
        if let Some(op) = go {
            self.start(cx, op);
        }
    }
}

/// The blob tree (documentView.js `renderDocumentHTML`). Returns true when
/// "Want with budget agent" was pressed.
fn sealed_tree(ui: &mut Ui, r: &sealed::SealedRecord, offers: &[Value], enabled: bool) -> bool {
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Document").strong());
        hash_label(ui, &r.merkle_root);
    });
    ui.horizontal_wrapped(|ui| {
        pill(
            ui,
            if r.sealed { "sealed" } else { "plain" },
            theme::neutral(),
        );
        let n = r.blob_total;
        pill(
            ui,
            &format!("{n} blob{}", if n == 1 { "" } else { "s" }),
            theme::neutral(),
        );
        if let Some(s) = r.size {
            pill(ui, &format!("{s} bytes"), theme::neutral());
        }
        if let Some(pk) = &r.publisher {
            muted(ui, "publisher");
            hash_label(ui, pk);
        }
        if r.sealed {
            muted(ui, format!("0/{n} opened"));
        }
    });
    Grid::new("files-sealed-tree")
        .striped(true)
        .num_columns(4)
        .show(ui, |ui| {
            for h in ["#", "blob hash", "payment hash", "providers"] {
                ui.label(RichText::new(h).color(theme::muted()));
            }
            ui.end_row();
            for b in &r.blobs {
                ui.label(b.index.to_string());
                let bh = b.hash.clone().unwrap_or_default();
                hash_label(ui, &bh);
                let ph = b.payment_hash.clone().unwrap_or_default();
                hash_label(ui, &ph);
                let ranked = sealed::offers_for_blob(offers, &bh);
                if ranked.is_empty() {
                    muted(ui, "no providers yet");
                } else {
                    ui.vertical(|ui| {
                        for o in ranked.iter().take(3) {
                            ui.label(sealed::offer_label(o));
                        }
                    });
                }
                ui.end_row();
            }
        });
    // "Let the budget agent pick the cheapest / nearest provider per blob".
    btn(ui, "Want with budget agent", false, enabled)
}

/// A monospace hash with its full value on hover.
fn hash_label(ui: &mut Ui, full: &str) {
    ui.label(
        RichText::new(sealed::short_hex(full))
            .font(egui::FontId::new(11.5, theme::mono()))
            .color(theme::muted()),
    )
    .on_hover_text(full);
}

fn offers(ui: &mut Ui, rows: &[Value]) {
    section_label(ui, "Offers");
    if rows.is_empty() {
        muted(
            ui,
            "No other peer listings for this file yet — Query peers to refresh inventories.",
        );
        return;
    }
    Grid::new("files-offers")
        .striped(true)
        .num_columns(3)
        .show(ui, |ui| {
            for h in ["Peer", "Price", ""] {
                ui.label(RichText::new(h).color(theme::muted()));
            }
            ui.end_row();
            for (i, o) in rows.iter().enumerate() {
                if truthy(o, "local") {
                    pill(ui, "this node", theme::neutral());
                } else {
                    let who = model::text(o, "peerAlias").unwrap_or_else(|| {
                        short_id(
                            &model::text(o, "peerPubkey")
                                .or_else(|| model::text(o, "peerAddress"))
                                .unwrap_or_else(|| "peer".into()),
                        )
                    });
                    pill(ui, &who, theme::accent());
                }
                let price = RichText::new(price_label(o));
                ui.label(if i == 0 {
                    price.color(theme::success())
                } else {
                    price
                });
                let note = if o.get("published") == Some(&Value::Bool(false)) {
                    "unpublished"
                } else if i == 0 {
                    "lowest"
                } else {
                    ""
                };
                muted(ui, note);
                ui.end_row();
            }
        });
}

impl Screen for FilesScreen {
    fn id(&self) -> &str {
        FILES_TAB_ID
    }
    fn title(&self) -> &str {
        "Files"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Sidecar
    }
    /// Advanced mode, the documents feature on, and not Offline Mode
    /// (Dashboard.js:961-969).
    fn visible(&self, g: &Gates) -> bool {
        g.advanced && g.feature("documents") && !g.offline
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if blocked(ui, cx, "Files", true) {
            return;
        }
        if self.reopen.check(ui.ctx()) {
            self.refresh();
        }
        self.pump(ui, cx);
        let criteria = self.criteria.clone();
        let rows: Vec<Value> = filter(&self.docs, &criteria).into_iter().cloned().collect();
        ScrollArea::vertical()
            .id_salt("files-tab")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.header(ui, cx);
                ui.add_space(8.0);
                self.create_form(ui, cx);
                self.search_controls(ui, rows.len());
                self.table(ui, cx, &rows);
                self.detail_view(ui, cx);
            });
    }
    fn on_shell(&mut self, ev: &ShellEvent) {
        if let ShellEvent::Picked { id, paths } = ev {
            if *id == PICK_FILE {
                if let Some(path) = paths.first() {
                    self.picked = Some(path.clone());
                }
            }
        }
    }
}
