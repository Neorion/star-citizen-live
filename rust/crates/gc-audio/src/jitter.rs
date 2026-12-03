//! Per-peer jitter buffer: reorders packets by RTP sequence number and says
//! what to decode for each 20 ms playout tick.
//!
//! - Playout starts once [`TARGET_FRAMES`] (60 ms) are buffered.
//! - A missing frame whose successor is here is rebuilt from the
//!   successor's in-band FEC ([`Next::Fec`]); otherwise Opus packet-loss
//!   concealment fills it ([`Next::Conceal`]).
//! - When the buffer runs dry, concealment covers up to
//!   [`MAX_CONCEAL_FRAMES`], then playout stops and rebuffers.
//! - When the buffer is more than [`MAX_FRAMES`] ahead of playout, the oldest
//!   frames are dropped so the delay returns to the target.
//! - Late (already played) and duplicate packets are ignored.

use std::collections::BTreeMap;

/// Frames buffered before playout starts (60 ms).
pub const TARGET_FRAMES: u64 = 3;
/// Frames ahead of playout before we drop the oldest (200 ms).
pub const MAX_FRAMES: u64 = 10;
/// Concealed frames on an empty buffer before playout stops (100 ms).
pub const MAX_CONCEAL_FRAMES: u32 = 5;
/// Packets held at most when nobody plays them out (one second).
pub const MAX_HELD: usize = 50;

/// What to decode for one tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    /// Decode this packet normally.
    Packet(Vec<u8>),
    /// The frame was lost; decode this (the next) packet with `fec = true`.
    Fec(Vec<u8>),
    /// The frame was lost; run Opus loss concealment.
    Conceal,
    /// Nothing is playing.
    Silence,
}

#[derive(Debug, Default)]
pub struct JitterBuffer {
    /// Packets by extended (unwrapped) sequence number.
    packets: BTreeMap<u64, Vec<u8>>,
    /// Highest extended sequence seen, for unwrapping.
    highest: Option<u64>,
    /// Next extended sequence to play, when playing.
    next: Option<u64>,
    concealed: u32,
}

impl JitterBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Queue a received packet.
    pub fn push(&mut self, seq: u16, data: Vec<u8>) {
        let ext = match self.highest {
            None => (1u64 << 32) + u64::from(seq),
            Some(h) => {
                let diff = i64::from(seq.wrapping_sub(h as u16) as i16);
                (h as i64 + diff) as u64
            }
        };
        if self.highest.is_none_or(|h| ext > h) {
            self.highest = Some(ext);
        }
        if self.next.is_some_and(|n| ext < n) {
            return;
        }
        self.packets.entry(ext).or_insert(data);
        while self.packets.len() > MAX_HELD {
            self.packets.pop_first();
        }
    }

    /// What to decode for the next 20 ms.
    pub fn pop(&mut self) -> Next {
        let mut n = match self.next {
            Some(n) => n,
            None => {
                if (self.packets.len() as u64) < TARGET_FRAMES {
                    return Next::Silence;
                }
                self.concealed = 0;
                *self.packets.keys().next().expect("non-empty")
            }
        };
        if let Some(h) = self.highest {
            if h >= n && h - n + 1 > MAX_FRAMES {
                n = h + 1 - TARGET_FRAMES;
                self.packets = self.packets.split_off(&n);
            }
        }
        if let Some(d) = self.packets.remove(&n) {
            self.next = Some(n + 1);
            self.concealed = 0;
            return Next::Packet(d);
        }
        if self.packets.is_empty() {
            if self.concealed < MAX_CONCEAL_FRAMES {
                self.concealed += 1;
                self.next = Some(n + 1);
                return Next::Conceal;
            }
            self.next = None;
            self.concealed = 0;
            return Next::Silence;
        }
        self.next = Some(n + 1);
        match self.packets.get(&(n + 1)) {
            Some(d) => Next::Fec(d.clone()),
            None => Next::Conceal,
        }
    }

    /// Packets waiting.
    pub fn len(&self) -> usize {
        self.packets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.packets.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(n: u8) -> Vec<u8> {
        vec![n]
    }

    #[test]
    fn waits_for_60_ms_then_plays_in_sequence_order() {
        let mut j = JitterBuffer::new();
        j.push(11, p(11));
        assert_eq!(j.pop(), Next::Silence);
        j.push(10, p(10));
        assert_eq!(j.pop(), Next::Silence);
        j.push(12, p(12));
        assert_eq!(j.pop(), Next::Packet(p(10)));
        assert_eq!(j.pop(), Next::Packet(p(11)));
        assert_eq!(j.pop(), Next::Packet(p(12)));
    }

    #[test]
    fn reorders_packets_that_arrive_out_of_order() {
        let mut j = JitterBuffer::new();
        for s in [3u16, 1, 2, 5, 4] {
            j.push(s, p(s as u8));
        }
        let got: Vec<Next> = (0..5).map(|_| j.pop()).collect();
        let want: Vec<Next> = (1..=5).map(|s| Next::Packet(p(s))).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn a_gap_uses_fec_from_the_next_packet_or_concealment() {
        let mut j = JitterBuffer::new();
        for s in [1u16, 2, 3, 5, 8] {
            j.push(s, p(s as u8));
        }
        assert_eq!(j.pop(), Next::Packet(p(1)));
        assert_eq!(j.pop(), Next::Packet(p(2)));
        assert_eq!(j.pop(), Next::Packet(p(3)));
        assert_eq!(j.pop(), Next::Fec(p(5))); // 4 lost, 5 is here
        assert_eq!(j.pop(), Next::Packet(p(5)));
        assert_eq!(j.pop(), Next::Conceal); // 6 lost, 7 not here
        assert_eq!(j.pop(), Next::Fec(p(8))); // 7 lost, 8 here
        assert_eq!(j.pop(), Next::Packet(p(8)));
    }

    #[test]
    fn late_and_duplicate_packets_are_ignored() {
        let mut j = JitterBuffer::new();
        for s in [1u16, 2, 3] {
            j.push(s, p(s as u8));
        }
        assert_eq!(j.pop(), Next::Packet(p(1)));
        j.push(1, p(99)); // late
        j.push(2, p(98)); // duplicate
        assert_eq!(j.pop(), Next::Packet(p(2)));
        assert_eq!(j.pop(), Next::Packet(p(3)));
        assert!(j.is_empty());
    }

    #[test]
    fn running_dry_conceals_briefly_then_rebuffers() {
        let mut j = JitterBuffer::new();
        for s in [1u16, 2, 3] {
            j.push(s, p(s as u8));
        }
        for _ in 0..3 {
            assert!(matches!(j.pop(), Next::Packet(_)));
        }
        for _ in 0..MAX_CONCEAL_FRAMES {
            assert_eq!(j.pop(), Next::Conceal);
        }
        assert_eq!(j.pop(), Next::Silence);
        // A new talk spurt buffers again before playing.
        j.push(40, p(40));
        assert_eq!(j.pop(), Next::Silence);
        j.push(41, p(41));
        j.push(42, p(42));
        assert_eq!(j.pop(), Next::Packet(p(40)));
    }

    #[test]
    fn far_behind_drops_the_oldest_back_to_the_target() {
        let mut j = JitterBuffer::new();
        for s in 1u16..=3 {
            j.push(s, p(s as u8));
        }
        assert_eq!(j.pop(), Next::Packet(p(1)));
        // A burst arrives: 2..=30 buffered, far more than MAX_FRAMES.
        for s in 4u16..=30 {
            j.push(s, p(s as u8));
        }
        assert_eq!(j.pop(), Next::Packet(p(28)));
        assert_eq!(j.len(), 2);
    }

    #[test]
    fn an_unplayed_buffer_stays_bounded() {
        let mut j = JitterBuffer::new();
        for s in 0u16..500 {
            j.push(s, p(s as u8));
        }
        assert_eq!(j.len(), MAX_HELD);
    }

    #[test]
    fn sequence_numbers_wrap() {
        let mut j = JitterBuffer::new();
        for s in [65534u16, 65535, 0, 1] {
            j.push(s, vec![s as u8]);
        }
        let got: Vec<Next> = (0..4).map(|_| j.pop()).collect();
        let want: Vec<Next> = [65534u16, 65535, 0, 1]
            .iter()
            .map(|&s| Next::Packet(vec![s as u8]))
            .collect();
        assert_eq!(got, want);
    }
}
