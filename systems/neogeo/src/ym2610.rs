//! The sound chip, Yamaha's YM2610. So far its timers, which the sound
//! programs keep time by, and its registers: it makes no sound yet.

use tessera_core::{StateError, StateReader, StateWriter};

/// Ticks of the board's crystal in a sample: 144 of the chip's 8 MHz.
pub const SAMPLE: u64 = 432;
/// How long it takes what it's told: 192 of the chip's.
const BUSY: u64 = 576;

pub struct Ym2610 {
    regs: Box<[u8; 0x200]>,
    /// Which register is next, with bit 8 for the second set.
    addr: u16,
    /// Ticks since the power came on, at the next sample.
    pub next: u64,
    busy_until: u64,
    /// Samples until each timer is up.
    timers: [u16; 2],
    /// Bit 0 the first timer was up, and bit 1 the second.
    status: u8,
    pub out: Vec<f32>,
}

impl Ym2610 {
    pub fn new() -> Ym2610 {
        Ym2610 {
            regs: Box::new([0; 0x200]),
            addr: 0,
            next: SAMPLE,
            busy_until: 0,
            timers: [0; 2],
            status: 0,
            out: Vec::new(),
        }
    }

    pub fn reset(&mut self) {
        let (next, out) = (self.next, std::mem::take(&mut self.out));
        *self = Ym2610 {
            next,
            out,
            ..Ym2610::new()
        };
    }

    /// Whether it asks for the Z80.
    pub fn interrupt(&self) -> bool {
        self.status != 0
    }

    fn period(&self, timer: usize) -> u16 {
        if timer == 0 {
            1024 - (u16::from(self.regs[0x24]) << 2 | u16::from(self.regs[0x25] & 3))
        } else {
            16 * (256 - u16::from(self.regs[0x26]))
        }
    }

    pub fn run_to(&mut self, clock: u64) {
        while self.next <= clock {
            self.next += SAMPLE;
            for timer in 0..2 {
                if self.regs[0x27] >> timer & 1 == 0 {
                    continue;
                }
                self.timers[timer] = self.timers[timer].saturating_sub(1);
                if self.timers[timer] == 0 {
                    self.timers[timer] = self.period(timer);
                    self.status |= self.regs[0x27] >> 2 & 1 << timer;
                }
            }
            self.out.extend([0.0; 2]);
        }
    }

    pub fn read(&self, port: u16, clock: u64) -> u8 {
        match port & 3 {
            0 => self.status | u8::from(clock < self.busy_until) << 7,
            1 if self.addr < 0x10 => self.regs[usize::from(self.addr)],
            // Which chip it is.
            1 if self.addr == 0xFF => 1,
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
        if self.addr == 0x27 {
            self.status &= !(value >> 4 & 3);
            for timer in 0..2 {
                if value & !self.regs[0x27] & 1 << timer != 0 {
                    self.timers[timer] = self.period(timer);
                }
            }
        }
        self.regs[usize::from(self.addr)] = value;
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&self.regs[..]);
        w.u16(self.addr);
        w.u64(self.next);
        w.u64(self.busy_until);
        self.timers.iter().for_each(|t| w.u16(*t));
        w.u8(self.status);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes_into(&mut self.regs[..])?;
        self.addr = r.u16()? & 0x1FF;
        self.next = r.u64()?;
        self.busy_until = r.u64()?;
        for timer in &mut self.timers {
            *timer = r.u16()?;
        }
        self.status = r.u8()?;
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
        ym.run_to(9 * SAMPLE);
        assert!(!ym.interrupt());
        ym.run_to(10 * SAMPLE);
        assert_eq!(ym.read(0, 10 * SAMPLE), 1);
        set(&mut ym, 0x27, 0x1F);
        assert!(!ym.interrupt());
        ym.run_to(20 * SAMPLE);
        assert_eq!(ym.status, 1);
        ym.run_to(32 * SAMPLE);
        assert_eq!(ym.status, 3);
    }
}
