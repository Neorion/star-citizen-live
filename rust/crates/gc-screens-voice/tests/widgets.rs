//! The widgets in a headless egui harness: what they draw and which action
//! each control returns.

use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gc_ptt::PttBind;
use gc_screens_voice::model::*;
use gc_screens_voice::{active_panel, join_button, settings_panel};

type State = (VoiceView, Vec<VoiceAction>);

fn member(id: &str, label: &str, is_me: bool) -> VoiceMember {
    VoiceMember {
        id: id.into(),
        label: label.into(),
        speaking: false,
        link: LinkState::Connected,
        volume: 1.0,
        is_me,
    }
}

fn joined() -> VoiceView {
    VoiceView {
        group_id: Some("g1".into()),
        room_name: "Demo Wing".into(),
        joined: true,
        members: vec![
            member("gv-a", "TestPilot", true),
            member("gv-b", "TestPilotTwo", false),
            VoiceMember {
                link: LinkState::Connecting,
                ..member("gv-c", "Outlaw-Joe", false)
            },
        ],
        me: MeView {
            input_devices: vec![
                Device {
                    id: "mic-1".into(),
                    label: "Desk Mic".into(),
                },
                Device {
                    id: "mic-2".into(),
                    label: "USB Headset".into(),
                },
            ],
            output_devices: vec![Device {
                id: "out-1".into(),
                label: "Speakers".into(),
            }],
            ..Default::default()
        },
        ..Default::default()
    }
}

fn harness(
    view: VoiceView,
    f: fn(&mut egui::Ui, &VoiceView) -> Option<VoiceAction>,
) -> Harness<'static, State> {
    let mut first = true;
    let mut h = Harness::builder()
        .with_size(egui::vec2(520.0, 640.0))
        // 10 ms steps, so a delayed repaint (50 or 100 ms) is not taken as an
        // immediate one.
        .with_step_dt(0.01)
        .build_ui_state(
            move |ui, (v, acts): &mut State| {
                if first {
                    // Fonts apply on the next frame.
                    gc_ui_kit::theme::apply(ui.ctx());
                    first = false;
                    return;
                }
                if let Some(a) = f(ui, v) {
                    acts.push(a);
                }
            },
            (view, Vec::new()),
        );
    h.run_steps(2);
    h.run();
    h
}

fn join_g1(ui: &mut egui::Ui, v: &VoiceView) -> Option<VoiceAction> {
    join_button(ui, v, "g1")
}

fn take(h: &mut Harness<'static, State>) -> Vec<VoiceAction> {
    std::mem::take(&mut h.state_mut().1)
}

#[test]
fn join_button_joins_and_leaves() {
    let mut h = harness(VoiceView::default(), join_g1);
    h.get_by_label("Join voice").click();
    h.run();
    assert_eq!(take(&mut h), vec![VoiceAction::Join("g1".into())]);

    let mut h = harness(joined(), join_g1);
    h.get_by_label("Leave voice").click();
    h.run();
    assert_eq!(take(&mut h), vec![VoiceAction::Leave]);

    // In another group's room: this group's button joins this group.
    let mut other = joined();
    other.group_id = Some("g2".into());
    let mut h = harness(other, join_g1);
    h.get_by_label("Join voice").click();
    h.run();
    assert_eq!(take(&mut h), vec![VoiceAction::Join("g1".into())]);
}

#[test]
fn join_button_is_disabled_while_busy_and_shows_errors() {
    let v = VoiceView {
        busy: true,
        error: Some("microphone failed".into()),
        ..Default::default()
    };
    let mut h = harness(v, join_g1);
    h.get_by_label("Join voice").click();
    h.run();
    assert!(take(&mut h).is_empty());
    h.get_by_label("microphone failed");
}

#[test]
fn active_panel_hidden_until_joined() {
    let h = harness(VoiceView::default(), active_panel);
    assert!(h.query_by_label("Leave voice").is_none());
}

#[test]
fn active_panel_buttons() {
    let mut h = harness(joined(), active_panel);
    for (label, action) in [
        ("Mute microphone", VoiceAction::ToggleMute),
        ("Deafen", VoiceAction::ToggleDeafen),
        ("Leave voice", VoiceAction::Leave),
        (
            "Open group \u{b7} Demo Wing \u{b7} 3/8",
            VoiceAction::OpenGroup,
        ),
    ] {
        h.get_by_label(label).click();
        h.run();
        assert_eq!(take(&mut h), vec![action], "{label}");
    }
    h.get_by_label("Hold to talk \u{b7} Shift+Tab");
    h.get_by_label("connecting");
    // A volume control for others, none for me.
    h.get_by_label("Volume TestPilotTwo");
    assert!(h.query_by_label("Volume TestPilot").is_none());
}

#[test]
fn active_panel_reflects_state() {
    let mut v = joined();
    v.me.muted = true;
    v.me.deafened = true;
    v.me.mode = TalkMode::Vad;
    let h = harness(v, active_panel);
    h.get_by_label("Unmute microphone");
    h.get_by_label("Undeafen");
    h.get_by_label("Voice activity detection");
    assert!(h.query_by_label("Hold to talk \u{b7} Shift+Tab").is_none());
}

#[test]
fn hold_button_reports_down_and_up() {
    let mut h = harness(joined(), active_panel);
    let c = h
        .get_by_label("Hold to talk \u{b7} Shift+Tab")
        .rect()
        .center();
    h.drag_at(c);
    h.run();
    assert_eq!(take(&mut h), vec![VoiceAction::HoldToTalk(true)]);
    h.drop_at(c);
    h.run();
    assert_eq!(take(&mut h), vec![VoiceAction::HoldToTalk(false)]);
}

fn repaint_delay(h: &Harness<'static, State>) -> std::time::Duration {
    h.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay
}

#[test]
fn idle_panel_does_not_ask_for_frames() {
    let mut h = harness(joined(), active_panel);
    assert!(h.try_run().is_ok());
    assert_eq!(
        repaint_delay(&h),
        std::time::Duration::MAX,
        "idle panel asked for a frame"
    );
    let mut h = harness(VoiceView::default(), settings_panel);
    assert!(h.try_run().is_ok());
    assert_eq!(
        repaint_delay(&h),
        std::time::Duration::MAX,
        "settings asked for a frame while not joined"
    );
}

#[test]
fn live_panel_asks_for_frames_at_a_slow_pace() {
    let mut v = joined();
    v.members[1].speaking = true;
    let mut h = harness(v, active_panel);
    assert!(h.try_run().is_ok(), "no immediate repaint loop");
    assert!(repaint_delay(&h) <= SPEAKING_REPAINT);
    assert!(repaint_delay(&h) > std::time::Duration::ZERO);
    let mut h = harness(joined(), settings_panel);
    assert!(h.try_run().is_ok());
    assert!(repaint_delay(&h) <= METER_REPAINT);
}

#[test]
fn settings_mode_and_bind_capture() {
    let mut h = harness(joined(), settings_panel);
    h.get_by_label("Push-to-talk").click();
    h.run();
    assert_eq!(take(&mut h), vec![VoiceAction::SetMode(TalkMode::Vad)]);
    h.get_by_label("Rebind").click();
    h.run();
    assert_eq!(take(&mut h), vec![VoiceAction::BeginBindCapture]);
    h.get_by_label("Reset").click();
    h.run();
    assert_eq!(take(&mut h), vec![VoiceAction::SetBind(PttBind::default())]);
    h.get_by_label("Shift+Tab");

    // Capturing: the field asks for a key; a key press becomes the bind.
    h.state_mut().0.me.capturing_bind = true;
    h.run();
    h.get_by_label("Press a key\u{2026}");
    let ctrl = Modifiers {
        ctrl: true,
        command: true,
        ..Default::default()
    };
    h.key_press_modifiers(ctrl, Key::V);
    h.run();
    let want = PttBind {
        code: "KeyV".into(),
        shift: false,
        alt: false,
        ctrl: true,
        meta: false,
    };
    assert_eq!(take(&mut h), vec![VoiceAction::SetBind(want)]);
    h.key_press(Key::Escape);
    h.run();
    assert_eq!(take(&mut h), vec![VoiceAction::CancelBindCapture]);
    h.get_by_label("Cancel").click();
    h.run();
    assert_eq!(take(&mut h), vec![VoiceAction::CancelBindCapture]);
}

#[test]
fn settings_vad_slider_and_devices() {
    let mut v = joined();
    v.me.mode = TalkMode::Vad;
    let mut h = harness(v, settings_panel);
    h.get_by_role_and_label(egui::accesskit::Role::Slider, "Voice-activity sensitivity");
    h.get_by_label("Input level meter");
    assert!(h.query_by_label("Rebind").is_none());
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Microphone")
        .click();
    h.run();
    h.get_by_label("USB Headset").click();
    h.run();
    assert_eq!(
        take(&mut h),
        vec![VoiceAction::SetInputDevice(Some("mic-2".into()))]
    );
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Speakers")
        .click();
    h.run();
    h.get_by_label("System default").click();
    h.run();
    assert_eq!(take(&mut h), vec![VoiceAction::SetOutputDevice(None)]);
}

#[test]
fn settings_microphone_test_toggle_out_of_voice() {
    // Out of voice: the toggle turns the test on, and off again.
    let mut h = harness(VoiceView::default(), settings_panel);
    h.get_by_label("Test microphone").click();
    h.run();
    assert_eq!(take(&mut h), vec![VoiceAction::SetMicTest(true)]);
    h.state_mut().0.mic_test = true;
    h.state_mut().0.me.input_level = 0.25;
    h.run();
    h.get_by_label("Test microphone").click();
    h.run();
    assert_eq!(take(&mut h), vec![VoiceAction::SetMicTest(false)]);
    // In a call the call's meter is live: no toggle.
    let h = harness(joined(), settings_panel);
    assert!(h.query_by_label("Test microphone").is_none());
}

#[test]
fn the_microphone_test_meter_asks_for_frames_only_while_on() {
    let v = VoiceView {
        mic_test: true,
        ..Default::default()
    };
    assert_eq!(v.repaint_after(true), Some(METER_REPAINT));
    assert_eq!(v.repaint_after(false), None);
    let mut h = harness(v, settings_panel);
    assert!(h.try_run().is_ok());
    assert!(repaint_delay(&h) <= METER_REPAINT);
    assert_eq!(VoiceView::default().repaint_after(true), None);
}
