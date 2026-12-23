//! Rewind buffer.
//!
//! Keeps the newest state in full and every older state as a compressed
//! delta against the state after it (XOR, then run-length encoding of the
//! zero runs). Consecutive states differ in only a few hundred bytes, so a
//! 20-second buffer for the Game Boy fits in a few megabytes. Rewinding pops
//! from the newest end, undoing one delta at a time.
//!
//! States needn't be the same length (a system's queues fill and empty):
//! the part they share is XORed, and the older state's extra bytes kept as
//! they are. A cap on memory drops the oldest states first, so a game whose
//! states differ a lot rewinds less far instead of filling memory.

use std::collections::VecDeque;

pub struct RewindBuffer {
    newest: Option<Vec<u8>>,
    /// `deltas[i]` turns state `i+1` back into state `i` (oldest first).
    deltas: VecDeque<Delta>,
    capacity: usize,
    max_bytes: usize,
    bytes: usize,
    /// The newest state's buffer once a delta replaces it, for the next.
    spare: Vec<u8>,
}

/// The most memory a rewind buffer keeps by default: 20 seconds of a
/// PlayStation movie can take more, and a phone has little to spare.
pub const DEFAULT_MAX_BYTES: usize = 128 << 20;

/// Turns a state back into the one before it.
struct Delta {
    /// The older state's length.
    len: usize,
    /// RLE-encoded XOR of the two states, over the length they share.
    xor: Vec<u8>,
    /// The older state's bytes past the newer one's end, if it was longer.
    tail: Vec<u8>,
}

impl Delta {
    fn new(older: &[u8], newer: &[u8]) -> Self {
        let shared = older.len().min(newer.len());
        Self {
            len: older.len(),
            xor: encode_xor(&older[..shared], &newer[..shared]),
            tail: older[shared..].to_vec(),
        }
    }

    fn undo(&self, mut state: Vec<u8>) -> Vec<u8> {
        state.truncate(self.len);
        apply_xor(&self.xor, &mut state);
        state.extend_from_slice(&self.tail);
        state
    }

    fn len(&self) -> usize {
        self.xor.len() + self.tail.len() + std::mem::size_of::<Self>()
    }
}

impl RewindBuffer {
    /// `capacity` = number of states kept (including the newest), in at
    /// most [`DEFAULT_MAX_BYTES`].
    pub fn new(capacity: usize) -> Self {
        Self::with_max_bytes(capacity, DEFAULT_MAX_BYTES)
    }

    /// `capacity` states (including the newest), or fewer if they'd take
    /// more than `max_bytes`. The newest is always kept.
    pub fn with_max_bytes(capacity: usize, max_bytes: usize) -> Self {
        Self { newest: None, deltas: VecDeque::new(), capacity, max_bytes, bytes: 0, spare: Vec::new() }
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
            let delta = Delta::new(&prev, &state);
            self.bytes += delta.len();
            self.deltas.push_back(delta);
            self.spare = prev;
        }
        while self.deltas.len() + 1 > self.capacity || (self.memory_with(&state) > self.max_bytes && !self.deltas.is_empty()) {
            if let Some(d) = self.deltas.pop_front() {
                self.bytes -= d.len();
            }
        }
        self.newest = Some(state);
    }

    fn memory_with(&self, newest: &[u8]) -> usize {
        self.bytes + newest.len()
    }

    /// Remove and return the newest state. The state before it becomes the
    /// newest, so repeated calls walk back in time.
    pub fn pop(&mut self) -> Option<Vec<u8>> {
        let newest = self.newest.take()?;
        if let Some(delta) = self.deltas.pop_back() {
            self.bytes -= delta.len();
            self.newest = Some(delta.undo(newest.clone()));
        }
        Some(newest)
    }

    /// A buffer to write the next state into: the one the last push
    /// replaced, so states as big as the PlayStation's don't each allocate.
    pub fn take_spare(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.spare)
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
        // Whole chunks first: compared as slices, they vectorize.
        while i + 64 <= n && a[i..i + 64] == b[i..i + 64] {
            i += 64;
        }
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
        // 49 deltas of a 4 KiB state that differs in ~12 bytes each (and
        // each delta's own few dozen bytes).
        assert!(r.memory_bytes() < 4096 + 49 * 128, "{}", r.memory_bytes());
    }

    #[test]
    fn states_of_other_lengths_walk_back() {
        let mut r = RewindBuffer::new(10);
        for s in [vec![1, 2, 3], vec![4, 5], vec![4, 5, 6, 7], vec![], vec![9]] {
            r.push(s);
        }
        let got: Vec<_> = std::iter::from_fn(|| r.pop()).collect();
        assert_eq!(got, [vec![9], vec![], vec![4, 5, 6, 7], vec![4, 5], vec![1, 2, 3]]);
    }

    #[test]
    fn a_change_of_length_keeps_the_delta_small() {
        // A queue at the end of a big state grows and shrinks: the shared
        // part still compares, as the PlayStation's states need.
        let mut r = RewindBuffer::new(100);
        let mut s = state(0);
        for i in 0..50u8 {
            s.truncate(4096);
            s[100] = i;
            s.extend(std::iter::repeat_n(i, (i % 7) as usize * 10));
            r.push(s.clone());
        }
        assert!(r.memory_bytes() < 4096 + 70 + 49 * 200, "{}", r.memory_bytes());
    }

    #[test]
    fn memory_is_capped() {
        // Every state differs everywhere: each delta is about a state's size.
        let mut r = RewindBuffer::with_max_bytes(100, 10_000);
        for i in 0..50u8 {
            r.push(vec![i; 1000]);
        }
        assert!(r.memory_bytes() <= 10_000, "{}", r.memory_bytes());
        assert!(r.len() >= 5, "{}", r.len());
        assert_eq!(r.pop().unwrap(), vec![49; 1000]);
        assert_eq!(r.pop().unwrap(), vec![48; 1000]);
    }

    #[test]
    fn the_newest_stays_however_big() {
        let mut r = RewindBuffer::with_max_bytes(100, 10);
        r.push(vec![1; 1000]);
        r.push(vec![2; 1000]);
        assert_eq!(r.len(), 1);
        assert_eq!(r.pop().unwrap(), vec![2; 1000]);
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
