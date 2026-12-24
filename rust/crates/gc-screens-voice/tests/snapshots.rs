//! Pictures of the voice widgets for `rust/docs/screenshots` (15a to 15f).
//! Need a wgpu adapter, so they only build with `--features snapshots`.
//! Write them with
//! `UPDATE_SNAPSHOTS=1 cargo test -p gc-screens-voice --features snapshots`.
//! Placeholder names only.
#![cfg(feature = "snapshots")]

use egui::{vec2, Frame, Margin};
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use gc_ptt::PttBind;
use gc_screens_voice::model::*;
use gc_screens_voice::{active_panel, join_button, settings_panel};
use gc_ui_kit::theme;
use std::path::PathBuf;

fn member(id: &str, label: &str, speaking: bool, link: LinkState, is_me: bool) -> VoiceMember {
    VoiceMember {
        id: id.into(),
        label: label.into(),
        speaking,
        link,
        volume: 1.0,
        is_me,
    }
}

fn room() -> VoiceView {
    VoiceView {
        group_id: Some("g1".into()),
        room_name: "Demo Wing".into(),
        joined: true,
        members: vec![
            member("gv-a", "TestPilot", false, LinkState::Connected, true),
            member("gv-b", "TestPilotTwo", true, LinkState::Connected, false),
            VoiceMember {
                volume: 0.6,
                ..member("gv-c", "Outlaw-Joe", false, LinkState::Connected, false)
            },
            member(
                "gv-d",
                "AVeryLongPlayerHandleThatGoesOn",
                false,
                LinkState::Connecting,
                false,
            ),
        ],
        me: MeView {
            input_devices: vec![
                Device {
                    id: "mic-1".into(),
                    label: "Desk Microphone".into(),
                },
                Device {
                    id: "mic-2".into(),
                    label: "USB Headset".into(),
                },
            ],
            output_devices: vec![Device {
                id: "out-1".into(),
                label: "USB Headset".into(),
            }],
            input_device: Some("mic-2".into()),
            input_level: 0.07,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn shot(
    size: egui::Vec2,
    view: VoiceView,
    draw: fn(&mut egui::Ui, &VoiceView),
) -> Harness<'static, VoiceView> {
    let mut first = true;
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(0.01)
        .build_ui_state(
            move |ui, v: &mut VoiceView| {
                if first {
                    theme::apply(ui.ctx());
                    first = false;
                    return;
                }
                ui.painter().rect_filled(ui.max_rect(), 0.0, theme::bg());
                Frame::new()
                    .inner_margin(Margin::same(16))
                    .show(ui, |ui| draw(ui, v));
            },
            view,
        );
    h.run_steps(4);
    h
}

fn panel(ui: &mut egui::Ui, v: &VoiceView) {
    let _ = active_panel(ui, v);
}

fn settings(ui: &mut egui::Ui, v: &VoiceView) {
    gc_ui_kit::widgets::panel::panel(ui, "Voice", |ui| {
        let _ = settings_panel(ui, v);
    });
}

fn joins(ui: &mut egui::Ui, _: &VoiceView) {
    let rows: [(&str, VoiceView); 4] = [
        ("Not in voice", VoiceView::default()),
        ("In this group's room", room()),
        (
            "Joining",
            VoiceView {
                busy: true,
                ..Default::default()
            },
        ),
        (
            "Join failed",
            VoiceView {
                error: Some("Microphone access was denied".into()),
                ..Default::default()
            },
        ),
    ];
    for (title, v) in rows {
        ui.label(egui::RichText::new(title).small().color(theme::muted()));
        let _ = join_button(ui, &v, "g1");
        ui.add_space(6.0);
    }
}

#[test]
fn voice_widgets() {
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/screenshots");
    let opts = SnapshotOptions::new().output_path(out);
    let mut results = SnapshotResults::new();

    let mut talking = room();
    talking.me.ptt_held = true;
    talking.me.transmitting = true;
    talking.me.input_level = 0.18;

    let mut vad = room();
    vad.me.mode = TalkMode::Vad;
    vad.me.muted = true;
    vad.me.deafened = true;
    vad.members[3].link = LinkState::Failed;
    vad.error = Some("Could not reach Outlaw-Joe".into());

    let mut capture = room();
    capture.me.capturing_bind = true;

    let mut vad_settings = room();
    vad_settings.me.mode = TalkMode::Vad;
    vad_settings.me.input_level = 0.2;
    vad_settings.me.transmitting = true;

    let mut not_joined = VoiceView::default();
    not_joined.me.bind = PttBind {
        code: "KeyV".into(),
        shift: false,
        alt: false,
        ctrl: true,
        meta: false,
    };
    not_joined.me.ptt_note =
        Some("Push-to-talk works only while this window has focus here (no X display).".into());

    let panel_size = vec2(240.0, 250.0);
    let settings_size = vec2(420.0, 500.0);
    for (name, size, view, draw) in [
        (
            "15a-voice-panel-talking",
            panel_size,
            talking,
            panel as fn(&mut egui::Ui, &VoiceView),
        ),
        ("15b-voice-panel-vad-muted", vec2(240.0, 290.0), vad, panel),
        ("15c-voice-settings-ptt", settings_size, room(), settings),
        (
            "15d-voice-settings-capture",
            settings_size,
            capture,
            settings,
        ),
        (
            "15e-voice-settings-vad",
            settings_size,
            vad_settings,
            settings,
        ),
        (
            "15f-voice-settings-not-joined",
            settings_size,
            not_joined,
            settings,
        ),
        (
            "15g-voice-join-button",
            vec2(320.0, 300.0),
            VoiceView::default(),
            joins,
        ),
    ] {
        results.add(shot(size, view, draw).try_snapshot_options(name, &opts));
    }
}
