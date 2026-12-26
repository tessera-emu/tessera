//! The cartridge: its ROM, its save memory, and where the board's wiring
//! puts each in the processor's 24 bits of address. The boards with no
//! chip of their own, so far.

use crate::header::{Header, Map};

#[derive(Clone)]
pub struct Cart {
    pub header: Header,
    rom: Vec<u8>,
    pub ram: Vec<u8>,
    /// Cheats' changes to the ROM: where, and the byte that was there.
    patched: Vec<(usize, u8)>,
}

/// Why a file can't be played.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotAGame;

impl std::fmt::Display for NotAGame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the file has no Super Nintendo header")
    }
}

impl std::error::Error for NotAGame {}

impl Cart {
    /// From a game's file, with or without a copier's header.
    pub fn from_bytes(file: &[u8]) -> Result<Self, NotAGame> {
        let header = Header::parse(file).ok_or(NotAGame)?;
        let rom = file[header.copier..].to_vec();
        // Save memory starts as a new battery leaves it.
        let ram = vec![0xFF; header.ram];
        Ok(Self { header, rom, ram, patched: Vec::new() })
    }

    /// Where an address past the ROM's end lands: each smaller piece of a
    /// ROM that isn't a power of two is repeated to fill the space.
    fn mirror(mut addr: usize, mut size: usize) -> usize {
        if size == 0 {
            return 0;
        }
        let (mut base, mut mask) = (0, 1 << 23);
        while addr >= size {
            while addr & mask == 0 {
                mask >>= 1;
            }
            addr -= mask;
            if size > mask {
                size -= mask;
                base += mask;
            }
            mask >>= 1;
        }
        base + addr
    }

    /// Where in the ROM or the save memory an address is, if anywhere.
    pub(crate) fn place(&self, bank: u8, addr: u16) -> Option<(bool, usize)> {
        let rom = |at: usize| Some((false, Self::mirror(at, self.rom.len())));
        let low = bank & 0x7F;
        match self.header.map {
            Map::LoRom => {
                if addr < 0x8000 {
                    if low >= 0x70 && !self.ram.is_empty() {
                        return Some((true, ((low as usize - 0x70) << 15 | addr as usize) % self.ram.len()));
                    }
                    if low < 0x40 {
                        return None;
                    }
                }
                rom((low as usize) << 15 | addr as usize & 0x7FFF)
            }
            Map::HiRom | Map::ExHiRom => {
                if low < 0x40 && addr < 0x8000 {
                    if addr >= 0x6000 && low >= 0x20 && !self.ram.is_empty() {
                        return Some((true, ((low as usize & 0x1F) << 13 | addr as usize & 0x1FFF) % self.ram.len()));
                    }
                    return None;
                }
                // A ROM past 4 MiB has its second half in the lower banks.
                let far = if self.header.map == Map::ExHiRom && bank < 0x80 { 0x40_0000 } else { 0 };
                rom(far | (low as usize & 0x3F) << 16 | addr as usize)
            }
        }
    }

    /// Have the ROM read as these bytes at these places, and as itself
    /// everywhere else.
    pub(crate) fn set_rom_patches(&mut self, patches: &[(usize, u8)]) {
        for (at, old) in self.patched.drain(..).rev() {
            self.rom[at] = old;
        }
        for &(at, value) in patches {
            self.patched.push((at, self.rom[at]));
            self.rom[at] = value;
        }
    }

    pub fn read(&self, bank: u8, addr: u16) -> Option<u8> {
        let (ram, at) = self.place(bank, addr)?;
        Some(if ram { self.ram[at] } else { self.rom[at] })
    }

    pub fn write(&mut self, bank: u8, addr: u16, value: u8) {
        if let Some((true, at)) = self.place(bank, addr) {
            self.ram[at] = value;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rom_that_is_not_a_power_of_two_repeats_its_last_piece() {
        // 3 units of a quarter: the fourth quarter is the third again.
        assert_eq!(Cart::mirror(0x30_0000, 0x30_0000), 0x20_0000);
        assert_eq!(Cart::mirror(0x40_0000, 0x30_0000), 0);
        assert_eq!(Cart::mirror(0x12_3456, 0x10_0000), 0x02_3456);
    }
}
