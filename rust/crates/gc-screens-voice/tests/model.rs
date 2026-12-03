//! The view model's rules (no UI).

use gc_screens_voice::model::*;
use std::time::Duration;

fn member(id: &str, speaking: bool, is_me: bool) -> VoiceMember {
    VoiceMember {
        id: id.into(),
        label: id.into(),
        speaking,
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
            member("me", false, true),
            member("TestPilotTwo", false, false),
        ],
        ..Default::default()
    }
}

#[test]
fn joined_to_needs_the_same_group() {
    let v = joined();
    assert!(v.joined_to("g1"));
    assert!(!v.joined_to("g2"));
    assert!(!VoiceView::default().joined_to("g1"));
}

#[test]
fn room_label_counts_members_against_the_cap() {
    assert_eq!(joined().room_label(), "Demo Wing \u{b7} 2/8");
    let v = VoiceView {
        joined: true,
        ..Default::default()
    };
    assert_eq!(v.room_label(), "Voice \u{b7} 0/8");
}

#[test]
fn no_repaint_when_nothing_is_live() {
    assert_eq!(VoiceView::default().repaint_after(false), None);
    assert_eq!(
        VoiceView::default().repaint_after(true),
        None,
        "meter idle when not joined"
    );
    assert_eq!(joined().repaint_after(false), None);
}

#[test]
fn repaint_while_speaking_or_meter_open() {
    let mut v = joined();
    v.members[1].speaking = true;
    assert_eq!(v.repaint_after(false), Some(SPEAKING_REPAINT));
    let mut v = joined();
    v.me.transmitting = true;
    assert!(v.anyone_speaking());
    assert_eq!(v.repaint_after(false), Some(SPEAKING_REPAINT));
    // Settings open while joined: the meter runs at its own pace.
    assert_eq!(joined().repaint_after(true), Some(METER_REPAINT));
    assert!(METER_REPAINT < SPEAKING_REPAINT && METER_REPAINT >= Duration::from_millis(20));
}

#[test]
fn status_lines() {
    let mut me = MeView::default();
    assert_eq!(me.status(), "Hold Shift+Tab to talk");
    me.ptt_held = true;
    me.transmitting = true;
    assert_eq!(me.status(), "Talking");
    me.muted = true;
    assert_eq!(me.status(), "Muted");
    me.deafened = true;
    assert_eq!(me.status(), "Deafened");
    let vad = MeView {
        mode: TalkMode::Vad,
        ..Default::default()
    };
    assert_eq!(vad.status(), "Voice activity");
    let vad_on = MeView {
        mode: TalkMode::Vad,
        transmitting: true,
        ..Default::default()
    };
    assert_eq!(vad_on.status(), "Talking");
}

#[test]
fn meter_and_vad_snapping() {
    assert_eq!(meter_fraction(0.0), 0.0);
    assert_eq!(meter_fraction(METER_FULL / 2.0), 0.5);
    assert_eq!(meter_fraction(5.0), 1.0);
    assert_eq!(meter_fraction(-1.0), 0.0);
    assert_eq!(meter_fraction(f32::NAN), 0.0);
    assert!((snap_vad(0.131) - 0.14).abs() < 1e-6);
    assert!((snap_vad(0.0) - VAD_MIN).abs() < 1e-6);
    assert!((snap_vad(9.0) - VAD_MAX).abs() < 1e-6);
}

#[test]
fn link_notes() {
    assert_eq!(LinkState::Connected.note(), None);
    assert_eq!(LinkState::Connecting.note(), Some("connecting"));
    assert_eq!(LinkState::Failed.note(), Some("no link"));
}
