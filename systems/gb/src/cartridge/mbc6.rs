//! MBC6 (Net de Get: Minigame @ 100): two 8 KiB ROM-or-flash windows, two
//! 4 KiB RAM windows, and a 1 MiB MX29F008 flash chip the game downloads
//! minigames into (Pan Docs, "MBC6").
//!
//! The flash is saved after the cartridge RAM. Programming and erasing
//! finish at once, so the status byte always reads "done" (bit 7).

use tessera_core::{StateError, StateReader, StateWriter};

pub const FLASH_SIZE: usize = 0x10_0000;
const SECTOR: usize = 0x2_0000;
const DONE: u8 = 0x80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flash {
    Read,
    /// The unlock cycles so far: 1 after 0xAA at 0x5555, 2 after 0x55 at
    /// 0x2AAA; `prefix` is the command that came before a second unlock.
    Unlock(u8),
    Id,
    /// Erase/program/protect underway or done: reads return status.
    Status,
    Program,
    ProgramHidden,
    ReadHidden,
}

#[derive(Debug, Clone)]
pub struct Mbc6 {
    pub ram_enabled: bool,
    ram_bank: [u8; 2],
    rom_bank: [u8; 2],
    is_flash: [bool; 2],
    flash_enabled: bool,
    /// 0x1000: lets sector 0 and the hidden region be erased and programmed.
    flash_writable: bool,
    sector0_protected: bool,
    flash: Vec<u8>,
    hidden: [u8; 256],
    state: Flash,
    /// The command given after the first unlock (0x80 or 0x60 lead to a
    /// second unlock and command).
    prefix: u8,
}

impl Default for Mbc6 {
    fn default() -> Self {
        Self {
            ram_enabled: false,
            ram_bank: [0, 0],
            rom_bank: [0, 0],
            is_flash: [false, false],
            flash_enabled: false,
            flash_writable: false,
            sector0_protected: false,
            flash: vec![0xFF; FLASH_SIZE],
            hidden: [0xFF; 256],
            state: Flash::Read,
            prefix: 0,
        }
    }
}

impl Mbc6 {
    pub fn flash(&self) -> &[u8] {
        &self.flash
    }

    pub fn load_flash(&mut self, data: &[u8]) {
        let n = data.len().min(FLASH_SIZE);
        self.flash[..n].copy_from_slice(&data[..n]);
    }

    /// Offset into cart RAM for 0xA000-0xBFFF: 4 KiB banks.
    pub fn ram_offset(&self, addr: u16) -> Option<usize> {
        if !self.ram_enabled {
            return None;
        }
        let half = (addr >= 0xB000) as usize;
        Some(self.ram_bank[half] as usize * 0x1000 + (addr & 0x0FFF) as usize)
    }

    pub fn write_register(&mut self, addr: u16, value: u8) {
        match addr {
            0x0000..=0x03FF => self.ram_enabled = value == 0x0A,
            0x0400..=0x07FF => self.ram_bank[0] = value & 0x07,
            0x0800..=0x0BFF => self.ram_bank[1] = value & 0x07,
            0x0C00..=0x0FFF => self.flash_enabled = value & 1 != 0,
            0x1000 => self.flash_writable = value & 1 != 0,
            0x2000..=0x27FF => self.rom_bank[0] = value & 0x7F,
            0x2800..=0x2FFF => self.is_flash[0] = value == 0x08,
            0x3000..=0x37FF => self.rom_bank[1] = value & 0x7F,
            0x3800..=0x3FFF => self.is_flash[1] = value == 0x08,
            0x4000..=0x7FFF => {
                let half = (addr >= 0x6000) as usize;
                if self.is_flash[half] && self.flash_enabled {
                    let at = self.rom_bank[half] as usize * 0x2000 + (addr & 0x1FFF) as usize;
                    self.flash_write(at, value);
                }
            }
            _ => {}
        }
    }

    /// A read of 0x4000-0x7FFF.
    pub fn read_rom(&self, addr: u16, rom: &[u8]) -> u8 {
        let half = (addr >= 0x6000) as usize;
        let at = self.rom_bank[half] as usize * 0x2000 + (addr & 0x1FFF) as usize;
        if !self.is_flash[half] {
            return rom[at % rom.len()];
        }
        if !self.flash_enabled {
            return 0xFF;
        }
        match self.state {
            Flash::Id => match at & 0xFF {
                0 => 0xC2,
                1 => 0x81,
                _ => 0xFF,
            },
            Flash::Status | Flash::Program | Flash::ProgramHidden => {
                DONE | (self.sector0_protected as u8) << 1
            }
            Flash::ReadHidden => self.hidden[at & 0xFF],
            _ => self.flash[at % FLASH_SIZE],
        }
    }

    fn sector0_open(&self) -> bool {
        self.flash_writable && !self.sector0_protected
    }

    fn flash_write(&mut self, at: usize, value: u8) {
        if value == 0xF0 && !matches!(self.state, Flash::Program | Flash::ProgramHidden) {
            self.state = Flash::Read;
            return;
        }
        match self.state {
            Flash::Program => {
                if value == 0xF0 {
                    self.state = Flash::Read;
                } else if at / SECTOR != 0 || self.sector0_open() {
                    // Programming only clears bits; erasing sets them.
                    self.flash[at % FLASH_SIZE] &= value;
                }
            }
            Flash::ProgramHidden => {
                if value == 0xF0 {
                    self.state = Flash::Read;
                } else {
                    self.hidden[at & 0xFF] &= value;
                }
            }
            Flash::Read | Flash::Id | Flash::Status | Flash::ReadHidden
                if at == 0x5555 && value == 0xAA =>
            {
                self.prefix = 0;
                self.state = Flash::Unlock(1);
            }
            Flash::Unlock(1) if at == 0x2AAA && value == 0x55 => self.state = Flash::Unlock(2),
            Flash::Unlock(2) => self.command(at, value),
            // A second unlock after 0x80 or 0x60.
            Flash::Unlock(3) if at == 0x5555 && value == 0xAA => self.state = Flash::Unlock(4),
            Flash::Unlock(4) if at == 0x2AAA && value == 0x55 => self.state = Flash::Unlock(5),
            Flash::Unlock(5) => self.second_command(at, value),
            _ => self.state = Flash::Read,
        }
    }

    fn command(&mut self, at: usize, value: u8) {
        self.state = match (at, value) {
            (0x5555, 0x80 | 0x60 | 0x77) => {
                self.prefix = value;
                Flash::Unlock(3)
            }
            (0x5555, 0x90) => Flash::Id,
            (0x5555, 0xA0) => Flash::Program,
            _ => Flash::Read,
        };
    }

    fn second_command(&mut self, at: usize, value: u8) {
        self.state = match (self.prefix, value) {
            // Erase a sector (the address picks it), or the whole chip.
            (0x80, 0x30) => {
                let sector = at % FLASH_SIZE / SECTOR;
                if sector != 0 || self.sector0_open() {
                    self.flash[sector * SECTOR..(sector + 1) * SECTOR].fill(0xFF);
                }
                Flash::Status
            }
            (0x80, 0x10) if at == 0x5555 => {
                let from = if self.sector0_open() { 0 } else { SECTOR };
                self.flash[from..].fill(0xFF);
                Flash::Status
            }
            (0x60, 0x04) if at == 0x5555 && self.flash_writable => {
                self.hidden.fill(0xFF);
                Flash::Status
            }
            (0x60, 0xE0) if at == 0x5555 && self.flash_writable => Flash::ProgramHidden,
            (0x60, 0x40) if at == 0x5555 && self.flash_writable => {
                self.sector0_protected = false;
                Flash::Status
            }
            (0x60, 0x20) if at == 0x5555 && self.flash_writable => {
                self.sector0_protected = true;
                Flash::Status
            }
            (0x77, 0x77) if at == 0x5555 => Flash::ReadHidden,
            _ => Flash::Read,
        };
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.bool(self.ram_enabled);
        w.bytes(&self.ram_bank);
        w.bytes(&self.rom_bank);
        w.bool(self.is_flash[0]);
        w.bool(self.is_flash[1]);
        w.bool(self.flash_enabled);
        w.bool(self.flash_writable);
        w.bool(self.sector0_protected);
        w.blob(&self.flash);
        w.bytes(&self.hidden);
        let (state, n) = match self.state {
            Flash::Read => (0, 0),
            Flash::Unlock(n) => (1, n),
            Flash::Id => (2, 0),
            Flash::Status => (3, 0),
            Flash::Program => (4, 0),
            Flash::ProgramHidden => (5, 0),
            Flash::ReadHidden => (6, 0),
        };
        w.u8(state);
        w.u8(n);
        w.u8(self.prefix);
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.ram_enabled = r.bool()?;
        r.bytes_into(&mut self.ram_bank)?;
        r.bytes_into(&mut self.rom_bank)?;
        self.is_flash = [r.bool()?, r.bool()?];
        self.flash_enabled = r.bool()?;
        self.flash_writable = r.bool()?;
        self.sector0_protected = r.bool()?;
        let flash = r.blob()?;
        self.load_flash(flash);
        r.bytes_into(&mut self.hidden)?;
        let (state, n) = (r.u8()?, r.u8()?);
        self.state = match state {
            1 => Flash::Unlock(n),
            2 => Flash::Id,
            3 => Flash::Status,
            4 => Flash::Program,
            5 => Flash::ProgramHidden,
            6 => Flash::ReadHidden,
            _ => Flash::Read,
        };
        self.prefix = r.u8()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Write `value` at flash address `at` through window A.
    fn poke(m: &mut Mbc6, rom: &[u8], at: usize, value: u8) {
        m.write_register(0x2000, (at / 0x2000) as u8);
        m.write_register(0x4000 + (at % 0x2000) as u16, value);
        let _ = rom;
    }

    fn unlock(m: &mut Mbc6, rom: &[u8], cmd: u8) {
        poke(m, rom, 0x5555, 0xAA);
        poke(m, rom, 0x2AAA, 0x55);
        poke(m, rom, 0x5555, cmd);
    }

    fn peek(m: &mut Mbc6, rom: &[u8], at: usize) -> u8 {
        m.write_register(0x2000, (at / 0x2000) as u8);
        m.read_rom(0x4000 + (at % 0x2000) as u16, rom)
    }

    #[test]
    fn flash_erases_programs_and_identifies() {
        let rom = vec![0x11u8; 0x10_0000];
        let mut m = Mbc6::default();
        m.write_register(0x2800, 0x08);
        assert_eq!(
            peek(&mut m, &rom, 0x20000),
            0xFF,
            "flash disabled reads open bus"
        );
        m.write_register(0x0C00, 1);
        unlock(&mut m, &rom, 0x90);
        assert_eq!((peek(&mut m, &rom, 0), peek(&mut m, &rom, 1)), (0xC2, 0x81));
        poke(&mut m, &rom, 0, 0xF0);

        unlock(&mut m, &rom, 0xA0);
        poke(&mut m, &rom, 0x20010, 0x3C);
        assert_eq!(
            peek(&mut m, &rom, 0x20010) & DONE,
            DONE,
            "status while programming"
        );
        poke(&mut m, &rom, 0x20010, 0xF0);
        assert_eq!(peek(&mut m, &rom, 0x20010), 0x3C);

        // Sector 0 stays protected without the write-enable bit.
        unlock(&mut m, &rom, 0xA0);
        poke(&mut m, &rom, 0x10, 0x00);
        poke(&mut m, &rom, 0x10, 0xF0);
        assert_eq!(peek(&mut m, &rom, 0x10), 0xFF);

        unlock(&mut m, &rom, 0x80);
        poke(&mut m, &rom, 0x5555, 0xAA);
        poke(&mut m, &rom, 0x2AAA, 0x55);
        poke(&mut m, &rom, 0x20000, 0x30);
        poke(&mut m, &rom, 0, 0xF0);
        assert_eq!(peek(&mut m, &rom, 0x20010), 0xFF, "sector erased");

        m.write_register(0x2800, 0x00);
        assert_eq!(peek(&mut m, &rom, 0x20010), 0x11, "window back on ROM");
    }

    #[test]
    fn ram_windows_bank_separately() {
        let mut m = Mbc6::default();
        assert_eq!(m.ram_offset(0xA000), None);
        m.write_register(0x0000, 0x0A);
        m.write_register(0x0400, 2);
        m.write_register(0x0800, 5);
        assert_eq!(m.ram_offset(0xA010), Some(0x2010));
        assert_eq!(m.ram_offset(0xB010), Some(0x5010));
    }
}
