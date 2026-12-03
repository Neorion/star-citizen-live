//! The group-voice WebRTC (Web Real-Time Communication) mesh: one peer
//! connection per remote room member, Opus audio over ICE (Interactive
//! Connectivity Establishment) and DTLS-SRTP (Datagram Transport Layer
//! Security keyed Secure Real-time Transport Protocol), signals shaped like
//! the browser's `toJSON()` so Electron/Chrome peers in the same room
//! interoperate. Behaviour follows `VoiceMesh` in
//! `functions/groupVoiceRtc.js`.
//!
//! Built on [str0m] (Sans-IO WebRTC, pure-Rust crypto). All peers share one
//! UDP socket; one thread drives them and exists only while the mesh has a
//! peer. Every [`Mesh`] call takes a short lock and returns: offers,
//! answers and candidates are produced inline, network I/O and timers run on
//! the thread.

pub mod stun;

// Only here to switch on aws-lc's prebuilt NASM objects (see Cargo.toml).
#[cfg(windows)]
use aws_lc_rs as _;

use gc_voice::{
    IceCandidate, Mesh, OpusPacket, PeerInfo, PeerLink, PeerState, RemotePacket,
    SessionDescription, Signal, FRAME_SAMPLES, STUN_URL,
};
use std::collections::BTreeMap;
use std::hash::{BuildHasher, Hasher};
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::config::CryptoProvider;
use str0m::format::Codec;
use str0m::media::{Direction, Frequency, MediaKind, MediaTime, Mid, Pt};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc, RtcConfig};

/// Longest the mesh thread sleeps between looks at its peers (it also wakes
/// for every datagram and every str0m timer). Only while a peer exists.
const MAX_WAIT: Duration = Duration::from_millis(50);
/// Timer for a failed link (the session removes it; nothing to drive).
const IDLE_TIMER: Duration = Duration::from_secs(3600);
const STUN_RETRY: Duration = Duration::from_millis(500);
const STUN_TRIES: u32 = 4;
/// Received packets kept for a caller that stops taking them (about 10 s of
/// audio from 8 peers); the oldest go first.
pub const MAX_RECEIVED: usize = 4096;
/// Documentation-range address used only to ask the OS which local address
/// routes outward (UDP `connect` sends nothing).
const ROUTE_PROBE: (Ipv4Addr, u16) = (Ipv4Addr::new(192, 0, 2, 1), 9);

/// How the mesh reaches peers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeshConfig {
    /// STUN (Session Traversal Utilities for NAT) servers as `stun:host:port`
    /// URLs, used to learn our public (server-reflexive) address. Default:
    /// [`STUN_URL`], like the Electron renderer. `turn:` URLs are ignored.
    pub ice_servers: Vec<String>,
    /// Local address to bind and advertise as the host candidate. `None`
    /// binds all interfaces and advertises the address of the default route.
    pub bind_ip: Option<IpAddr>,
}

impl Default for MeshConfig {
    fn default() -> Self {
        Self {
            ice_servers: vec![STUN_URL.to_string()],
            bind_ip: None,
        }
    }
}

impl MeshConfig {
    /// Loopback only, no STUN servers (tests, same-machine peers).
    pub fn loopback() -> Self {
        Self {
            ice_servers: Vec::new(),
            bind_ip: Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        }
    }
}

/// The [`Mesh`] implementation.
pub struct RtcMesh {
    shared: Arc<Mutex<State>>,
}

struct State {
    config: MeshConfig,
    crypto: Arc<CryptoProvider>,
    closed: bool,
    peers: BTreeMap<String, Peer>,
    outgoing: Vec<(String, Signal)>,
    received: Vec<(RemotePacket, u64)>,
    net: Option<Net>,
    next_gen: u64,
    rtp_time: u64,
    wakeups: u64,
}

/// The shared socket; present exactly while the mesh thread runs.
struct Net {
    socket: UdpSocket,
    host: SocketAddr,
    srflx: Option<SocketAddr>,
    gen: u64,
}

struct Peer {
    rtc: Rtc,
    link: PeerLink,
    timeout: Instant,
    pending_offer: Option<SdpPendingOffer>,
    remote_set: bool,
    queued_remote: Vec<Candidate>,
    /// Our offer/answer has gone out; candidates may follow it.
    local_sent: bool,
    queued_local: Vec<String>,
    local_mid: String,
    local_ufrag: String,
    mid: Option<Mid>,
    opus_pt: Option<Pt>,
}

type Received = Vec<(RemotePacket, u64)>;

impl RtcMesh {
    pub fn new(config: MeshConfig) -> Self {
        let crypto = Arc::new(str0m::crypto::from_feature_flags());
        let rtp_time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::from(d.subsec_nanos()))
            & 0x7fff_ffff;
        Self {
            shared: Arc::new(Mutex::new(State {
                config,
                crypto,
                closed: false,
                peers: BTreeMap::new(),
                outgoing: Vec::new(),
                received: Vec::new(),
                net: None,
                next_gen: 0,
                rtp_time,
                wakeups: 0,
            })),
        }
    }

    /// True while the mesh thread (and its socket) exists: from the first
    /// peer until shortly after the last one goes or [`Mesh::close`].
    pub fn is_running(&self) -> bool {
        lock(&self.shared).net.is_some()
    }

    /// Times the mesh thread has woken (tests check it does not spin).
    #[doc(hidden)]
    pub fn wakeups(&self) -> u64 {
        lock(&self.shared).wakeups
    }

    /// Like [`Mesh::take_received`], with each packet's RTP timestamp
    /// (48 kHz units, extended to 64 bits).
    pub fn take_received_timed(&mut self) -> Vec<(RemotePacket, u64)> {
        std::mem::take(&mut lock(&self.shared).received)
    }
}

impl Drop for RtcMesh {
    fn drop(&mut self) {
        self.close();
    }
}

fn lock(m: &Mutex<State>) -> MutexGuard<'_, State> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Mesh for RtcMesh {
    fn add_peer(&mut self, peer: PeerInfo, we_offer: bool) {
        let id = peer.webrtc_peer_id;
        let mut st = lock(&self.shared);
        if st.closed || id.is_empty() || st.peers.contains_key(&id) {
            return;
        }
        st.create_peer(&id, &self.shared);
        if we_offer {
            st.make_offer(&id);
        }
    }

    fn remove_peer(&mut self, webrtc_peer_id: &str) {
        let mut st = lock(&self.shared);
        if let Some(mut p) = st.peers.remove(webrtc_peer_id) {
            p.rtc.disconnect();
        }
    }

    fn handle_signal(&mut self, from_peer_id: &str, signal: Signal) {
        let mut st = lock(&self.shared);
        if st.closed || from_peer_id.is_empty() {
            return;
        }
        if !st.peers.contains_key(from_peer_id) {
            st.create_peer(from_peer_id, &self.shared);
        }
        match signal {
            Signal::Sdp { sdp } => match sdp.kind.as_str() {
                "offer" => st.accept_offer(from_peer_id, &sdp.sdp),
                "answer" => st.accept_answer(from_peer_id, &sdp.sdp),
                _ => {}
            },
            Signal::Ice { candidate } => st.remote_candidate(from_peer_id, &candidate),
        }
    }

    fn take_outgoing(&mut self) -> Vec<(String, Signal)> {
        std::mem::take(&mut lock(&self.shared).outgoing)
    }

    fn send_audio(&mut self, packet: &OpusPacket) {
        let mut st = lock(&self.shared);
        let time = MediaTime::new(st.rtp_time, Frequency::FORTY_EIGHT_KHZ);
        st.rtp_time = st.rtp_time.wrapping_add(FRAME_SAMPLES as u64);
        let data: Arc<[u8]> = packet.data.as_slice().into();
        let now = Instant::now();
        let State {
            peers,
            net,
            received,
            ..
        } = &mut *st;
        let socket = net.as_ref().map(|n| &n.socket);
        for (id, p) in peers.iter_mut() {
            if p.link != PeerLink::Connected {
                continue;
            }
            let Some(mid) = p.mid else { continue };
            if p.opus_pt.is_none() {
                p.opus_pt = p.rtc.writer(mid).and_then(|w| {
                    w.payload_params()
                        .find(|pp| pp.spec().codec == Codec::Opus)
                        .map(|pp| pp.pt())
                });
            }
            let (Some(pt), Some(w)) = (p.opus_pt, p.rtc.writer(mid)) else {
                continue;
            };
            let _ = w.write(pt, now, time, data.clone());
            drain(id, p, socket, received);
        }
    }

    fn take_received(&mut self) -> Vec<RemotePacket> {
        self.take_received_timed()
            .into_iter()
            .map(|(p, _)| p)
            .collect()
    }

    fn peers(&self) -> Vec<PeerState> {
        lock(&self.shared)
            .peers
            .iter()
            .map(|(id, p)| PeerState {
                webrtc_peer_id: id.clone(),
                link: p.link,
            })
            .collect()
    }

    fn close(&mut self) {
        let mut st = lock(&self.shared);
        st.closed = true;
        for p in st.peers.values_mut() {
            p.rtc.disconnect();
        }
        st.peers.clear();
        st.outgoing.clear();
    }
}

impl State {
    /// A new link in the answering role (an offer may follow).
    fn create_peer(&mut self, id: &str, shared: &Arc<Mutex<State>>) {
        let net_ok = self.ensure_net(shared);
        let rtc = RtcConfig::new()
            .clear_codecs()
            .enable_opus(true, false)
            .set_crypto_provider(self.crypto.clone())
            .build(Instant::now());
        let mut p = Peer {
            rtc,
            link: if net_ok {
                PeerLink::Connecting
            } else {
                PeerLink::Failed
            },
            timeout: Instant::now(),
            pending_offer: None,
            remote_set: false,
            queued_remote: Vec::new(),
            local_sent: false,
            queued_local: Vec::new(),
            local_mid: String::new(),
            local_ufrag: String::new(),
            mid: None,
            opus_pt: None,
        };
        if let Some(net) = &self.net {
            let socket = Some(&net.socket);
            let mut cands = Vec::new();
            if let Ok(c) = Candidate::host(net.host, "udp") {
                cands.push(c);
            }
            if let Some(Ok(c)) = net
                .srflx
                .map(|a| Candidate::server_reflexive(a, net.host, "udp"))
            {
                cands.push(c);
            }
            for c in cands {
                p.add_local(id, c, socket, &mut self.received);
            }
        }
        self.peers.insert(id.to_string(), p);
    }

    fn make_offer(&mut self, id: &str) {
        let State {
            peers,
            net,
            outgoing,
            received,
            ..
        } = self;
        let Some(p) = peers.get_mut(id) else { return };
        let socket = net.as_ref().map(|n| &n.socket);
        let mut api = p.rtc.sdp_api();
        // The offering side gets no MediaAdded for its own m-line.
        p.mid = Some(api.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None));
        let applied = api.apply();
        drain(id, p, socket, received);
        if let Some((offer, pending)) = applied {
            p.pending_offer = Some(pending);
            p.send_local(id, "offer", offer.to_sdp_string(), outgoing);
        }
    }

    fn accept_offer(&mut self, id: &str, sdp: &str) {
        let State {
            peers,
            net,
            outgoing,
            received,
            ..
        } = self;
        let Some(p) = peers.get_mut(id) else { return };
        let socket = net.as_ref().map(|n| &n.socket);
        let Ok(offer) = SdpOffer::from_sdp_string(sdp) else {
            // The browser's setRemoteDescription would reject it too.
            p.link = PeerLink::Failed;
            return;
        };
        // Glare cannot happen with the offer rule; if it does, theirs wins.
        p.pending_offer = None;
        let result = p.rtc.sdp_api().accept_offer(offer);
        drain(id, p, socket, received);
        match result {
            Ok(answer) => {
                p.remote_described(id, socket, received);
                p.send_local(id, "answer", answer.to_sdp_string(), outgoing);
            }
            Err(_) => p.link = PeerLink::Failed,
        }
    }

    fn accept_answer(&mut self, id: &str, sdp: &str) {
        let State {
            peers,
            net,
            received,
            ..
        } = self;
        let Some(p) = peers.get_mut(id) else { return };
        let socket = net.as_ref().map(|n| &n.socket);
        let Some(pending) = p.pending_offer.take() else {
            return;
        };
        let Ok(answer) = SdpAnswer::from_sdp_string(sdp) else {
            p.pending_offer = Some(pending);
            return;
        };
        let result = p.rtc.sdp_api().accept_answer(pending, answer);
        drain(id, p, socket, received);
        match result {
            Ok(()) => p.remote_described(id, socket, received),
            Err(_) => p.link = PeerLink::Failed,
        }
    }

    fn remote_candidate(&mut self, id: &str, c: &IceCandidate) {
        let State {
            peers,
            net,
            received,
            ..
        } = self;
        let Some(p) = peers.get_mut(id) else { return };
        let line = c.candidate.trim();
        let line = line.strip_prefix("a=").unwrap_or(line);
        if line.is_empty() {
            return; // end-of-candidates
        }
        // mDNS (`.local`) host names and unparsable lines are skipped; the
        // remote's other candidates or peer-reflexive discovery still work.
        let Ok(cand) = Candidate::from_sdp_string(line) else {
            return;
        };
        if p.remote_set {
            p.rtc.add_remote_candidate(cand);
            drain(id, p, net.as_ref().map(|n| &n.socket), received);
        } else {
            p.queued_remote.push(cand);
        }
    }

    /// Bind the shared socket and start the mesh thread, if not running.
    fn ensure_net(&mut self, shared: &Arc<Mutex<State>>) -> bool {
        if self.net.is_some() {
            return true;
        }
        let bind_ip = self
            .config
            .bind_ip
            .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        let Ok(socket) = UdpSocket::bind((bind_ip, 0)) else {
            return false;
        };
        let (Ok(local), Ok(recv)) = (socket.local_addr(), socket.try_clone()) else {
            return false;
        };
        let host_ip = if bind_ip.is_unspecified() {
            default_route_ip()
        } else {
            bind_ip
        };
        self.next_gen += 1;
        let gen = self.next_gen;
        let host = SocketAddr::new(host_ip, local.port());
        let servers = self.config.ice_servers.clone();
        let shared = shared.clone();
        let spawned = std::thread::Builder::new()
            .name("gc-voice-rtc".into())
            .spawn(move || run(shared, recv, host, gen, servers));
        if spawned.is_err() {
            return false;
        }
        self.net = Some(Net {
            socket,
            host,
            srflx: None,
            gen,
        });
        true
    }

    /// Feed due timers to every peer.
    fn tick(&mut self, now: Instant) {
        let State {
            peers,
            net,
            received,
            ..
        } = self;
        let socket = net.as_ref().map(|n| &n.socket);
        for (id, p) in peers.iter_mut() {
            if p.timeout <= now && p.link != PeerLink::Failed {
                if p.rtc.handle_input(Input::Timeout(now)).is_err() {
                    p.link = PeerLink::Failed;
                }
                drain(id, p, socket, received);
            }
            if !p.rtc.is_alive() {
                p.link = PeerLink::Failed;
            }
            if p.link == PeerLink::Failed {
                // Nothing more to drive; do not let its last timer spin us.
                p.timeout = now + IDLE_TIMER;
            }
        }
    }

    fn receive(&mut self, source: SocketAddr, data: &[u8]) {
        let State {
            peers,
            net,
            received,
            ..
        } = self;
        let Some(net) = net.as_ref() else { return };
        let Ok(contents) = data.try_into() else {
            return;
        };
        let input = Input::Receive(
            Instant::now(),
            Receive {
                proto: Protocol::Udp,
                source,
                destination: net.host,
                contents,
            },
        );
        let Some((id, p)) = peers.iter_mut().find(|(_, p)| p.rtc.accepts(&input)) else {
            return;
        };
        if p.rtc.handle_input(input).is_err() {
            p.link = PeerLink::Failed;
        }
        drain(id, p, Some(&net.socket), received);
    }

    fn add_srflx(&mut self, addr: SocketAddr) {
        let State {
            peers,
            net,
            outgoing,
            received,
            ..
        } = self;
        let Some(net) = net.as_mut() else { return };
        if addr == net.host || net.srflx.is_some() {
            return;
        }
        net.srflx = Some(addr);
        let Ok(cand) = Candidate::server_reflexive(addr, net.host, "udp") else {
            return;
        };
        for (id, p) in peers.iter_mut() {
            p.add_local(id, cand.clone(), Some(&net.socket), received);
            p.flush_local(id, outgoing);
        }
    }
}

impl Peer {
    fn add_local(
        &mut self,
        id: &str,
        c: Candidate,
        socket: Option<&UdpSocket>,
        received: &mut Received,
    ) {
        if let Some(added) = self.rtc.add_local_candidate(c) {
            self.queued_local.push(added.to_sdp_string());
        }
        drain(id, self, socket, received);
    }

    /// Our description goes out, then the candidates gathered so far.
    fn send_local(&mut self, id: &str, kind: &str, sdp: String, out: &mut Vec<(String, Signal)>) {
        let attr = |name: &str| {
            sdp.lines()
                .find_map(|l| l.trim_end().strip_prefix(name))
                .unwrap_or_default()
                .to_string()
        };
        self.local_mid = attr("a=mid:");
        self.local_ufrag = attr("a=ice-ufrag:");
        self.local_sent = true;
        out.push((
            id.to_string(),
            Signal::Sdp {
                sdp: SessionDescription {
                    kind: kind.to_string(),
                    sdp,
                },
            },
        ));
        self.flush_local(id, out);
    }

    fn flush_local(&mut self, id: &str, out: &mut Vec<(String, Signal)>) {
        if !self.local_sent {
            return;
        }
        for candidate in self.queued_local.drain(..) {
            out.push((
                id.to_string(),
                Signal::Ice {
                    candidate: IceCandidate {
                        candidate,
                        sdp_mid: Some(self.local_mid.clone()),
                        sdp_m_line_index: Some(0),
                        username_fragment: Some(self.local_ufrag.clone()),
                    },
                },
            ));
        }
    }

    /// The remote description is set: queued remote candidates apply now.
    fn remote_described(&mut self, id: &str, socket: Option<&UdpSocket>, received: &mut Received) {
        self.remote_set = true;
        for c in std::mem::take(&mut self.queued_remote) {
            self.rtc.add_remote_candidate(c);
            drain(id, self, socket, received);
        }
    }
}

/// Run str0m until it has nothing more to say (its single-mutation rule:
/// every mutation is followed by a full drain).
fn drain(id: &str, p: &mut Peer, socket: Option<&UdpSocket>, received: &mut Received) {
    loop {
        match p.rtc.poll_output() {
            Ok(Output::Timeout(t)) => {
                p.timeout = t;
                return;
            }
            Ok(Output::Transmit(t)) => {
                if let Some(s) = socket {
                    let _ = s.send_to(&t.contents, t.destination);
                }
            }
            Ok(Output::Event(e)) => match e {
                Event::Connected => p.link = PeerLink::Connected,
                Event::IceConnectionStateChange(IceConnectionState::Disconnected) => {
                    p.link = PeerLink::Failed;
                }
                Event::MediaAdded(m) => p.mid = Some(m.mid),
                Event::MediaData(d) => push_received(
                    received,
                    (
                        RemotePacket {
                            from_peer_id: id.to_string(),
                            seq: d.seq_range.start().as_u16(),
                            packet: OpusPacket {
                                data: d.data.to_vec(),
                            },
                        },
                        d.time.numer(),
                    ),
                ),
                _ => {}
            },
            Err(_) => {
                p.link = PeerLink::Failed;
                return;
            }
        }
    }
}

fn push_received(q: &mut Received, item: (RemotePacket, u64)) {
    if q.len() >= MAX_RECEIVED {
        q.drain(..MAX_RECEIVED / 4);
    }
    q.push(item);
}

fn default_route_ip() -> IpAddr {
    UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .and_then(|s| {
            s.connect(ROUTE_PROBE)?;
            s.local_addr()
        })
        .map(|a| a.ip())
        .ok()
        .filter(|ip| !ip.is_unspecified())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
}

fn random_txid() -> [u8; 12] {
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
    );
    let a = h.finish().to_le_bytes();
    h.write_u8(1);
    let b = h.finish().to_le_bytes();
    std::array::from_fn(|i| if i < 8 { a[i] } else { b[i - 8] })
}

/// Our server-reflexive address lookup, on the mesh thread.
struct StunQuery {
    urls: Vec<String>,
    servers: Vec<SocketAddr>,
    txid: [u8; 12],
    tries: u32,
    next: Option<Instant>,
}

impl StunQuery {
    fn new(urls: Vec<String>) -> Self {
        let next = (!urls.is_empty()).then(Instant::now);
        Self {
            urls,
            servers: Vec::new(),
            txid: random_txid(),
            tries: 0,
            next,
        }
    }

    fn poll(&mut self, socket: &UdpSocket, now: Instant) {
        let Some(due) = self.next else { return };
        if due > now {
            return;
        }
        if self.tries == 0 {
            // DNS may block: this runs on the mesh thread, outside the lock.
            self.servers = self.urls.iter().flat_map(|u| stun::resolve(u)).collect();
        }
        if self.servers.is_empty() || self.tries >= STUN_TRIES {
            self.next = None;
            return;
        }
        let req = stun::binding_request(self.txid);
        for s in &self.servers {
            let _ = socket.send_to(&req, s);
        }
        self.tries += 1;
        self.next = Some(now + STUN_RETRY);
    }

    fn answer(&mut self, buf: &[u8]) -> Option<SocketAddr> {
        let a = stun::parse_binding_success(buf, &self.txid)?;
        self.next = None;
        Some(a)
    }
}

/// The mesh thread: timers, the socket, STUN. Ends when the mesh has no
/// peer (or was closed), clearing `net` so the next peer starts a new one.
fn run(
    shared: Arc<Mutex<State>>,
    socket: UdpSocket,
    host: SocketAddr,
    gen: u64,
    urls: Vec<String>,
) {
    let mut stun = StunQuery::new(urls);
    let mut buf = vec![0u8; 2048];
    loop {
        let wait = {
            let mut st = lock(&shared);
            if st.net.as_ref().map(|n| n.gen) != Some(gen) {
                return;
            }
            if st.peers.is_empty() {
                st.net = None;
                return;
            }
            st.wakeups += 1;
            let now = Instant::now();
            st.tick(now);
            let mut next = st
                .peers
                .values()
                .map(|p| p.timeout)
                .min()
                .unwrap_or(now + MAX_WAIT);
            drop(st);
            stun.poll(&socket, now);
            if let Some(t) = stun.next {
                next = next.min(t);
            }
            next.saturating_duration_since(now)
                .clamp(Duration::from_millis(1), MAX_WAIT)
        };
        if socket.set_read_timeout(Some(wait)).is_err() {
            std::thread::sleep(wait);
            continue;
        }
        match socket.recv_from(&mut buf) {
            Ok((n, source)) => {
                let data = &buf[..n];
                if let Some(addr) = stun.answer(data) {
                    if addr.is_ipv4() == host.is_ipv4() {
                        lock(&shared).add_srflx(addr);
                    }
                    continue;
                }
                let mut st = lock(&shared);
                if st.net.as_ref().map(|n| n.gen) == Some(gen) {
                    st.receive(source, data);
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            // Windows reports an earlier ICMP "port unreachable" this way.
            Err(e) if e.kind() == ErrorKind::ConnectionReset => {}
            Err(_) => std::thread::sleep(MAX_WAIT),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn received_queue_drops_the_oldest_past_its_bound() {
        let mut q = Received::new();
        for i in 0..(MAX_RECEIVED + 10) {
            let p = RemotePacket {
                from_peer_id: "gv-x".into(),
                seq: i as u16,
                packet: OpusPacket { data: Vec::new() },
            };
            push_received(&mut q, (p, i as u64));
        }
        assert!(q.len() <= MAX_RECEIVED);
        assert_eq!(q.last().map(|(_, t)| *t), Some((MAX_RECEIVED + 9) as u64));
    }
}
