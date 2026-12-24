//! The join button and the active voice panel.

use crate::icons;
use crate::model::{TalkMode, VoiceAction, VoiceView, VOLUME_MAX};
use egui::{vec2, Color32, Frame, Margin, Painter, Rect, Response, Sense, Stroke, StrokeKind, Ui};
use gc_ui_kit::theme;
use gc_ui_kit::widgets::text::caps;

/// Join or leave the voice room of `group_id` (Electron `JoinVoiceButton`).
/// Shows "Leave voice" in green while in this group's room, is disabled
/// while a join or leave is in flight, and shows the view's error beside it.
pub fn join_button(ui: &mut Ui, view: &VoiceView, group_id: &str) -> Option<VoiceAction> {
    let joined = view.joined_to(group_id);
    let mut action = None;
    ui.horizontal(|ui| {
        let resp = ui
            .add_enabled_ui(!view.busy, |ui| {
                let (text, tip) = if joined {
                    ("Leave voice", "Leave voice")
                } else {
                    ("Join voice", "Join voice (push-to-talk)")
                };
                text_button(ui, text, joined).on_hover_text(tip)
            })
            .inner;
        if resp.clicked() && !view.busy {
            action = Some(if joined {
                VoiceAction::Leave
            } else {
                VoiceAction::Join(group_id.to_string())
            });
        }
        let ours = view.group_id.as_deref().is_none_or(|g| g == group_id);
        if let (Some(err), true) = (&view.error, ours) {
            ui.label(egui::RichText::new(err).small().color(theme::hostile()));
        }
    });
    action
}

/// A mono caps button 6.75 rem wide, green when `on` (Electron
/// `.chat-voice-btn`).
fn text_button(ui: &mut Ui, text: &str, on: bool) -> Response {
    let enabled = ui.is_enabled();
    let ink = if on { theme::success() } else { theme::ink() };
    let galley = caps(
        ui,
        text,
        theme::HUD_SIZE,
        theme::mono_bold(),
        theme::LABEL_SPACING,
        ink,
    );
    let size = vec2((galley.size().x + 24.0).max(108.0), theme::CONTROL_H);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered() && enabled;
    let (fill, stroke) = match (on, hovered) {
        (true, _) => (theme::fade(theme::success(), 0.12), theme::success()),
        (false, true) => (theme::fade(theme::accent(), 0.1), theme::accent()),
        (false, false) => (theme::controls(), theme::line()),
    };
    let dim = |c: Color32| if enabled { c } else { theme::fade(c, 0.45) };
    let p = ui.painter();
    p.rect(
        rect,
        theme::radius(),
        dim(fill),
        Stroke::new(1.0, dim(stroke)),
        StrokeKind::Inside,
    );
    p.galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, dim(ink));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, text));
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    Plain,
    /// Toggled on (muted, deafened): accent.
    On,
    /// Live audio: green.
    Live,
    /// Leave: red ink.
    Danger,
}

/// A 34 px square glyph button with a tooltip; `tip` is also its
/// accessible name.
fn icon_button(
    ui: &mut Ui,
    tip: &str,
    tone: Tone,
    sense: Sense,
    paint: impl FnOnce(&Painter, Rect, Color32),
) -> Response {
    let enabled = ui.is_enabled();
    let (rect, resp) = ui.allocate_exact_size(vec2(34.0, 34.0), sense);
    let hovered = resp.hovered() && enabled;
    let (fill, stroke, ink) = match tone {
        Tone::On => (
            theme::fade(theme::accent(), 0.14),
            theme::accent(),
            theme::accent_ink(),
        ),
        Tone::Live => (
            theme::fade(theme::success(), 0.14),
            theme::success(),
            theme::success(),
        ),
        Tone::Danger if hovered => (
            theme::fade(theme::hostile(), 0.12),
            theme::hostile(),
            theme::hostile(),
        ),
        Tone::Danger => (Color32::TRANSPARENT, Color32::TRANSPARENT, theme::hostile()),
        Tone::Plain if hovered => (theme::wash_hover(), theme::line(), theme::ink()),
        Tone::Plain => (Color32::TRANSPARENT, Color32::TRANSPARENT, theme::ink()),
    };
    let p = ui.painter();
    p.rect(
        rect,
        theme::radius(),
        fill,
        Stroke::new(1.0, stroke),
        StrokeKind::Inside,
    );
    let ink = if enabled { ink } else { theme::fade(ink, 0.55) };
    paint(p, rect.shrink(8.0), ink);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
    resp.on_hover_text(tip)
}

/// The active voice panel (Electron `ActiveVoicePanel`): the room and who
/// is speaking, a volume per member, then group, mute, talk, deafen and
/// leave buttons. Draws nothing while not joined. The app places it (for
/// example in a bottom-left `egui::Area`) and passes the in-window and
/// global push-to-talk state in the view.
pub fn active_panel(ui: &mut Ui, view: &VoiceView) -> Option<VoiceAction> {
    if !view.joined {
        return None;
    }
    let mut action = None;
    let me = &view.me;
    let room = view.room_label();
    if let Some(err) = &view.error {
        Frame::new()
            .fill(theme::fade(theme::hostile(), 0.12))
            .stroke(Stroke::new(1.0, theme::fade(theme::hostile(), 0.35)))
            .corner_radius(theme::radius())
            .inner_margin(Margin::symmetric(8, 5))
            .show(ui, |ui| {
                ui.label(egui::RichText::new(err).small().color(theme::hostile()));
            });
    }
    Frame::new()
        .fill(theme::panel())
        .stroke(Stroke::new(1.0, theme::line()))
        .corner_radius(theme::radius())
        .shadow(theme::shadow())
        .inner_margin(Margin::same(6))
        .show(ui, |ui| {
            ui.set_width(198.0);
            ui.spacing_mut().item_spacing = vec2(2.0, 3.0);
            // Compact rows and a small volume handle.
            ui.spacing_mut().interact_size.y = 16.0;
            // Room and what my microphone does.
            ui.horizontal(|ui| {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(&room)
                        .small()
                        .strong()
                        .color(theme::ink()),
                );
            });
            ui.horizontal(|ui| {
                ui.add_space(4.0);
                let color = if me.transmitting && !me.muted && !me.deafened {
                    theme::success()
                } else {
                    theme::muted()
                };
                ui.label(egui::RichText::new(me.status()).small().color(color));
            });
            for m in &view.members {
                if let Some(a) = member_row(ui, m, me.transmitting) {
                    action = Some(a);
                }
            }
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                let speaking = view.anyone_speaking();
                let tone = if speaking { Tone::Live } else { Tone::Plain };
                let tip = format!("Open group \u{b7} {room}");
                if icon_button(ui, &tip, tone, Sense::click(), icons::people).clicked() {
                    action = Some(VoiceAction::OpenGroup);
                }
                let (tip, tone) = if me.muted {
                    ("Unmute microphone", Tone::On)
                } else {
                    ("Mute microphone", Tone::Plain)
                };
                if icon_button(ui, tip, tone, Sense::click(), |p, r, c| {
                    icons::mic(p, r, c, me.muted)
                })
                .clicked()
                {
                    action = Some(VoiceAction::ToggleMute);
                }
                match me.mode {
                    TalkMode::Ptt => {
                        if let Some(a) = hold_button(ui, view) {
                            action = Some(a);
                        }
                    }
                    TalkMode::Vad => {
                        let tone = if me.transmitting {
                            Tone::Live
                        } else {
                            Tone::Plain
                        };
                        icon_button(
                            ui,
                            "Voice activity detection",
                            tone,
                            Sense::hover(),
                            icons::talk,
                        );
                    }
                }
                let (tip, tone) = if me.deafened {
                    ("Undeafen", Tone::On)
                } else {
                    ("Deafen", Tone::Plain)
                };
                if icon_button(ui, tip, tone, Sense::click(), |p, r, c| {
                    icons::headphones(p, r, c, me.deafened)
                })
                .clicked()
                {
                    action = Some(VoiceAction::ToggleDeafen);
                }
                if icon_button(
                    ui,
                    "Leave voice",
                    Tone::Danger,
                    Sense::click(),
                    |p, r, c| gc_ui_kit::widgets::icons::cross(p, r.shrink(2.0), c),
                )
                .clicked()
                {
                    action = Some(VoiceAction::Leave);
                }
            });
        });
    if let Some(d) = view.repaint_after(false) {
        ui.ctx().request_repaint_after(d);
    }
    action
}

/// Hold to talk with the mouse (Electron: pointer down, up or leave).
fn hold_button(ui: &mut Ui, view: &VoiceView) -> Option<VoiceAction> {
    let me = &view.me;
    let label = me.bind.label();
    let tip = if me.ptt_held {
        format!("Talking \u{b7} release {label}")
    } else {
        format!("Hold to talk \u{b7} {label}")
    };
    // The accessible name stays the same while held so it can be found.
    let name = format!("Hold to talk \u{b7} {label}");
    let tone = if me.ptt_held { Tone::Live } else { Tone::Plain };
    let resp = icon_button(ui, &name, tone, Sense::click_and_drag(), icons::talk);
    let resp = if me.ptt_held {
        resp.on_hover_text(tip)
    } else {
        resp
    };
    let down = resp.is_pointer_button_down_on() && resp.contains_pointer();
    let id = resp.id.with("holding");
    let was = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
    if down != was {
        ui.data_mut(|d| d.insert_temp(id, down));
        return Some(VoiceAction::HoldToTalk(down));
    }
    None
}

/// One member: speaking dot, name, link note, and a volume for others.
fn member_row(ui: &mut Ui, m: &crate::model::VoiceMember, me_talking: bool) -> Option<VoiceAction> {
    let mut action = None;
    ui.horizontal(|ui| {
        ui.set_height(20.0);
        ui.add_space(4.0);
        let speaking = if m.is_me { me_talking } else { m.speaking };
        let (rect, _) = ui.allocate_exact_size(vec2(10.0, 20.0), Sense::hover());
        let c = rect.center();
        if speaking {
            ui.painter()
                .circle_filled(c, 5.0, theme::fade(theme::success(), 0.25));
            ui.painter().circle_filled(c, 3.0, theme::success());
        } else {
            ui.painter().circle_filled(c, 3.0, theme::dim());
        }
        let name_w = if m.is_me { 160.0 } else { 88.0 };
        let mut text = egui::RichText::new(&m.label).small().color(theme::ink());
        if m.is_me {
            text = text.color(theme::muted());
        }
        ui.allocate_ui_with_layout(
            vec2(name_w, 20.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_width(name_w);
                ui.add(egui::Label::new(text).truncate());
            },
        );
        if m.is_me {
            return;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some(note) = m.link.note() {
                ui.label(egui::RichText::new(note).small().color(theme::warning()));
                return;
            }
            crate::settings::compact_slider_style(ui);
            ui.spacing_mut().slider_width = 64.0;
            let mut v = m.volume;
            let resp = ui.add(
                egui::Slider::new(&mut v, 0.0..=VOLUME_MAX)
                    .show_value(false)
                    .step_by(0.05)
                    .trailing_fill(true),
            );
            let name = format!("Volume {}", m.label);
            let pct = (m.volume * 100.0).round();
            resp.widget_info(|| {
                egui::WidgetInfo::slider(true, (pct / 100.0) as f64, name.as_str())
            });
            let resp = resp.on_hover_text(format!("{} \u{b7} {pct:.0} %", m.label));
            if resp.changed() {
                action = Some(VoiceAction::SetPeerVolume {
                    peer_id: m.id.clone(),
                    volume: v,
                });
            }
        });
    });
    action
}
