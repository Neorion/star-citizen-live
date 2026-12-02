//! Incremental line splitting (tail.md section 5).
//!
//! Split on `\n`, strip one trailing `\r`, decode UTF-8 lossily per line, skip
//! lines that are empty after `trim()`. An incomplete tail is kept as raw
//! bytes, so a multi-byte character or a `\r\n` pair split across chunks is
//! handled exactly like a whole-buffer split.

/// Longest line kept; the excess of a longer line is dropped so memory stays
/// bounded whatever the file holds. Offsets stay exact.
pub const MAX_LINE_BYTES: usize = 1 << 20;

/// A complete, non-blank line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitLine {
    pub text: String,
    /// Absolute offset just after this line's `\n`.
    pub end_offset: u64,
    /// 1-based physical line number counted from where the splitter started
    /// (blank lines count).
    pub line_no: u64,
}

#[derive(Debug)]
pub struct LineSplitter {
    partial: Vec<u8>,
    truncated: bool,
    /// Absolute offset of the next byte to be pushed.
    next_offset: u64,
    /// Absolute offset just after the last `\n` seen (blank lines included).
    consumed: u64,
    lines_seen: u64,
    max_partial_capacity: usize,
}

impl LineSplitter {
    pub fn new(start_offset: u64) -> Self {
        Self {
            partial: Vec::new(),
            truncated: false,
            next_offset: start_offset,
            consumed: start_offset,
            lines_seen: 0,
            max_partial_capacity: 0,
        }
    }

    /// Offset just after the last complete line, blank lines included. Never
    /// covers the held-back partial line. This is the durable cursor value.
    pub fn consumed_offset(&self) -> u64 {
        self.consumed
    }

    /// Offset of the next byte to push (`consumed_offset` + `partial_len`
    /// unless an overlong line was truncated).
    pub fn next_offset(&self) -> u64 {
        self.next_offset
    }

    /// Bytes of the held-back incomplete line.
    pub fn partial_len(&self) -> usize {
        self.partial.len()
    }

    /// High-water mark of the partial-line buffer capacity, for memory tests.
    pub fn max_partial_capacity(&self) -> usize {
        self.max_partial_capacity
    }

    /// The held-back partial line, decoded lossily (EOF handling by callers).
    pub fn take_partial(&mut self) -> Option<SplitLine> {
        if self.partial.is_empty() {
            return None;
        }
        self.lines_seen += 1;
        let text = decode(&self.partial);
        self.partial.clear();
        self.truncated = false;
        self.consumed = self.next_offset;
        if text.trim().is_empty() {
            None
        } else {
            Some(SplitLine {
                text,
                end_offset: self.next_offset,
                line_no: self.lines_seen,
            })
        }
    }

    /// Feed bytes; complete lines are appended to `out`.
    pub fn push(&mut self, chunk: &[u8], out: &mut Vec<SplitLine>) {
        let chunk_start = self.next_offset;
        self.next_offset += chunk.len() as u64;
        let mut start = 0usize;
        while let Some(rel) = chunk[start..].iter().position(|&b| b == b'\n') {
            let end = start + rel;
            self.lines_seen += 1;
            let end_offset = chunk_start + end as u64 + 1;
            self.consumed = end_offset;
            let text = if self.partial.is_empty() && !self.truncated {
                decode(&chunk[start..end.min(start + MAX_LINE_BYTES)])
            } else {
                self.append(&chunk[start..end]);
                let t = decode(&self.partial);
                self.partial.clear();
                self.truncated = false;
                t
            };
            if !text.trim().is_empty() {
                out.push(SplitLine {
                    text,
                    end_offset,
                    line_no: self.lines_seen,
                });
            }
            start = end + 1;
        }
        if start < chunk.len() {
            self.append(&chunk[start..]);
        }
    }

    fn append(&mut self, bytes: &[u8]) {
        if self.truncated {
            return;
        }
        let room = MAX_LINE_BYTES.saturating_sub(self.partial.len());
        if bytes.len() > room {
            self.partial.extend_from_slice(&bytes[..room]);
            self.truncated = true;
        } else {
            self.partial.extend_from_slice(bytes);
        }
        self.max_partial_capacity = self.max_partial_capacity.max(self.partial.capacity());
    }
}

fn decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(chunks: &[&[u8]]) -> (Vec<SplitLine>, LineSplitter) {
        let mut s = LineSplitter::new(0);
        let mut out = Vec::new();
        for c in chunks {
            s.push(c, &mut out);
        }
        (out, s)
    }

    #[test]
    fn basic_rules() {
        let (out, s) = run(&[b"a\r\n\r\n  \nb\nc"]);
        let t: Vec<_> = out.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(t, ["a", "b"]);
        assert_eq!(out[1].end_offset, 10);
        assert_eq!(out[1].line_no, 4);
        assert_eq!(s.consumed_offset(), 10);
        assert_eq!(s.partial_len(), 1);
        assert_eq!(s.next_offset(), 11);
    }

    #[test]
    fn only_one_cr_stripped() {
        let (out, _) = run(&[b"a\r\r\n"]);
        assert_eq!(out[0].text, "a\r");
    }

    #[test]
    fn cr_lf_split_between_chunks() {
        let (out, _) = run(&[b"a\r", b"\nb\n"]);
        assert_eq!(out[0].text, "a");
        assert_eq!(out[0].end_offset, 3);
    }

    #[test]
    fn overlong_line_is_bounded() {
        let big = vec![b'x'; MAX_LINE_BYTES * 3];
        let mut s = LineSplitter::new(0);
        let mut out = Vec::new();
        for c in big.chunks(4096) {
            s.push(c, &mut out);
        }
        s.push(b"\nok\n", &mut out);
        assert_eq!(out[0].text.len(), MAX_LINE_BYTES);
        assert_eq!(out[1].text, "ok");
        assert_eq!(out[1].end_offset, (MAX_LINE_BYTES * 3 + 4) as u64);
        assert!(s.max_partial_capacity() <= MAX_LINE_BYTES * 2);
    }
}
