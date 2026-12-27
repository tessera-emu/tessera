//! The cartridge: its ROM, its save memory, and where the board's wiring
//! puts each in the processor's 24 bits of address. The boards with no
//! chip of their own, the Super FX's, and the SA-1's.

use tessera_core::{StateError, StateReader, StateWriter};

use crate::header::{Chip, Header, Map};
use crate::sa1::{Pak, Sa1};
use crate::superfx::{Memory, SuperFx};

#[derive(Clone)]
pub struct Cart {
    pub header: Header,
    rom: Vec<u8>,
    pub ram: Vec<u8>,
    /// Cheats' changes to the ROM: where, and the byte that was there.
    patched: Vec<(usize, u8)>,
    /// The Super FX, in a cartridge that has one.
    pub fx: Option<Box<SuperFx>>,
    pub sa1: Option<Box<Sa1>>,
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
        let fx = (header.chip == Some(Chip::SuperFx)).then(|| Box::new(SuperFx::new(crate::bus::Bus::chip_clock(header.is_pal()), !header.mario_chip())));
        let sa1 = (header.chip == Some(Chip::Sa1)).then(|| Box::new(Sa1::new(header.is_pal())));
        Ok(Self { header, rom, ram, patched: Vec::new(), fx, sa1 })
    }

    /// Whether the cartridge's chip, if it has one, is one this core has.
    pub fn playable(&self) -> bool {
        matches!(self.header.chip, None | Some(Chip::SuperFx | Chip::Sa1))
    }

    /// The power coming on, or the reset button, as the chip sees it.
    pub fn power(&mut self) {
        if let Some(fx) = &mut self.fx {
            fx.power();
        }
        if let Some(sa1) = &mut self.sa1 {
            sa1.power();
        }
    }

    /// Whether the cartridge has a processor of its own, which runs
    /// beside the console's.
    pub(crate) fn has_processor(&self) -> bool {
        self.fx.is_some() || self.sa1.is_some()
    }

    /// The console's clock went on: the chip's goes on with it. `mar` is
    /// the address the console's bus last carried.
    pub(crate) fn run_chip(&mut self, clocks: u64, mar: u32) {
        if let Some(fx) = &mut self.fx {
            fx.run(clocks, &mut Memory::new(&self.rom, &mut self.ram));
        }
        if let Some(sa1) = &mut self.sa1 {
            sa1.run(clocks, mar, &mut Pak { rom: &self.rom, ram: &mut self.ram });
        }
    }

    /// Whether the chip is asking the console for an interrupt.
    pub(crate) fn irq(&mut self) -> bool {
        if let Some(sa1) = &mut self.sa1 {
            return sa1.irq(&mut Pak { rom: &self.rom, ram: &mut self.ram });
        }
        self.fx.as_ref().is_some_and(|fx| fx.irq())
    }

    /// Have the chip done with all the console's time so far: before
    /// anything looks at the memory it shares.
    pub(crate) fn settle(&mut self) {
        if let Some(sa1) = &mut self.sa1 {
            sa1.catch_up(&mut Pak { rom: &self.rom, ram: &mut self.ram });
        }
    }

    /// The console's region changed, and its clock with it.
    pub(crate) fn set_region(&mut self, pal: bool) {
        if let Some(fx) = &mut self.fx {
            fx.set_console_rate(crate::bus::Bus::chip_clock(pal));
        }
        if let Some(sa1) = &mut self.sa1 {
            sa1.set_pal(pal);
        }
    }

    /// The console's read on an SA-1's board, if the address is the
    /// cartridge's: `mdr`, what the bus last carried, where nothing
    /// answers.
    pub(crate) fn sa1_read(&mut self, addr: u32, mdr: u8) -> Option<u8> {
        let sa1 = self.sa1.as_mut()?;
        Some(sa1.read(addr, &mut Pak { rom: &self.rom, ram: &mut self.ram })?.unwrap_or(mdr))
    }

    /// The console's write on an SA-1's board: whether the address was
    /// the cartridge's.
    pub(crate) fn sa1_write(&mut self, addr: u32, value: u8) -> bool {
        match &mut self.sa1 {
            Some(sa1) => sa1.write(addr, value, &mut Pak { rom: &self.rom, ram: &mut self.ram }),
            None => false,
        }
    }

    /// The Super FX's board, as bsnes has it: the ROM in the lower banks
    /// as a LoROM and whole from `$40`, the RAM's first 8 KiB at `$6000`
    /// and all of it at `$70`.
    fn place_fx(&self, bank: u8, addr: u16) -> Option<(bool, usize)> {
        let rom = |at: usize| Some((false, Self::mirror(at, self.rom.len())));
        let ram = |at: usize| (!self.ram.is_empty()).then(|| (true, at % self.ram.len()));
        match (bank & 0x7F, addr) {
            (0x00..=0x3F, 0x8000..=0xFFFF) => rom((bank as usize) << 15 | addr as usize & 0x7FFF),
            (0x00..=0x3F, 0x6000..=0x7FFF) => ram(addr as usize & 0x1FFF),
            (0x40..=0x5F, _) => rom((bank as usize) << 16 | addr as usize),
            (0x70..=0x71, _) => ram((bank as usize & 1) << 16 | addr as usize),
            _ => None,
        }
    }

    pub(crate) fn save_state(&self, w: &mut StateWriter) {
        if let Some(fx) = &self.fx {
            fx.save_state(w);
        }
        if let Some(sa1) = &self.sa1 {
            sa1.save_state(w);
        }
    }

    pub(crate) fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        if let Some(fx) = &mut self.fx {
            fx.load_state(r)?;
        }
        if let Some(sa1) = &mut self.sa1 {
            sa1.load_state(r)?;
        }
        Ok(())
    }

    /// Where an address past the ROM's end lands: each smaller piece of a
    /// ROM that isn't a power of two is repeated to fill the space.
    pub(crate) fn mirror(mut addr: usize, mut size: usize) -> usize {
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
        if self.fx.is_some() {
            return self.place_fx(bank, addr);
        }
        if self.sa1.is_some() {
            // The chip does its own wiring.
            return None;
        }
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
        // While the chip runs with the ROM or the RAM, the console finds
        // the chip's own vectors in the one and nothing in the other.
        if let Some(fx) = &self.fx {
            if ram && fx.has_ram() {
                return None;
            }
            if !ram && fx.has_rom() {
                return Some(SuperFx::vector(at));
            }
        }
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
