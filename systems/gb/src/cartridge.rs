//! Cartridge header parsing and memory bank controllers.
//! Implemented: ROM-only and MBC1. MBC2/3/5 come next.

use std::fmt;

use tessera_core::{StateError, StateReader, StateWriter};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CartridgeError {
    TooSmall(usize),
    BadHeaderChecksum { expected: u8, computed: u8 },
}

impl fmt::Display for CartridgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooSmall(n) => write!(f, "ROM is only {n} bytes; a header needs at least 0x150"),
            Self::BadHeaderChecksum { expected, computed } => write!(
                f,
                "header checksum mismatch (header says {expected:#04x}, computed {computed:#04x})"
            ),
        }
    }
}

impl std::error::Error for CartridgeError {}

#[derive(Debug, Clone)]
pub struct Header {
    pub title: String,
    pub cartridge_type: u8,
    pub rom_banks: u32,
    pub ram_bytes: u32,
    pub cgb_flag: u8,
}

impl Header {
    pub fn mapper_name(&self) -> &'static str {
        match self.cartridge_type {
            0x00 => "ROM only",
            0x01..=0x03 => "MBC1",
            0x05 | 0x06 => "MBC2",
            0x0F..=0x13 => "MBC3",
            0x19..=0x1E => "MBC5",
            _ => "unknown",
        }
    }

    /// Whether the cartridge keeps its RAM (and RTC) alive with a battery.
    pub fn has_battery(&self) -> bool {
        matches!(self.cartridge_type, 0x03 | 0x06 | 0x09 | 0x0D | 0x0F | 0x10 | 0x13 | 0x1B | 0x1E | 0x22 | 0xFF)
    }
}

/// Memory bank controller state.
#[derive(Debug, Clone)]
enum Mapper {
    /// ROM-only carts, and mappers not implemented yet (mapped flat).
    None,
    Mbc1 {
        /// 5-bit ROM bank register (0 is treated as 1 for the switchable window).
        rom_bank: u8,
        /// 2-bit register: upper ROM bank bits, or the RAM bank in mode 1.
        upper: u8,
        ram_enabled: bool,
        /// 0 = simple banking, 1 = advanced (upper bits also affect 0x0000 and RAM).
        mode: u8,
    },
}

#[derive(Debug, Clone)]
pub struct Cartridge {
    pub header: Header,
    rom: Vec<u8>,
    ram: Vec<u8>,
    mapper: Mapper,
}

impl Cartridge {
    pub fn from_bytes(rom: Vec<u8>) -> Result<Self, CartridgeError> {
        if rom.len() < 0x150 {
            return Err(CartridgeError::TooSmall(rom.len()));
        }

        let computed = rom[0x134..=0x14C].iter().fold(0u8, |acc, &b| acc.wrapping_sub(b).wrapping_sub(1));
        if computed != rom[0x14D] {
            return Err(CartridgeError::BadHeaderChecksum { expected: rom[0x14D], computed });
        }

        let title_bytes = &rom[0x134..0x144];
        let end = title_bytes.iter().position(|&b| b == 0 || b >= 0x80).unwrap_or(title_bytes.len());
        let title = String::from_utf8_lossy(&title_bytes[..end]).trim().to_string();

        let ram_bytes = match rom[0x149] {
            0x02 => 8 * 1024,
            0x03 => 32 * 1024,
            0x04 => 128 * 1024,
            0x05 => 64 * 1024,
            _ => 0,
        };

        let header = Header {
            title,
            cartridge_type: rom[0x147],
            rom_banks: 2u32 << rom[0x148].min(8),
            ram_bytes,
            cgb_flag: rom[0x143],
        };
        let mapper = match header.cartridge_type {
            0x01..=0x03 => Mapper::Mbc1 { rom_bank: 1, upper: 0, ram_enabled: false, mode: 0 },
            _ => Mapper::None,
        };
        // Uninitialised SRAM on real carts reads mostly 0xFF.
        Ok(Self { ram: vec![0xFF; ram_bytes as usize], header, rom, mapper })
    }

    /// Cartridge RAM (battery-backed on some carts).
    pub fn ram(&self) -> &[u8] {
        &self.ram
    }

    pub fn ram_mut(&mut self) -> &mut [u8] {
        &mut self.ram
    }

    /// Restore cartridge RAM from a save file. Files from other emulators
    /// sometimes carry extra bytes (e.g. an appended RTC block), so a longer
    /// file is accepted and truncated; a shorter one is rejected.
    pub fn load_ram(&mut self, data: &[u8]) -> Result<(), String> {
        if data.len() < self.ram.len() {
            return Err(format!("save file is {} bytes; this cartridge has {} bytes of RAM", data.len(), self.ram.len()));
        }
        let n = self.ram.len();
        self.ram.copy_from_slice(&data[..n]);
        Ok(())
    }

    fn rom_at(&self, offset: usize) -> u8 {
        // ROM sizes are powers of two, so bank numbers wrap like address lines.
        self.rom[offset % self.rom.len()]
    }

    /// Offset into cart RAM for `addr`, or `None` if RAM is absent/disabled.
    fn ram_offset(&self, addr: u16) -> Option<usize> {
        if self.ram.is_empty() {
            return None;
        }
        let bank = match self.mapper {
            Mapper::None => 0,
            Mapper::Mbc1 { ram_enabled: false, .. } => return None,
            Mapper::Mbc1 { upper, mode, .. } => if mode == 1 { upper as usize } else { 0 },
        };
        Some((bank * 0x2000 + (addr - 0xA000) as usize) % self.ram.len())
    }

    pub fn read(&self, addr: u16) -> u8 {
        match (addr, &self.mapper) {
            (0x0000..=0x7FFF, Mapper::None) => self.rom_at(addr as usize),
            (0x0000..=0x3FFF, &Mapper::Mbc1 { upper, mode, .. }) => {
                let bank = if mode == 1 { (upper as usize) << 5 } else { 0 };
                self.rom_at(bank * 0x4000 + addr as usize)
            }
            (0x4000..=0x7FFF, &Mapper::Mbc1 { rom_bank, upper, .. }) => {
                let bank = ((upper as usize) << 5) | rom_bank.max(1) as usize;
                self.rom_at(bank * 0x4000 + (addr - 0x4000) as usize)
            }
            (0xA000..=0xBFFF, _) => self.ram_offset(addr).map_or(0xFF, |o| self.ram[o]),
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, addr: u16, value: u8) {
        match (addr, &mut self.mapper) {
            (0xA000..=0xBFFF, _) => {
                if let Some(o) = self.ram_offset(addr) {
                    self.ram[o] = value;
                }
            }
            (_, Mapper::None) => {}
            (0x0000..=0x1FFF, Mapper::Mbc1 { ram_enabled, .. }) => *ram_enabled = value & 0x0F == 0x0A,
            (0x2000..=0x3FFF, Mapper::Mbc1 { rom_bank, .. }) => *rom_bank = value & 0x1F,
            (0x4000..=0x5FFF, Mapper::Mbc1 { upper, .. }) => *upper = value & 0x03,
            (0x6000..=0x7FFF, Mapper::Mbc1 { mode, .. }) => *mode = value & 0x01,
            _ => {}
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.blob(&self.ram);
        if let Mapper::Mbc1 { rom_bank, upper, ram_enabled, mode } = self.mapper {
            w.u8(rom_bank);
            w.u8(upper);
            w.bool(ram_enabled);
            w.u8(mode);
        }
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let ram = r.blob()?;
        if ram.len() == self.ram.len() {
            self.ram.copy_from_slice(ram);
        }
        if let Mapper::Mbc1 { rom_bank, upper, ram_enabled, mode } = &mut self.mapper {
            *rom_bank = r.u8()?;
            *upper = r.u8()?;
            *ram_enabled = r.bool()?;
            *mode = r.u8()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rom_with_title(title: &[u8]) -> Vec<u8> {
        let mut rom = vec![0u8; 0x8000];
        rom[0x134..0x134 + title.len()].copy_from_slice(title);
        let sum = rom[0x134..=0x14C].iter().fold(0u8, |a, &b| a.wrapping_sub(b).wrapping_sub(1));
        rom[0x14D] = sum;
        rom
    }

    #[test]
    fn parses_header() {
        let cart = Cartridge::from_bytes(rom_with_title(b"TESSERA")).unwrap();
        assert_eq!(cart.header.title, "TESSERA");
        assert_eq!(cart.header.mapper_name(), "ROM only");
        assert_eq!(cart.header.rom_banks, 2);
    }

    #[test]
    fn mbc1_switches_rom_banks() {
        let mut rom = rom_with_title(b"BANKS");
        rom.resize(0x4000 * 8, 0);
        rom[0x147] = 0x01;
        rom[0x14D] = rom[0x134..=0x14C].iter().fold(0u8, |a, &b| a.wrapping_sub(b).wrapping_sub(1));
        for bank in 0..8 {
            rom[bank * 0x4000 + 0x10] = bank as u8;
        }
        let mut cart = Cartridge::from_bytes(rom).unwrap();
        assert_eq!(cart.read(0x4010), 1, "bank 0 in the switchable window reads as bank 1");
        cart.write(0x2000, 5);
        assert_eq!(cart.read(0x4010), 5);
        cart.write(0x2000, 0);
        assert_eq!(cart.read(0x4010), 1);
        assert_eq!(cart.read(0x0010), 0);
    }

    #[test]
    fn rejects_bad_checksum() {
        let mut rom = rom_with_title(b"X");
        rom[0x14D] ^= 0xFF;
        assert!(matches!(Cartridge::from_bytes(rom), Err(CartridgeError::BadHeaderChecksum { .. })));
    }
}
