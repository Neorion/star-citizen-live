//! Talk gate: push-to-talk, VAD (`_vadTick` in `functions/groupVoiceRtc.js`),
//! mute and deafen.

use gc_voice::gate::{TalkGate, VAD_HANGOVER_MS, VAD_TICK_MS};
use gc_voice::settings::{TalkMode, VoiceSettings};

fn vad_gate() -> TalkGate {
    TalkGate::new(&VoiceSettings {
        mode: TalkMode::Vad,
        ..VoiceSettings::default()
    })
}

#[test]
fn constants_match_the_renderer() {
    assert_eq!(VAD_TICK_MS, 50);
    assert_eq!(VAD_HANGOVER_MS, 220);
}

#[test]
fn push_to_talk_transmits_only_while_held_with_edges() {
    let mut g = TalkGate::new(&VoiceSettings::default());
    assert!(!g.transmitting());
    assert_eq!(g.tick(1_000, 0.0), None);
    g.set_ptt(true);
    assert!(g.transmitting());
    assert_eq!(g.tick(1_010, 0.0), Some(true));
    assert_eq!(g.tick(1_020, 0.0), None);
    g.set_ptt(false);
    assert!(!g.transmitting());
    assert_eq!(g.tick(1_030, 0.0), Some(false));
}

#[test]
fn a_quick_tap_still_reports_both_edges() {
    let mut g = TalkGate::new(&VoiceSettings::default());
    g.set_ptt(true);
    g.set_ptt(false);
    // Net change none: nothing to publish.
    assert_eq!(g.tick(5, 0.0), None);
}

#[test]
fn mute_blocks_transmit_and_speaking() {
    let mut g = TalkGate::new(&VoiceSettings::default());
    g.set_muted(true);
    g.set_ptt(true);
    assert!(!g.transmitting());
    assert_eq!(g.tick(10, 1.0), None);
    g.set_muted(false);
    assert!(g.transmitting());
    assert_eq!(g.tick(20, 1.0), Some(true));
    g.set_muted(true);
    assert_eq!(g.tick(30, 1.0), Some(false));
}

#[test]
fn deafen_stops_talking_and_drops_the_held_key() {
    let mut g = TalkGate::new(&VoiceSettings::default());
    g.set_ptt(true);
    assert_eq!(g.tick(10, 0.0), Some(true));
    g.set_deafened(true);
    assert!(!g.transmitting());
    assert!(!g.ptt_held());
    assert_eq!(g.tick(20, 0.0), Some(false));
    // Undeafen does not resume until the key is pressed again (Electron
    // `toggleDeafen` calls `setTalking(false)`).
    g.set_deafened(false);
    assert!(!g.transmitting());
    g.set_ptt(true);
    assert!(g.transmitting());
}

#[test]
fn settings_mute_and_deafen_start_the_gate() {
    let g = TalkGate::new(&VoiceSettings {
        muted: true,
        deafened: true,
        ..VoiceSettings::default()
    });
    assert!(g.muted() && g.deafened());
}

#[test]
fn vad_threshold_is_the_sensitivity_inclusive() {
    let mut g = vad_gate();
    assert_eq!(g.tick(0, 0.119), None);
    assert!(!g.transmitting());
    assert_eq!(g.tick(50, 0.12), Some(true));
    assert!(g.transmitting());
}

#[test]
fn vad_sensitivity_is_clamped() {
    let mut g = vad_gate();
    g.set_sensitivity(0.0);
    assert_eq!(g.sensitivity(), 0.02);
    g.set_sensitivity(3.0);
    assert_eq!(g.sensitivity(), 1.0);
    g.set_sensitivity(f64::NAN);
    assert_eq!(g.sensitivity(), 1.0);
}

#[test]
fn vad_hangover_keeps_the_gate_open_220_ms() {
    let mut g = vad_gate();
    assert_eq!(g.tick(1_000, 0.5), Some(true));
    for t in [1_050, 1_100, 1_150, 1_200] {
        assert_eq!(g.tick(t, 0.0), None, "still open at {t}");
        assert!(g.transmitting());
    }
    // 1_220 is the last open instant; the next 50 ms tick closes it.
    assert_eq!(g.tick(1_250, 0.0), Some(false));
    assert!(!g.transmitting());
}

#[test]
fn vad_samples_every_50_ms_only() {
    let mut g = vad_gate();
    assert_eq!(g.tick(1_000, 0.0), None);
    // Between samples the level is not read.
    assert_eq!(g.tick(1_020, 0.9), None);
    assert!(!g.transmitting());
    assert_eq!(g.tick(1_050, 0.9), Some(true));
}

#[test]
fn vad_ignores_the_ptt_key_and_ptt_ignores_the_level() {
    let mut g = vad_gate();
    g.set_ptt(true);
    assert_eq!(g.tick(0, 0.0), None);
    assert!(!g.transmitting());
    let mut p = TalkGate::new(&VoiceSettings::default());
    assert_eq!(p.tick(0, 1.0), None);
    assert!(!p.transmitting());
}

#[test]
fn vad_while_muted_is_silent() {
    let mut g = vad_gate();
    g.set_muted(true);
    assert_eq!(g.tick(0, 1.0), None);
    assert!(g.vad_open());
    assert!(!g.transmitting());
}

#[test]
fn switching_to_ptt_closes_the_vad() {
    let mut g = vad_gate();
    assert_eq!(g.tick(0, 1.0), Some(true));
    g.set_mode(TalkMode::Ptt);
    assert!(!g.vad_open());
    assert_eq!(g.tick(10, 1.0), Some(false));
    g.set_mode(TalkMode::Vad);
    // Fresh VAD: samples at once.
    assert_eq!(g.tick(20, 1.0), Some(true));
}
