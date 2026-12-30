//! The 32X's sound: two channels fed a sample at a time, through queues of
//! three, at a rate the game picks. The timer that tells the SH-2s to send
//! more is here too. The registers, and how loud it is beside the
//! console's own sound, are as jgenesis, by jsgroth, has them.

use tessera_core::{StateError, StateReader, StateWriter};

/// The rate and the samples have twelve bits.
const BITS: u16 = 0xFFF;
/// SH-2 cycles in one of the console's samples of sound: 1,008 master
/// clocks.
const SAMPLE: u64 = 432;
/// Its loudest against the console's full volume: 2 dB under all six of
/// the FM chip's voices.
const LEVEL: f32 = 0.452;
/// How much of its level is left a sample later by the filter that takes
/// away what doesn't change (20 Hz): the pulses only go one way from
/// nothing.
const KEEP: f32 = 0.99764;

#[derive(Clone, Default)]
struct Queue {
    samples: [u16; 3],
    len: u8,
}

impl Queue {
    /// Into a full one, the oldest is lost.
    fn push(&mut self, sample: u16) {
        if self.len == 3 {
            self.pop();
        }
        self.samples[self.len as usize] = sample & BITS;
        self.len += 1;
    }

    fn pop(&mut self) -> Option<u16> {
        self.len = self.len.checked_sub(1)?;
        let first = self.samples[0];
        self.samples.rotate_left(1);
        Some(first)
    }
}

#[derive(Clone)]
pub struct Pwm {
    control: u16,
    /// The SH-2 cycles in a sample, and one.
    rate: u16,
    queues: [Queue; 2],
    /// The samples being played.
    pub out: [u16; 2],
    /// The SH-2 cycle of the next sample, while a channel is on.
    next: Option<u64>,
    /// Samples to go before the timer asks for more.
    left: u8,
    /// It has asked the SH-2s' second DMA channel.
    pub request: bool,
    /// The SH-2 cycle its sound is made up to, the sum of the sample that
    /// is in, and the whole ones not taken yet.
    made: u64,
    sum: [f32; 2],
    samples: Vec<[f32; 2]>,
    /// What the filters remember: the last sample in, that with only its
    /// changes left, and that through the console's low-pass.
    last: [f32; 2],
    level: [f32; 2],
    low: [f32; 2],
}

impl Pwm {
    pub fn new() -> Pwm {
        Pwm { control: 0, rate: 0, queues: Default::default(), out: [0; 2], next: None, left: 16, request: false, made: 0, sum: [0.0; 2], samples: Vec::new(), last: [0.0; 2], level: [0.0; 2], low: [0.0; 2] }
    }

    fn period(&self) -> u64 {
        u64::from(self.rate.wrapping_sub(1) & BITS)
    }

    /// The SH-2 cycle at which there is something to do.
    pub fn next(&self) -> u64 {
        self.next.unwrap_or(u64::MAX)
    }

    /// Make the sound up to an SH-2 cycle, with what is played now.
    pub fn play(&mut self, until: u64) {
        let width = self.period().max(1) as f32;
        let side = |bits: u16, own: usize| match bits & 3 {
            1 => f32::from(self.out[own]).min(width) / width,
            2 => f32::from(self.out[own ^ 1]).min(width) / width,
            _ => 0.0,
        };
        let now = [side(self.control, 0), side(self.control >> 2, 1)];
        while self.made < until {
            let end = (self.made / SAMPLE + 1) * SAMPLE;
            let to = end.min(until);
            let part = (to - self.made) as f32 / SAMPLE as f32;
            self.made = to;
            self.sum[0] += now[0] * part;
            self.sum[1] += now[1] * part;
            if to == end {
                self.samples.push(std::mem::take(&mut self.sum));
            }
        }
    }

    /// Add it to the console's samples, pairs of left and right, through
    /// its low-pass filter if there is one.
    pub fn mix(&mut self, out: &mut [f32], filter: Option<f32>) {
        let pairs = out.len() / 2;
        for (i, out) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let new = self.samples.get(i).copied().unwrap_or(self.last);
            for side in 0..2 {
                self.level[side] = (self.level[side] + new[side] - self.last[side]) * KEEP;
                self.low[side] += (self.level[side] - self.low[side]) * filter.unwrap_or(1.0);
                // From its lowest to its highest is twice full volume.
                out[side] = (out[side] + self.low[side] * 2.0 * LEVEL).clamp(-1.0, 1.0);
            }
            self.last = new;
        }
        // The console's can be a sample behind this, but not further: it
        // starts one over when the FM chip is reset.
        let ahead = self.samples.len().saturating_sub(pairs).min(1);
        self.samples.drain(..self.samples.len() - ahead);
    }

    /// Play the next sample if its time has come at this SH-2 cycle: a
    /// program may have stopped it since that was looked up. Whether the
    /// timer goes off with it.
    pub fn sample(&mut self, now: u64) -> bool {
        if self.next() > now {
            return false;
        }
        self.play(self.next());
        self.next = self.next.map(|at| at + self.period());
        for (out, queue) in self.out.iter_mut().zip(&mut self.queues) {
            *out = queue.pop().unwrap_or(*out);
        }
        self.left = self.left.saturating_sub(1);
        if self.left > 0 {
            return false;
        }
        self.left = match self.control >> 8 & 15 {
            0 => 16,
            n => n as u8,
        };
        self.request |= self.control & 0x80 != 0;
        true
    }

    /// From 0xA15130 for the 68000 and 0x4030 for the SH-2s.
    pub fn read(&self, reg: u32) -> u16 {
        let state = |full: bool, empty: bool| u16::from(full) << 15 | u16::from(empty) << 14;
        let [l, r] = [self.queues[0].len, self.queues[1].len];
        match reg & 15 {
            0 => self.control,
            2 => self.rate,
            4 => state(l == 3, l == 0),
            6 => state(r == 3, r == 0),
            8 => state(l == 3 || r == 3, l == 0 && r == 0),
            _ => 0,
        }
    }

    /// `now` is the SH-2 cycle. The timer is the SH-2s' alone to set.
    pub fn write(&mut self, reg: u32, value: u16, sh2: bool, now: u64) {
        self.play(now);
        match reg & 15 {
            0 => {
                self.control = if sh2 { value & 0xF8F } else { self.control & 0xF80 | value & 0xF };
                self.request &= self.control & 0x80 != 0;
            }
            2 => self.rate = value & BITS,
            4 => self.queues[0].push(value),
            6 => self.queues[1].push(value),
            8 => self.queues.iter_mut().for_each(|q| q.push(value)),
            _ => {}
        }
        // Stopped with both channels off, or a sample no time long.
        let on = |bits: u16| matches!(bits & 3, 1 | 2);
        let running = (on(self.control) || on(self.control >> 2)) && self.rate != 1;
        self.next = if running { self.next.or(Some(now + self.period())) } else { None };
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u16(self.control);
        w.u16(self.rate);
        for queue in &self.queues {
            queue.samples.iter().for_each(|&s| w.u16(s));
            w.u8(queue.len);
        }
        w.u16(self.out[0]);
        w.u16(self.out[1]);
        w.bool(self.next.is_some());
        w.u64(self.next.unwrap_or(0));
        w.u8(self.left);
        w.bool(self.request);
        w.u64(self.made);
        // Between frames there is at most the sample [`Pwm::mix`] left.
        let left = self.samples.last().copied();
        w.bool(left.is_some());
        for v in [self.sum, self.last, self.level, self.low, left.unwrap_or_default()].iter().flatten() {
            w.u32(v.to_bits());
        }
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.control = r.u16()?;
        self.rate = r.u16()? & BITS;
        for queue in &mut self.queues {
            for sample in &mut queue.samples {
                *sample = r.u16()?;
            }
            queue.len = r.u8()?.min(3);
        }
        self.out = [r.u16()?, r.u16()?];
        let running = r.bool()?;
        let next = r.u64()?;
        // One that has no length would never let time pass.
        self.next = (running && self.rate != 1).then_some(next);
        self.left = r.u8()?;
        self.request = r.bool()?;
        self.made = r.u64()?;
        let one = r.bool()?;
        let mut left = [0.0; 2];
        for v in [&mut self.sum, &mut self.last, &mut self.level, &mut self.low, &mut left].into_iter().flatten() {
            *v = f32::from_bits(r.u32()?);
        }
        self.samples.clear();
        self.samples.extend(one.then_some(left));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_leave_at_the_games_rate_and_the_timer_counts_them() {
        let mut p = Pwm::new();
        p.write(2, 1047, true, 0);
        assert_eq!(p.next(), u64::MAX, "off until a channel has a side");
        p.write(0, 0x0285, true, 100);
        assert_eq!(p.next(), 1146);
        p.write(0, 0xF05, false, 200);
        assert_eq!((p.read(0), p.next()), (0x285, 1146), "the timer isn't the 68000's");
        for s in 1..=4 {
            p.write(4, s, true, 0);
        }
        assert_eq!((p.read(4), p.read(6), p.read(8)), (0x8000, 0x4000, 0x8000));
        let went: Vec<bool> = (0..18).map(|_| p.sample(p.next())).collect();
        assert_eq!((went[15], went[17], went.iter().filter(|w| **w).count()), (true, true, 2));
        assert_eq!((p.out, p.request, p.next()), ([4, 0], true, 1146 + 18 * 1046));
        p.write(0, 0, true, 0);
        assert_eq!((p.request, p.next()), (false, u64::MAX));
        assert!(!p.sample(1 << 40), "stopped");
    }

    #[test]
    fn its_sound_is_as_high_as_the_pulses_are_wide_and_settles_to_nothing() {
        let mut p = Pwm::new();
        p.write(2, 1001, true, 0);
        p.write(0, 5, true, 0);
        p.play(SAMPLE * 10);
        p.write(4, 1000, true, SAMPLE * 10);
        p.write(6, 500, true, SAMPLE * 10);
        while p.next() < SAMPLE * 60_000 {
            p.sample(p.next());
        }
        p.play(SAMPLE * 60_000);
        assert_eq!(p.samples.len(), 60_000);
        let mut out = vec![0.0; 120_000];
        p.mix(&mut out, None);
        assert_eq!(out[..20], [0.0; 20]);
        let (left, right) = (out[30], out[31]);
        assert!(left > 0.8 && left < 2.0 * LEVEL && (left - 2.0 * right).abs() < 0.001, "{left} {right}");
        assert!(out[119_998].abs() < 0.001, "{}", out[119_998]);
    }

    #[test]
    fn a_saved_state_keeps_the_sample_that_is_left_over() {
        let mut p = Pwm::new();
        p.write(2, 1001, true, 0);
        p.write(0, 5, true, 0);
        p.write(8, 700, true, 0);
        p.sample(p.next());
        p.play(SAMPLE * 11);
        p.mix(&mut [0.0; 20], None);
        assert_eq!(p.samples.len(), 1);
        let mut w = StateWriter::new();
        p.save_state(&mut w);
        let mut q = Pwm::new();
        q.load_state(&mut StateReader::new(&w.into_bytes())).unwrap();
        let next = |p: &mut Pwm| {
            let mut out = [0.0; 20];
            p.play(SAMPLE * 21);
            p.mix(&mut out, None);
            out
        };
        assert_eq!(next(&mut p), next(&mut q));
    }
}
