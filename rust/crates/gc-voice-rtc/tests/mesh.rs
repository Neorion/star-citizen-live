//! Two and three meshes in one process over loopback, every signal
//! round-tripped through the sidecar JSON. Offline: no STUN servers.

mod common;

use common::*;
use gc_voice::{IceCandidate, Mesh, OpusPacket, PeerLink, RemotePacket, Signal};
use std::time::Duration;

fn packet(tag: u8, i: u16) -> OpusPacket {
    // Opus TOC byte for a 20 ms CELT fullband mono frame, then a marker.
    let [hi, lo] = i.to_be_bytes();
    OpusPacket {
        data: vec![0xfc, tag, hi, lo, 0x55, 0xaa],
    }
}

/// Send `count` packets from `from` (every 20 ms) while pumping, then return
/// what `to` received from `from`.
fn talk(nodes: &mut [Node], from: usize, tag: u8, count: u16) {
    for i in 0..count {
        nodes[from].mesh.send_audio(&packet(tag, i));
        pump(nodes);
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn collect(node: &mut Node, from_id: &str, want: usize, got: &mut Vec<RemotePacket>) -> bool {
    wait_for(5, || {
        got.extend(
            node.mesh
                .take_received()
                .into_iter()
                .filter(|p| p.from_peer_id == from_id),
        );
        got.len() >= want
    })
}

fn assert_in_order(got: &[RemotePacket], tag: u8) {
    assert!(!got.is_empty());
    for w in got.windows(2) {
        assert_eq!(
            w[1].seq,
            w[0].seq.wrapping_add(1),
            "sequence numbers not consecutive"
        );
    }
    let idx: Vec<u16> = got
        .iter()
        .map(|p| {
            assert_eq!(p.packet.data[0], 0xfc);
            assert_eq!(p.packet.data[1], tag);
            u16::from_be_bytes([p.packet.data[2], p.packet.data[3]])
        })
        .collect();
    for w in idx.windows(2) {
        assert_eq!(w[1], w[0] + 1, "payloads out of order: {idx:?}");
    }
}

#[test]
fn two_meshes_connect_and_audio_flows_both_ways_in_order() {
    let mut nodes = vec![Node::new('a', 10), Node::new('b', 20)];
    join_all(&mut nodes);
    assert!(
        pump_until(&mut nodes, 10, all_connected),
        "not connected: {:?} / {:?}",
        nodes[0].mesh.peers(),
        nodes[1].mesh.peers()
    );

    let (a_id, b_id) = (nodes[0].id().to_string(), nodes[1].id().to_string());
    talk(&mut nodes, 0, 0xa0, 20);
    let mut at_b = Vec::new();
    assert!(
        collect(&mut nodes[1], &a_id, 20, &mut at_b),
        "b got {}",
        at_b.len()
    );
    assert_in_order(&at_b, 0xa0);
    assert_eq!(
        u16::from_be_bytes([at_b[0].packet.data[2], at_b[0].packet.data[3]]),
        0,
        "first packet after connect was lost"
    );

    talk(&mut nodes, 1, 0xb0, 20);
    let mut at_a = Vec::new();
    assert!(
        collect(&mut nodes[0], &b_id, 20, &mut at_a),
        "a got {}",
        at_a.len()
    );
    assert_in_order(&at_a, 0xb0);

    for n in nodes.iter_mut() {
        n.mesh.close();
    }
}

#[test]
fn rtp_timestamps_advance_960_per_packet() {
    let mut nodes = vec![Node::new('a', 10), Node::new('b', 20)];
    join_all(&mut nodes);
    assert!(pump_until(&mut nodes, 10, all_connected));
    talk(&mut nodes, 0, 0xa0, 10);
    let mut got = Vec::new();
    assert!(wait_for(5, || {
        got.extend(nodes[1].mesh.take_received_timed());
        got.len() >= 10
    }));
    for w in got.windows(2) {
        assert_eq!(w[1].1.wrapping_sub(w[0].1), 960, "{:?}", got);
    }
    for n in nodes.iter_mut() {
        n.mesh.close();
    }
}

#[test]
fn three_peer_mesh_everyone_hears_everyone() {
    let mut nodes = vec![Node::new('a', 10), Node::new('b', 20), Node::new('c', 30)];
    join_all(&mut nodes);
    assert!(
        pump_until(&mut nodes, 10, all_connected),
        "not all connected"
    );
    for (i, tag) in [(0usize, 0xa0u8), (1, 0xb0), (2, 0xc0)] {
        talk(&mut nodes, i, tag, 10);
        let from = nodes[i].id().to_string();
        for (j, node) in nodes.iter_mut().enumerate() {
            if j == i {
                continue;
            }
            let mut got = Vec::new();
            assert!(collect(node, &from, 10, &mut got), "{j} from {i}");
            assert_in_order(&got, tag);
        }
    }
    for n in nodes.iter_mut() {
        n.mesh.close();
    }
}

#[test]
fn signal_from_unknown_peer_creates_answering_link() {
    // b never calls add_peer: a's offer alone creates the link on b.
    let mut nodes = vec![Node::new('a', 10), Node::new('b', 20)];
    let b_info = nodes[1].info.clone();
    nodes[0].mesh.add_peer(b_info, true);
    assert!(pump_until(&mut nodes, 10, all_connected));
    for n in nodes.iter_mut() {
        n.mesh.close();
    }
}

fn strip_candidates(s: Signal) -> Signal {
    let Signal::Sdp { mut sdp } = s else {
        return s;
    };
    sdp.sdp = sdp
        .sdp
        .split_inclusive("\r\n")
        .filter(|l| !l.starts_with("a=candidate:"))
        .collect();
    assert!(!sdp.sdp.contains("candidate:"));
    Signal::Sdp { sdp }
}

#[test]
fn remote_candidates_before_the_description_are_queued() {
    let mut nodes = vec![Node::new('a', 10), Node::new('b', 20)];
    let b_info = nodes[1].info.clone();
    let a_id = nodes[0].id().to_string();
    let b_id = nodes[1].id().to_string();
    nodes[0].mesh.add_peer(b_info, true);
    let out = nodes[0].mesh.take_outgoing();
    let (sdps, ices): (Vec<_>, Vec<_>) = out
        .into_iter()
        .partition(|(_, s)| matches!(s, Signal::Sdp { .. }));
    assert!(!ices.is_empty());
    // Candidates first, to a mesh that has never heard of `a`.
    for (_, s) in ices {
        nodes[1].mesh.handle_signal(&a_id, wire(&s));
    }
    // Like a browser's trickle offer, the description itself carries no
    // candidates: the early ones are the only way to reach `a`.
    for (_, s) in sdps {
        nodes[1]
            .mesh
            .handle_signal(&a_id, wire(&strip_candidates(s)));
    }
    // From here on only b's answer reaches a, none of b's candidates: the
    // link can only come up if b kept a's early candidates (b checks a's
    // address; a learns b's address from those checks).
    let ok = wait_for(10, || {
        for (to, s) in nodes[1].mesh.take_outgoing() {
            if to == a_id && matches!(s, Signal::Sdp { .. }) {
                nodes[0]
                    .mesh
                    .handle_signal(&b_id, wire(&strip_candidates(s)));
            }
        }
        all_connected(&nodes)
    });
    assert!(
        ok,
        "{:?} / {:?}",
        nodes[0].mesh.peers(),
        nodes[1].mesh.peers()
    );
    for n in nodes.iter_mut() {
        n.mesh.close();
    }
}

#[test]
fn idle_mesh_runs_no_thread() {
    let mut m = mesh();
    assert!(!m.is_running(), "thread before any peer");
    m.add_peer(peer('b', 20), true);
    assert!(m.is_running(), "no thread with a peer");
    m.remove_peer(&peer('b', 20).webrtc_peer_id);
    assert!(m.peers().is_empty());
    assert!(wait_for(2, || !m.is_running()), "thread kept running");
    // A new peer starts it again.
    m.add_peer(peer('c', 20), false);
    assert!(m.is_running());
    m.close();
    assert!(m.peers().is_empty());
    assert!(
        wait_for(2, || !m.is_running()),
        "thread kept running after close"
    );
}

#[test]
fn remove_peer_tears_down_one_link_only() {
    let mut nodes = vec![Node::new('a', 10), Node::new('b', 20), Node::new('c', 30)];
    join_all(&mut nodes);
    assert!(pump_until(&mut nodes, 10, all_connected));
    let b_id = nodes[1].id().to_string();
    let c_id = nodes[2].id().to_string();
    nodes[0].mesh.remove_peer(&b_id);
    let peers = nodes[0].mesh.peers();
    assert_eq!(peers.len(), 1);
    assert_eq!(peers[0].webrtc_peer_id, c_id);
    assert_eq!(peers[0].link, PeerLink::Connected);
    // a still reaches c, and nothing goes to b.
    let _ = nodes[1].mesh.take_received();
    talk(&mut nodes, 0, 0xa0, 5);
    let a_id = nodes[0].id().to_string();
    let mut got = Vec::new();
    assert!(collect(&mut nodes[2], &a_id, 5, &mut got));
    std::thread::sleep(Duration::from_millis(100));
    assert!(nodes[1]
        .mesh
        .take_received()
        .iter()
        .all(|p| p.from_peer_id != a_id));
    for n in nodes.iter_mut() {
        n.mesh.close();
        assert!(n.mesh.peers().is_empty());
    }
    for n in &nodes {
        assert!(wait_for(2, || !n.mesh.is_running()));
    }
}

#[test]
fn closed_mesh_ignores_new_work() {
    let mut m = mesh();
    m.close();
    m.add_peer(peer('b', 20), true);
    m.handle_signal(
        &peer('c', 1).webrtc_peer_id,
        Signal::Ice {
            candidate: IceCandidate {
                candidate: "candidate:1 1 udp 2122260223 192.0.2.10 54321 typ host".into(),
                sdp_mid: Some("0".into()),
                sdp_m_line_index: Some(0),
                username_fragment: None,
            },
        },
    );
    assert!(m.peers().is_empty());
    assert!(m.take_outgoing().is_empty());
    assert!(!m.is_running());
}

#[test]
fn unparsable_offer_fails_the_link_without_spinning() {
    let mut m = mesh();
    m.handle_signal(
        &peer('z', 1).webrtc_peer_id,
        Signal::Sdp {
            sdp: gc_voice::SessionDescription {
                kind: "offer".into(),
                sdp: "not an sdp".into(),
            },
        },
    );
    assert_eq!(m.peers()[0].link, PeerLink::Failed);
    assert!(m.is_running());
    std::thread::sleep(Duration::from_millis(100));
    let before = m.wakeups();
    std::thread::sleep(Duration::from_millis(500));
    let woke = m.wakeups() - before;
    // MAX_WAIT is 50 ms: about 10 wakes in 500 ms, never hundreds.
    assert!(woke <= 15, "thread woke {woke} times in 500 ms");
    m.close();
}

/// Slow (str0m gives up on a silent remote after about 22 s): run with
/// `cargo test -p gc-voice-rtc -- --ignored`.
#[test]
#[ignore]
fn vanished_peer_is_marked_failed_and_the_thread_stays_calm() {
    let mut nodes = vec![Node::new('a', 10), Node::new('b', 20)];
    join_all(&mut nodes);
    assert!(pump_until(&mut nodes, 10, all_connected));
    let t = std::time::Instant::now();
    nodes[1].mesh.close(); // b's socket goes away; a hears nothing more.
    let a = &nodes[0];
    let b = &nodes[1];
    assert!(
        wait_for(30, || a.link_to(b) == Some(PeerLink::Failed)),
        "{:?}",
        a.mesh.peers()
    );
    assert!(t.elapsed() < Duration::from_secs(30));
    std::thread::sleep(Duration::from_millis(100));
    let before = a.mesh.wakeups();
    std::thread::sleep(Duration::from_millis(500));
    let woke = a.mesh.wakeups() - before;
    assert!(woke <= 15, "thread woke {woke} times in 500 ms");
    nodes[0].mesh.close();
}
