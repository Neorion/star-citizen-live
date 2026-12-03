//! Server-reflexive candidates from a STUN server: a fake one on loopback,
//! never a public server.

mod common;

use common::*;
use gc_voice::{Mesh, Signal, STUN_URL};
use gc_voice_rtc::{stun, MeshConfig, RtcMesh};
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Answers every Binding request with `mapped`; counts requests.
fn fake_stun(mapped: SocketAddr) -> (SocketAddr, Arc<AtomicUsize>) {
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let addr = sock.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    sock.set_read_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    std::thread::spawn(move || {
        let mut buf = [0u8; 1500];
        while let Ok((n, from)) = sock.recv_from(&mut buf) {
            if let Some(txid) = stun::request_txid(&buf[..n]) {
                h.fetch_add(1, Ordering::SeqCst);
                let _ = sock.send_to(&stun::binding_success(&txid, mapped), from);
            }
        }
    });
    (addr, hits)
}

#[test]
fn default_config_uses_the_electron_stun_server() {
    let c = MeshConfig::default();
    assert_eq!(c.ice_servers, vec![STUN_URL.to_string()]);
    assert_eq!(c.bind_ip, None);
    assert!(MeshConfig::loopback().ice_servers.is_empty());
}

#[test]
fn stun_server_yields_a_trickled_srflx_candidate() {
    let mapped: SocketAddr = "203.0.113.7:40000".parse().unwrap();
    let (server, hits) = fake_stun(mapped);
    let mut m = RtcMesh::new(MeshConfig {
        ice_servers: vec![format!("stun:{server}")],
        ..MeshConfig::loopback()
    });
    m.add_peer(peer('b', 20), true);
    let mut ice = Vec::new();
    let found = wait_for(5, || {
        for (_, s) in m.take_outgoing() {
            if let Signal::Ice { candidate } = wire(&s) {
                ice.push(candidate);
            }
        }
        ice.iter().any(|c| c.candidate.contains("typ srflx"))
    });
    assert!(found, "no srflx candidate in {ice:?}");
    let c = ice
        .iter()
        .find(|c| c.candidate.contains("typ srflx"))
        .unwrap();
    assert!(
        c.candidate.contains(" 203.0.113.7 40000 typ srflx raddr "),
        "{c:?}"
    );
    assert!(c.sdp_mid.is_some() && c.username_fragment.is_some());
    assert!(hits.load(Ordering::SeqCst) >= 1);

    // A peer added later gets it at once, after its own description.
    m.add_peer(peer('c', 30), true);
    let out = m.take_outgoing();
    assert!(matches!(out[0].1, Signal::Sdp { .. }));
    assert!(out.iter().any(|(_, s)| matches!(
        s,
        Signal::Ice { candidate } if candidate.candidate.contains("typ srflx")
    )));
    m.close();
}

#[test]
fn answering_side_holds_srflx_until_its_answer() {
    let mapped: SocketAddr = "203.0.113.8:40001".parse().unwrap();
    let (server, hits) = fake_stun(mapped);
    let mut m = RtcMesh::new(MeshConfig {
        ice_servers: vec![format!("stun:{server}")],
        ..MeshConfig::loopback()
    });
    m.add_peer(peer('a', 5), false);
    assert!(wait_for(5, || hits.load(Ordering::SeqCst) >= 1));
    std::thread::sleep(Duration::from_millis(100));
    assert!(m.take_outgoing().is_empty(), "candidate before any answer");
    m.close();
}
