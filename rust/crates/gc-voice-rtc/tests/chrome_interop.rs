//! Interop with a real Chrome `RTCPeerConnection`, used the way Electron's
//! `VoiceMesh` (`functions/groupVoiceRtc.js`) uses it: Opus audio from a
//! local track, trickle ICE, signals `{type:"sdp",sdp:{type,sdp}}` /
//! `{type:"ice",candidate:{...}}` written with `JSON.stringify`, the
//! `shouldOffer` rule. The page (`chrome_interop.html`) is served from
//! 127.0.0.1 by a tiny HTTP server here, which also carries the signals
//! (polling fetch, shaped like the sidecar's voice signal routes).
//!
//! Needs a Chrome or Chromium binary, so the tests are ignored by default:
//!
//! ```text
//! GC_CHROME_BIN=/path/to/chrome cargo test -p gc-voice-rtc --test chrome_interop -- --ignored
//! ```
//!
//! Without `GC_CHROME_BIN` an ignored run passes with a "skipped" note.
//! Chrome runs headless with fake media; no STUN server, no network beyond
//! this machine. Each test passes when the Rust link is Connected, Rust
//! receives Opus packets from Chrome that decode, and Chrome's `getStats()`
//! shows inbound audio packets (and audio energy) from Rust's `send_audio`.

use gc_voice::{Mesh, OpusPacket, PeerInfo, PeerLink, RemotePacket, Signal, FRAME_SAMPLES};
use gc_voice_rtc::{MeshConfig, RtcMesh};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PAGE: &str = include_str!("chrome_interop.html");
/// Both ids are `gv-` + 64 hex, like real peers.
const RUST: char = 'a';
const CHROME: char = 'c';
const DEADLINE: Duration = Duration::from_secs(40);
/// One Chrome at a time (the tests share a small CI box).
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn peer(n: char, joined_at: u64) -> PeerInfo {
    PeerInfo {
        webrtc_peer_id: format!("gv-{}", n.to_string().repeat(64)),
        joined_at,
        pubkey: String::new(),
    }
}

/// What the page and the test exchange through the server.
#[derive(Default)]
struct Hub {
    /// `{fromPeerId, signal}` rows waiting for the page's next poll.
    to_chrome: Vec<Value>,
    /// `{toPeerId, signal}` bodies the page posted.
    from_chrome: Vec<Value>,
    report: Value,
    logs: Vec<String>,
}

type Shared = Arc<Mutex<Hub>>;

fn hub(h: &Shared) -> std::sync::MutexGuard<'_, Hub> {
    h.lock().unwrap_or_else(|e| e.into_inner())
}

/// Serve the page and the signal routes on 127.0.0.1; returns the port.
fn serve(h: Shared) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let h = h.clone();
            std::thread::spawn(move || {
                let _ = handle(stream, &h);
            });
        }
    });
    port
}

fn handle(stream: TcpStream, h: &Shared) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let path = target.split('?').next().unwrap_or("");
    let mut len = 0usize;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = header.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                len = v.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let (kind, out) = match (method, path) {
        ("GET", "/") => ("text/html; charset=utf-8", PAGE.to_string()),
        ("GET", "/signals") => {
            let rows = std::mem::take(&mut hub(h).to_chrome);
            ("application/json", json!({ "data": rows }).to_string())
        }
        ("POST", "/signal") => {
            hub(h).from_chrome.push(body);
            ("application/json", "{}".into())
        }
        ("POST", "/report") => {
            hub(h).report = body;
            ("application/json", "{}".into())
        }
        ("POST", "/log") => {
            hub(h)
                .logs
                .push(body["m"].as_str().unwrap_or("").to_string());
            ("application/json", "{}".into())
        }
        _ => ("text/plain", String::new()),
    };
    let mut stream = stream;
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{out}",
        out.len()
    )?;
    stream.flush()
}

/// Headless Chrome on the page; killed (and its profile removed) on drop.
struct Chrome {
    child: Child,
    profile: PathBuf,
}

impl Drop for Chrome {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.profile);
    }
}

fn launch(bin: &std::ffi::OsStr, url: &str, hide_ips_with_mdns: bool, tag: &str) -> Chrome {
    let profile = std::env::temp_dir().join(format!("gc-chrome-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&profile);
    let mut cmd = Command::new(bin);
    cmd.arg("--headless=new")
        // CI runners (and containers running as root) cannot use Chrome's
        // sandbox; the page is our own, served from 127.0.0.1.
        .arg("--no-sandbox")
        .arg("--disable-gpu")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--autoplay-policy=no-user-gesture-required")
        .arg("--use-fake-device-for-media-stream")
        .arg(format!("--user-data-dir={}", profile.display()));
    if !hide_ips_with_mdns {
        // Grant getUserMedia without a prompt (a granted microphone also
        // makes Chrome stop hiding host addresses, so not in the mDNS case).
        cmd.arg("--use-fake-ui-for-media-stream");
        // Host candidates carry real addresses instead of `<uuid>.local`.
        cmd.arg("--disable-features=WebRtcHideLocalIpsWithMdns");
    }
    let child = cmd
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start Chrome (GC_CHROME_BIN)");
    Chrome { child, profile }
}

/// 20 ms frames of a 440 Hz tone, Opus-encoded like gc-audio does.
struct Tone {
    enc: opus::Encoder,
    phase: f32,
}

impl Tone {
    fn new() -> Self {
        let enc = opus::Encoder::new(48_000, opus::Channels::Mono, opus::Application::Voip)
            .expect("opus encoder");
        Self { enc, phase: 0.0 }
    }
    fn next(&mut self) -> OpusPacket {
        let step = 2.0 * std::f32::consts::PI * 440.0 / 48_000.0;
        let pcm: Vec<f32> = (0..FRAME_SAMPLES)
            .map(|_| {
                self.phase = (self.phase + step) % (2.0 * std::f32::consts::PI);
                0.3 * self.phase.sin()
            })
            .collect();
        OpusPacket {
            data: self.enc.encode_vec_float(&pcm, 1500).expect("encode"),
        }
    }
}

#[derive(Clone, Copy)]
enum Offerer {
    Chrome,
    Rust,
}

#[derive(Clone, Copy, PartialEq)]
enum Candidates {
    /// `--disable-features=WebRtcHideLocalIpsWithMdns` and a getUserMedia
    /// (fake) microphone: Chrome's host candidates carry IP addresses.
    Plain,
    /// Chrome's default with no getUserMedia (the track is an oscillator):
    /// host candidates are `<uuid>.local` mDNS names, as a listen-only
    /// Electron peer would send.
    Mdns,
}

struct Outcome {
    chrome_hosts: Vec<String>,
}

fn run(offerer: Offerer, cands: Candidates, tag: &str) -> Option<Outcome> {
    let Some(bin) = std::env::var_os("GC_CHROME_BIN") else {
        eprintln!("skipped: set GC_CHROME_BIN to a Chrome or Chromium binary");
        return None;
    };
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let (rust, chrome) = match offerer {
        Offerer::Rust => (peer(RUST, 10), peer(CHROME, 20)),
        Offerer::Chrome => (peer(RUST, 20), peer(CHROME, 10)),
    };
    let rust_offers = gc_voice::should_offer(&rust, &chrome);
    assert_eq!(rust_offers, matches!(offerer, Offerer::Rust));

    let h: Shared = Arc::default();
    let port = serve(h.clone());
    let source = if cands == Candidates::Mdns {
        "osc"
    } else {
        "mic"
    };
    let url = format!(
        "http://127.0.0.1:{port}/?me={}&meJoined={}&peer={}&peerJoined={}&source={source}",
        chrome.webrtc_peer_id, chrome.joined_at, rust.webrtc_peer_id, rust.joined_at
    );

    let mut mesh = RtcMesh::new(MeshConfig::loopback());
    mesh.add_peer(chrome.clone(), rust_offers);
    let _chrome = launch(&bin, &url, cands == Candidates::Mdns, tag);

    let mut tone = Tone::new();
    let mut decoder = opus::Decoder::new(48_000, opus::Channels::Mono).expect("decoder");
    let mut pcm = vec![0f32; FRAME_SAMPLES * 6];
    let mut chrome_hosts = Vec::new();
    let mut got: Vec<RemotePacket> = Vec::new();
    let mut loud_frames = 0usize;
    let mut next_send = Instant::now();
    let start = Instant::now();
    let done = loop {
        // Chrome -> Rust: the page's JSON must parse as our Signal.
        for body in std::mem::take(&mut hub(&h).from_chrome) {
            assert_eq!(body["toPeerId"], json!(rust.webrtc_peer_id), "{body}");
            let raw = body["signal"].clone();
            let signal: Signal = serde_json::from_value(raw.clone())
                .unwrap_or_else(|e| panic!("Chrome signal does not parse ({e}): {raw}"));
            if let Signal::Ice { candidate } = &signal {
                if candidate.candidate.contains(" typ host") {
                    chrome_hosts.push(candidate.candidate.clone());
                }
            }
            mesh.handle_signal(&chrome.webrtc_peer_id, signal);
        }
        // Rust -> Chrome, as the sidecar's signal rows.
        for (to, signal) in mesh.take_outgoing() {
            assert_eq!(to, chrome.webrtc_peer_id);
            hub(&h).to_chrome.push(json!({
                "fromPeerId": rust.webrtc_peer_id,
                "signal": signal,
            }));
        }
        let connected = mesh.peers().first().map(|p| p.link) == Some(PeerLink::Connected);
        if connected && Instant::now() >= next_send {
            mesh.send_audio(&tone.next());
            next_send += Duration::from_millis(20);
        }
        for p in mesh.take_received() {
            assert_eq!(p.from_peer_id, chrome.webrtc_peer_id);
            let n = decoder
                .decode_float(&p.packet.data, &mut pcm, false)
                .unwrap_or_else(|e| panic!("Chrome sent a packet Opus cannot decode: {e}"));
            if pcm[..n].iter().any(|s| s.abs() > 0.01) {
                loud_frames += 1;
            }
            got.push(p);
        }
        let report = hub(&h).report.clone();
        let inbound = &report["inbound"];
        let chrome_hears = inbound["packetsReceived"].as_u64().unwrap_or(0) >= 25
            && inbound["totalAudioEnergy"].as_f64().unwrap_or(0.0) > 0.0;
        if connected && got.len() >= 25 && loud_frames > 0 && chrome_hears {
            break true;
        }
        if start.elapsed() > DEADLINE {
            break false;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let h = hub(&h);
    assert!(
        done,
        "interop failed after {:?}\nrust peers: {:?}\nreceived from Chrome: {} (loud {loud_frames})\n\
         chrome report: {}\nchrome host candidates: {chrome_hosts:?}\nchrome log: {:?}",
        start.elapsed(),
        mesh.peers(),
        got.len(),
        h.report,
        h.logs
    );
    assert_eq!(
        h.report["inboundCodec"],
        json!("audio/opus"),
        "{}",
        h.report
    );
    for w in got.windows(2) {
        assert_eq!(
            w[1].seq,
            w[0].seq.wrapping_add(1),
            "gap in Chrome's sequence"
        );
    }
    eprintln!(
        "{tag}: linked in {:?}; Rust got {} packets, Chrome report {}; Chrome host candidates {chrome_hosts:?}",
        start.elapsed(),
        got.len(),
        h.report
    );
    mesh.close();
    Some(Outcome { chrome_hosts })
}

fn assert_hosts(o: &Outcome, mdns: bool) {
    assert!(!o.chrome_hosts.is_empty(), "Chrome sent no host candidate");
    for c in &o.chrome_hosts {
        assert_eq!(c.contains(".local "), mdns, "host candidate: {c}");
    }
}

#[test]
#[ignore = "needs GC_CHROME_BIN"]
fn chrome_offers_rust_answers() {
    if let Some(o) = run(Offerer::Chrome, Candidates::Plain, "chrome-offers") {
        assert_hosts(&o, false);
    }
}

#[test]
#[ignore = "needs GC_CHROME_BIN"]
fn rust_offers_chrome_answers() {
    if let Some(o) = run(Offerer::Rust, Candidates::Plain, "rust-offers") {
        assert_hosts(&o, false);
    }
}

#[test]
#[ignore = "needs GC_CHROME_BIN"]
fn chrome_offers_with_only_mdns_host_candidates() {
    if let Some(o) = run(Offerer::Chrome, Candidates::Mdns, "chrome-offers-mdns") {
        assert_hosts(&o, true);
    }
}

#[test]
#[ignore = "needs GC_CHROME_BIN"]
fn rust_offers_with_only_mdns_host_candidates() {
    if let Some(o) = run(Offerer::Rust, Candidates::Mdns, "rust-offers-mdns") {
        assert_hosts(&o, true);
    }
}
