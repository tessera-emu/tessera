//! Rewind buffer.
//!
//! Keeps the newest state in full and every older state as a compressed
//! delta against the state after it (XOR, then run-length encoding of the
//! zero runs). Consecutive states differ in only a few hundred bytes, so a
//! 20-second buffer for the Game Boy fits in a few megabytes. Rewinding pops
//! from the newest end, undoing one delta at a time.

use std::collections::VecDeque;

pub struct RewindBuffer {
    newest: Option<Vec<u8>>,
    /// `deltas[i]` turns state `i+1` back into state `i` (oldest first).
    deltas: VecDeque<Delta>,
    capacity: usize,
    bytes: usize,
}

enum Delta {
    /// RLE-encoded XOR against the next newer state (same length).
    Xor(Vec<u8>),
    /// Full copy, used when the state size changed.
    Full(Vec<u8>),
}

impl Delta {
    fn len(&self) -> usize {
        match self {
            Delta::Xor(v) | Delta::Full(v) => v.len(),
        }
    }
}

impl RewindBuffer {
    /// `capacity` = number of states kept (including the newest).
    pub fn new(capacity: usize) -> Self {
        Self { newest: None, deltas: VecDeque::new(), capacity, bytes: 0 }
    }

    pub fn len(&self) -> usize {
        self.deltas.len() + self.newest.is_some() as usize
    }

    pub fn is_empty(&self) -> bool {
        self.newest.is_none()
    }

    /// Approximate memory used, for diagnostics.
    pub fn memory_bytes(&self) -> usize {
        self.bytes + self.newest.as_ref().map_or(0, Vec::len)
    }

    pub fn clear(&mut self) {
        self.newest = None;
        self.deltas.clear();
        self.bytes = 0;
    }

    pub fn push(&mut self, state: Vec<u8>) {
        if self.capacity == 0 {
            return;
        }
        if let Some(prev) = self.newest.take() {
            let delta = if prev.len() == state.len() { Delta::Xor(encode_xor(&prev, &state)) } else { Delta::Full(prev) };
            self.bytes += delta.len();
            self.deltas.push_back(delta);
            while self.deltas.len() + 1 > self.capacity {
                if let Some(d) = self.deltas.pop_front() {
                    self.bytes -= d.len();
                }
            }
        }
        self.newest = Some(state);
    }

    /// Remove and return the newest state. The state before it becomes the
    /// newest, so repeated calls walk back in time.
    pub fn pop(&mut self) -> Option<Vec<u8>> {
        let newest = self.newest.take()?;
        if let Some(delta) = self.deltas.pop_back() {
            self.bytes -= delta.len();
            self.newest = Some(match delta {
                Delta::Xor(rle) => {
                    let mut prev = newest.clone();
                    apply_xor(&rle, &mut prev);
                    prev
                }
                Delta::Full(prev) => prev,
            });
        }
        Some(newest)
    }

    /// The newest state without removing it.
    pub fn peek(&self) -> Option<&[u8]> {
        self.newest.as_deref()
    }
}

/// Encode `a XOR b` as repeated `[zero_run: u32][literal_len: u32][literal]`.
fn encode_xor(a: &[u8], b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    let n = a.len();
    while i < n {
        let zero_start = i;
        while i < n && a[i] == b[i] {
            i += 1;
        }
        let lit_start = i;
        // A literal run ends at the next stretch of 8+ equal bytes, so short
        // gaps don't pay the header cost.
        while i < n {
            if a[i] == b[i] {
                let run = a[i..].iter().zip(&b[i..]).take(8).take_while(|(x, y)| x == y).count();
                if run >= 8 || i + run == n {
                    break;
                }
                i += run;
            } else {
                i += 1;
            }
        }
        out.extend_from_slice(&((lit_start - zero_start) as u32).to_le_bytes());
        out.extend_from_slice(&((i - lit_start) as u32).to_le_bytes());
        out.extend(a[lit_start..i].iter().zip(&b[lit_start..i]).map(|(x, y)| x ^ y));
    }
    out
}

fn apply_xor(rle: &[u8], target: &mut [u8]) {
    let mut r = 0;
    let mut pos = 0;
    let u32_at = |r: usize| u32::from_le_bytes(rle[r..r + 4].try_into().unwrap()) as usize;
    while r < rle.len() {
        pos += u32_at(r);
        let lit = u32_at(r + 4);
        r += 8;
        for (t, x) in target[pos..pos + lit].iter_mut().zip(&rle[r..r + lit]) {
            *t ^= x;
        }
        pos += lit;
        r += lit;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(seed: u8) -> Vec<u8> {
        let mut v = vec![0u8; 4096];
        v[100] = seed;
        v[2000..2010].fill(seed.wrapping_mul(3));
        v[4095] = seed ^ 0x55;
        v
    }

    #[test]
    fn walks_back_through_history() {
        let mut r = RewindBuffer::new(100);
        for s in 0..10 {
            r.push(state(s));
        }
        for s in (0..10).rev() {
            assert_eq!(r.pop().unwrap(), state(s));
        }
        assert!(r.pop().is_none());
    }

    #[test]
    fn capacity_drops_oldest() {
        let mut r = RewindBuffer::new(3);
        for s in 0..10 {
            r.push(state(s));
        }
        assert_eq!(r.len(), 3);
        let got: Vec<_> = std::iter::from_fn(|| r.pop()).collect();
        assert_eq!(got, [state(9), state(8), state(7)]);
    }

    #[test]
    fn deltas_are_small() {
        let mut r = RewindBuffer::new(100);
        for s in 0..50 {
            r.push(state(s));
        }
        // 49 deltas of a 4 KiB state that differs in ~12 bytes each.
        assert!(r.memory_bytes() < 4096 + 49 * 64, "{}", r.memory_bytes());
    }

    #[test]
    fn size_change_falls_back_to_full_copy() {
        let mut r = RewindBuffer::new(10);
        r.push(vec![1, 2, 3]);
        r.push(vec![4, 5]);
        assert_eq!(r.pop().unwrap(), [4, 5]);
        assert_eq!(r.pop().unwrap(), [1, 2, 3]);
    }

    #[test]
    fn xor_codec_round_trips_random_data() {
        // Deterministic pseudo-random bytes.
        let mut x = 0x1234_5678u32;
        let mut rnd = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        };
        let a: Vec<u8> = (0..5000).map(|_| rnd()).collect();
        let mut b = a.clone();
        for i in (0..5000).step_by(37) {
            b[i] = rnd();
        }
        let enc = encode_xor(&a, &b);
        let mut restored = b.clone();
        apply_xor(&enc, &mut restored);
        assert_eq!(restored, a);
    }
}
