//! Playback side at 48 kHz mono: one decoder and jitter buffer per peer,
//! per-peer volume, deafen, and speaking detection from decoded energy.

use crate::codec;
use crate::jitter::{JitterBuffer, Next};
use crate::level::level_from_f32;
use gc_voice::api::{RemotePacket, FRAME_SAMPLES, ROOM_CAP};
use std::collections::HashMap;

/// Decoded level (renderer scale) at or above which a peer counts as
/// speaking. Inferred, not tuned on real voices: about -34 dBFS RMS, well
/// under normal speech and well over Opus comfort noise.
pub const DEFAULT_SPEAKING_THRESHOLD: f32 = 0.03;
/// Frames a peer stays "speaking" after the last loud frame: 220 ms, the
/// renderer's `VAD_HANGOVER_MS`.
pub const SPEAKING_HANGOVER_FRAMES: u32 = 11;
/// Most peers we decode at once (a room holds `ROOM_CAP`; leave room for
/// peers that left but have not been removed yet).
pub const MAX_PEERS: usize = ROOM_CAP * 2;
/// Highest per-peer volume (linear, 2.0 is +6 dB).
pub const MAX_VOLUME: f32 = 2.0;

struct PeerChan {
    jitter: JitterBuffer,
    decoder: opus::Decoder,
    speaking_left: u32,
}

pub struct Mixer {
    peers: HashMap<String, PeerChan>,
    volumes: HashMap<String, f32>,
    deafened: bool,
    speaking_threshold: f32,
    scratch: Vec<f32>,
}

impl Mixer {
    pub fn new(speaking_threshold: f32) -> Self {
        Mixer {
            peers: HashMap::new(),
            volumes: HashMap::new(),
            deafened: false,
            speaking_threshold,
            scratch: vec![0.0; FRAME_SAMPLES],
        }
    }

    /// Queue a received packet; the peer is added on its first packet.
    pub fn push(&mut self, packet: RemotePacket) {
        let data = packet.packet.data;
        if data.is_empty() || data.len() > codec::MAX_PACKET {
            return;
        }
        if !self.peers.contains_key(&packet.from_peer_id) {
            if self.peers.len() >= MAX_PEERS {
                return;
            }
            let Ok(decoder) = codec::new_decoder() else {
                return;
            };
            self.peers.insert(
                packet.from_peer_id.clone(),
                PeerChan {
                    jitter: JitterBuffer::new(),
                    decoder,
                    speaking_left: 0,
                },
            );
        }
        if let Some(p) = self.peers.get_mut(&packet.from_peer_id) {
            p.jitter.push(packet.seq, data);
        }
    }

    /// Linear volume for one peer, clamped to 0..=[`MAX_VOLUME`]; kept for
    /// a peer that has not sent audio yet.
    pub fn set_volume(&mut self, peer: &str, volume: f32) {
        let v = if volume.is_finite() {
            volume.clamp(0.0, MAX_VOLUME)
        } else {
            1.0
        };
        if self.volumes.len() >= MAX_PEERS * 4 && !self.volumes.contains_key(peer) {
            return;
        }
        self.volumes.insert(peer.to_string(), v);
    }

    pub fn set_deafened(&mut self, on: bool) {
        self.deafened = on;
    }

    pub fn remove_peer(&mut self, peer: &str) {
        self.peers.remove(peer);
        self.volumes.remove(peer);
    }

    /// Advance every peer by one 20 ms frame and write the mix to `out`
    /// (`FRAME_SAMPLES` long). Peers advance even when deafened, so their
    /// buffers do not grow and speaking still updates.
    pub fn mix_frame(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        let frame = &mut self.scratch;
        for (id, p) in self.peers.iter_mut() {
            p.speaking_left = p.speaking_left.saturating_sub(1);
            let (decoded, heard) = match p.jitter.pop() {
                Next::Silence => continue,
                Next::Packet(d) => (p.decoder.decode_float(&d, frame, false), true),
                Next::Fec(d) => (p.decoder.decode_float(&d, frame, true), true),
                Next::Conceal => (p.decoder.decode_float(&[], frame, false), false),
            };
            let n = match decoded {
                Ok(n) => n.min(frame.len()),
                // A bad packet: conceal instead.
                Err(_) => match p.decoder.decode_float(&[], frame, false) {
                    Ok(n) => n.min(frame.len()),
                    Err(_) => continue,
                },
            };
            if heard && level_from_f32(&frame[..n]) >= self.speaking_threshold {
                p.speaking_left = SPEAKING_HANGOVER_FRAMES;
            }
            if self.deafened {
                continue;
            }
            let v = self.volumes.get(id).copied().unwrap_or(1.0);
            if v == 0.0 {
                continue;
            }
            for (o, s) in out.iter_mut().zip(&frame[..n]) {
                *o += s * v;
            }
        }
        for o in out.iter_mut() {
            *o = o.clamp(-1.0, 1.0);
        }
    }

    /// Peers heard above the threshold within the hangover, sorted.
    pub fn speaking_peers(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .peers
            .iter()
            .filter(|(_, p)| p.speaking_left > 0)
            .map(|(id, _)| id.clone())
            .collect();
        v.sort();
        v
    }

    pub fn peer_count(&self) -> usize {
        self.peers.len()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::capture::Capture;
    use gc_voice::api::OpusPacket;
    use std::f32::consts::PI;

    pub(crate) fn sine(freq: f32, amp: f32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| amp * (2.0 * PI * freq * i as f32 / 48_000.0).sin())
            .collect()
    }

    pub(crate) fn rms(s: &[f32]) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt()
    }

    pub(crate) fn encode(pcm: &[f32]) -> Vec<OpusPacket> {
        let mut c = Capture::new(codec::DEFAULT_BITRATE).unwrap();
        let mut out = Vec::new();
        for f in pcm.chunks(FRAME_SAMPLES) {
            c.push(f);
            out.extend(c.take());
        }
        out
    }

    /// One peer's packets in send order; `None` is a lost packet.
    pub(crate) struct Stream<'a> {
        pub peer: &'a str,
        pub first_seq: u16,
        pub packets: Vec<Option<OpusPacket>>,
    }

    pub(crate) fn lossless<'a>(peer: &'a str, first_seq: u16, p: Vec<OpusPacket>) -> Stream<'a> {
        Stream {
            peer,
            first_seq,
            packets: p.into_iter().map(Some).collect(),
        }
    }

    /// Real-time delivery: each tick every stream delivers its next packet,
    /// then one frame is mixed. Returns the mixed output.
    fn run(m: &mut Mixer, streams: &[Stream], frames: usize) -> Vec<f32> {
        let mut out = Vec::new();
        let mut f = vec![0.0; FRAME_SAMPLES];
        for t in 0..frames {
            for s in streams {
                if let Some(Some(p)) = s.packets.get(t) {
                    m.push(RemotePacket {
                        from_peer_id: s.peer.into(),
                        seq: s.first_seq.wrapping_add(t as u16),
                        packet: p.clone(),
                    });
                }
            }
            m.mix_frame(&mut f);
            out.extend_from_slice(&f);
        }
        out
    }

    /// Ticks from delivery to playout: playout starts on the third packet.
    const DELAY: usize = 2;

    #[test]
    fn sine_in_encode_decode_mix_gives_the_energy_back() {
        let pcm = sine(440.0, 0.3, FRAME_SAMPLES * 50);
        let mut m = Mixer::new(DEFAULT_SPEAKING_THRESHOLD);
        let out = run(&mut m, &[lossless("gv-a", 100, encode(&pcm))], 50);
        // Skip the codec's start-up frames.
        let got = rms(&out[FRAME_SAMPLES * 10..FRAME_SAMPLES * 48]);
        let want = rms(&pcm);
        assert!((got / want - 1.0).abs() < 0.2, "got {got}, want {want}");
    }

    #[test]
    fn a_lost_packet_is_filled_not_silent() {
        let pcm = sine(300.0, 0.3, FRAME_SAMPLES * 30);
        let mut packets: Vec<Option<OpusPacket>> = encode(&pcm).into_iter().map(Some).collect();
        // Lose frame 15 (rebuilt from 16's FEC) and 20..=21 (20 concealed,
        // 21 from 22's FEC).
        for lost in [15usize, 20, 21] {
            packets[lost] = None;
        }
        let mut m = Mixer::new(DEFAULT_SPEAKING_THRESHOLD);
        let s = Stream {
            peer: "gv-a",
            first_seq: 0,
            packets,
        };
        let out = run(&mut m, &[s], 30);
        for lost in [15usize, 20, 21] {
            let at = lost + DELAY;
            let f = &out[at * FRAME_SAMPLES..(at + 1) * FRAME_SAMPLES];
            assert!(rms(f) > 0.05, "frame {lost} rms {}", rms(f));
        }
    }

    #[test]
    fn peers_mix_with_their_own_volume() {
        let a = encode(&sine(440.0, 0.2, FRAME_SAMPLES * 40));
        let b = encode(&sine(660.0, 0.2, FRAME_SAMPLES * 40));
        let level = |va: f32, vb: f32| {
            let mut m = Mixer::new(DEFAULT_SPEAKING_THRESHOLD);
            m.set_volume("gv-a", va);
            m.set_volume("gv-b", vb);
            let streams = [
                lossless("gv-a", 0, a.clone()),
                lossless("gv-b", 7, b.clone()),
            ];
            rms(&run(&mut m, &streams, 40)[FRAME_SAMPLES * 10..FRAME_SAMPLES * 38])
        };
        let one = level(1.0, 0.0);
        let both = level(1.0, 1.0);
        let half = level(0.5, 0.0);
        let muted = level(0.0, 0.0);
        assert!(one > 0.1, "{one}");
        // Two uncorrelated tones of equal level add in power.
        assert!(
            (both / one - std::f32::consts::SQRT_2).abs() < 0.15,
            "{both} {one}"
        );
        assert!((half / one - 0.5).abs() < 0.05, "{half} {one}");
        assert!(muted < 1e-4, "{muted}");
        // Out-of-range volumes are clamped.
        assert!((level(10.0, 0.0) / one - MAX_VOLUME).abs() < 0.3);
        assert!(level(-3.0, 0.0) < 1e-4);
    }

    #[test]
    fn deafen_silences_output_but_keeps_speaking() {
        let mut m = Mixer::new(DEFAULT_SPEAKING_THRESHOLD);
        m.set_deafened(true);
        let p = encode(&sine(440.0, 0.3, FRAME_SAMPLES * 20));
        let out = run(&mut m, &[lossless("gv-a", 0, p[..10].to_vec())], 10);
        assert!(out.iter().all(|&s| s == 0.0));
        assert_eq!(m.speaking_peers(), vec!["gv-a".to_string()]);
        m.set_deafened(false);
        let out = run(&mut m, &[lossless("gv-a", 10, p[10..].to_vec())], 5);
        assert!(rms(&out) > 0.1, "{}", rms(&out));
    }

    #[test]
    fn speaking_follows_decoded_energy_with_a_short_hangover() {
        let mut pcm = sine(440.0, 0.3, FRAME_SAMPLES * 20);
        pcm.extend(std::iter::repeat_n(0.0, FRAME_SAMPLES * 40));
        let loud = lossless("gv-loud", 0, encode(&pcm));
        let quiet = lossless("gv-quiet", 0, encode(&vec![0.0; FRAME_SAMPLES * 60]));
        let streams = [loud, quiet];
        let mut m = Mixer::new(DEFAULT_SPEAKING_THRESHOLD);
        // Tick by tick: speaking while the tone plays (frames 0..20, heard
        // DELAY ticks later) and for the hangover after it, then not.
        let mut on = Vec::new();
        let mut f = vec![0.0; FRAME_SAMPLES];
        for t in 0..60 {
            for s in &streams {
                if let Some(Some(p)) = s.packets.get(t) {
                    m.push(RemotePacket {
                        from_peer_id: s.peer.into(),
                        seq: t as u16,
                        packet: p.clone(),
                    });
                }
            }
            m.mix_frame(&mut f);
            let sp = m.speaking_peers();
            assert!(!sp.contains(&"gv-quiet".to_string()), "tick {t}");
            on.push(sp.contains(&"gv-loud".to_string()));
        }
        let first_on = on.iter().position(|&x| x).unwrap();
        let last_on = on.iter().rposition(|&x| x).unwrap();
        // The first decoded frame holds the encoder's look-ahead.
        assert!(first_on == DELAY || first_on == DELAY + 1, "{on:?}");
        assert!(on[first_on..=last_on].iter().all(|&x| x), "{on:?}");
        // Tone heard until tick 21 (+ up to 2 frames of codec tail), then
        // 11 frames of hangover.
        let tone_end = 20 + DELAY;
        let hang = SPEAKING_HANGOVER_FRAMES as usize;
        assert!(
            last_on + 1 >= tone_end + hang - 1 && last_on < tone_end + hang + 3,
            "last on at {last_on}: {on:?}"
        );
    }

    #[test]
    fn remove_peer_drops_its_audio_and_state() {
        let p = encode(&sine(440.0, 0.3, FRAME_SAMPLES * 40));
        let mut m = Mixer::new(DEFAULT_SPEAKING_THRESHOLD);
        m.set_volume("gv-a", 0.5);
        run(&mut m, &[lossless("gv-a", 0, p[..6].to_vec())], 6);
        assert_eq!(m.peer_count(), 1);
        m.remove_peer("gv-a");
        assert_eq!(m.peer_count(), 0);
        assert!(m.speaking_peers().is_empty());
        assert!(run(&mut m, &[], 5).iter().all(|&s| s == 0.0));
        // Volume does not stick to a removed peer.
        let out = run(&mut m, &[lossless("gv-a", 50, p[6..].to_vec())], 30);
        let full = rms(&out[FRAME_SAMPLES * 8..FRAME_SAMPLES * 30]);
        assert!(full > 0.15, "{full}");
    }

    #[test]
    fn peer_count_is_capped() {
        let mut m = Mixer::new(DEFAULT_SPEAKING_THRESHOLD);
        let p = encode(&sine(440.0, 0.3, FRAME_SAMPLES));
        for i in 0..(MAX_PEERS + 5) {
            m.push(RemotePacket {
                from_peer_id: format!("gv-{i}"),
                seq: 0,
                packet: p[0].clone(),
            });
        }
        assert_eq!(m.peer_count(), MAX_PEERS);
    }
}
