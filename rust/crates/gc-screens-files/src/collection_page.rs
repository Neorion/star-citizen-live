//! The collection record page at `/collections/<kind>/<id>` (port of
//! `components/CollectionRecord.js`): search hits that are not profiles,
//! groups, missions, files or locations (notes, Discord servers, channels,
//! messages, fleets, inbox rows, Fabric messages, ...).
//!
//! One `GET P/collections/<kind>/<id>` when the page opens; its actions and
//! links only navigate inside the app.

use crate::model::{self, dec, enc, hit_route, kind_label, route_of_href};
use crate::util::{blocked, btn, err_text, heading, muted, p, Reopen};
use egui::{RichText, ScrollArea, Ui};
use gc_screen::{Action, Cx, PageFactory, Pending, Screen, ScreenClass};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{panel, pill};
use serde_json::{json, Value};

/// Route prefix of this page.
pub const COLLECTION_PREFIX: &str = "/collections/";

pub struct CollectionPage {
    pub kind: String,
    pub record_id: String,
    route: String,
    req: Option<Pending>,
    pub detail: Option<Value>,
    error: Option<String>,
    reopen: Reopen,
}

impl CollectionPage {
    pub fn new(kind: &str, id: &str) -> Self {
        CollectionPage {
            kind: kind.to_string(),
            record_id: id.to_string(),
            route: format!("{COLLECTION_PREFIX}{}/{}", enc(kind), enc(id)),
            req: None,
            detail: None,
            error: None,
            reopen: Reopen::default(),
        }
    }

    fn body(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let Some(d) = self.detail.clone() else {
            match &self.error {
                Some(e) => {
                    ui.label(RichText::new(e).color(theme::hostile()));
                }
                None => muted(ui, "Loading…"),
            }
            return;
        };
        let kind = model::text(&d, "kind").unwrap_or_else(|| self.kind.clone());
        let rec = d.get("record").cloned().unwrap_or(json!({}));
        panel(ui, kind_label(&kind), |ui| {
            ui.horizontal_wrapped(|ui| {
                let title = model::text(&d, "title")
                    .or_else(|| model::text(&d, "id"))
                    .unwrap_or_else(|| "Record".into());
                heading(ui, &title);
                pill(ui, kind_label(&kind), theme::accent());
            });
            let sub = model::text(&d, "subtitle")
                .or_else(|| model::text(&d, "href"))
                .or_else(|| model::text(&d, "id"))
                .unwrap_or_default();
            muted(ui, sub);
        });
        if truthy_missing(&d) {
            muted(
                ui,
                "This Fabric message is not in this node’s live AMP log (ring buffer). The hash is still a stable collection id.",
            );
        }
        ui.horizontal_wrapped(|ui| {
            for a in model::arr(&d, "actions") {
                let label = model::text(a, "title")
                    .or_else(|| model::text(a, "rel"))
                    .unwrap_or_else(|| "Open".into());
                let route = model::text(a, "href")
                    .and_then(|h| route_of_href(&h))
                    .or_else(|| {
                        let mut hit = a.clone();
                        if let Some(o) = hit.as_object_mut() {
                            o.remove("href");
                        }
                        hit_route(&hit)
                    })
                    .unwrap_or_else(|| "home".into());
                if btn(ui, &label, false, true) {
                    cx.actions.push(Action::Navigate(route));
                }
            }
            for l in model::arr(&d, "links") {
                let label = model::text(l, "title").unwrap_or_else(|| "Open".into());
                let route = model::text(l, "href").and_then(|h| route_of_href(&h));
                if let Some(route) = route {
                    if btn(ui, &label, false, true) {
                        cx.actions.push(Action::Navigate(route));
                    }
                }
            }
        });
        if kind == "snapshot" {
            if let Some(id) = model::text(&rec, "id") {
                ui.add_space(6.0);
                if btn(ui, "Open in Library", false, true) {
                    cx.actions.push(Action::Navigate("library".into()));
                }
                muted(ui, format!("Snapshot {id}"));
            }
        }
        ui.add_space(8.0);
        panel(ui, "Record", |ui| {
            let pretty = serde_json::to_string_pretty(&rec).unwrap_or_default();
            ScrollArea::vertical()
                .id_salt("collection-json")
                .max_height(420.0)
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(pretty)
                            .font(egui::FontId::new(11.0, theme::mono()))
                            .color(theme::ink()),
                    );
                });
        });
    }
}

fn truthy_missing(d: &Value) -> bool {
    model::truthy(d, "missing")
}

impl Screen for CollectionPage {
    fn id(&self) -> &str {
        &self.route
    }
    fn title(&self) -> &str {
        "Record"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Sidecar
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if blocked(ui, cx, "search records", false) {
            return;
        }
        if self.reopen.check(ui.ctx()) && self.req.is_none() {
            self.req = Some(cx.remote.get(&p(&format!(
                "/collections/{}/{}",
                enc(&self.kind),
                enc(&self.record_id)
            ))));
        }
        if let Some(r) = self.req.as_mut().and_then(Pending::take) {
            self.req = None;
            match r {
                Ok(v) => {
                    self.detail = Some(gc_screen::data(&v).clone());
                    self.error = None;
                }
                Err(e) => self.error = Some(err_text(&e)),
            }
        }
        ScrollArea::vertical()
            .id_salt("collection-page")
            .auto_shrink([false, false])
            .show(ui, |ui| self.body(ui, cx));
    }
}

/// Opens [`CollectionPage`] for `/collections/<kind>/<id>`.
pub struct CollectionPageFactory;

impl PageFactory for CollectionPageFactory {
    fn prefix(&self) -> &str {
        COLLECTION_PREFIX
    }
    fn open(&self, route: &str) -> Option<Box<dyn Screen>> {
        let rest = route.strip_prefix(COLLECTION_PREFIX)?;
        let rest = rest.split(['?', '#']).next().unwrap_or("");
        let mut parts = rest.split('/');
        let kind = dec(parts.next().unwrap_or(""));
        let id = dec(parts.next().unwrap_or(""));
        if kind.trim().is_empty() || id.trim().is_empty() {
            return None;
        }
        Some(Box::new(CollectionPage::new(&kind, &id)))
    }
}
