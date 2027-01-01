//! The sound chip, Yamaha's YM2610: its registers, its two timers, which the
//! sound programs keep time by, and the mix. Ported from ymfm; see `fm.rs`.

use tessera_core::{StateError, StateReader, StateWriter};

use crate::fm::Fm;
use crate::samples::{Drums, Melody};
use crate::squares::Squares;

/// Ticks of the board's crystal in a sample: 144 of the chip's 8 MHz.
pub const SAMPLE: u64 = 432;
/// How long it takes what it's told: 192 of the chip's.
const BUSY: u64 = 576;

/// How loud the square waves are on the board, and the rest, as MAME has it.
const SQUARES: f32 = 0.84 / 32768.0;
const REST: f32 = 0.98 / 32768.0;

/// What the samples are read from: for the six channels, and the seventh.
#[derive(Clone, Copy)]
pub struct Samples<'a>(pub &'a [u8], pub &'a [u8]);

pub struct Ym2610 {
    fm: Fm,
    squares: Squares,
    drums: Drums,
    melody: Melody,
    /// Which register is next, with bit 8 for the second set.
    addr: u16,
    /// Ticks since the power came on, at the next sample.
    pub next: u64,
    busy_until: u64,
    /// Samples there were, and until each timer is up.
    count: u32,
    timers: [u16; 2],
    /// Bit 0 the first timer was up, and bit 1 the second.
    status: u8,
    /// The sample channels that got to their end, bit 7 the seventh, and
    /// those that are told of it.
    ended: u8,
    tell: u8,
    /// The seventh's as it was last seen.
    seen: bool,
    pub out: Vec<f32>,
}

impl Default for Ym2610 {
    fn default() -> Ym2610 {
        Ym2610::new()
    }
}

impl Ym2610 {
    pub fn new() -> Ym2610 {
        Ym2610 {
            fm: Fm::new(),
            squares: Squares::new(),
            drums: Drums::new(),
            melody: Melody::new(),
            addr: 0,
            next: SAMPLE,
            busy_until: 0,
            count: 0,
            timers: [0; 2],
            status: 0,
            ended: 0,
            tell: 0xBF,
            seen: false,
            out: Vec::new(),
        }
    }

    pub fn reset(&mut self) {
        let mut new = Ym2610::new();
        std::mem::swap(&mut new.fm, &mut self.fm);
        std::mem::swap(&mut new.squares, &mut self.squares);
        new.fm.reset();
        new.squares.reset();
        (new.next, new.count) = (self.next, self.count);
        new.out = std::mem::take(&mut self.out);
        *self = new;
    }

    /// Whether it asks for the Z80.
    pub fn interrupt(&self) -> bool {
        self.status != 0
    }

    fn period(&self, timer: usize) -> u16 {
        let regs = &self.fm.regs;
        if timer == 0 {
            1024 - (u16::from(regs[0x24]) << 2 | u16::from(regs[0x25] & 3))
        } else {
            16 * (256 - u16::from(regs[0x26]))
        }
    }

    pub fn run_to(&mut self, clock: u64, samples: Samples) {
        while self.next <= clock {
            self.next += SAMPLE;
            let ([left, right], squares) = self.sample(samples);
            let squares = squares as f32 * SQUARES;
            self.out.push(left as f32 * REST + squares);
            self.out.push(right as f32 * REST + squares);
        }
    }

    /// The next sample: the two sides, and the square waves on both.
    pub fn sample(&mut self, samples: Samples) -> ([i32; 2], i32) {
        for timer in 0..2 {
            let mode = self.fm.regs[0x27];
            if mode >> timer & 1 == 0 {
                continue;
            }
            self.timers[timer] = self.timers[timer].saturating_sub(1);
            if self.timers[timer] == 0 {
                self.timers[timer] = self.period(timer);
                self.status |= mode >> 2 & 1 << timer;
                if timer == 0 {
                    self.fm.timer();
                }
            }
        }
        self.count = self.count.wrapping_add(1);
        let (mut out, third) = self.fm.run();
        if third {
            self.ended |= self.drums.run(samples.0);
        }
        self.melody.run(samples.1);
        if self.melody.ended != self.seen {
            self.seen = self.melody.ended;
            self.ended = self.ended & 0x7F | u8::from(self.seen) << 7;
        }
        self.drums.add_to(&mut out);
        self.melody.add_to(&mut out);
        (out.map(|v| v.clamp(-32768, 32767)), self.squares.run())
    }

    pub fn read(&self, port: u16, clock: u64) -> u8 {
        match port & 3 {
            0 => self.status | u8::from(clock < self.busy_until) << 7,
            1 if self.addr < 0xE => self.squares.regs[usize::from(self.addr)],
            1 if self.addr < 0x10 => 0xFF,
            // Which chip it is.
            1 if self.addr == 0xFF => 1,
            2 => self.ended & self.tell,
            _ => 0,
        }
    }

    pub fn write(&mut self, port: u16, value: u8, clock: u64) {
        let second = port >> 1 & 1;
        if port & 1 == 0 {
            self.addr = second << 8 | u16::from(value);
            return;
        }
        if self.addr >> 8 != second {
            return;
        }
        self.busy_until = clock + BUSY;
        let at = usize::from(self.addr);
        match at {
            0..0xE => self.squares.write(at, value),
            // It can only play from its own memory.
            0x10 => self.melody.write(0, value),
            0x11..0x1C if at != 0x18 => self.melody.write(at - 0x10, value),
            0x1C => {
                self.tell = !value & 0xBF;
                self.ended &= !(value & 0xBF);
                self.melody.ended &= value & 0x80 == 0;
            }
            0x27 => {
                self.status &= !(value >> 4 & 3);
                let started = value & !self.fm.regs[0x27];
                self.fm.write(at, value);
                if started & 1 != 0 {
                    self.timers[0] = self.period(0);
                }
                if started & 2 != 0 {
                    // Its sixteens of samples go on by themselves.
                    self.timers[1] = self.period(1) - (self.count & 15) as u16;
                }
            }
            0x1D..0x100 | 0x130.. => self.fm.write(at, value),
            0x100..0x130 => self.drums.write(at - 0x100, value),
            _ => {}
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        self.fm.save_state(w);
        self.squares.save_state(w);
        self.drums.save_state(w);
        self.melody.save_state(w);
        w.u16(self.addr);
        w.u64(self.next);
        w.u64(self.busy_until);
        w.u32(self.count);
        self.timers.iter().for_each(|t| w.u16(*t));
        w.u8(self.status);
        w.u8(self.ended);
        w.u8(self.tell);
        w.bool(self.seen);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.fm.load_state(r)?;
        self.squares.load_state(r)?;
        self.drums.load_state(r)?;
        self.melody.load_state(r)?;
        self.addr = r.u16()? & 0x1FF;
        self.next = r.u64()?;
        self.busy_until = r.u64()?;
        self.count = r.u32()?;
        for timer in &mut self.timers {
            *timer = r.u16()?;
        }
        self.status = r.u8()?;
        self.ended = r.u8()?;
        self.tell = r.u8()?;
        self.seen = r.bool()?;
        self.out.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_timer_asks_when_it_is_up_and_starts_over() {
        let mut ym = Ym2610::new();
        let set = |ym: &mut Ym2610, reg: u8, value: u8| {
            ym.write(0, reg, 0);
            ym.write(1, value, 0);
        };
        // Ten samples for the first, and 32 for the second.
        set(&mut ym, 0x24, 0xFD);
        set(&mut ym, 0x25, 2);
        set(&mut ym, 0x26, 254);
        set(&mut ym, 0x27, 0x0F);
        ym.run_to(9 * SAMPLE, Samples(&[], &[]));
        assert!(!ym.interrupt());
        ym.run_to(10 * SAMPLE, Samples(&[], &[]));
        assert_eq!(ym.read(0, 10 * SAMPLE), 1);
        set(&mut ym, 0x27, 0x1F);
        assert!(!ym.interrupt());
        ym.run_to(20 * SAMPLE, Samples(&[], &[]));
        assert_eq!(ym.status, 1);
        ym.run_to(32 * SAMPLE, Samples(&[], &[]));
        assert_eq!(ym.status, 3);
    }
}
