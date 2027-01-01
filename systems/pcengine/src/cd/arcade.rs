//! The Arcade Card: 2 MB behind four ports, each with a place of its own
//! that moves on by itself, and a shifter.
//!
//! By the guide to the hardware of
//! [Turbo Tests](https://github.com/drhelius/turbo-tests/wiki/Arcade-Card).

use crate::state::{Done, Io};

const SIZE: u32 = 0x20_0000;

/// A port's control register.
const MOVES: u8 = 0x01;
const OFFSET: u8 = 0x02;
const STEP_SIGNED: u8 = 0x04;
const OFFSET_SIGNED: u8 = 0x08;
const MOVES_BASE: u8 = 0x10;

/// A write so few clocks after a read is lost.
const TOO_SOON: u64 = 9;

#[derive(Debug, Clone, Copy, Default)]
struct Port {
    base: u32,
    offset: u16,
    step: u16,
    control: u8,
}

/// A 16-bit value as 24 bits are added to, signed or not.
fn wide(v: u16, signed: bool) -> u32 {
    if signed {
        i32::from(v as i16) as u32
    } else {
        v.into()
    }
}

impl Port {
    fn shift(&self) -> u32 {
        wide(self.offset, self.control & OFFSET_SIGNED != 0)
    }

    /// The address now, and go on.
    fn next(&mut self) -> usize {
        let on = |bit| self.control & bit != 0;
        let at = self
            .base
            .wrapping_add(if on(OFFSET) { self.shift() } else { 0 });
        if on(MOVES) && on(MOVES_BASE) {
            let step = wide(self.step, on(STEP_SIGNED));
            self.base = self.base.wrapping_add(step) & 0xFF_FFFF;
        } else if on(MOVES) {
            self.offset = self.offset.wrapping_add(self.step);
        }
        (at & (SIZE - 1)) as usize
    }

    fn read(&self, register: u32) -> u8 {
        let [b0, b1, b2, _] = self.base.to_le_bytes();
        let ([o0, o1], [s0, s1]) = (self.offset.to_le_bytes(), self.step.to_le_bytes());
        let all = [b0, b1, b2, o0, o1, s0, s1, self.control, 0];
        *all.get(register as usize - 2).unwrap_or(&0xFF)
    }

    fn write(&mut self, register: u32, v: u8) {
        let put = |to: &mut u16, high: bool| {
            let [l, h] = to.to_le_bytes();
            *to = u16::from_le_bytes(if high { [l, v] } else { [v, h] });
        };
        match register {
            2..=4 => {
                let mut b = self.base.to_le_bytes();
                b[register as usize - 2] = v;
                self.base = u32::from_le_bytes(b);
            }
            5 | 6 => put(&mut self.offset, register == 6),
            7 | 8 => put(&mut self.step, register == 8),
            9 => self.control = v & 0x7F,
            _ => {}
        }
        // Which write adds the offset to the base for good.
        if [0, 5, 6, 10][usize::from(self.control >> 5 & 3)] == register {
            self.base = self.base.wrapping_add(self.shift()) & 0xFF_FFFF;
        }
    }
}

#[derive(Clone)]
pub struct Arcade {
    /// Empty until something is written.
    ram: Vec<u8>,
    ports: [Port; 4],
    read_at: u64,
    value: u32,
    shift: u8,
    rotate: u8,
}

impl Arcade {
    pub fn new() -> Arcade {
        Arcade {
            ram: Vec::new(),
            ports: [Port::default(); 4],
            read_at: 0,
            value: 0,
            shift: 0,
            rotate: 0,
        }
    }

    /// The memory through a port.
    pub fn read_data(&mut self, port: u32, now: u64) -> u8 {
        self.read_at = now;
        let at = self.ports[port as usize & 3].next();
        self.ram.get(at).copied().unwrap_or(0)
    }

    pub fn write_data(&mut self, port: u32, v: u8, now: u64) {
        if now - self.read_at <= TOO_SOON {
            return;
        }
        let at = self.ports[port as usize & 3].next();
        self.ram.resize(SIZE as usize, 0);
        self.ram[at] = v;
    }

    /// The registers, from 0x1A00 of the console's page.
    pub fn read(&mut self, register: u32, now: u64) -> u8 {
        match register & 0xFF {
            r @ 0..=0x3F if r & 15 < 2 => self.read_data(r >> 4, now),
            r @ 0..=0x3F => self.ports[r as usize >> 4].read(r & 15),
            r @ 0xE0..=0xE3 => self.value.to_le_bytes()[r as usize & 3],
            0xE4 => self.shift,
            0xE5 => self.rotate,
            0xFC | 0xFD => 0,
            0xFE => 0x10,
            0xFF => 0x51,
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, register: u32, v: u8, now: u64) {
        let (left, right) = (u32::from(v & 7), 16 - u32::from(v & 15));
        match register & 0xFF {
            r @ 0..=0x3F if r & 15 < 2 => self.write_data(r >> 4, v, now),
            r @ 0..=0x3F => self.ports[r as usize >> 4].write(r & 15, v),
            r @ 0xE0..=0xE3 => {
                let mut b = self.value.to_le_bytes();
                b[r as usize & 3] = v;
                self.value = u32::from_le_bytes(b);
            }
            0xE4 => {
                self.shift = v & 15;
                self.value = if v & 8 != 0 {
                    self.value >> right
                } else {
                    self.value << left
                };
            }
            0xE5 => {
                self.rotate = v & 15;
                self.value = if v & 8 != 0 {
                    self.value.rotate_right(right)
                } else {
                    self.value.rotate_left(left)
                };
            }
            _ => {}
        }
    }

    pub fn fields(&mut self, io: &mut Io, now: u64) -> Done {
        let mut used = !self.ram.is_empty();
        io.bool(&mut used)?;
        if used {
            self.ram.resize(SIZE as usize, 0);
            io.bytes(&mut self.ram)?;
        } else {
            self.ram.clear();
        }
        for p in &mut self.ports {
            io.u32(&mut p.base)?;
            p.base &= 0xFF_FFFF;
            io.u16(&mut p.offset)?;
            io.u16(&mut p.step)?;
            io.u8(&mut p.control)?;
        }
        io.u64(&mut self.read_at)?;
        self.read_at = self.read_at.min(now);
        io.u32(&mut self.value)?;
        io.u8(&mut self.shift)?;
        io.u8(&mut self.rotate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The guide's tables.
    #[test]
    fn ports_and_the_shifter_count_as_the_guide_says() {
        for (control, base, offset, at) in [
            (0x02, 0x10, 0x8000, 0x8010),
            (0x0A, 0x10, 0x8000, 0x1F_8010),
            (0x02, 0x1F_FFFE, 3, 1),
            (0x08, 0x1234, 0x5678, 0x1234),
            (0x0A, 0xFF_0005, 0xFFF0, 0x1E_FFF5),
        ] {
            let mut p = Port {
                base,
                offset,
                step: 1,
                control,
            };
            assert_eq!(p.next(), at);
        }
        for (control, base) in [(0x11, 0x05_FFFE), (0x15, 0x02_FFFE)] {
            let mut p = Port {
                base: 0x03_0001,
                offset: 0,
                step: 0xFFFF,
                control,
            };
            (0..3).for_each(|_| _ = p.next());
            assert_eq!(p.base, base);
        }
        for (control, register, v, base) in [
            (0x20, 5, 0x56, 0x2256),
            (0x40, 6, 0x56, 0x6634),
            (0x60, 10, 0, 0x2234),
        ] {
            let mut p = Port {
                base: 0x1000,
                offset: 0x1234,
                step: 0,
                control,
            };
            p.write(register, v);
            assert_eq!(p.base, base);
        }
        for (register, v, value) in [
            (0xE4, 7, 0xE152_F980),
            (0xE4, 8, 0x0081_C2A5),
            (0xE5, 1, 0x0385_4BE7),
            (0xE5, 0xFF, 0xC0E1_52F9),
        ] {
            let mut card = Arcade::new();
            card.value = 0x81C2_A5F3;
            card.write(register, v, 100);
            assert_eq!(card.value, value, "{v}");
        }
    }
}
