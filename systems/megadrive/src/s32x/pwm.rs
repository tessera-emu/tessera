//! The 32X's sound: two channels fed a sample at a time, through queues of
//! three, at a rate the game picks. The timer that tells the SH-2s to send
//! more is here too. Nothing listens to it yet: the sound is the plan's
//! step 3. The registers are as jgenesis, by jsgroth, has them.

use tessera_core::{StateError, StateReader, StateWriter};

/// The rate and the samples have twelve bits.
const BITS: u16 = 0xFFF;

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
}

impl Pwm {
    pub fn new() -> Pwm {
        Pwm { control: 0, rate: 0, queues: Default::default(), out: [0; 2], next: None, left: 16, request: false }
    }

    fn period(&self) -> u64 {
        u64::from(self.rate.wrapping_sub(1) & BITS)
    }

    /// The SH-2 cycle at which there is something to do.
    pub fn next(&self) -> u64 {
        self.next.unwrap_or(u64::MAX)
    }

    /// The next sample's time has come. Whether the timer goes off with it.
    pub fn sample(&mut self) -> bool {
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
        let went: Vec<bool> = (0..18).map(|_| p.sample()).collect();
        assert_eq!((went[15], went[17], went.iter().filter(|w| **w).count()), (true, true, 2));
        assert_eq!((p.out, p.request, p.next()), ([4, 0], true, 1146 + 18 * 1046));
        p.write(0, 0, true, 0);
        assert_eq!((p.request, p.next()), (false, u64::MAX));
    }
}
