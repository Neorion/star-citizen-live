//! Private notes about a person (JS `components/IdentityNotePanel.js`), a
//! panel on the profile page.
//!
//! Routes: `GET P/notes?subject=<actor>` (or `?mine=1` on the own profile),
//! `POST P/notes`, `PUT P/notes/:id`, `POST P/notes/:id/pin`,
//! `POST P/notes/:id/share`. The sidecar has no route that deletes or
//! un-shares a note, so neither is offered.
//!
//! Pinning and sharing publish. Both need a second click on a text that
//! says who receives the note. A published note is signed but not
//! encrypted end to end: the receiving app decides whether to show it.

use crate::profile::{is_fabric_pubkey, is_key, profile_short_key};
use crate::util::{enc, err_text, p, s, Load};
use egui::{RichText, Ui};
use gc_model::ApiError;
use gc_screen::{Cx, Pending};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::{button, panel, pill, ButtonKind};
use serde_json::{json, Value};

/// JS `identityNotes` body limit.
const BODY_MAX: usize = 2000;

/// `02`/`03` + 64 hex without its parity byte, lowercase; the sidecar stores
/// note authors and subjects that way.
pub fn bare_key(pk: &str) -> String {
    let k = pk.trim().to_ascii_lowercase();
    if is_fabric_pubkey(&k) {
        k[2..].to_string()
    } else {
        k
    }
}

/// Groups that hold both keys: `(id, name)`, or all groups of `me` when
/// `them` is `None`.
pub fn groups_with(groups: &Value, me: &str, them: Option<&str>) -> Vec<(String, String)> {
    let me = bare_key(me);
    let them = them.map(bare_key);
    let rows = groups.as_array().map(Vec::as_slice).unwrap_or(&[]);
    rows.iter()
        .filter(|g| {
            let has = |k: &str| {
                g["members"]
                    .as_array()
                    .is_some_and(|m| m.iter().filter_map(Value::as_str).any(|m| bare_key(m) == k))
            };
            has(&me) && them.as_deref().is_none_or(has)
        })
        .filter_map(|g| {
            let id = s(g, "id")?;
            Some((id.to_string(), s(g, "name").unwrap_or(id).to_string()))
        })
        .collect()
}

/// The sidecar compares the stored author with the full signed-in key, so
/// it refuses edits of notes stored under the bare key (every note written
/// while signed in). The comparison here is exact on purpose. Offer Edit only where the route accepts it.
fn can_edit(note: &Value, me: &str) -> bool {
    note["inbound"] != true && s(note, "author").is_some_and(|a| a == me || a == "local")
}

/// Who the panel is about.
pub(crate) struct NotesProps<'a> {
    /// The actor id: a pubkey or `discord:<id>`.
    pub subject: &'a str,
    /// Display name of the person.
    pub name: &'a str,
    /// The own profile: lists the user's notes about anyone.
    pub mine: bool,
    /// The signed-in key.
    pub me: &'a str,
    /// Groups the signed-in key is a member of.
    pub groups: &'a [(String, String)],
}

#[derive(Clone, Debug, PartialEq)]
enum Ask {
    Pin,
    /// Choose who gets it.
    Share,
    Group(String, String),
    Person,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Create,
    Edit,
    Pin,
    Unpin,
    Share,
}

#[derive(Default)]
pub(crate) struct NotesPanel {
    list: Load,
    op: Option<(Op, Pending)>,
    draft: String,
    /// The note being edited and its text.
    edit: Option<(String, String)>,
    /// A publish waiting for its second click.
    ask: Option<(String, Ask)>,
    error: Option<String>,
    notice: Option<&'static str>,
}

fn hint(ui: &mut Ui, t: &str) {
    ui.add(egui::Label::new(RichText::new(t).small().color(theme::muted())).wrap());
}

fn warn(ui: &mut Ui, t: &str) {
    ui.add(egui::Label::new(RichText::new(t).color(theme::warning())).wrap());
}

fn btn(ui: &mut Ui, t: &str, kind: ButtonKind, enabled: bool) -> bool {
    ui.add_enabled_ui(enabled, |ui| button(ui, t, kind))
        .inner
        .clicked()
}

fn text_box(ui: &mut Ui, label: &str, text: &mut String) {
    let l = ui.label(RichText::new(label).small().color(theme::muted()));
    ui.add(
        egui::TextEdit::multiline(text)
            .desired_rows(2)
            .char_limit(BODY_MAX)
            .desired_width(f32::INFINITY),
    )
    .labelled_by(l.id);
}

impl NotesPanel {
    fn done(&mut self, op: Op, r: Result<Value, ApiError>) {
        self.notice = None;
        match r {
            Ok(_) => {
                self.error = None;
                self.ask = None;
                match op {
                    Op::Create => self.draft.clear(),
                    Op::Edit => self.edit = None,
                    Op::Pin => {
                        self.notice = Some("Pinned. Your groups get it when this app is connected.")
                    }
                    Op::Unpin => {
                        self.notice =
                            Some("Unpinned here. People who already received it can keep it.")
                    }
                    Op::Share => {
                        self.notice =
                            Some("Handed to the network. It only arrives if this app is connected.")
                    }
                }
            }
            Err(e) => self.error = Some(err_text(&e)),
        }
    }

    pub fn show(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, props: &NotesProps<'_>) {
        let path = p(&if props.mine {
            "/notes?mine=1".to_string()
        } else {
            format!("/notes?subject={}", enc(props.subject))
        });
        self.list.ensure(cx.remote, &path);
        self.list.poll();
        if let Some(r) = self.op.as_mut().and_then(|(_, p)| p.take()) {
            if let Some((op, _)) = self.op.take() {
                self.done(op, r);
                // A refused share can still have changed the note.
                self.list.reload(cx.remote, &path);
            }
        }
        let idle = self.op.is_none();
        let title = if props.mine {
            "My notes"
        } else {
            "Private notes"
        };
        panel(ui, title, |ui| {
            hint(
                ui,
                "Only you see these until you share or pin one. If you linked other apps to \
                 this identity, notes are also copied to them over the network, not encrypted.",
            );
            if let Some(e) = &self.error {
                ui.label(RichText::new(e).color(theme::hostile()));
            }
            if let Some(n) = self.notice {
                ui.label(RichText::new(n).color(theme::success()));
            }
            if props.mine {
                hint(ui, "To write a note about someone, open their profile.");
            } else {
                text_box(ui, "New note", &mut self.draft);
                let body = self.draft.trim();
                if btn(
                    ui,
                    "Save note",
                    ButtonKind::Primary,
                    idle && !body.is_empty(),
                ) {
                    let sent = json!({
                        "subject": props.subject, "handle": props.name, "body": body
                    });
                    self.op = Some((Op::Create, cx.remote.post(&p("/notes"), &sent)));
                }
                hint(ui, "A saved note can't be changed or deleted afterwards.");
            }
            let rows: Vec<Value> = match (self.list.value(), self.list.error()) {
                (Some(v), _) => v.as_array().cloned().unwrap_or_default(),
                (_, Some(e)) => {
                    let t = format!("Notes could not be loaded: {}", err_text(e));
                    ui.label(RichText::new(t).color(theme::hostile()));
                    return;
                }
                _ => {
                    hint(ui, "Loading notes…");
                    return;
                }
            };
            if rows.is_empty() {
                hint(ui, "No notes yet.");
            }
            for n in &rows {
                ui.add_space(6.0);
                egui::Frame::new()
                    .fill(theme::sunken())
                    .stroke(theme::hairline())
                    .corner_radius(theme::radius())
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        self.row(ui, cx, props, n);
                    });
            }
        });
    }

    fn row(&mut self, ui: &mut Ui, cx: &mut Cx<'_>, props: &NotesProps<'_>, n: &Value) {
        let Some(id) = s(n, "id").map(str::to_string) else {
            return;
        };
        let idle = self.op.is_none();
        let inbound = n["inbound"] == true;
        let pinned = n["profilePinned"] == true;
        if let Some((_, text)) = self.edit.as_mut().filter(|(e, _)| *e == id) {
            text_box(ui, "Edit note", text);
            let body = text.trim().to_string();
            ui.horizontal(|ui| {
                if btn(
                    ui,
                    "Save changes",
                    ButtonKind::Primary,
                    idle && !body.is_empty(),
                ) {
                    let pd = cx.remote.put(
                        &p(&format!("/notes/{}", enc(&id))),
                        &json!({ "body": body }),
                    );
                    self.op = Some((Op::Edit, pd));
                }
                if btn(ui, "Cancel", ButtonKind::Ghost, idle) {
                    self.edit = None;
                }
            });
            return;
        }
        ui.add(
            egui::Label::new(RichText::new(s(n, "body").unwrap_or("")).color(theme::ink())).wrap(),
        );
        ui.horizontal_wrapped(|ui| {
            if inbound {
                pill(ui, "received", theme::friendly());
            } else {
                match s(n, "visibility") {
                    Some("group") => {
                        let gid = s(n, "shareGroupId").unwrap_or("");
                        let name = props
                            .groups
                            .iter()
                            .find(|g| g.0 == gid)
                            .map(|g| g.1.as_str());
                        pill(ui, "shared", theme::warning());
                        hint(ui, &format!("with group {}", name.unwrap_or(gid)));
                    }
                    Some("peer") => {
                        let to = profile_short_key(s(n, "sharePeerPubkey").unwrap_or(""));
                        pill(ui, "shared", theme::warning());
                        hint(ui, &format!("with {to}"));
                    }
                    _ if !pinned => {
                        pill(ui, "private", theme::muted());
                    }
                    _ => {}
                }
            }
            if pinned {
                pill(ui, "pinned", theme::warning());
            }
            let mut meta = Vec::new();
            if props.mine {
                meta.push(format!(
                    "about {}",
                    s(n, "subjectHandle")
                        .map(str::to_string)
                        .unwrap_or_else(|| profile_short_key(s(n, "subject").unwrap_or("")))
                ));
            }
            if inbound {
                meta.push(format!(
                    "from {}",
                    profile_short_key(s(n, "author").unwrap_or(""))
                ));
            }
            if let Some(t) = s(n, "updatedAt") {
                meta.push(t.chars().take(10).collect());
            }
            hint(ui, &meta.join(" · "));
        });
        // Someone else's note is read only; the sidecar refuses to pin it.
        if inbound {
            return;
        }
        let asked = self
            .ask
            .as_ref()
            .filter(|(a, _)| *a == id)
            .map(|a| a.1.clone());
        let Some(ask) = asked else {
            ui.horizontal(|ui| {
                if can_edit(n, props.me) && btn(ui, "Edit", ButtonKind::Ghost, idle) {
                    self.edit = Some((id.clone(), s(n, "body").unwrap_or("").to_string()));
                }
                if pinned {
                    if btn(ui, "Unpin", ButtonKind::Ghost, idle) {
                        self.pin(cx, &id, false);
                    }
                } else if btn(ui, "Pin to public profile…", ButtonKind::Ghost, idle) {
                    self.ask = Some((id.clone(), Ask::Pin));
                }
                if btn(ui, "Share…", ButtonKind::Ghost, idle) {
                    self.ask = Some((id.clone(), Ask::Share));
                }
            });
            return;
        };
        const NOT_PRIVATE: &str = "It is signed with your key but not encrypted, so other apps \
             and hubs on the network could read it. It can't be taken back, and later changes \
             are not sent.";
        let share = p(&format!("/notes/{}/share", enc(&id)));
        match &ask {
            Ask::Pin => {
                warn(
                    ui,
                    &format!(
                        "Members of every group you are in will see this note on the profile, \
                         with you as its author. {NOT_PRIVATE}"
                    ),
                );
            }
            Ask::Share => {
                hint(ui, "Who should get this note?");
                ui.horizontal_wrapped(|ui| {
                    for (gid, name) in props.groups {
                        if btn(ui, &format!("Group {name}"), ButtonKind::Secondary, idle) {
                            self.ask = Some((id.clone(), Ask::Group(gid.clone(), name.clone())));
                        }
                    }
                    if !props.mine && is_key(props.subject) {
                        let t = format!("{}, who it is about", props.name);
                        if btn(ui, &t, ButtonKind::Secondary, idle) {
                            self.ask = Some((id.clone(), Ask::Person));
                        }
                    }
                });
                if props.groups.is_empty() {
                    hint(ui, "You are not in any group.");
                }
            }
            Ask::Group(_, name) => {
                warn(
                    ui,
                    &format!("Everyone in the group {name} will get this note. {NOT_PRIVATE}"),
                );
            }
            Ask::Person => {
                warn(
                    ui,
                    &format!(
                        "{}, the person this note is about, will get it. {NOT_PRIVATE}",
                        props.name
                    ),
                );
            }
        }
        ui.horizontal(|ui| {
            match &ask {
                Ask::Pin => {
                    if btn(ui, "Pin for all my groups", ButtonKind::Primary, idle) {
                        self.pin(cx, &id, true);
                    }
                }
                Ask::Group(gid, name) => {
                    if btn(ui, &format!("Send to {name}"), ButtonKind::Primary, idle) {
                        let b = json!({ "scope": "group", "groupId": gid });
                        self.op = Some((Op::Share, cx.remote.post(&share, &b)));
                    }
                }
                Ask::Person => {
                    if btn(
                        ui,
                        &format!("Send to {}", props.name),
                        ButtonKind::Primary,
                        idle,
                    ) {
                        let b = json!({ "scope": "peer", "peerPubkey": props.subject });
                        self.op = Some((Op::Share, cx.remote.post(&share, &b)));
                    }
                }
                Ask::Share => {}
            }
            if btn(ui, "Cancel", ButtonKind::Ghost, idle) {
                self.ask = None;
            }
        });
    }

    fn pin(&mut self, cx: &mut Cx<'_>, id: &str, on: bool) {
        let pd = cx.remote.post(
            &p(&format!("/notes/{}/pin", enc(id))),
            &json!({ "pinned": on }),
        );
        self.op = Some((if on { Op::Pin } else { Op::Unpin }, pd));
    }
}
