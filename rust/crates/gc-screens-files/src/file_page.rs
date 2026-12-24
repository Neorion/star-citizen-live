//! The file page at `/files/<id>` (port of `components/FilePage.js`).
//!
//! `GET P/files/<id>` when the page opens; `POST P/files/<id>/pin` and
//! `POST P/files/<id>/cluster-sync` only on a button press, and only for a
//! file of this node (`self`, not a peer listing) outside Offline Mode.

use crate::files_tab::FILES_TAB_ID;
use crate::model::{self, dec, enc, format_bytes, short_key, thousands, truthy};
use crate::util::{blocked, btn, err_text, heading, mono, muted, p, Flash, Reopen};
use egui::{RichText, ScrollArea, Ui};
use gc_screen::{Action, Cx, Gates, PageFactory, Pending, Screen, ScreenClass};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{panel, pill};
use serde_json::{json, Value};

/// Route prefix of this page.
pub const FILE_PREFIX: &str = "/files/";

/// The Files tab shows (Dashboard.js:961-969); its link only then.
pub fn files_tab_visible(g: &Gates) -> bool {
    g.advanced && g.feature("documents") && !g.offline
}

enum Write {
    Pin(bool),
    Cluster(bool),
}

pub struct FilePage {
    pub file_id: String,
    route: String,
    req: Option<Pending>,
    pub detail: Option<Value>,
    load_error: Option<String>,
    flash: Flash,
    write: Option<(Write, Pending)>,
    reopen: Reopen,
}

impl FilePage {
    pub fn new(file_id: &str) -> Self {
        FilePage {
            file_id: file_id.to_string(),
            route: format!("{FILE_PREFIX}{}", enc(file_id)),
            req: None,
            detail: None,
            load_error: None,
            flash: Flash::default(),
            write: None,
            reopen: Reopen::default(),
        }
    }

    fn load(&mut self, cx: &Cx<'_>) {
        self.req = Some(cx.remote.get(&p(&format!("/files/{}", enc(&self.file_id)))));
    }

    fn pump(&mut self, cx: &Cx<'_>) {
        if let Some(r) = self.req.as_mut().and_then(Pending::take) {
            self.req = None;
            match r {
                Ok(v) => {
                    self.detail = Some(gc_screen::data(&v).clone());
                    self.load_error = None;
                }
                Err(e) => self.load_error = Some(err_text(&e)),
            }
        }
        if let Some(r) = self.write.as_mut().and_then(|(_, p)| p.take()) {
            let Some((w, _)) = self.write.take() else {
                return;
            };
            match r {
                Ok(v) => {
                    let d = gc_screen::data(&v);
                    if d.is_object() {
                        self.detail = Some(d.clone());
                    }
                    self.flash.ok(match w {
                        Write::Pin(true) => "Pinned to your profile for Federation groups.",
                        Write::Pin(false) => "Unpinned from your profile.",
                        Write::Cluster(true) => {
                            "This file will copy to your linked signers over Fabric."
                        }
                        Write::Cluster(false) => {
                            "Stopped syncing this file to your linked signers."
                        }
                    });
                    self.load(cx);
                }
                Err(e) => self.flash.err(err_text(&e)),
            }
        }
    }

    fn send(&mut self, cx: &Cx<'_>, w: Write) {
        if self.write.is_some() {
            return;
        }
        self.flash.clear();
        let id = enc(&self.file_id);
        let pending = match w {
            Write::Pin(on) => cx
                .remote
                .post(&p(&format!("/files/{id}/pin")), &json!({ "pinned": on })),
            Write::Cluster(on) => cx.remote.post(
                &p(&format!("/files/{id}/cluster-sync")),
                &json!({ "clusterSync": on }),
            ),
        };
        self.write = Some((w, pending));
    }

    fn body(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        let Some(d) = self.detail.clone() else {
            match &self.load_error {
                Some(e) => {
                    ui.label(RichText::new(e).color(theme::hostile()));
                }
                None => muted(ui, "Loading file…"),
            }
            return;
        };
        let rec = d
            .get("record")
            .or_else(|| d.get("file"))
            .filter(|r| r.is_object())
            .cloned()
            .unwrap_or_else(|| json!({}));
        let id = model::text(&rec, "id")
            .or_else(|| model::text(&d, "id"))
            .unwrap_or_else(|| self.file_id.clone());
        let pinned = d.get("profilePinned") == Some(&Value::Bool(true))
            || rec.get("profilePinned") == Some(&Value::Bool(true));
        let cluster = d.get("clusterSync") == Some(&Value::Bool(true))
            || rec.get("clusterSync") == Some(&Value::Bool(true));
        let offline = cx.gates.offline;
        let can_pin = !offline
            && d.get("self") == Some(&Value::Bool(true))
            && d.get("local") != Some(&Value::Bool(false));
        let publisher = model::text(&d, "publisher").or_else(|| model::text(&rec, "publisher"));
        let offers = model::arr(&d, "offers");
        let writing = self.write.is_some();
        let mut want: Option<Write> = None;

        panel(ui, "File", |ui| {
            ui.horizontal_wrapped(|ui| {
                let title = model::text(&rec, "name")
                    .or_else(|| model::text(&d, "title"))
                    .unwrap_or_else(|| "File".into());
                heading(ui, &title);
                if truthy(&rec, "published") {
                    pill(ui, "published", theme::success());
                }
                if pinned {
                    pill(ui, "on profile", theme::crimestat());
                }
                if cluster {
                    let t = if truthy(&rec, "clusterPending") {
                        "sync pending"
                    } else {
                        "signer sync"
                    };
                    pill(ui, t, theme::accent());
                }
                if d.get("local") == Some(&Value::Bool(false)) {
                    pill(ui, "peer listing", theme::accent());
                }
            });
            mono(ui, &id);
            if can_pin {
                let label = if pinned {
                    "Unpin from profile"
                } else {
                    "Pin to profile"
                };
                if btn(ui, label, pinned, !writing) {
                    want = Some(Write::Pin(!pinned));
                }
            }
        });
        self.flash.show(ui);
        ui.horizontal(|ui| {
            if let Some(pk) = &publisher {
                if btn(ui, "Publisher profile", false, true) {
                    cx.actions
                        .push(Action::Navigate(format!("/profiles/{}", enc(pk))));
                }
            }
            if files_tab_visible(cx.gates) && btn(ui, "Files catalog", false, true) {
                cx.actions.push(Action::Navigate(FILES_TAB_ID.into()));
            }
        });
        ui.add_space(8.0);
        panel(ui, "Listing", |ui| {
            muted(
                ui,
                if !can_pin {
                    "Metadata only on this page. Bytes stay with the offering node until a Fabric inventory transfer."
                } else if pinned {
                    "Pinned — Federation groups you belong to see this listing on your profile (name, size, price — not the bytes)."
                } else {
                    "Pin to profile to list this file for group members. A local developer install uses the same pin to share GoonCitizen builds over Fabric."
                },
            );
            if can_pin {
                let mut on = cluster;
                let r = ui.add_enabled(
                    !writing,
                    egui::Checkbox::new(&mut on, "Sync to my linked signers"),
                );
                if r.changed() {
                    want = Some(Write::Cluster(on));
                }
                muted(
                    ui,
                    "Copies this file to phones and desktops in your identity cluster over Fabric. Not a public listing, and not the same as pinning to your profile.",
                );
            }
            kv(
                ui,
                "type",
                &model::text(&rec, "mime").unwrap_or_else(|| "application/octet-stream".into()),
            );
            kv(ui, "size", &format_bytes(rec.get("size")));
            let price = model::count(&rec, "purchasePriceSats");
            kv(
                ui,
                "price",
                &if price > 0 {
                    format!("{} sats", thousands(price))
                } else {
                    "free".into()
                },
            );
            if let Some(m) = model::text(&rec, "merkleRootHex") {
                kv(ui, "merkle", &m);
            }
            if let Some(t) = rec.get("blobTotal").filter(|v| !v.is_null()) {
                let total = match t {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                let chunk = model::text(&rec, "chunkBytes")
                    .filter(|c| c != "0")
                    .map(|c| format!(" × {c} B"))
                    .unwrap_or_default();
                kv(ui, "blobs", &format!("{total}{chunk}"));
            }
            if let Some(pk) = &publisher {
                kv(ui, "publisher", &short_key(pk));
            }
        });
        if !offline && !offers.is_empty() {
            ui.add_space(8.0);
            panel(ui, "Offers", |ui| {
                for o in offers.iter().take(12) {
                    let who = model::text(o, "peerAlias")
                        .or_else(|| model::text(o, "peerPubkey").map(|k| short_key(&k)))
                        .unwrap_or_else(|| "peer".into());
                    let price = match o.get("purchasePriceSats") {
                        None | Some(Value::Null) => "—".to_string(),
                        Some(_) => {
                            format!("{} sats", thousands(model::count(o, "purchasePriceSats")))
                        }
                    };
                    mono(ui, format!("{who} · {price}"));
                }
            });
        }
        if let Some(w) = want {
            self.send(cx, w);
        }
    }
}

fn kv(ui: &mut Ui, key: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(key).color(theme::muted()).small());
        mono(ui, value);
    });
}

impl Screen for FilePage {
    fn id(&self) -> &str {
        &self.route
    }
    fn title(&self) -> &str {
        "File"
    }
    fn class(&self) -> ScreenClass {
        ScreenClass::Sidecar
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>) {
        if blocked(ui, cx, "this file page", false) {
            return;
        }
        if self.reopen.check(ui.ctx()) && self.req.is_none() {
            self.load(cx);
        }
        self.pump(cx);
        ScrollArea::vertical()
            .id_salt("file-page")
            .auto_shrink([false, false])
            .show(ui, |ui| self.body(ui, cx));
    }
}

/// Opens [`FilePage`] for `/files/<id>`.
pub struct FilePageFactory;

impl PageFactory for FilePageFactory {
    fn prefix(&self) -> &str {
        FILE_PREFIX
    }
    fn open(&self, route: &str) -> Option<Box<dyn Screen>> {
        let rest = route.strip_prefix(FILE_PREFIX)?;
        let raw = rest.split(['/', '?', '#']).next().unwrap_or("");
        let id = dec(raw);
        if id.trim().is_empty() {
            return None;
        }
        Some(Box::new(FilePage::new(&id)))
    }
}
