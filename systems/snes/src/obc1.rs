//! The OBC1, in Metal Combat alone: a chip between the console and the
//! cartridge's memory that keeps a sprite table there, so the game writes
//! a sprite's four bytes and its two spare bits through five registers.
//!
//! After bsnes's (`sfc/coprocessor/obc1`, GPL-3.0-or-later).

use tessera_core::{StateError, StateReader, StateWriter};

#[derive(Clone, Default)]
pub struct Obc1 {
    /// Where in the memory the table is.
    base: u16,
    /// The sprite the registers speak of.
    sprite: u16,
    /// Where in its byte that sprite's two spare bits are.
    shift: u8,
}

impl Obc1 {
    /// The chip's settings are kept in the memory itself, which a battery
    /// holds: the power coming on reads them back.
    pub fn power(&mut self, ram: &[u8]) {
        self.set_base(peek(ram, 0x1FF5));
        self.set_sprite(peek(ram, 0x1FF6));
    }

    fn set_base(&mut self, value: u8) {
        self.base = if value & 1 != 0 { 0x1800 } else { 0x1C00 };
    }

    fn set_sprite(&mut self, value: u8) {
        self.sprite = (value & 0x7F) as u16;
        self.shift = (value & 3) << 1;
    }

    /// Where the sprite's bytes are, and where its spare bits are.
    fn bytes(&self) -> u16 {
        self.base + (self.sprite << 2)
    }

    fn bits(&self) -> u16 {
        self.base + (self.sprite >> 2) + 0x200
    }

    pub fn read(&self, addr: u16, ram: &[u8]) -> u8 {
        let addr = addr & 0x1FFF;
        match addr {
            0x1FF0..=0x1FF3 => peek(ram, self.bytes() + (addr & 3)),
            0x1FF4 => peek(ram, self.bits()),
            _ => peek(ram, addr),
        }
    }

    pub fn write(&mut self, addr: u16, value: u8, ram: &mut [u8]) {
        let addr = addr & 0x1FFF;
        match addr {
            0x1FF0..=0x1FF3 => poke(ram, self.bytes() + (addr & 3), value),
            0x1FF4 => {
                let old = peek(ram, self.bits());
                poke(ram, self.bits(), old & !(3 << self.shift) | (value & 3) << self.shift);
            }
            _ => {
                match addr {
                    0x1FF5 => self.set_base(value),
                    0x1FF6 => self.set_sprite(value),
                    _ => {}
                }
                poke(ram, addr, value);
            }
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u16(self.base);
        w.u16(self.sprite);
        w.u8(self.shift);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.base = r.u16()?;
        self.sprite = r.u16()?;
        self.shift = r.u8()?;
        Ok(())
    }
}

fn peek(ram: &[u8], addr: u16) -> u8 {
    ram.get(addr as usize & 0x1FFF).copied().unwrap_or(0)
}

fn poke(ram: &mut [u8], addr: u16, value: u8) {
    if let Some(byte) = ram.get_mut(addr as usize & 0x1FFF) {
        *byte = value;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sprite_is_written_through_the_registers() {
        let mut ram = vec![0; 0x2000];
        let mut chip = Obc1::default();
        chip.power(&ram);
        // Sprite 5 of the table at $1800.
        chip.write(0x7FF5, 1, &mut ram);
        chip.write(0x7FF6, 5, &mut ram);
        for (i, value) in [0x11, 0x22, 0x33, 0x44].into_iter().enumerate() {
            chip.write(0x7FF0 + i as u16, value, &mut ram);
        }
        assert_eq!(ram[0x1814..0x1818], [0x11, 0x22, 0x33, 0x44]);
        assert_eq!(chip.read(0x7FF2, &ram), 0x33);
        // Its spare bits are the second pair of the second byte.
        ram[0x1A01] = 0xFF;
        chip.write(0x7FF4, 0b10, &mut ram);
        assert_eq!(ram[0x1A01], 0b1111_1011);
        assert_eq!(chip.read(0x7FF4, &ram), 0b1111_1011);
        // Anywhere else is the memory itself.
        chip.write(0x6123, 0x5A, &mut ram);
        assert_eq!((ram[0x0123], chip.read(0x6123, &ram)), (0x5A, 0x5A));
    }

    #[test]
    fn the_settings_come_back_from_the_memory() {
        let mut ram = vec![0; 0x2000];
        (ram[0x1FF5], ram[0x1FF6]) = (0, 0x7F);
        let mut chip = Obc1::default();
        chip.power(&ram);
        chip.write(0x7FF0, 0x99, &mut ram);
        assert_eq!(ram[0x1C00 + 0x7F * 4], 0x99);
    }
}
