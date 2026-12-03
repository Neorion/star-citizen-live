//! The sidecar's `GroupVoice` snapshot (`functions/groupVoice.js`
//! `snapshot` + `groupVoiceHttp.js` `snapshotOf`) and the roster diff.

use gc_voice::roster::{diff_roster, parse_signals, VoiceSnapshot};
use gc_voice::settings::TalkMode;
use gc_voice::{PeerInfo, Signal};
use serde_json::json;
use std::collections::BTreeSet;

fn x(c: &str) -> String {
    c.repeat(32)
}

fn joined_body() -> serde_json::Value {
    json!({
        "type": "GroupVoice",
        "data": {
            "joined": true,
            "groupId": "g-wing",
            "groupName": "Voice Wing",
            "webrtcPeerId": format!("gv-{}", x("bb")),
            "joinedAt": 2_000,
            "memberCount": 3,
            "cap": 8,
            "hubOrigin": "https://hub.example.invalid",
            "members": [
                {"pubkey": format!("02{}", x("aa")), "webrtcPeerId": format!("gv-{}", x("aa")),
                 "handle": "TestPilot", "joinedAt": 1_000, "speaking": true},
                {"pubkey": format!("03{}", x("bb")), "webrtcPeerId": format!("gv-{}", x("bb")),
                 "handle": null, "joinedAt": 2_000, "speaking": false},
                {"pubkey": format!("02{}", x("cc")), "webrtcPeerId": format!("gv-{}", x("cc")),
                 "handle": "TestPilotTwo", "joinedAt": 3_000, "speaking": false}
            ],
            "settings": {"mode": "vad", "pttKey": {"shift": true, "code": "KeyV"}, "vadSensitivity": 0.3}
        }
    })
}

#[test]
fn parses_the_joined_snapshot_envelope() {
    let s = VoiceSnapshot::from_response(&joined_body()).unwrap();
    assert!(s.joined);
    assert_eq!(s.group_id.as_deref(), Some("g-wing"));
    assert_eq!(s.group_name.as_deref(), Some("Voice Wing"));
    assert_eq!(s.cap, 8);
    assert_eq!(s.members.len(), 3);
    assert_eq!(s.members[0].label(), "TestPilot");
    // No handle: first 8 characters of the pubkey (ActiveVoicePanel).
    assert_eq!(s.members[1].label(), "03bbbbbb");
    assert!(s.members[0].speaking);
    assert_eq!(s.settings.mode, TalkMode::Vad);
    assert_eq!(s.settings.ptt_key.label(), "Shift+V");
    let me = s.local_peer().unwrap();
    assert_eq!(me.webrtc_peer_id, format!("gv-{}", x("bb")));
    assert_eq!(me.joined_at, 2_000);
}

#[test]
fn parses_the_not_joined_snapshot_and_a_bare_body() {
    let body = json!({"joined": false, "groupId": null, "groupName": null,
        "webrtcPeerId": null, "joinedAt": 0, "memberCount": 0, "cap": 8,
        "hubOrigin": "https://hub.example.invalid", "members": []});
    let s = VoiceSnapshot::from_response(&body).unwrap();
    assert!(!s.joined);
    assert_eq!(s.local_peer(), None);
    // Settings missing: defaults.
    assert_eq!(s.settings.mode, TalkMode::Ptt);
    assert!(VoiceSnapshot::from_response(&json!("nope")).is_err());
}

#[test]
fn a_member_without_a_peer_id_gets_one_from_its_pubkey() {
    let body = json!({"data": {"joined": true, "groupId": "g", "webrtcPeerId": "gv-1",
        "joinedAt": 1, "members": [{"pubkey": format!("02{}", x("dd")), "joinedAt": 5}]}});
    let s = VoiceSnapshot::from_response(&body).unwrap();
    assert_eq!(s.members[0].peer_id(), format!("gv-{}", x("dd")));
    assert_eq!(s.members[0].label(), "02dddddd");
}

#[test]
fn diff_adds_new_peers_with_the_offer_rule_and_removes_gone_ones() {
    let s = VoiceSnapshot::from_response(&joined_body()).unwrap();
    let me = s.local_peer().unwrap();
    let d = diff_roster(&me, &BTreeSet::new(), &s.members);
    // Self is skipped; the earlier joiner (aa) offers to us, we offer to cc.
    let adds: Vec<(String, bool)> = d
        .add
        .iter()
        .map(|(p, o)| (p.webrtc_peer_id.clone(), *o))
        .collect();
    assert_eq!(
        adds,
        vec![
            (format!("gv-{}", x("aa")), false),
            (format!("gv-{}", x("cc")), true)
        ]
    );
    assert_eq!(d.add[0].0.pubkey, format!("02{}", x("aa")));
    assert!(d.remove.is_empty());

    // cc left, a stale link to zz is dropped, aa is already linked.
    let linked: BTreeSet<String> = [format!("gv-{}", x("aa")), "gv-zz".to_string()].into();
    let members: Vec<_> = s.members.iter().take(2).cloned().collect();
    let d = diff_roster(&me, &linked, &members);
    assert!(d.add.is_empty());
    assert_eq!(d.remove, vec!["gv-zz".to_string()]);
}

#[test]
fn diff_ignores_duplicates_and_empty_ids() {
    let me = PeerInfo {
        webrtc_peer_id: "gv-me".into(),
        joined_at: 10,
        pubkey: String::new(),
    };
    let body = json!({"joined": true, "members": [
        {"webrtcPeerId": "gv-b", "joinedAt": 10},
        {"webrtcPeerId": "gv-b", "joinedAt": 10},
        {"webrtcPeerId": "", "pubkey": "not-a-key", "joinedAt": 1}
    ]});
    let s = VoiceSnapshot::from_response(&body).unwrap();
    let d = diff_roster(&me, &BTreeSet::new(), &s.members);
    assert_eq!(d.add.len(), 1);
    // Same join time: the smaller id offers ("gv-b" < "gv-me").
    assert!(!d.add[0].1);
}

#[test]
fn parses_drained_signals_and_skips_bad_rows() {
    let body = json!({"type": "GroupVoiceSignals", "data": [
        {"fromPeerId": "gv-a", "toPeerId": "gv-me", "signal": {"type": "sdp", "sdp": {"type": "offer", "sdp": "v=0"}}},
        {"fromPeerId": "gv-a", "signal": {"type": "ice", "candidate": {"candidate": "candidate:1 1 udp 1 192.0.2.7 5000 typ host", "sdpMid": "0", "sdpMLineIndex": 0}, "fabric": {"v": 1}}},
        {"fromPeerId": "", "signal": {"type": "ice", "candidate": {"candidate": "x"}}},
        {"fromPeerId": "gv-a", "signal": {"type": "bye"}},
        "junk"
    ]});
    let rows = parse_signals(&body);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].from_peer_id, "gv-a");
    assert!(matches!(rows[0].signal, Signal::Sdp { .. }));
    assert!(matches!(rows[1].signal, Signal::Ice { .. }));
    assert!(parse_signals(&json!({"data": null})).is_empty());
}
