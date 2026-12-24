//! Network ▸ Live feed (`renderLive`, Dashboard.js ~2735; `filterLiveFeed`,
//! functions/liveFeed.js ~737).
//!
//! Items come from `monitor.feed.items`. A new `LiveEvent` on the bus shows
//! at once as a provisional row built from the parsed line; the next monitor
//! read (at most every 2 s, only while shown) replaces it with the engine's
//! own item.

use crate::bg::{Refresh, Slot};
use crate::model::Pick;
use crate::rules::{self, Rule};
use crate::widgets::{chip_row, short_time, sub};
use gc_model::{BusMessage, LocalApi, ParsedLine};
use gc_screen::{Cx, Gates, Poller, Prefs, Screen, ScreenClass};
use gc_ui_kit::names::friendly_text;
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{
    badge, mono_column_width, pill, secondary_button, Column, ColumnWidth, DataTable, TableState,
};
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

pub const FEED_SOURCES_KEY: &str = "feedSources";
const LIVE_CAP: usize = 500;
/// Peers', groups' and chat events come from the sidecar, asked for only
/// while the feed shows more than this PC's log.
const SHARED_FEED: &str = "/services/star-citizen/feed?limit=1000";
const SHARED_EVERY: Duration = Duration::from_secs(10);

/// The sidecar's items this PC's own log does not already give.
fn shared_items(v: &Value) -> Vec<FeedItem> {
    v["items"]
        .as_array()
        .into_iter()
        .flatten()
        .map(FeedItem::from_json)
        .filter(|i| {
            i.source != "local" || matches!(i.category.as_str(), "chat" | "broadcast" | "note")
        })
        .collect()
}

/// One feed item (`FeedItem`, server.md section 3).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FeedItem {
    pub id: String,
    pub ts: String,
    pub category: String,
    pub source: String,
    pub source_id: Option<String>,
    pub kind: String,
    pub label: String,
    pub who: Option<String>,
    pub body: String,
    pub meta: Option<String>,
    /// `(kind, label, value)`.
    pub badges: Vec<(String, String, String)>,
    pub raw: Option<String>,
    pub has_raw: bool,
    pub prov_label: String,
    pub prov_detail: Option<String>,
    pub peer_alias: Option<String>,
    pub peer_id: Option<String>,
    /// Built here from a bus event, waiting for the next monitor read.
    pub provisional: bool,
}

fn st(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

impl FeedItem {
    pub fn from_json(v: &Value) -> FeedItem {
        let prov = &v["provenance"];
        FeedItem {
            id: v["id"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| v["id"].to_string()),
            ts: st(v, "ts").unwrap_or_default(),
            category: st(v, "category").unwrap_or_else(|| "log".into()),
            source: st(v, "source").unwrap_or_else(|| "local".into()),
            source_id: st(v, "sourceId"),
            kind: st(v, "kind").unwrap_or_default(),
            label: st(v, "label").unwrap_or_default(),
            who: st(v, "who"),
            body: st(v, "body").unwrap_or_default(),
            meta: st(v, "meta"),
            badges: v["badges"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|b| {
                            let kind = st(b, "kind").unwrap_or_default();
                            (
                                kind.clone(),
                                st(b, "label").unwrap_or(kind),
                                st(b, "value").unwrap_or_default(),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default(),
            raw: st(v, "raw"),
            has_raw: v["hasRaw"].as_bool().unwrap_or(false),
            prov_label: st(prov, "label").unwrap_or_else(|| "local".into()),
            prov_detail: st(prov, "detail"),
            peer_alias: st(prov, "peerAlias"),
            peer_id: st(prov, "peerId"),
            provisional: false,
        }
    }

    /// A provisional item for a line straight off the live tail (port of
    /// `itemFromRecent`'s main cases).
    pub fn from_line(line: &ParsedLine, seq: u64) -> FeedItem {
        let kind = line.kind.clone();
        let recognized = kind != "log:raw" && kind != "log:notice";
        let category = if recognized {
            category_for_kind(&kind)
        } else {
            "log"
        };
        let q = first_quoted(&line.raw);
        let rest = strip_log_prefix(&line.raw);
        let body = match kind.as_str() {
            "quantum:select" => q.map_or("Selected a quantum target".into(), |q| {
                format!("Selected quantum target: {q}")
            }),
            "quantum:arrive" => q.map_or("Quantum drive arrived".into(), |q| {
                format!("Arrived at {q}")
            }),
            "quantum:route" => q.map_or("Calculating quantum route".into(), |q| {
                format!("Plotted route to {q}")
            }),
            "session:start" => "Game session started".into(),
            _ if kind.starts_with("mission:") => q
                .map(str::to_string)
                .unwrap_or_else(|| rest.chars().take(160).collect()),
            _ => rest.chars().take(160).collect(),
        };
        let label: String = if recognized {
            humanize_kind(&kind)
                .split(" \u{b7} ")
                .next()
                .unwrap_or("")
                .chars()
                .take(18)
                .collect()
        } else if kind == "log:notice" {
            "notice".into()
        } else {
            "log".into()
        };
        let who = line
            .str_field("player")
            .or_else(|| line.str_field("handle"))
            .map(str::to_string);
        let raw = line.raw.trim().to_string();
        let has_raw = !raw.is_empty() && raw != body.trim();
        let ts = line.timestamp.clone().unwrap_or_default();
        FeedItem {
            id: format!("live:{seq}:{ts}:{kind}"),
            ts,
            category: category.into(),
            source: "local".into(),
            kind,
            badges: vec![(
                "type".into(),
                if recognized { "event" } else { "status" }.into(),
                if recognized {
                    label.clone()
                } else {
                    "unrecognized".into()
                },
            )],
            label,
            who,
            body,
            meta: line.tag.clone(),
            raw: Some(raw),
            has_raw,
            prov_label: "local".into(),
            prov_detail: Some("This Game.log / node".into()),
            provisional: true,
            ..Default::default()
        }
    }
}

/// `categoryForKind` for Game.log kinds.
pub fn category_for_kind(k: &str) -> &'static str {
    if k == "ChatMessage" || k == "chat" {
        "chat"
    } else if k == "MissionBroadcast" || k == "broadcast" {
        "broadcast"
    } else if k.starts_with("mission:") || k.starts_with("Mission") {
        "mission"
    } else if matches!(
        k,
        "kill" | "player:death" | "player:incap" | "vehicle:destroy"
    ) {
        "combat"
    } else if k.starts_with("quantum:") {
        "quantum"
    } else if k == "hud:notification" {
        "notify"
    } else if k == "player:login" || k == "player:crimestat" || k.starts_with("session:") {
        "player"
    } else if k.is_empty() || k == "log" || k == "log:raw" || k == "log:notice" {
        "log"
    } else if k.starts_with("player:") {
        "player"
    } else {
        "log"
    }
}

fn humanize_kind(kind: &str) -> String {
    let k = if kind.is_empty() { "event" } else { kind };
    let mut s = match k.find(':') {
        Some(i) if k[..i].chars().all(|c| c.is_ascii_lowercase()) && i > 0 => {
            format!("{} {}", &k[..i], &k[i + 1..])
        }
        _ => k.to_string(),
    };
    s = s.replace(':', " \u{b7} ").replace('_', " ");
    s
}

fn strip_log_prefix(raw: &str) -> String {
    let mut s = raw.trim();
    if s.starts_with('<')
        && s.get(1..5)
            .is_some_and(|y| y.bytes().all(|b| b.is_ascii_digit()))
    {
        if let Some(i) = s.find('>') {
            s = s[i + 1..].trim_start();
        }
    }
    for ch in ["[Notice]", "[Error]", "[Warning]", "[Display]"] {
        if s.len() >= ch.len() && s[..ch.len()].eq_ignore_ascii_case(ch) {
            s = s[ch.len()..].trim_start();
        }
    }
    if s.starts_with('<') {
        if let Some(i) = s.find('>') {
            s = s[i + 1..].trim_start();
        }
    }
    s.trim().to_string()
}

fn first_quoted(raw: &str) -> Option<&str> {
    let mut rest = raw;
    while let Some(i) = rest.find('\'') {
        let after = &rest[i + 1..];
        let j = after.find('\'')?;
        let inner = &after[..j];
        let n = inner.chars().count();
        if (2..=80).contains(&n) {
            return Some(inner);
        }
        rest = after;
    }
    None
}

/// Feed filters (`filterLiveFeed`): `None` or empty sets include all.
#[derive(Debug, Clone, Default)]
pub struct FeedFilter {
    pub categories: Pick,
    pub sources: Pick,
    pub keywords: Vec<String>,
}

/// `keywordsFrom`: comma-separated, trimmed, lower case.
pub fn keywords_from(s: &str) -> Vec<String> {
    s.split(',')
        .map(|k| k.trim().to_lowercase())
        .filter(|k| !k.is_empty())
        .collect()
}

pub fn filter_live_feed<'a>(items: &'a [FeedItem], f: &FeedFilter) -> Vec<&'a FeedItem> {
    let on = |set: &Pick, v: &str| set.as_ref().is_none_or(|s| s.is_empty() || s.contains(v));
    items
        .iter()
        .filter(|it| {
            if !on(&f.categories, &it.category) || !on(&f.sources, &it.source) {
                return false;
            }
            if f.keywords.is_empty() {
                return true;
            }
            let badge_text: Vec<String> = it
                .badges
                .iter()
                .map(|(_, l, v)| format!("{l} {v}"))
                .collect();
            let hay = [
                it.body.as_str(),
                it.raw.as_deref().unwrap_or(""),
                it.who.as_deref().unwrap_or(""),
                it.kind.as_str(),
                it.label.as_str(),
                &badge_text.join(" "),
                it.prov_label.as_str(),
                it.prov_detail.as_deref().unwrap_or(""),
                it.peer_alias.as_deref().unwrap_or(""),
                it.peer_id.as_deref().unwrap_or(""),
            ]
            .join(" ")
            .to_lowercase();
            f.keywords.iter().any(|k| hay.contains(k.as_str()))
        })
        .collect()
}

/// Prefs `feedSources`: missing = local only; `"all"`, `""` or `[]` = all.
pub fn read_sources(p: &Prefs) -> Pick {
    match p.get(FEED_SOURCES_KEY) {
        None => Some(["local".to_string()].into_iter().collect()),
        Some(Value::String(_)) => None,
        Some(Value::Array(a)) if a.is_empty() => None,
        Some(Value::Array(a)) => Some(
            a.iter()
                .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
                .collect(),
        ),
        Some(_) => Some(["local".to_string()].into_iter().collect()),
    }
}

pub fn write_sources(p: &mut Prefs, s: &Pick) {
    match s {
        Some(set) if !set.is_empty() => p.set(
            FEED_SOURCES_KEY,
            Value::Array(set.iter().cloned().map(Value::from).collect()),
        ),
        _ => p.set(FEED_SOURCES_KEY, Value::from("all")),
    }
}

/// What a monitor read gives the feed.
#[derive(Debug, Clone, Default)]
pub struct FeedData {
    pub items: Vec<FeedItem>,
    pub categories: Vec<(String, String)>,
    pub sources: Vec<(String, String)>,
    pub mission_stats: String,
    pub log_sub: String,
    pub error: Option<String>,
}

fn pairs(v: &Value) -> Vec<(String, String)> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    Some((
                        p.get(0)?.as_str()?.to_string(),
                        p.get(1)?.as_str()?.to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Read and parse the monitor (worker thread).
pub fn load_feed(api: &dyn LocalApi) -> FeedData {
    match api.monitor(Some(300)) {
        Err(e) => FeedData {
            error: Some(
                e.body["error"]
                    .as_str()
                    .unwrap_or("monitor unavailable")
                    .to_string(),
            ),
            ..Default::default()
        },
        Ok(v) => {
            let feed = &v["feed"];
            let ms = &v["missionStats"];
            let n = |k: &str| ms[k].as_u64().unwrap_or(0);
            let info = &v["loginfo"];
            let log_sub = if info["exists"].as_bool() == Some(true) {
                format!(
                    "{} \u{b7} {} \u{b7} {}",
                    info["channel"].as_str().unwrap_or("log"),
                    crate::widgets::fmt_bytes(info["size"].as_u64().unwrap_or(0)),
                    short_time(info["mtime"].as_str().unwrap_or(""))
                )
            } else {
                "Game.log not found \u{2014} set path in Settings".into()
            };
            let mut categories = pairs(&feed["categories"]);
            if categories.is_empty() {
                categories = DEFAULT_CATEGORIES
                    .iter()
                    .map(|(a, b)| (a.to_string(), b.to_string()))
                    .collect();
            }
            let mut sources = pairs(&feed["sources"]);
            if sources.is_empty() {
                sources = vec![
                    ("local".into(), "Local".into()),
                    ("peer".into(), "Peers".into()),
                    ("group".into(), "Groups".into()),
                ];
            }
            FeedData {
                items: feed["items"]
                    .as_array()
                    .map(|a| a.iter().map(FeedItem::from_json).collect())
                    .unwrap_or_default(),
                categories,
                sources,
                mission_stats: format!(
                    "missions \u{2714}{} \u{b7} \u{21a9}{} \u{b7} \u{2716}{} \u{b7} \u{25cf}{}",
                    n("completed"),
                    n("abandoned"),
                    n("failed"),
                    n("active")
                ),
                log_sub,
                error: None,
            }
        }
    }
}

const DEFAULT_CATEGORIES: [(&str, &str); 9] = [
    ("chat", "Chat"),
    ("mission", "Missions"),
    ("combat", "Combat"),
    ("player", "Players"),
    ("quantum", "Quantum"),
    ("broadcast", "Broadcasts"),
    ("note", "Notes"),
    ("notify", "HUD"),
    ("log", "Other"),
];

/// A table row for one visible item.
struct Row {
    idx: usize,
    time: String,
    label: String,
    who: String,
    text: String,
    from: String,
    hit: bool,
    provisional: bool,
}

/// The Network ▸ Live feed sub-view.
pub struct FeedScreen {
    job: Slot<(u64, FeedData)>,
    data: Option<FeedData>,
    refresh: Refresh,
    rules_job: Slot<Vec<Rule>>,
    rules: Option<Vec<Rule>>,
    active_rules: Vec<Regex>,
    disabled: BTreeSet<String>,
    shared_poll: Poller,
    shared: Vec<FeedItem>,
    /// Provisional items from the bus, oldest first, with their sequence.
    live: VecDeque<(u64, FeedItem)>,
    live_seq: u64,
    categories: Pick,
    keyword: String,
    raw: bool,
    table: TableState,
    /// Every item shown (provisional first), and the filtered rows over it.
    all: Vec<FeedItem>,
    rows: Vec<Row>,
    /// Item id of each row, to keep the selection across rebuilds.
    rows_prev_id: Vec<String>,
    dirty: bool,
}

impl Default for FeedScreen {
    fn default() -> Self {
        FeedScreen {
            job: Slot::default(),
            data: None,
            refresh: Refresh::new(Duration::from_secs(2)),
            rules_job: Slot::default(),
            rules: None,
            active_rules: Vec::new(),
            disabled: BTreeSet::new(),
            shared_poll: Poller::new(SHARED_FEED, SHARED_EVERY),
            shared: Vec::new(),
            live: VecDeque::new(),
            live_seq: 0,
            categories: None,
            keyword: String::new(),
            raw: false,
            table: TableState::default(),
            all: Vec::new(),
            rows: Vec::new(),
            rows_prev_id: Vec::new(),
            dirty: true,
        }
    }
}

impl FeedScreen {
    pub fn new() -> Self {
        Self::default()
    }

    fn rebuild(&mut self, sources: &Pick) {
        let mut all: Vec<FeedItem> = self.live.iter().rev().map(|(_, i)| i.clone()).collect();
        if let Some(d) = &self.data {
            all.extend(d.items.iter().cloned());
        }
        if !self.shared.is_empty() {
            let known: std::collections::HashSet<&str> =
                all.iter().map(|i| i.id.as_str()).collect();
            let more: Vec<FeedItem> = self
                .shared
                .iter()
                .filter(|i| !known.contains(i.id.as_str()))
                .cloned()
                .collect();
            all.extend(more);
            // Newest first; ISO times sort as text, and equal ones keep
            // their order.
            all.sort_by(|a, b| b.ts.cmp(&a.ts));
        }
        let filter = FeedFilter {
            categories: self.categories.clone(),
            sources: sources.clone(),
            keywords: keywords_from(&self.keyword),
        };
        let shown = filter_live_feed(&all, &filter);
        let index: std::collections::HashMap<&str, usize> = all
            .iter()
            .enumerate()
            .map(|(i, it)| (it.id.as_str(), i))
            .collect();
        self.rows = shown
            .iter()
            .map(|it| {
                let raw = it.raw.as_deref().unwrap_or("");
                Row {
                    idx: index.get(it.id.as_str()).copied().unwrap_or(0),
                    time: short_time(&it.ts),
                    label: it.label.clone(),
                    who: it.who.as_deref().map(friendly_text).unwrap_or_default(),
                    // Raw lines: the original Game.log line, ids and all.
                    text: if self.raw && !raw.is_empty() {
                        raw.to_string()
                    } else {
                        friendly_text(&it.body)
                    },
                    from: it.prov_label.clone(),
                    hit: rules::hits(&self.active_rules, raw),
                    provisional: it.provisional,
                }
            })
            .collect();
        let keep = self
            .table
            .selected
            .and_then(|i| self.rows_prev_id.get(i).cloned());
        self.all = all;
        self.rows_prev_id = self
            .rows
            .iter()
            .map(|r| {
                self.all
                    .get(r.idx)
                    .map(|it| it.id.clone())
                    .unwrap_or_default()
            })
            .collect();
        self.table.selected = keep.and_then(|id| self.rows_prev_id.iter().position(|x| *x == id));
        self.table.invalidate();
        self.dirty = false;
    }

    fn detail(&self, ui: &mut egui::Ui, it: &FeedItem) {
        gc_ui_kit::widgets::panel(ui, "Selected item", |ui| {
            ui.horizontal_wrapped(|ui| {
                badge(ui, &it.label, theme::Status::Neutral);
                if let Some(w) = &it.who {
                    ui.label(egui::RichText::new(w).strong());
                }
                ui.label(egui::RichText::new(&it.ts).color(theme::muted()));
                if it.provisional {
                    pill(ui, "live", theme::accent_ink());
                }
            });
            ui.label(friendly_text(&it.body));
            ui.horizontal_wrapped(|ui| {
                for (kind, label, value) in &it.badges {
                    let color = match kind.as_str() {
                        "outcome" | "status" => theme::warning(),
                        "player" => theme::friendly(),
                        _ => theme::neutral(),
                    };
                    pill(ui, &format!("{label}: {value}"), color);
                }
            });
            sub(
                ui,
                format!(
                    "from {}{}",
                    it.prov_label,
                    it.prov_detail
                        .as_deref()
                        .map(|d| format!(" \u{b7} {d}"))
                        .unwrap_or_default()
                ),
            );
            if let Some(raw) = it.raw.as_deref().filter(|r| !r.is_empty()) {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(raw)
                            .font(egui::FontId::monospace(11.5))
                            .color(theme::muted()),
                    )
                    .wrap(),
                );
            }
            if secondary_button(ui, "Copy").clicked() {
                ui.ctx()
                    .copy_text(it.raw.clone().unwrap_or_else(|| it.body.clone()));
            }
        });
    }
}

impl Screen for FeedScreen {
    fn id(&self) -> &str {
        "network/feed"
    }
    fn title(&self) -> &str {
        "Feed"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Local
    }
    fn visible(&self, gates: &Gates) -> bool {
        !gates.offline
    }

    fn on_bus(&mut self, msg: &BusMessage) {
        match msg {
            BusMessage::LiveEvent(line) => {
                self.live_seq += 1;
                self.live
                    .push_back((self.live_seq, FeedItem::from_line(line, self.live_seq)));
                while self.live.len() > LIVE_CAP {
                    self.live.pop_front();
                }
                self.refresh.mark();
                self.dirty = true;
            }
            BusMessage::HistoryUpdated(_) | BusMessage::LogStatus { .. } => self.refresh.mark(),
            _ => {}
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, cx: &mut Cx<'_>) {
        let ctx = ui.ctx().clone();
        // Collect answers.
        if let Some((seq, d)) = self.job.poll() {
            // Items seen before the read started are in it now.
            self.live.retain(|(s, _)| *s > seq);
            self.data = Some(d);
            self.dirty = true;
        }
        if let Some(r) = self.rules_job.poll() {
            self.rules = Some(r);
            self.dirty = true;
        }
        if self.rules.is_none() && !self.rules_job.busy() {
            let api: Arc<dyn LocalApi> = Arc::clone(cx.local);
            self.rules_job.start(&ctx, "rules", move || {
                api.rules().map(|v| rules::parse(&v)).unwrap_or_default()
            });
        }
        if !self.job.busy() && self.refresh.due(&ctx, cx.now) {
            let api: Arc<dyn LocalApi> = Arc::clone(cx.local);
            let seq = self.live_seq;
            self.job
                .start(&ctx, "feed", move || (seq, load_feed(api.as_ref())));
        }
        let off = rules::disabled(cx.prefs);
        if off != self.disabled || (self.active_rules.is_empty() && self.rules.is_some()) {
            if let Some(r) = &self.rules {
                self.active_rules = rules::active(r, &off);
            }
            self.disabled = off;
            self.dirty = true;
        }
        let mut sources = read_sources(cx.prefs);
        let widened = !sources
            .as_ref()
            .is_some_and(|s| s.len() == 1 && s.contains("local"));
        if widened && cx.gates.sidecar_up && self.shared_poll.tick(&ctx, cx.remote, cx.now) {
            if let Some(v) = self.shared_poll.value() {
                self.shared = shared_items(v);
                self.dirty = true;
            }
        }

        // Header.
        ui.horizontal_wrapped(|ui| {
            ui.heading("Live feed");
            if let Some(d) = &self.data {
                sub(ui, &d.mission_stats);
                sub(ui, &d.log_sub);
            }
            if secondary_button(ui, "My logs\u{2026}").clicked() {
                cx.actions.push(gc_screen::Action::Navigate("/logs".into()));
            }
            if secondary_button(ui, "Copy all").clicked() {
                let text: Vec<String> = self
                    .rows
                    .iter()
                    .filter_map(|r| self.all.get(r.idx))
                    .map(|it| it.raw.clone().unwrap_or_else(|| it.body.clone()))
                    .filter(|s| !s.is_empty())
                    .collect();
                ui.ctx().copy_text(text.join("\n"));
            }
        });
        let local_only = sources
            .as_ref()
            .is_some_and(|s| s.len() == 1 && s.contains("local"));
        sub(
            ui,
            if local_only {
                "Showing your local Game.log by default \u{2014} enable Peers / Groups (or All) to widen context."
            } else {
                "Parsed Game.log, peer shares, group chat & broadcasts \u{2014} newest first."
            },
        );

        // Filters.
        let (cats, srcs) = match &self.data {
            Some(d) => (d.categories.clone(), d.sources.clone()),
            None => (
                DEFAULT_CATEGORIES
                    .iter()
                    .map(|(a, b)| (a.to_string(), b.to_string()))
                    .collect(),
                vec![
                    ("local".to_string(), "Local".to_string()),
                    ("peer".to_string(), "Peers".to_string()),
                    ("group".to_string(), "Groups".to_string()),
                ],
            ),
        };
        if let Some(v) = chip_row(ui, "type", &cats, &self.categories) {
            if v.is_empty() {
                self.categories = None;
            } else {
                crate::model::toggle(&mut self.categories, &v);
            }
            self.dirty = true;
        }
        if let Some(v) = chip_row(ui, "from", &srcs, &sources) {
            if v.is_empty() {
                sources = None;
            } else {
                crate::model::toggle(&mut sources, &v);
            }
            write_sources(cx.prefs, &sources);
            self.dirty = true;
        }
        ui.horizontal(|ui| {
            let te = ui.add(
                egui::TextEdit::singleline(&mut self.keyword)
                    .hint_text("filter by keyword(s), comma-separated\u{2026}")
                    .desired_width(320.0),
            );
            if te.changed() {
                self.dirty = true;
            }
            if ui.checkbox(&mut self.raw, "Raw lines").changed() {
                self.dirty = true;
            }
        });
        if self.dirty {
            self.rebuild(&sources);
        }
        sub(
            ui,
            if self.rows.len() != self.all.len() {
                format!("{} shown / {}", self.rows.len(), self.all.len())
            } else {
                format!("{} shown", self.rows.len())
            },
        );
        if let Some(e) = self.data.as_ref().and_then(|d| d.error.as_ref()) {
            ui.colored_label(theme::hostile(), e);
        }
        if widened && (!cx.gates.sidecar_up || self.shared_poll.error().is_some()) {
            ui.colored_label(
                theme::warning(),
                "Peers and groups can't be read right now \u{2014} showing this PC's log.",
            );
        }

        if let Some(it) = self
            .table
            .selected
            .and_then(|i| self.rows.get(i))
            .and_then(|r| self.all.get(r.idx))
            .cloned()
        {
            self.detail(ui, &it);
        }

        if self.rows.is_empty() {
            let msg = if self.data.is_none() && self.live.is_empty() {
                "loading the feed\u{2026}"
            } else if !self.all.is_empty() {
                if local_only {
                    "only local events are shown \u{2014} enable Peers, Groups, or All on from to expand"
                } else {
                    "nothing matches these filters \u{2014} click All on type/from, or clear keywords"
                }
            } else {
                "nothing local yet \u{2014} play to collect Game.log events, or expand from to Peers / Groups"
            };
            gc_ui_kit::widgets::empty_state(ui, "No feed items", msg, None);
            return;
        }
        let cols = [
            Column::new(
                "Time",
                ColumnWidth::Fixed(mono_column_width(ui, "00:00:00")),
                |r: &Row| r.time.clone(),
            )
            .mono(),
            Column::new("Event", ColumnWidth::Fixed(120.0), |r: &Row| {
                r.label.clone()
            })
            .colored(|r: &Row| {
                if r.provisional {
                    Some(theme::accent_ink())
                } else {
                    None
                }
            }),
            Column::new("Who", ColumnWidth::Fixed(130.0), |r: &Row| r.who.clone()),
            Column::new("Line", ColumnWidth::Fill(1.0), |r: &Row| r.text.clone()).colored(
                |r: &Row| {
                    if r.hit {
                        Some(theme::warning())
                    } else {
                        None
                    }
                },
            ),
            Column::new("From", ColumnWidth::Fixed(70.0), |r: &Row| r.from.clone()),
        ];
        DataTable::new("gc-live-feed", &cols, &self.rows).show(ui, &mut self.table);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn item(cat: &str, src: &str, body: &str) -> FeedItem {
        FeedItem {
            id: body.into(),
            category: cat.into(),
            source: src.into(),
            body: body.into(),
            ..Default::default()
        }
    }

    #[test]
    fn filter_matches_js() {
        let items = vec![
            item("mission", "local", "Mission accepted"),
            item("combat", "peer", "TestPilot died"),
            item("chat", "group", "hello"),
        ];
        let mut f = FeedFilter::default();
        assert_eq!(filter_live_feed(&items, &f).len(), 3);
        f.sources = Some(["local".to_string()].into_iter().collect());
        assert_eq!(filter_live_feed(&items, &f).len(), 1);
        f.sources = None;
        f.keywords = keywords_from(" DIED , nothing ");
        assert_eq!(filter_live_feed(&items, &f)[0].body, "TestPilot died");
        f.keywords.clear();
        f.categories = Some(["chat".to_string()].into_iter().collect());
        assert_eq!(filter_live_feed(&items, &f).len(), 1);
    }

    #[test]
    fn rows_show_friendly_names_and_raw_toggle_keeps_the_line() {
        let raw = "<2026-01-01T09:28:32Z> [Notice] <Actor Death> CActor::Kill: \
                   'PU_Human-NineTails-Gunner-Male-Light_01_5616254923321' [1] ...";
        let it = FeedItem {
            id: "k1".into(),
            ts: "2026-01-01T09:28:32Z".into(),
            category: "combat".into(),
            source: "local".into(),
            body: "TestPilot killed PU_Human-NineTails-Gunner-Male-Light_01_5616254923321 \
                   with BEHR_LaserCannon_S5_9796670561043"
                .into(),
            raw: Some(raw.into()),
            ..Default::default()
        };
        let mut f = FeedScreen::new();
        f.data = Some(FeedData {
            items: vec![it],
            ..Default::default()
        });
        f.rebuild(&None);
        assert_eq!(f.rows[0].time, "09:28:32");
        assert_eq!(
            f.rows[0].text,
            "TestPilot killed Nine Tails Gunner (NPC) with Laser Cannon S5"
        );
        f.raw = true;
        f.rebuild(&None);
        assert_eq!(f.rows[0].text, raw);
    }

    #[test]
    fn time_column_fits_hh_mm_ss() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        ctx.run_ui(Default::default(), |_| {})
            .textures_delta
            .clear();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let w = mono_column_width(ui, "00:00:00");
            let text = ui
                .painter()
                .layout_no_wrap(
                    "09:28:32".into(),
                    egui::FontId::monospace(12.5),
                    theme::ink(),
                )
                .size()
                .x;
            // Cell = width minus 10 pt padding each side.
            assert!(w - 20.0 >= text, "{w} too narrow for {text}");
            assert!(w > 78.0 || text + 20.0 <= 78.0);
        });
        out.textures_delta.clear();
    }

    #[test]
    fn sources_pref_round_trip() {
        let mut p = Prefs::default();
        assert_eq!(read_sources(&p).unwrap().len(), 1);
        write_sources(&mut p, &None);
        assert!(read_sources(&p).is_none());
        let s: Pick = Some(
            ["peer".to_string(), "local".to_string()]
                .into_iter()
                .collect(),
        );
        write_sources(&mut p, &s);
        assert_eq!(read_sources(&p), s);
    }

    #[test]
    fn provisional_item_from_line() {
        let line: ParsedLine = serde_json::from_value(json!({
            "kind": "quantum:select", "channel": "Notice", "tag": "Jump Drive",
            "timestamp": "2026-07-23T23:55:53.091Z",
            "raw": "<2026-07-23T23:55:53.091Z> [Notice] <Jump Drive> selected 'Port Olisar' now",
            "rest": "selected 'Port Olisar' now", "verified": true
        }))
        .unwrap();
        let it = FeedItem::from_line(&line, 1);
        assert_eq!(it.category, "quantum");
        assert_eq!(it.body, "Selected quantum target: Port Olisar");
        assert_eq!(it.label, "quantum select");
        assert!(it.has_raw && it.provisional);
        assert_eq!(category_for_kind("player:death"), "combat");
        assert_eq!(
            strip_log_prefix("<2026-01-01T00:00:00Z> [Notice] <Tag> body"),
            "body"
        );
        assert_eq!(first_quoted("a 'x' b 'yes'"), Some(" b "));
        assert_eq!(first_quoted("go 'yes' now"), Some("yes"));
    }
}
