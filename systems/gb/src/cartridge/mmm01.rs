//! MMM01 (Momotarou Collection 2, Taito Variety Pack, later Mani 4 in 1s):
//! an MBC1 with extra bank bits that a menu in the last 32 KiB of the ROM
//! sets to pick a game, then locks (Pan Docs, "MMM01").

use tessera_core::{StateError, StateReader, StateWriter};

#[derive(Debug, Clone, Default)]
pub struct Mmm01 {
    /// 0x0000: bits 0-3 RAM enable, 4-5 RAM bank mask, 6 mapped.
    ram_reg: u8,
    /// 0x2000: bits 0-4 ROM bank low, 5-6 ROM bank mid.
    rom_reg: u8,
    /// 0x4000: bits 0-1 RAM bank low, 2-3 RAM bank high, 4-5 ROM bank
    /// high, 6 MBC1 mode write lock.
    bank_reg: u8,
    /// 0x6000: bit 0 MBC1 mode, 1-5 ROM bank mask, 6 multiplex.
    mode_reg: u8,
}

impl Mmm01 {
    fn mapped(&self) -> bool {
        self.ram_reg & 0x40 != 0
    }

    pub fn ram_enabled(&self) -> bool {
        self.ram_reg & 0x0F == 0x0A
    }

    fn rom_mask(&self) -> u8 {
        // The mask's lowest bit always reads as 0.
        (self.mode_reg >> 1) & 0x1E
    }

    fn ram_mask(&self) -> u8 {
        (self.ram_reg >> 4) & 0x03
    }

    fn mode(&self) -> u8 {
        self.mode_reg & 1
    }

    fn multiplex(&self) -> bool {
        self.mode_reg & 0x40 != 0
    }

    fn rom_low(&self) -> u8 {
        self.rom_reg & 0x1F
    }

    fn rom_mid(&self) -> u8 {
        (self.rom_reg >> 5) & 3
    }

    fn ram_low(&self) -> u8 {
        self.bank_reg & 3
    }

    fn ram_high(&self) -> u8 {
        (self.bank_reg >> 2) & 3
    }

    fn rom_high(&self) -> u8 {
        (self.bank_reg >> 4) & 3
    }

    /// Write `value` over `reg`, leaving the bits in `locked` alone.
    fn merge(reg: u8, value: u8, writable: u8) -> u8 {
        (reg & !writable) | (value & writable)
    }

    pub fn write_register(&mut self, addr: u16, value: u8) {
        let mapped = self.mapped();
        match addr {
            0x0000..=0x1FFF => {
                let writable = if mapped { 0x0F } else { 0x7F };
                self.ram_reg = Self::merge(self.ram_reg, value, writable);
            }
            0x2000..=0x3FFF => {
                let low = 0x1F & !self.rom_mask();
                let writable = if mapped { low } else { low | 0x60 };
                self.rom_reg = Self::merge(self.rom_reg, value, writable);
            }
            0x4000..=0x5FFF => {
                let low = 0x03 & !self.ram_mask();
                let writable = if mapped { low } else { low | 0x7C };
                self.bank_reg = Self::merge(self.bank_reg, value, writable);
            }
            0x6000..=0x7FFF => {
                let mode = if self.bank_reg & 0x40 != 0 { 0 } else { 1 };
                let writable = if mapped { mode } else { mode | 0x7E };
                self.mode_reg = Self::merge(self.mode_reg, value, writable);
            }
            _ => {}
        }
    }

    /// Bits 19-20 of the address: ROM bank mid, or with multiplex the RAM
    /// bank low (masked in mode 0 for the first window).
    fn mid(&self, first_window: bool) -> usize {
        if !self.multiplex() {
            return self.rom_mid() as usize;
        }
        if first_window && self.mode() == 0 {
            (self.ram_low() & self.ram_mask()) as usize
        } else {
            self.ram_low() as usize
        }
    }

    /// The ROM offset of `addr` (0x0000-0x7FFF), for a ROM of `len` bytes.
    pub fn rom_offset(&self, addr: u16, len: usize) -> usize {
        if !self.mapped() {
            // The menu: always the last 32 KiB.
            return len.saturating_sub(0x8000) + addr as usize;
        }
        let low = if addr < 0x4000 {
            (self.rom_low() & self.rom_mask()) as usize
        } else if self.rom_low() & !self.rom_mask() & 0x1F == 0 {
            (self.rom_low() | 1) as usize
        } else {
            self.rom_low() as usize
        };
        let bank = low | self.mid(addr < 0x4000) << 5 | (self.rom_high() as usize) << 7;
        bank * 0x4000 + (addr & 0x3FFF) as usize
    }

    pub fn ram_bank(&self) -> usize {
        let low = if self.multiplex() {
            self.rom_mid()
        } else if self.mode() == 0 {
            self.ram_low() & self.ram_mask()
        } else {
            self.ram_low()
        };
        (low | self.ram_high() << 2) as usize
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.bytes(&[self.ram_reg, self.rom_reg, self.bank_reg, self.mode_reg]);
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let mut regs = [0u8; 4];
        r.bytes_into(&mut regs)?;
        [self.ram_reg, self.rom_reg, self.bank_reg, self.mode_reg] = regs;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_then_a_game() {
        let len = 0x80000;
        let mut m = Mmm01::default();
        assert_eq!(
            m.rom_offset(0x0100, len),
            0x78100,
            "the menu is the last 32 KiB"
        );
        assert_eq!(m.rom_offset(0x4000, len), 0x7C000);
        // The menu picks a 128 KiB game at bank 8: ROM low 8, mask 11000.
        m.write_register(0x2000, 0x08);
        m.write_register(0x6000, 0x18 << 1);
        m.write_register(0x0000, 0x40);
        assert_eq!(m.rom_offset(0x0000, len), 0x20000, "the game's bank 0");
        assert_eq!(m.rom_offset(0x4000, len), 0x24000, "bank 0 high reads as 1");
        m.write_register(0x2000, 0x1F);
        assert_eq!(
            m.rom_offset(0x4000, len),
            0x3C000,
            "the game banks within its 128 KiB"
        );
        m.write_register(0x0000, 0x00);
        assert!(m.mapped(), "mapping can't be undone");
    }
}
