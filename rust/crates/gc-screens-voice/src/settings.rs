//! The voice settings panel.

use crate::model::{
    meter_fraction, snap_vad, Device, TalkMode, VoiceAction, VoiceView, METER_FULL, VAD_MAX,
    VAD_MIN, VAD_STEP,
};
use egui::{vec2, Sense, Stroke, StrokeKind, Ui};
use gc_ptt::egui_keys::{capture_from_events, Capture};
use gc_ptt::PttBind;
use gc_ui_kit::theme;
use gc_ui_kit::widgets::button::ghost_button;

const INTRO: &str = "Group voice for your groups. Push-to-talk is the default (Shift+Tab) \
and works while the game has focus. Audio goes peer to peer; the public Hub only passes \
the connection setup.";

/// The voice settings (Electron `VoiceSettingsPanel`): push-to-talk or
/// voice activity, the bind with press-a-key capture (Escape cancels), the
/// VAD sensitivity with a live input meter, and microphone and speaker
/// pickers. While `me.capturing_bind`, this frame's key presses are read
/// here; the app should not treat them as push-to-talk.
pub fn settings_panel(ui: &mut Ui, view: &VoiceView) -> Option<VoiceAction> {
    let me = &view.me;
    let mut action = None;
    if me.capturing_bind {
        let events = ui.input(|i| i.events.clone());
        match capture_from_events(&events) {
            Some(Capture::Bind(b)) => action = Some(VoiceAction::SetBind(b)),
            Some(Capture::Cancel) => action = Some(VoiceAction::CancelBindCapture),
            None => {}
        }
    }
    let muted = |s: &str| egui::RichText::new(s).small().color(theme::muted());
    ui.label(muted(INTRO));
    ui.add_space(4.0);

    let mut ptt = me.mode == TalkMode::Ptt;
    if ui.checkbox(&mut ptt, "Push-to-talk").changed() {
        action = Some(VoiceAction::SetMode(if ptt {
            TalkMode::Ptt
        } else {
            TalkMode::Vad
        }));
    }
    ui.label(muted(if me.mode == TalkMode::Ptt {
        "Hold the bind to talk. Works in the game window. Uncheck to use voice activity instead."
    } else {
        "Microphone opens when you speak. Check Push-to-talk to require a hold key."
    }));
    ui.add_space(6.0);

    if me.mode == TalkMode::Ptt {
        ui.label(muted("PTT key"));
        ui.horizontal(|ui| {
            bind_field(ui, me.capturing_bind, &me.bind);
            if me.capturing_bind {
                if ghost_button(ui, "Cancel").clicked() {
                    action = Some(VoiceAction::CancelBindCapture);
                }
            } else if ghost_button(ui, "Rebind").clicked() {
                action = Some(VoiceAction::BeginBindCapture);
            }
            let reset = ui
                .add_enabled_ui(!me.capturing_bind, |ui| ghost_button(ui, "Reset"))
                .inner;
            if reset.clicked() && !me.capturing_bind {
                action = Some(VoiceAction::SetBind(PttBind::default()));
            }
        });
        if let Some(note) = &me.ptt_note {
            ui.label(egui::RichText::new(note).small().color(theme::warning()));
        }
    } else {
        ui.label(muted("Sensitivity (lower opens the microphone sooner)"));
        let mut v = me.vad_sensitivity;
        let resp = ui
            .scope(|ui| {
                compact_slider_style(ui);
                ui.spacing_mut().slider_width = 236.0;
                ui.add(
                    egui::Slider::new(&mut v, VAD_MIN..=VAD_MAX)
                        .step_by(VAD_STEP as f64)
                        .fixed_decimals(2)
                        .trailing_fill(true),
                )
            })
            .inner;
        let value = v as f64;
        resp.widget_info(|| egui::WidgetInfo::slider(true, value, "Voice-activity sensitivity"));
        if resp.changed() {
            action = Some(VoiceAction::SetVadSensitivity(snap_vad(v)));
        }
    }
    ui.add_space(6.0);
    if !view.joined {
        let mut on = view.mic_test;
        if ui.checkbox(&mut on, "Test microphone").changed() {
            action = Some(VoiceAction::SetMicTest(on));
        }
    }
    level_meter(ui, view);
    ui.add_space(6.0);

    if let Some(a) = device_picker(ui, "Microphone", &me.input_devices, &me.input_device) {
        action = Some(VoiceAction::SetInputDevice(a));
    }
    if let Some(a) = device_picker(ui, "Speakers", &me.output_devices, &me.output_device) {
        action = Some(VoiceAction::SetOutputDevice(a));
    }

    if let Some(d) = view.repaint_after(true) {
        ui.ctx().request_repaint_after(d);
    }
    action
}

/// A visible rail on the controls surface and a small handle.
pub(crate) fn compact_slider_style(ui: &mut Ui) {
    ui.spacing_mut().interact_size.y = 18.0;
    let w = &mut ui.visuals_mut().widgets;
    w.inactive.bg_fill = theme::sunken();
    w.inactive.fg_stroke = Stroke::new(1.0, theme::ink());
    ui.visuals_mut().selection.bg_fill = theme::accent();
}

/// The read-only bind field: the bind's label, or "Press a key…" with an
/// accent ring while capturing.
fn bind_field(ui: &mut Ui, capturing: bool, bind: &PttBind) {
    let text = if capturing {
        "Press a key\u{2026}".to_string()
    } else {
        bind.label()
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(180.0, theme::CONTROL_H), Sense::hover());
    let p = ui.painter();
    let stroke = if capturing {
        Stroke::new(1.0, theme::accent())
    } else {
        Stroke::new(1.0, theme::line())
    };
    p.rect(
        rect,
        theme::radius(),
        theme::sunken(),
        stroke,
        StrokeKind::Inside,
    );
    if capturing {
        p.rect_stroke(
            rect.expand(2.0),
            theme::radius(),
            Stroke::new(2.0, theme::fade(theme::accent(), 0.18)),
            StrokeKind::Outside,
        );
    }
    let color = if capturing {
        theme::muted()
    } else {
        theme::ink()
    };
    let galley = p.layout_no_wrap(
        text.clone(),
        egui::FontId::new(13.0, egui::FontFamily::Monospace),
        color,
    );
    p.galley(
        egui::pos2(rect.left() + 10.0, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text));
}

/// Input level bar with the VAD threshold marked. Live only while the
/// microphone runs: in a call, or during the microphone test.
fn level_meter(ui: &mut Ui, view: &VoiceView) {
    let me = &view.me;
    let live = view.joined || view.mic_test;
    ui.label(
        egui::RichText::new(if live {
            "Input level"
        } else {
            "Input level (test your microphone, or join voice)"
        })
        .small()
        .color(theme::muted()),
    );
    let (rect, resp) = ui.allocate_exact_size(vec2(300.0, 8.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 2.0, theme::sunken());
    let level = if live { me.input_level } else { 0.0 };
    let frac = meter_fraction(level);
    let open = if me.mode == TalkMode::Vad {
        level >= me.vad_sensitivity
    } else {
        // Push-to-talk: green while sending, or while the test is live.
        me.transmitting || view.mic_test
    };
    if frac > 0.0 {
        let mut fill = rect;
        fill.set_width(rect.width() * frac);
        let c = if open && !me.muted {
            theme::success()
        } else {
            theme::neutral()
        };
        p.rect_filled(fill, 2.0, c);
    }
    if me.mode == TalkMode::Vad {
        let x = rect.left() + rect.width() * meter_fraction(me.vad_sensitivity);
        p.line_segment(
            [
                egui::pos2(x, rect.top() - 3.0),
                egui::pos2(x, rect.bottom() + 3.0),
            ],
            Stroke::new(2.0, theme::accent_ink()),
        );
    }
    let value = (level / METER_FULL).clamp(0.0, 1.0) as f64;
    resp.widget_info(|| egui::WidgetInfo::slider(false, value, "Input level meter"));
}

/// A device combo box; returns `Some(choice)` when the user picks one
/// (`Some(None)` = system default).
fn device_picker(
    ui: &mut Ui,
    label: &str,
    devices: &[Device],
    selected: &Option<String>,
) -> Option<Option<String>> {
    let current = selected
        .as_ref()
        .and_then(|id| devices.iter().find(|d| &d.id == id))
        .map(|d| d.label.clone())
        .unwrap_or_else(|| {
            if selected.is_some() {
                "Unavailable device".into()
            } else {
                "System default".into()
            }
        });
    let mut out = None;
    let label_id = ui
        .label(egui::RichText::new(label).small().color(theme::muted()))
        .id;
    let combo = egui::ComboBox::from_id_salt(("voice-device", label))
        .width(300.0)
        .selected_text(current)
        .show_ui(ui, |ui| {
            if ui
                .selectable_label(selected.is_none(), "System default")
                .clicked()
            {
                out = Some(None);
            }
            for d in devices {
                let on = selected.as_deref() == Some(d.id.as_str());
                if ui.selectable_label(on, &d.label).clicked() {
                    out = Some(Some(d.id.clone()));
                }
            }
        });
    let _ = combo.response.labelled_by(label_id);
    out
}
