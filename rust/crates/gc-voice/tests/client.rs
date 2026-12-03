//! The voice API over `gc_screen::Remote`: same routes and bodies as
//! `functions/groupVoiceClient.js`, plus the error mapping and the fake.

use gc_model::ApiError;
use gc_screen::testing::FakeTransport;
use gc_voice::client::{RemoteVoiceApi, RequestKind, VoiceApi, VoiceError, VoiceRequest, BASE};
use gc_voice::settings::VoiceSettings;
use gc_voice::testing::FakeVoiceApi;
use gc_voice::{IceCandidate, Signal};
use serde_json::json;
use std::time::Duration;

fn ice() -> Signal {
    Signal::Ice {
        candidate: IceCandidate {
            candidate: "candidate:1 1 udp 1 192.0.2.9 5000 typ host".into(),
            sdp_mid: Some("0".into()),
            sdp_m_line_index: Some(0),
            username_fragment: None,
        },
    }
}

#[test]
fn routes_and_bodies_match_group_voice_client_js() {
    assert_eq!(BASE, "/services/star-citizen");
    let cases: Vec<(VoiceRequest, &str, &str, Option<serde_json::Value>)> = vec![
        (
            VoiceRequest::Fetch,
            "GET",
            "/services/star-citizen/voice",
            None,
        ),
        (
            VoiceRequest::Join {
                group_id: "g 1/x".into(),
                pubkey: None,
                handle: Some("TestPilot".into()),
            },
            "POST",
            "/services/star-citizen/groups/g%201%2Fx/voice/join",
            Some(json!({"handle": "TestPilot"})),
        ),
        (
            VoiceRequest::Leave { group_id: None },
            "POST",
            "/services/star-citizen/voice/leave",
            Some(json!({})),
        ),
        (
            VoiceRequest::Leave {
                group_id: Some("g1".into()),
            },
            "POST",
            "/services/star-citizen/groups/g1/voice/leave",
            Some(json!({})),
        ),
        (
            VoiceRequest::Signal {
                group_id: "g1".into(),
                to_peer_id: "gv-b".into(),
                signal: ice(),
            },
            "POST",
            "/services/star-citizen/groups/g1/voice/signal",
            Some(
                json!({"toPeerId": "gv-b", "signal": {"type": "ice", "candidate": {
                "candidate": "candidate:1 1 udp 1 192.0.2.9 5000 typ host", "sdpMid": "0", "sdpMLineIndex": 0}}}),
            ),
        ),
        (
            VoiceRequest::DrainSignals,
            "GET",
            "/services/star-citizen/voice/signals",
            None,
        ),
        (
            VoiceRequest::Speaking {
                group_id: "g1".into(),
                speaking: true,
            },
            "POST",
            "/services/star-citizen/groups/g1/voice/speaking",
            Some(json!({"speaking": true})),
        ),
        (
            VoiceRequest::SaveSettings(VoiceSettings::default()),
            "PUT",
            "/settings/voice",
            Some(json!({"value": VoiceSettings::default()})),
        ),
    ];
    for (req, method, path, body) in cases {
        assert_eq!(req.method().as_str(), method, "{req:?}");
        assert_eq!(req.path(), path, "{req:?}");
        assert_eq!(req.body(), body, "{req:?}");
    }
}

#[test]
fn join_sends_the_claimed_pubkey_when_given() {
    let req = VoiceRequest::Join {
        group_id: "g1".into(),
        pubkey: Some("02abc".into()),
        handle: None,
    };
    assert_eq!(req.body(), Some(json!({"pubkey": "02abc"})));
    assert_eq!(req.kind(), RequestKind::Join);
}

#[test]
fn remote_api_sends_over_the_transport_without_blocking() {
    let t = FakeTransport::new();
    t.on(
        "POST /services/star-citizen/groups/g1/voice/join",
        401,
        json!({"error": "Unlock your identity"}),
    );
    t.on(
        "GET /services/star-citizen/voice",
        200,
        json!({"type": "GroupVoice", "data": {"joined": false}}),
    );
    let mut api = RemoteVoiceApi::new(t.remote());
    let mut call = api.start(&VoiceRequest::Join {
        group_id: "g1".into(),
        pubkey: None,
        handle: None,
    });
    let err = call.wait(Duration::from_secs(5)).unwrap().unwrap_err();
    assert_eq!(VoiceError::from_api(&err), VoiceError::IdentityLocked);
    let mut call = api.start(&VoiceRequest::Fetch);
    let ok = call.wait(Duration::from_secs(5)).unwrap().unwrap();
    assert_eq!(ok["data"]["joined"], false);
    let log = t.requests();
    assert_eq!(log[0].0, "POST");
    assert_eq!(log[0].2, Some(json!({})));
    assert_eq!(log[1].1, "/services/star-citizen/voice");
}

#[test]
fn offline_remote_is_sidecar_down() {
    let mut api = RemoteVoiceApi::new(gc_screen::Remote::offline());
    let r = api.start(&VoiceRequest::Fetch).take().unwrap().unwrap_err();
    assert!(matches!(
        VoiceError::from_api(&r),
        VoiceError::SidecarDown(_)
    ));
}

#[test]
fn errors_map_to_what_the_operator_must_do() {
    let e = |s: u16, m: &str| VoiceError::from_api(&ApiError::new(s, m));
    assert_eq!(e(401, "Unlock your identity"), VoiceError::IdentityLocked);
    assert_eq!(e(403, "forbidden: members only"), VoiceError::NotMember);
    assert_eq!(e(409, "voice room is full"), VoiceError::RoomFull);
    assert_eq!(
        e(409, "join this room first"),
        VoiceError::Conflict("join this room first".into())
    );
    assert_eq!(e(404, "Group not found"), VoiceError::GroupNotFound);
    assert!(matches!(
        e(503, "sidecar not running"),
        VoiceError::SidecarDown(_)
    ));
    assert_eq!(
        e(502, "Hub signaling failed"),
        VoiceError::Other {
            status: 502,
            message: "Hub signaling failed".into()
        }
    );
    assert!(VoiceError::IdentityLocked.to_string().contains("Unlock"));
    assert!(VoiceError::RoomFull.to_string().contains("full"));
}

#[test]
fn fake_api_scripts_answers_and_records_requests() {
    let fake = FakeVoiceApi::new();
    fake.push(RequestKind::Fetch, Ok(json!({"data": {"joined": true}})));
    let mut api: Box<dyn VoiceApi> = Box::new(fake.clone());
    let first = api.start(&VoiceRequest::Fetch).take().unwrap().unwrap();
    assert_eq!(first["data"]["joined"], true);
    // Queue used up: the default for Fetch is "not joined".
    let next = api.start(&VoiceRequest::Fetch).take().unwrap().unwrap();
    assert_eq!(next["data"]["joined"], false);
    assert_eq!(fake.count(RequestKind::Fetch), 2);
    // Held calls answer only when released.
    fake.hold(true);
    let mut held = api.start(&VoiceRequest::DrainSignals);
    assert!(held.take().is_none());
    fake.release();
    assert!(held.take().unwrap().is_ok());
}
