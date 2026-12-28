//! The Satellaview itself: the unit under the console, which the BS-X
//! cartridge speaks to through `$2188-$219F`. It received the broadcast;
//! here it is a receiver with nothing in the air, and a clock.
//!
//! After bsnes's (`sfc/expansion/satellaview`, GPL-3.0-or-later), which
//! keeps what is written and answers for the time and little else.

use tessera_core::{StateError, StateReader, StateWriter};

/// The first of its registers, and how many there are.
const BASE: u16 = 0x2188;
const COUNT: usize = 0x18;

#[derive(Clone, Default, PartialEq, Debug)]
pub struct BaseUnit {
    regs: [u8; COUNT],
    /// Which byte of the time the next read of `$2192` gives, of 18.
    turn: u8,
    /// The time, taken as the first byte is read: seconds, minutes, hours.
    time: [u8; 3],
}

impl BaseUnit {
    pub fn power(&mut self) {
        *self = Self::default();
    }

    /// Whether an address in the lower banks is the unit's.
    pub fn has(a: u16) -> bool {
        (BASE..BASE + COUNT as u16).contains(&a)
    }

    fn reg(&mut self, a: u16) -> &mut u8 {
        &mut self.regs[(a - BASE) as usize]
    }

    /// A read, at `now` seconds since 1970: `None` where nothing answers.
    pub fn read(&mut self, a: u16, now: u64) -> Option<u8> {
        Some(match a {
            0x2188 | 0x2189 | 0x218A | 0x218C | 0x218E | 0x218F | 0x2190 | 0x2194 | 0x2196 | 0x2197 | 0x2199 => *self.reg(a),
            0x2192 => {
                let turn = self.turn;
                self.turn = (turn + 1) % 18;
                if turn == 0 {
                    self.time = [(now % 60) as u8, (now / 60 % 60) as u8, (now / 3600 % 24) as u8];
                }
                match turn {
                    5 | 6 => 1,
                    10..=12 => self.time[turn as usize - 10],
                    _ => 0,
                }
            }
            0x2193 => *self.reg(a) & !0x0C,
            _ => return None,
        })
    }

    pub fn write(&mut self, a: u16, value: u8) {
        match a {
            0x2188 | 0x2189 | 0x218A | 0x218B | 0x218C | 0x218E | 0x2193 | 0x2194 | 0x2197 | 0x2199 => *self.reg(a) = value,
            0x218F => {
                let (e, f) = (*self.reg(0x218E), *self.reg(0x218F));
                *self.reg(0x218E) = f.wrapping_sub(e >> 1);
                *self.reg(0x218F) = f >> 1;
            }
            0x2191 => {
                *self.reg(a) = value;
                self.turn = 0;
            }
            0x2192 => *self.reg(0x2190) = 0x80,
            _ => {}
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&self.regs);
        w.u8(self.turn);
        w.bytes(&self.time);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes_into(&mut self.regs)?;
        self.turn = r.u8()? % 18;
        r.bytes_into(&mut self.time)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_comes_in_eighteen_reads() {
        let mut unit = BaseUnit::default();
        // 13:46:40 on a day in 2001.
        let now = 1_000_000_000;
        let bytes: Vec<u8> = (0..18).map(|_| unit.read(0x2192, now).unwrap()).collect();
        assert_eq!(bytes, [0, 0, 0, 0, 0, 1, 1, 0, 0, 0, 40, 46, 1, 0, 0, 0, 0, 0]);
        // The time is the one it was at the first read, and a write to
        // `$2191` starts over.
        unit.read(0x2192, now);
        unit.write(0x2191, 0);
        assert_eq!((0..11).map(|_| unit.read(0x2192, now + 5).unwrap()).last(), Some(45));
    }

    #[test]
    fn what_is_written_is_read_back_where_bsnes_keeps_it() {
        let mut unit = BaseUnit::default();
        unit.write(0x2188, 0x12);
        unit.write(0x2193, 0xFF);
        unit.write(0x2192, 0);
        assert_eq!((unit.read(0x2188, 0), unit.read(0x2193, 0), unit.read(0x2190, 0), unit.read(0x218B, 0), unit.read(0x219A, 0)), (Some(0x12), Some(0xF3), Some(0x80), None, None));
        assert!(BaseUnit::has(0x2188) && BaseUnit::has(0x219F) && !BaseUnit::has(0x2187) && !BaseUnit::has(0x21A0));
    }
}
