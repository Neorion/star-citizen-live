//! My logs (`renderMyLogsBody`, Dashboard.js ~1466, and `LogBrowser.js`):
//! the corpus feeding cumulative history, a folder browser over `fs_list`,
//! import and remove of folders and files, and re-scan. A page at `/logs`.

use crate::bg::{Refresh, Slot};
use crate::widgets::{chip, fmt_bytes, short_path, short_time, sub};
use gc_model::{BusMessage, LocalApi};
use gc_screen::{Action, Cx, PageFactory, PickKind, Screen, ScreenClass, ShellEvent};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{
    empty_state, panel, primary_button, secondary_button, Column, ColumnWidth, DataTable,
    TableState,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub const ROUTE: &str = "/logs";

/// Picker request ids, unique within the process.
static NEXT_PICK: AtomicU64 = AtomicU64::new(0x4c4f_4700_0000);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CorpusFile {
    pub path: String,
    pub role: String,
    pub channel: Option<String>,
    pub size: u64,
    pub synced: bool,
    pub exists: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Corpus {
    pub file_count: u64,
    pub total_size: u64,
    pub pending: u64,
    pub files: Vec<CorpusFile>,
    pub imported_dirs: Vec<String>,
    pub imported_files: Vec<String>,
    pub owner: Option<String>,
    pub history: Option<String>,
    pub live_logfile: Option<String>,
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

impl Corpus {
    pub fn parse(v: &Value) -> Corpus {
        let hc = &v["historyCounts"];
        Corpus {
            file_count: v["fileCount"].as_u64().unwrap_or(0),
            total_size: v["totalSize"].as_u64().unwrap_or(0),
            pending: v["pendingFiles"].as_u64().unwrap_or(0),
            files: v["files"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|f| CorpusFile {
                            path: f["path"].as_str().unwrap_or_default().to_string(),
                            role: f["role"].as_str().unwrap_or("corpus").to_string(),
                            channel: f["channel"].as_str().map(str::to_string),
                            size: f["size"].as_u64().unwrap_or(0),
                            synced: f["synced"].as_bool().unwrap_or(false),
                            exists: f["exists"].as_bool().unwrap_or(true),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            imported_dirs: strings(&v["importedDirs"]),
            imported_files: strings(&v["importedFiles"]),
            owner: v["ownerPubkey"].as_str().map(str::to_string),
            history: hc.is_object().then(|| {
                let n = |k: &str| hc[k].as_u64().unwrap_or(0);
                format!(
                    "History: {} missions \u{b7} {} deaths \u{b7} {} sessions \u{b7} {} pilots{}",
                    n("missions"),
                    n("deaths"),
                    n("sessions"),
                    n("players"),
                    v["lastSyncAt"]
                        .as_str()
                        .map(|t| format!(" \u{b7} flushed {}", short_time(t)))
                        .unwrap_or_default()
                )
            }),
            live_logfile: v["liveLogfile"].as_str().map(str::to_string),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_log: bool,
    pub size: Option<u64>,
    pub log_count: u64,
}

#[derive(Debug, Clone, Default)]
pub struct Listing {
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<Entry>,
    pub error: Option<String>,
}

impl Listing {
    pub fn parse(v: &Value) -> Listing {
        Listing {
            path: v["path"].as_str().unwrap_or_default().to_string(),
            parent: v["parent"].as_str().map(str::to_string),
            entries: v["entries"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|e| Entry {
                            name: e["name"].as_str().unwrap_or_default().to_string(),
                            path: e["path"].as_str().unwrap_or_default().to_string(),
                            is_dir: e["type"] == "dir",
                            is_log: e["isLog"].as_bool().unwrap_or(false),
                            size: e["size"].as_u64(),
                            log_count: e["logCount"].as_u64().unwrap_or(0),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            error: v["error"].as_str().map(str::to_string),
        }
    }
}

fn err_text(e: &gc_model::ApiError) -> String {
    e.body["error"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| format!("HTTP {}", e.status))
}

fn load_corpus(api: &dyn LocalApi) -> Result<Corpus, String> {
    api.corpus()
        .map(|v| Corpus::parse(&v))
        .map_err(|e| err_text(&e))
}

fn load_listing(api: &dyn LocalApi, path: &str) -> Result<Listing, String> {
    match api.fs_list(path) {
        Ok(v) => Ok(Listing::parse(&v)),
        // "path not found" still carries a listing to show.
        Err(e) if e.body.get("entries").is_some() => Ok(Listing::parse(&e.body)),
        Err(e) => Err(err_text(&e)),
    }
}

/// What an import, remove or sync reported.
fn summary(kind: &str, dirs: usize, files: usize, v: &Value) -> String {
    let res = &v["result"];
    match kind {
        "import" => {
            let mut parts = Vec::new();
            if dirs > 0 {
                parts.push(format!("{dirs} folder(s)"));
            }
            if files > 0 {
                parts.push(format!("{files} file(s)"));
            }
            format!(
                "Imported {} \u{b7} {} log files in corpus \u{b7} {} new lines parsed",
                parts.join(" + "),
                res["files"].as_u64().unwrap_or(0),
                res["lines"].as_u64().unwrap_or(0)
            )
        }
        "remove" => "Removed from import list (history kept)".into(),
        _ => format!(
            "Re-scan done \u{b7} {} files \u{b7} {} new lines",
            res["files"].as_u64().unwrap_or(0),
            res["lines"].as_u64().unwrap_or(0)
        ),
    }
}

/// The My logs page.
pub struct MyLogsPage {
    corpus_job: Slot<Result<Corpus, String>>,
    corpus: Option<Result<Corpus, String>>,
    refresh: Refresh,
    action_job: Slot<Result<String, String>>,
    status: Option<Result<String, String>>,
    fs_job: Slot<Result<Listing, String>>,
    listing: Option<Result<Listing, String>>,
    browse_to: Option<String>,
    path_input: String,
    selected: BTreeSet<String>,
    pick_dirs: Option<u64>,
    pick_files: Option<u64>,
    /// Paths the picker returned, waiting for `show` to import them.
    picked: Option<(Vec<String>, Vec<String>)>,
    table: TableState,
}

impl Default for MyLogsPage {
    fn default() -> Self {
        MyLogsPage {
            corpus_job: Slot::default(),
            corpus: None,
            refresh: Refresh::new(Duration::from_secs(2)),
            action_job: Slot::default(),
            status: None,
            fs_job: Slot::default(),
            listing: None,
            browse_to: None,
            path_input: String::new(),
            selected: BTreeSet::new(),
            pick_dirs: None,
            pick_files: None,
            picked: None,
            table: TableState::default(),
        }
    }
}

impl MyLogsPage {
    pub fn new() -> Self {
        Self::default()
    }

    fn run_action(&mut self, ctx: &egui::Context, cx: &Cx<'_>, kind: &'static str, body: Value) {
        let api: Arc<dyn LocalApi> = Arc::clone(cx.local);
        let dirs = body["dirs"].as_array().map_or(0, Vec::len);
        let files = body["files"].as_array().map_or(0, Vec::len);
        let started = self.action_job.start(ctx, kind, move || {
            let r = match kind {
                "import" => api.corpus_import(&body),
                "remove" => api.corpus_remove(&body),
                _ => api.corpus_sync(),
            };
            r.map(|v| summary(kind, dirs, files, &v))
                .map_err(|e| err_text(&e))
        });
        if started {
            self.status = Some(Ok(match kind {
                "import" => "Importing\u{2026}".into(),
                "remove" => "Removing\u{2026}".into(),
                _ => "Re-scanning logs\u{2026}".into(),
            }));
        }
    }

    fn corpus_panel(&mut self, ui: &mut egui::Ui, cx: &mut Cx<'_>) {
        let ctx = ui.ctx().clone();
        let mut sync = false;
        panel(
            ui,
            "My logs \u{2014} corpus feeding cumulative history",
            |ui| {
                let c = match &self.corpus {
                    None => {
                        sub(ui, "locating Game.log + logbackups\u{2026}");
                        return;
                    }
                    Some(Err(e)) => {
                        ui.colored_label(theme::hostile(), e);
                        return;
                    }
                    Some(Ok(c)) => c,
                };
                ui.horizontal_wrapped(|ui| {
                    sub(
                        ui,
                        format!(
                            "{} files \u{b7} {} \u{b7} {}",
                            c.file_count,
                            fmt_bytes(c.total_size),
                            if c.pending > 0 {
                                format!("{} pending sync", c.pending)
                            } else {
                                "cursors up to date".into()
                            }
                        ),
                    );
                    let busy = self.action_job.busy();
                    if ui
                        .add_enabled_ui(!busy, |ui| secondary_button(ui, "Re-scan logs"))
                        .inner
                        .clicked()
                    {
                        sync = true;
                    }
                });
                match &c.owner {
                Some(o) => sub(
                    ui,
                    format!("Owner key {}\u{2026}", o.chars().take(16).collect::<String>()),
                ),
                None => sub(
                    ui,
                    "Unlock identity to stamp this corpus as yours (local analyze works either way).",
                ),
            };
                if c.files.is_empty() {
                    sub(
                    ui,
                    "No Game.log or logbackups found yet. Import folders/files below, set the path in Settings, or start the game once.",
                );
                } else {
                    let cols = [
                        Column::new("Role", ColumnWidth::Fixed(80.0), |f: &CorpusFile| {
                            f.role.clone()
                        })
                        .sortable(|a, b| a.role.cmp(&b.role)),
                        Column::new("Status", ColumnWidth::Fixed(80.0), |f: &CorpusFile| {
                            if !f.exists {
                                "missing"
                            } else if f.synced {
                                "synced"
                            } else {
                                "pending"
                            }
                            .to_string()
                        })
                        .colored(|f: &CorpusFile| {
                            Some(if f.synced {
                                theme::success()
                            } else {
                                theme::warning()
                            })
                        }),
                        Column::new("File", ColumnWidth::Fill(1.0), |f: &CorpusFile| {
                            short_path(&f.path)
                        })
                        .sortable(|a, b| a.path.cmp(&b.path)),
                        Column::new("Channel", ColumnWidth::Fixed(80.0), |f: &CorpusFile| {
                            f.channel.clone().unwrap_or_default()
                        }),
                        Column::new("Size", ColumnWidth::Fixed(90.0), |f: &CorpusFile| {
                            fmt_bytes(f.size)
                        })
                        .right()
                        .mono()
                        .sortable(|a, b| a.size.cmp(&b.size)),
                    ];
                    let h = (c.files.len() as f32 * theme::ROW_H + 40.0).min(260.0);
                    ui.allocate_ui(egui::vec2(ui.available_width(), h), |ui| {
                        DataTable::new("logs-corpus", &cols, &c.files).show(ui, &mut self.table);
                    });
                }
                if let Some(h) = &c.history {
                    sub(ui, h);
                }
            },
        );
        if sync {
            self.run_action(&ctx, cx, "sync", Value::Null);
        }
    }

    fn import_panel(&mut self, ui: &mut egui::Ui, cx: &mut Cx<'_>) {
        let ctx = ui.ctx().clone();
        let (dirs, files) = match &self.corpus {
            Some(Ok(c)) => (c.imported_dirs.clone(), c.imported_files.clone()),
            _ => (Vec::new(), Vec::new()),
        };
        let busy = self.action_job.busy();
        let mut remove: Option<Value> = None;
        panel(
            ui,
            "Import logs \u{2014} folders and/or individually selected *.log files",
            |ui| {
                sub(
                ui,
                "Import an entire folder of Star Citizen logs, or tick individual *.log files. Parsed into cumulative history \u{2014} the game install is never modified.",
            );
                ui.horizontal_wrapped(|ui| {
                    ui.add_enabled_ui(!busy, |ui| {
                        if primary_button(ui, "Add folder\u{2026}").clicked() {
                            let id = NEXT_PICK.fetch_add(1, Ordering::Relaxed);
                            self.pick_dirs = Some(id);
                            cx.actions.push(Action::Pick {
                                id,
                                kind: PickKind::Folder,
                            });
                        }
                        if secondary_button(ui, "Add log files\u{2026}").clicked() {
                            let id = NEXT_PICK.fetch_add(1, Ordering::Relaxed);
                            self.pick_files = Some(id);
                            cx.actions.push(Action::Pick {
                                id,
                                kind: PickKind::LogFiles,
                            });
                        }
                    });
                });
                match &self.status {
                    Some(Ok(s)) => {
                        sub(ui, s);
                    }
                    Some(Err(e)) => {
                        ui.colored_label(theme::hostile(), e);
                    }
                    None => {}
                }
                if dirs.is_empty() && files.is_empty() {
                    sub(
                    ui,
                    "Nothing imported yet \u{2014} choose a folder, pick files, or browse below. Auto-discovery still covers the install Game.log + logbackups.",
                );
                }
                for (list, is_dir) in [(&dirs, true), (&files, false)] {
                    if list.is_empty() {
                        continue;
                    }
                    sub(
                        ui,
                        format!(
                            "{} imported {}{}",
                            list.len(),
                            if is_dir { "folder" } else { "file" },
                            if list.len() == 1 { "" } else { "s" }
                        ),
                    );
                    for p in list {
                        ui.horizontal(|ui| {
                            chip(ui, if is_dir { "folder" } else { "log" }, !is_dir);
                            ui.label(egui::RichText::new(short_path(p)).color(theme::muted()))
                                .on_hover_text(p);
                            if ui
                                .add_enabled_ui(!busy, |ui| secondary_button(ui, "Remove"))
                                .inner
                                .clicked()
                            {
                                remove = Some(if is_dir {
                                    json!({"dirs": [p], "files": []})
                                } else {
                                    json!({"dirs": [], "files": [p]})
                                });
                            }
                        });
                    }
                }
            },
        );
        if let Some(body) = remove {
            self.run_action(&ctx, cx, "remove", body);
        }
    }

    fn browser_panel(&mut self, ui: &mut egui::Ui, cx: &mut Cx<'_>) {
        let ctx = ui.ctx().clone();
        let busy = self.action_job.busy();
        let mut go: Option<String> = None;
        let mut import: Option<Value> = None;
        panel(ui, "Browse folders", |ui| {
            ui.horizontal(|ui| {
                let te = ui.add(
                    egui::TextEdit::singleline(&mut self.path_input)
                        .hint_text("folder path")
                        .desired_width(420.0),
                );
                if (te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                    || secondary_button(ui, "Go").clicked()
                {
                    go = Some(self.path_input.clone());
                }
                if self.fs_job.busy() {
                    sub(ui, "listing\u{2026}");
                }
            });
            let listing = match &self.listing {
                None => {
                    sub(ui, "loading\u{2026}");
                    return;
                }
                Some(Err(e)) => {
                    ui.colored_label(theme::hostile(), e);
                    return;
                }
                Some(Ok(l)) => l,
            };
            // Breadcrumbs.
            ui.horizontal_wrapped(|ui| {
                let sep = if listing.path.contains('\\') {
                    '\\'
                } else {
                    '/'
                };
                let mut acc = String::new();
                if listing.path.starts_with('/') {
                    acc.push('/');
                }
                let parts: Vec<&str> = listing
                    .path
                    .split(['/', '\\'])
                    .filter(|s| !s.is_empty())
                    .collect();
                for (i, part) in parts.iter().enumerate() {
                    if i > 0 {
                        ui.label(egui::RichText::new(sep.to_string()).color(theme::faint()));
                        if !acc.ends_with(sep) {
                            acc.push(sep);
                        }
                    }
                    acc.push_str(part);
                    if i + 1 == parts.len() {
                        ui.label(egui::RichText::new(*part).strong());
                    } else if ui.link(*part).clicked() {
                        go = Some(acc.clone());
                    }
                }
            });
            if let Some(e) = &listing.error {
                ui.colored_label(theme::warning(), e);
            }
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    if secondary_button(ui, "Import this folder").clicked() {
                        import = Some(json!({"dirs": [listing.path], "files": [], "sync": true}));
                    }
                    let n = self.selected.len();
                    if ui
                        .add_enabled_ui(n > 0, |ui| {
                            primary_button(ui, &format!("Import {n} selected"))
                        })
                        .inner
                        .clicked()
                    {
                        import = Some(json!({
                            "dirs": [],
                            "files": self.selected.iter().cloned().collect::<Vec<_>>(),
                            "sync": true,
                        }));
                    }
                });
                if secondary_button(ui, "Select all logs here").clicked() {
                    for e in listing.entries.iter().filter(|e| e.is_log) {
                        self.selected.insert(e.path.clone());
                    }
                }
                if !self.selected.is_empty() && secondary_button(ui, "Clear selection").clicked() {
                    self.selected.clear();
                }
            });
            egui::ScrollArea::vertical()
                .id_salt("logs-browser")
                .max_height(280.0)
                .show(ui, |ui| {
                    if let Some(p) = &listing.parent {
                        if ui.button("\u{2191} ..").clicked() {
                            go = Some(p.clone());
                        }
                    }
                    if listing.entries.is_empty() {
                        sub(ui, "Empty folder");
                    }
                    for e in &listing.entries {
                        ui.horizontal(|ui| {
                            if e.is_dir {
                                chip(ui, "dir", false);
                                if ui.link(&e.name).on_hover_text(&e.path).clicked() {
                                    go = Some(e.path.clone());
                                }
                                if e.log_count > 0 {
                                    sub(ui, format!("{} .log", e.log_count));
                                }
                            } else if e.is_log {
                                let mut on = self.selected.contains(&e.path);
                                if ui.checkbox(&mut on, &e.name).changed() {
                                    if on {
                                        self.selected.insert(e.path.clone());
                                    } else {
                                        self.selected.remove(&e.path);
                                    }
                                }
                                if let Some(s) = e.size {
                                    sub(ui, fmt_bytes(s));
                                }
                            } else {
                                chip(ui, "file", false);
                                ui.label(egui::RichText::new(&e.name).color(theme::faint()));
                            }
                        });
                    }
                });
        });
        if let Some(p) = go {
            self.browse_to = Some(p);
        }
        if let Some(body) = import {
            let files = body["files"].as_array().map_or(0, Vec::len);
            self.run_action(&ctx, cx, "import", body);
            if files > 0 {
                self.selected.clear();
            }
        }
    }
}

impl Screen for MyLogsPage {
    fn id(&self) -> &str {
        ROUTE
    }
    fn title(&self) -> &str {
        "My logs"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Local
    }

    fn on_bus(&mut self, msg: &BusMessage) {
        if matches!(msg, BusMessage::HistoryUpdated(_)) {
            self.refresh.mark();
        }
    }

    fn on_shell(&mut self, ev: &ShellEvent) {
        if let ShellEvent::Picked { id, paths } = ev {
            if paths.is_empty() {
                return;
            }
            if self.pick_dirs == Some(*id) {
                self.pick_dirs = None;
                self.picked = Some((paths.clone(), Vec::new()));
            } else if self.pick_files == Some(*id) {
                self.pick_files = None;
                self.picked = Some((Vec::new(), paths.clone()));
            }
        }
    }

    fn draws_back(&self) -> bool {
        true
    }
    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Cx<'_>) {
        let ctx = ui.ctx().clone();
        if let Some(r) = self.corpus_job.poll() {
            if let (Ok(c), None) = (&r, &self.listing) {
                // First answer: start browsing at the live log's folder.
                let start = c
                    .live_logfile
                    .clone()
                    .or_else(|| c.files.first().map(|f| f.path.clone()))
                    .and_then(|p| {
                        std::path::Path::new(&p)
                            .parent()
                            .map(|d| d.to_string_lossy().to_string())
                    })
                    .unwrap_or_default();
                if self.browse_to.is_none() {
                    self.browse_to = Some(start);
                }
            }
            self.corpus = Some(r);
        }
        if let Some(r) = self.fs_job.poll() {
            if let Ok(l) = &r {
                self.path_input = l.path.clone();
            }
            self.listing = Some(r);
        }
        if let Some(r) = self.action_job.poll() {
            self.status = Some(r);
            self.refresh.mark();
        }
        if let Some((dirs, files)) = self.picked.take() {
            if self.action_job.busy() {
                self.picked = Some((dirs, files));
            } else {
                self.run_action(
                    &ctx,
                    cx,
                    "import",
                    json!({"dirs": dirs, "files": files, "sync": true}),
                );
            }
        }
        if !self.corpus_job.busy() && self.refresh.due(&ctx, cx.now) {
            let api: Arc<dyn LocalApi> = Arc::clone(cx.local);
            self.corpus_job
                .start(&ctx, "corpus", move || load_corpus(api.as_ref()));
        }
        if !self.fs_job.busy() {
            if let Some(p) = self.browse_to.take() {
                let api: Arc<dyn LocalApi> = Arc::clone(cx.local);
                self.fs_job
                    .start(&ctx, "fs", move || load_listing(api.as_ref(), &p));
            }
        }

        egui::ScrollArea::vertical()
            .id_salt("logs-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if secondary_button(ui, "\u{2190} Back").clicked() {
                        cx.actions.push(Action::Back);
                    }
                    ui.heading("My logs");
                });
                ui.add_space(6.0);
                if self.corpus.is_none() && !self.corpus_job.busy() {
                    empty_state(ui, "My logs", "loading\u{2026}", None);
                }
                self.corpus_panel(ui, cx);
                ui.add_space(8.0);
                self.import_panel(ui, cx);
                ui.add_space(8.0);
                self.browser_panel(ui, cx);
            });
    }
}

/// Opens [`MyLogsPage`] for `/logs`.
pub struct LogsPages;

impl PageFactory for LogsPages {
    fn prefix(&self) -> &str {
        ROUTE
    }
    fn open(&self, route: &str) -> Option<Box<dyn Screen>> {
        let rest = route.strip_prefix(ROUTE)?;
        (rest.is_empty() || rest.starts_with('/') || rest.starts_with('?'))
            .then(|| Box::new(MyLogsPage::new()) as Box<dyn Screen>)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factory_matches_route_only() {
        assert!(LogsPages.open("/logs").is_some());
        assert!(LogsPages.open("/logs/").is_some());
        assert!(LogsPages.open("/logsx").is_none());
        assert!(LogsPages.open("/groups").is_none());
    }

    #[test]
    fn parses_corpus() {
        let c = Corpus::parse(&json!({
            "fileCount": 1, "totalSize": 10, "pendingFiles": 0,
            "files": [{"path": "/x/Game.log", "role": "live", "synced": true, "size": 10, "exists": true}],
            "importedDirs": ["/x"], "importedFiles": [],
            "historyCounts": {"missions": 1, "deaths": 0, "sessions": 1, "players": 1},
            "liveLogfile": "/x/Game.log"
        }));
        assert_eq!(c.files[0].role, "live");
        assert_eq!(c.imported_dirs, vec!["/x".to_string()]);
        assert!(c.history.unwrap().starts_with("History: 1 missions"));
    }
}
