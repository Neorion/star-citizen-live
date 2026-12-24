//! The Quiet servers tab: pick a city or a time zone, see when each server
//! region is likely asleep in your own clock. Estimates only; see
//! [`crate::quiet`].

use super::{chip, sub};
use crate::quiet::cities::{self, City, CITIES};
use crate::quiet::{self, Row, Window, LEVELS, REGIONS};
use egui::{Color32, RichText, Sense, Stroke, StrokeKind, Ui};
use gc_screen::{Cx, Screen, ScreenClass};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::panel;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde_json::json;
use std::time::Duration;

/// Preference keys (saved with the app's other preferences).
pub const PREF_CITY: &str = "quietServers.city";
pub const PREF_ZONE: &str = "quietServers.zone";
/// Days offered: today and the six after it.
const DAYS: usize = 7;

/// Busy colours, asleep to peak (Neo's page).
const LEVEL_COLORS: [Color32; 5] = [
    Color32::from_rgb(0x0d, 0x5c, 0x3a),
    Color32::from_rgb(0x2f, 0x7a, 0x3f),
    Color32::from_rgb(0x7a, 0x6f, 0x2a),
    Color32::from_rgb(0xa3, 0x5a, 0x22),
    Color32::from_rgb(0xa3, 0x2f, 0x2f),
];

pub struct QuietServersScreen {
    loaded: bool,
    city: Option<&'static City>,
    zone_name: String,
    zone: TimeZone,
    day: usize,
    city_filter: String,
    zone_filter: String,
    zones: Vec<String>,
    cache: Option<(String, Date, Vec<Row>)>,
}

impl Default for QuietServersScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl QuietServersScreen {
    pub fn new() -> Self {
        QuietServersScreen {
            loaded: false,
            city: None,
            zone_name: "UTC".into(),
            zone: TimeZone::UTC,
            day: 0,
            city_filter: String::new(),
            zone_filter: String::new(),
            zones: Vec::new(),
            cache: None,
        }
    }

    /// The time zone the dashboard shows (IANA name).
    pub fn zone_name(&self) -> &str {
        &self.zone_name
    }

    /// The chosen city, if any.
    pub fn city(&self) -> Option<&'static City> {
        self.city
    }

    fn set_zone(&mut self, name: &str) {
        self.zone_name = name.to_string();
        self.zone = quiet::zone(name);
        self.cache = None;
    }

    /// Choose a city (its zone follows) and save it.
    pub fn choose_city(&mut self, c: &'static City, cx: &mut Cx<'_>) {
        self.city = Some(c);
        self.set_zone(c.tz);
        cx.prefs.set(PREF_CITY, json!(c.id));
        cx.prefs.set(PREF_ZONE, json!(c.tz));
    }

    /// Choose a time zone without a city (no ping guess) and save it.
    pub fn choose_zone(&mut self, name: &str, cx: &mut Cx<'_>) {
        if !quiet::zone_exists(name) {
            return;
        }
        self.city = None;
        self.set_zone(name);
        cx.prefs.set(PREF_CITY, json!(null));
        cx.prefs.set(PREF_ZONE, json!(name));
    }

    /// Saved city, else saved zone, else this computer's zone.
    fn load(&mut self, cx: &Cx<'_>) {
        self.loaded = true;
        if let Some(c) = cx.prefs.str(PREF_CITY).and_then(cities::by_id) {
            self.city = Some(c);
            self.set_zone(c.tz);
            return;
        }
        match cx.prefs.str(PREF_ZONE).filter(|z| quiet::zone_exists(z)) {
            Some(z) => {
                let z = z.to_string();
                self.set_zone(&z);
            }
            None => self.set_zone(&quiet::system_zone_name()),
        }
    }

    fn rows(&mut self, date: Date) -> &[Row] {
        let fresh = matches!(&self.cache, Some((z, d, _)) if *z == self.zone_name && *d == date);
        if !fresh {
            let rows = quiet::grid(&self.zone, date);
            self.cache = Some((self.zone_name.clone(), date, rows));
        }
        self.cache
            .as_ref()
            .map(|(_, _, r)| r.as_slice())
            .unwrap_or(&[])
    }

    fn pings(&self) -> [Option<(u32, u32)>; 5] {
        let mut out = [None; 5];
        if let Some(c) = self.city {
            for (o, r) in out.iter_mut().zip(REGIONS.iter()) {
                *o = Some(quiet::ping_guess(c, r));
            }
        }
        out
    }

    fn pickers(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        ui.horizontal_wrapped(|ui| {
            let city_label = ui.label("City").id;
            let city_text = self.city.map(|c| c.name).unwrap_or("Choose a city\u{2026}");
            let mut picked_city = None;
            let combo = egui::ComboBox::from_id_salt("quiet-city")
                .selected_text(city_text)
                .width(240.0)
                .show_ui(ui, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.city_filter)
                            .hint_text("Search cities"),
                    );
                    let f = self.city_filter.to_lowercase();
                    for c in CITIES.iter().filter(|c| c.name.to_lowercase().contains(&f)) {
                        let on = self.city.is_some_and(|s| s.id == c.id);
                        if ui.selectable_label(on, c.name).clicked() {
                            picked_city = Some(c);
                        }
                    }
                });
            let _ = combo.response.labelled_by(city_label);
            if let Some(c) = picked_city {
                self.choose_city(c, cx);
            }
            ui.add_space(12.0);
            let zone_label = ui.label("or time zone").id;
            let mut picked_zone = None;
            let combo = egui::ComboBox::from_id_salt("quiet-zone")
                .selected_text(self.zone_name.as_str())
                .width(240.0)
                .show_ui(ui, |ui| {
                    if self.zones.is_empty() {
                        self.zones = quiet::all_zone_names();
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut self.zone_filter)
                            .hint_text("Search time zones"),
                    );
                    let f = self.zone_filter.to_lowercase().replace(' ', "_");
                    for z in self.zones.iter().filter(|z| z.to_lowercase().contains(&f)) {
                        if ui
                            .selectable_label(*z == self.zone_name, z.as_str())
                            .clicked()
                        {
                            picked_zone = Some(z.clone());
                        }
                    }
                });
            let _ = combo.response.labelled_by(zone_label);
            if let Some(z) = picked_zone {
                self.choose_zone(&z, cx);
            }
        });
    }

    fn day_chips(&mut self, ui: &mut Ui, days: &[Date]) {
        ui.horizontal_wrapped(|ui| {
            for (i, d) in days.iter().enumerate() {
                let label = match i {
                    0 => format!("Today ({})", d.strftime("%a")),
                    1 => format!("Tomorrow ({})", d.strftime("%a")),
                    _ => d.strftime("%a %-d %b").to_string(),
                };
                if chip(ui, &label, self.day == i).clicked() {
                    self.day = i;
                }
            }
        });
    }
}

fn ping_text(p: Option<(u32, u32)>) -> String {
    match p {
        Some((lo, hi)) => format!("~{lo}\u{2013}{hi} ms"),
        None => "\u{2014}".into(),
    }
}

fn window_line(w: &Window) -> String {
    format!(
        "{} \u{2192} {} ({} there)",
        quiet::range_label(w.start, w.len),
        REGIONS[w.region].name,
        quiet::range_label(w.region_start, w.len)
    )
}

fn legend(ui: &mut Ui) {
    ui.horizontal_wrapped(|ui| {
        for (name, color) in LEVELS.iter().zip(LEVEL_COLORS) {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), Sense::hover());
            ui.painter().rect_filled(rect, 2.0, color);
            ui.label(RichText::new(*name).size(12.0).color(theme::muted()));
            ui.add_space(6.0);
        }
    });
}

fn busy_grid(ui: &mut Ui, rows: &[Row], now_hour: Option<i8>) {
    let label_w = 64.0;
    let gap = 2.0;
    let col_w = ((ui.available_width() - label_w) / REGIONS.len() as f32 - gap).clamp(56.0, 150.0);
    let h = 20.0;
    ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
    ui.horizontal(|ui| {
        ui.add_sized(
            [label_w, h],
            egui::Label::new(RichText::new("You").size(12.0).color(theme::muted())),
        );
        for r in REGIONS {
            ui.add_sized(
                [col_w, h],
                egui::Label::new(RichText::new(r.name).size(12.0).strong()),
            );
        }
    });
    for row in rows {
        let is_now = now_hour == Some(row.hour);
        ui.horizontal(|ui| {
            let you = RichText::new(quiet::hour_label(row.hour))
                .size(12.0)
                .color(if is_now {
                    theme::accent_ink()
                } else {
                    theme::muted()
                });
            ui.add_sized([label_w, h], egui::Label::new(you));
            for (cell, region) in row.cells.iter().zip(REGIONS.iter()) {
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(col_w, h), Sense::hover());
                let p = ui.painter();
                p.rect_filled(rect, 2.0, LEVEL_COLORS[cell.level.min(4) as usize]);
                if is_now {
                    p.rect_stroke(
                        rect,
                        2.0,
                        Stroke::new(2.0, theme::accent()),
                        StrokeKind::Inside,
                    );
                }
                p.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    quiet::hour_label(cell.hour).replace(' ', ""),
                    egui::FontId::proportional(11.0),
                    Color32::WHITE,
                );
                resp.on_hover_text(format!(
                    "{}: {} local{} \u{b7} {}",
                    region.name,
                    quiet::hour_label(cell.hour),
                    if cell.weekend { ", weekend" } else { "" },
                    LEVELS[cell.level.min(4) as usize]
                ));
            }
        });
    }
}

impl Screen for QuietServersScreen {
    fn id(&self) -> &str {
        "quiet-servers"
    }
    fn title(&self) -> &str {
        "Quiet servers"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Local
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if !self.loaded {
            self.load(cx);
        }
        // The "now" row moves on the hour.
        ui.ctx().request_repaint_after(Duration::from_secs(60));
        let today = quiet::today(&self.zone);
        let days = quiet::days_from(today, DAYS);
        self.day = self.day.min(days.len().saturating_sub(1));
        let date = days.get(self.day).copied().unwrap_or(today);
        let now_hour = (self.day == 0).then(|| quiet::current_hour(&self.zone));
        let pings = self.pings();

        egui::ScrollArea::vertical()
            .id_salt("quiet-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                panel(ui, "Quiet servers", |ui| {
                    sub(
                        ui,
                        "When each server region is likely asleep, in your own clock. An estimate from a \
                         typical daily curve in each region's local time, with daylight saving as it is on \
                         the chosen day. Not live player counts.",
                    );
                    ui.add_space(6.0);
                    self.pickers(ui, cx);
                    sub(
                        ui,
                        match self.city {
                            Some(_) => format!("Showing {} time.", self.zone_name),
                            None => format!(
                                "Showing {} time. Choose a city for a ping guess.",
                                self.zone_name
                            ),
                        },
                    );
                    ui.add_space(4.0);
                    self.day_chips(ui, &days);
                });
                ui.add_space(8.0);
                let rows = self.rows(date).to_vec();
                let ping_ms: [Option<u32>; 5] = pings.map(|p| p.map(|(lo, _)| lo));
                panel(ui, "Best quiet windows", |ui| {
                    let picks = quiet::quiet_picks(&rows, &ping_ms);
                    if picks.is_empty() {
                        sub(ui, "No region has two quiet hours in a row on this day.");
                    }
                    for w in &picks {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(window_line(w)).strong());
                            if let Some(p) = pings[w.region] {
                                sub(ui, format!("ping {}", ping_text(Some(p))));
                            }
                        });
                    }
                    let peaks = quiet::peak_windows(&rows);
                    if !peaks.is_empty() {
                        ui.add_space(6.0);
                        let avoid: Vec<String> = peaks
                            .iter()
                            .map(|w| {
                                format!(
                                    "{} {}",
                                    REGIONS[w.region].name,
                                    quiet::range_label(w.start, w.len)
                                )
                            })
                            .collect();
                        sub(ui, format!("Busiest (peak): {}.", avoid.join(", ")));
                    }
                });
                ui.add_space(8.0);
                panel(ui, "Regions", |ui| {
                    egui::Grid::new("quiet-regions")
                        .num_columns(5)
                        .spacing([16.0, 6.0])
                        .striped(true)
                        .show(ui, |ui| {
                            for head in ["Region", "Data centre", "Ahead of you", "Ping guess", "Population"] {
                                ui.label(RichText::new(head).size(12.0).color(theme::muted()));
                            }
                            ui.end_row();
                            for (r, p) in REGIONS.iter().zip(pings) {
                                ui.label(RichText::new(r.name).strong());
                                ui.label(r.datacenter);
                                ui.label(quiet::offset_text(&self.zone, r, date));
                                ui.label(ping_text(p));
                                ui.label(r.population.label());
                                ui.end_row();
                            }
                        });
                    sub(
                        ui,
                        "Ping guess: distance only, for orientation. Your provider and route change it; \
                         check in game with r_DisplayInfo 3.",
                    );
                });
                ui.add_space(8.0);
                panel(ui, "Hour by hour", |ui| {
                    legend(ui);
                    ui.add_space(4.0);
                    busy_grid(ui, &rows, now_hour);
                    sub(ui, "Left column is your local time; each cell shows the region's local time.");
                });
                ui.add_space(8.0);
                panel(ui, "Worth knowing", |ui| {
                    for line in [
                        "Quiet is not automatically better: low server frame rate usually hurts more than \
                         ping, and a quiet shard tends to hold a better server frame rate.",
                        "High ping is felt in ship combat, player combat and tight landings; mining, hauling, \
                         salvage and exploring barely notice it.",
                        "Empty cuts both ways: fewer griefers, but thin markets and no pick-up crew.",
                        "Change region before entering the universe, and land and log out cleanly first.",
                        "Patch days and free-fly events make every region busy for about a week.",
                    ] {
                        sub(ui, format!("\u{2022} {line}"));
                    }
                });
            });
    }
}
