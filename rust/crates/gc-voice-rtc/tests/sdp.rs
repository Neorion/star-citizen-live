//! Offer/answer shape: what Chrome needs from our offer, and our answer to a
//! Chrome-format audio offer. Offline, loopback only.

mod common;

use common::*;
use gc_voice::{IceCandidate, Mesh, PeerLink, SessionDescription, Signal};

fn sdp_of(out: &[(String, Signal)], kind: &str) -> Option<String> {
    out.iter().find_map(|(_, s)| match s {
        Signal::Sdp { sdp } if sdp.kind == kind => Some(sdp.sdp.clone()),
        _ => None,
    })
}

fn ice_of(out: &[(String, Signal)]) -> Vec<IceCandidate> {
    out.iter()
        .filter_map(|(_, s)| match s {
            Signal::Ice { candidate } => Some(candidate.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn offer_contains_what_chrome_needs() {
    let mut m = mesh();
    let b = peer('b', 20);
    m.add_peer(b.clone(), true);
    let out = m.take_outgoing();
    assert!(out.iter().all(|(to, _)| to == &b.webrtc_peer_id));
    let offer = sdp_of(&out, "offer").expect("an offer");
    for need in [
        "m=audio ",
        "UDP/TLS/RTP/SAVPF",
        "a=rtpmap:111 opus/48000/2",
        "a=fmtp:111 minptime=10;useinbandfec=1",
        "a=setup:actpass",
        "a=fingerprint:sha-256 ",
        "a=ice-ufrag:",
        "a=ice-pwd:",
        "a=mid:",
        "a=sendrecv",
        "a=rtcp-mux",
        "a=group:BUNDLE ",
        // Electron's ontrack plays only tracks that come with a stream.
        "a=msid:",
    ] {
        assert!(offer.contains(need), "offer lacks {need:?}:\n{offer}");
    }
    assert!(!offer.contains("m=video"), "{offer}");
    assert!(!offer.contains("m=application"), "{offer}");
    assert_eq!(offer.matches("m=").count(), 1, "{offer}");
}

#[test]
fn trickles_host_candidate_with_mid_and_ufrag() {
    let mut m = mesh();
    m.add_peer(peer('b', 20), true);
    let out = m.take_outgoing();
    let offer = sdp_of(&out, "offer").expect("an offer");
    let mid = offer
        .lines()
        .find_map(|l| l.strip_prefix("a=mid:"))
        .expect("mid")
        .to_string();
    let ufrag = offer
        .lines()
        .find_map(|l| l.strip_prefix("a=ice-ufrag:"))
        .expect("ufrag")
        .to_string();
    let ice = ice_of(&out);
    assert!(!ice.is_empty(), "no trickled candidate");
    let c = &ice[0];
    assert!(c.candidate.starts_with("candidate:"), "{c:?}");
    assert!(c.candidate.contains(" udp "), "{c:?}");
    assert!(c.candidate.contains("127.0.0.1"), "{c:?}");
    assert!(c.candidate.contains("typ host"), "{c:?}");
    assert_eq!(c.sdp_mid.as_deref(), Some(mid.as_str()));
    assert_eq!(c.sdp_m_line_index, Some(0));
    assert_eq!(c.username_fragment.as_deref(), Some(ufrag.as_str()));
    // The offer goes out before its candidates (the browser needs the
    // description first).
    assert!(matches!(out[0].1, Signal::Sdp { .. }));
}

#[test]
fn answering_side_waits_for_the_offer() {
    let mut m = mesh();
    m.add_peer(peer('b', 5), false);
    let out = m.take_outgoing();
    assert!(out.is_empty(), "answerer sent {out:?}");
    assert_eq!(m.peers().len(), 1);
    assert_eq!(m.peers()[0].link, PeerLink::Connecting);
}

/// An audio-only offer in Chrome's current unified-plan format (written by
/// hand; documentation-range addresses; made-up ids and fingerprint).
pub const CHROME_OFFER: &[&str] = &[
    "v=0",
    "o=- 4611731400430051336 2 IN IP4 127.0.0.1",
    "s=-",
    "t=0 0",
    "a=group:BUNDLE 0",
    "a=extmap-allow-mixed",
    "a=msid-semantic: WMS 6a1f0e9c-2b7d-4d6e-9f43-1c0d6f2b8a11",
    "m=audio 9 UDP/TLS/RTP/SAVPF 111 63 9 0 8 13 110 126",
    "c=IN IP4 0.0.0.0",
    "a=rtcp:9 IN IP4 0.0.0.0",
    "a=ice-ufrag:Xq3v",
    "a=ice-pwd:4bV1o7dTfQkM2e9cWZr8pYhN",
    "a=ice-options:trickle",
    "a=fingerprint:sha-256 3A:91:0C:5E:7B:22:D4:18:6F:A0:E3:47:9B:C2:15:8D:F1:6E:04:B9:27:5A:CC:83:D0:1F:6B:94:E7:3C:A8:52",
    "a=setup:actpass",
    "a=mid:0",
    "a=extmap:1 urn:ietf:params:rtp-hdrext:ssrc-audio-level",
    "a=extmap:2 http://www.webrtc.org/experiments/rtp-hdrext/abs-send-time",
    "a=extmap:3 http://www.ietf.org/id/draft-holmer-rmcat-transport-wide-cc-extensions-01",
    "a=extmap:4 urn:ietf:params:rtp-hdrext:sdes:mid",
    "a=sendrecv",
    "a=msid:6a1f0e9c-2b7d-4d6e-9f43-1c0d6f2b8a11 3c2b7a6d-0e1f-4a5b-8c9d-7e6f5a4b3c2d",
    "a=rtcp-mux",
    "a=rtcp-rsize",
    "a=rtpmap:111 opus/48000/2",
    "a=rtcp-fb:111 transport-cc",
    "a=fmtp:111 minptime=10;useinbandfec=1",
    "a=rtpmap:63 red/48000/2",
    "a=fmtp:63 111/111",
    "a=rtpmap:9 G722/8000",
    "a=rtpmap:0 PCMU/8000",
    "a=rtpmap:8 PCMA/8000",
    "a=rtpmap:13 CN/8000",
    "a=rtpmap:110 telephone-event/48000",
    "a=rtpmap:126 telephone-event/8000",
    "a=ssrc:1234567890 cname:Zx9yQw3e4r5t6y7u",
    "a=ssrc:1234567890 msid:6a1f0e9c-2b7d-4d6e-9f43-1c0d6f2b8a11 3c2b7a6d-0e1f-4a5b-8c9d-7e6f5a4b3c2d",
];

fn chrome_offer() -> String {
    let mut s = CHROME_OFFER.join("\r\n");
    s.push_str("\r\n");
    s
}

#[test]
fn chrome_offer_is_answered_with_opus_and_dtls() {
    let mut m = mesh();
    let chrome = peer('c', 1);
    // The signal JSON exactly as the renderer sends it, Hub field included.
    let json = serde_json::json!({
        "type": "sdp",
        "sdp": { "type": "offer", "sdp": chrome_offer() },
        "fabric": { "v": 1 }
    });
    let signal: Signal = serde_json::from_value(json).unwrap();
    m.handle_signal(&chrome.webrtc_peer_id, signal);

    let out = m.take_outgoing();
    assert!(out.iter().all(|(to, _)| to == &chrome.webrtc_peer_id));
    let answer = sdp_of(&out, "answer").expect("an answer");
    for need in [
        "m=audio ",
        "UDP/TLS/RTP/SAVPF 111",
        "a=rtpmap:111 opus/48000/2",
        "a=fmtp:111 minptime=10;useinbandfec=1",
        "a=fingerprint:sha-256 ",
        "a=ice-ufrag:",
        "a=ice-pwd:",
        "a=mid:0",
        "a=sendrecv",
        "a=rtcp-mux",
        "a=group:BUNDLE 0",
        "a=msid:",
    ] {
        assert!(answer.contains(need), "answer lacks {need:?}:\n{answer}");
    }
    assert!(
        answer.contains("a=setup:active") || answer.contains("a=setup:passive"),
        "{answer}"
    );
    assert!(!answer.contains("a=setup:actpass"), "{answer}");
    let ice = ice_of(&out);
    assert!(!ice.is_empty());
    assert_eq!(ice[0].sdp_mid.as_deref(), Some("0"));
    assert_eq!(m.peers().len(), 1);
    assert_eq!(m.peers()[0].webrtc_peer_id, chrome.webrtc_peer_id);
    assert_eq!(m.peers()[0].link, PeerLink::Connecting);

    // Chrome's trickled candidates in its toJSON shape, including kinds we
    // cannot use (mDNS name, TCP) and the empty end-of-candidates marker.
    for c in [
        r#"{"candidate":"candidate:1840965416 1 udp 2122260223 192.0.2.10 54321 typ host generation 0 ufrag Xq3v network-id 1 network-cost 10","sdpMid":"0","sdpMLineIndex":0,"usernameFragment":"Xq3v"}"#,
        r#"{"candidate":"candidate:842163049 1 udp 1686052607 203.0.113.20 61000 typ srflx raddr 192.0.2.10 rport 54321 generation 0 ufrag Xq3v network-id 1 network-cost 10","sdpMid":"0","sdpMLineIndex":0,"usernameFragment":"Xq3v"}"#,
        r#"{"candidate":"candidate:2203472340 1 udp 2122260223 0c1d2e3f-4a5b-4c6d-8e7f-9a0b1c2d3e4f.local 54322 typ host generation 0 ufrag Xq3v network-id 2","sdpMid":"0","sdpMLineIndex":0,"usernameFragment":"Xq3v"}"#,
        r#"{"candidate":"candidate:1306373048 1 tcp 1518280447 192.0.2.10 9 typ host tcptype active generation 0 ufrag Xq3v network-id 1 network-cost 10","sdpMid":"0","sdpMLineIndex":0,"usernameFragment":"Xq3v"}"#,
        r#"{"candidate":"","sdpMid":"0","sdpMLineIndex":0,"usernameFragment":"Xq3v"}"#,
    ] {
        let candidate: IceCandidate = serde_json::from_str(c).unwrap();
        m.handle_signal(&chrome.webrtc_peer_id, Signal::Ice { candidate });
    }
    assert_eq!(m.peers()[0].link, PeerLink::Connecting);
    m.close();
}

#[test]
fn answer_for_unknown_peer_is_ignored() {
    let mut m = mesh();
    m.handle_signal(
        "gv-nobody",
        Signal::Sdp {
            sdp: SessionDescription {
                kind: "answer".into(),
                sdp: chrome_offer(),
            },
        },
    );
    // An answer cannot start a link: nothing was offered, so nothing is sent.
    assert!(m.take_outgoing().is_empty());
    m.close();
}
