//! The BS-X cartridge's board (`BSC-1A5B9P-01`): a megabyte of ROM with
//! the Satellaview's town in it, 512 KiB of memory that downloads are
//! copied to, a slot for a memory pack, and the MCC, a chip that decides
//! which of the three is where.
//!
//! The MCC has fourteen settings of one bit each, one to a bank at
//! `$00-$0D:5000`. A write is held until bit 7 is written to `$0E:5000`,
//! when all of them take hold at once: a program can't otherwise change
//! the memory it is running from.
//!
//! After bsnes's (`sfc/coprocessor/mcc`, GPL-3.0-or-later).

use tessera_core::{StateError, StateReader, StateWriter};

use crate::bsmemory::Pack;
use crate::cart::Cart;
use crate::satellaview::BaseUnit;

/// The memory downloads run from.
pub const PSRAM: usize = 0x8_0000;

// The settings, by the bank each is written at.
/// How the memory is laid out: 0 as a LoROM, 1 as a HiROM.
const MAPPING: u16 = 1 << 2;
const PSRAM_LOW: u16 = 1 << 3;
const PSRAM_HIGH: u16 = 1 << 4;
/// Two bits: which of four places the memory is at.
const PSRAM_PLACE: u16 = 3 << 5;
const ROM_LOW: u16 = 1 << 7;
const ROM_HIGH: u16 = 1 << 8;
/// A second slot, which this board doesn't have: where it would be,
/// nothing answers.
const EX_LOW: u16 = 1 << 9;
const EX_HIGH: u16 = 1 << 10;
const EX_PLACE: u16 = 1 << 11;
/// Whether the console's writes reach the pack.
const PACK_WRITES: u16 = 1 << 12;
/// The pack's pin, which lets its locked blocks be written.
const PACK_PIN: u16 = 1 << 13;
/// As the power leaves them.
const POWER: u16 = MAPPING | PSRAM_LOW | PSRAM_PLACE | ROM_LOW | ROM_HIGH | EX_LOW | EX_PLACE;

/// As the BS-X cartridge leaves them when it starts a download that runs
/// where it is in the pack: its own ROM gone, and the memory out of the
/// way at `$60` or `$70`. Read from the cartridge's own program doing it,
/// for nineteen downloads (`crates/loader/examples/bsx_trace.rs`).
const IN_PLACE: u16 = PSRAM_LOW | PSRAM_PLACE | EX_LOW | EX_PLACE;
/// And for one it copied to the memory first: the memory where a
/// cartridge's ROM would be, in both halves, and the pack open to writes.
const COPIED: u16 = PSRAM_LOW | PSRAM_HIGH | EX_LOW | EX_PLACE | PACK_WRITES | PACK_PIN;

/// What an address reaches.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum At {
    Rom(usize),
    Psram(usize),
    Pack(u32),
    Nothing,
}

#[derive(Clone)]
pub struct Bsx {
    /// The settings as written, and as they stand.
    written: u16,
    set: u16,
    /// A bit that is kept and does nothing known.
    irq_enable: bool,
    pub psram: Vec<u8>,
    pub pack: Option<Pack>,
    /// The pack as it was put in, for a save state to start from.
    pack_file: Vec<u8>,
    pub unit: BaseUnit,
    /// The console's clock, ticks a second: the pack keeps time by it.
    rate: u64,
    /// The settings a download is handed over with ([`Self::hand_over`]).
    start: u16,
    /// Whether that download is copied to the memory as it starts, and
    /// which of the pack's 128 KiB blocks are its own: bit n for block n,
    /// none for all of them.
    copied: bool,
    blocks: u32,
}

impl Bsx {
    pub fn new(rate: u32) -> Self {
        Self { written: POWER, set: POWER, irq_enable: false, psram: vec![0; PSRAM], pack: None, pack_file: Vec::new(), unit: BaseUnit::default(), rate: rate as u64, start: POWER, copied: false, blocks: 0 }
    }

    /// The board with the pack in `file` in its slot, ready to start the
    /// pack's first download as the cartridge's program would
    /// ([`Self::hand_over`]): wired as a HiROM or not, and copied to the
    /// memory or run where it is. `blocks` is which of the pack's blocks
    /// the download has, as its header says.
    pub fn started(rate: u32, file: &[u8], hirom: bool, copied: bool, blocks: u32) -> Self {
        let mut bsx = Self::new(rate);
        bsx.blocks = blocks;
        bsx.start = if copied { COPIED } else { IN_PLACE } | if hirom { MAPPING } else { 0 };
        bsx.copied = copied;
        bsx.set_pack(Some(file));
        bsx
    }

    /// Do what the BS-X cartridge's program does last on starting a
    /// download: copy it to the memory if it is one that is copied, and
    /// set the chip for it.
    pub fn hand_over(&mut self) {
        if self.copied {
            // The download's blocks one after another, wherever in the
            // pack they are.
            let block = crate::pack::BLOCK;
            let whole = self.pack_file.len() / block;
            let own = |n: &usize| self.blocks == 0 || *n < 32 && self.blocks >> n & 1 != 0;
            for (to, from) in (0..whole).filter(own).take(PSRAM / block).enumerate() {
                self.psram[to * block..(to + 1) * block].copy_from_slice(&self.pack_file[from * block..(from + 1) * block]);
            }
        }
        self.written = self.start;
        self.commit();
    }

    /// The settings as they stand: bit n is the one written at bank n.
    pub fn settings(&self) -> u16 {
        self.set
    }

    /// Put a memory pack in the slot, or take it out.
    pub fn set_pack(&mut self, file: Option<&[u8]>) {
        self.pack_file = file.map_or(Vec::new(), <[u8]>::to_vec);
        self.pack = file.map(Pack::flash);
        // Its episodes are "BS ZELDA" and a number; the later *Inishie no
        // Sekiban* has another title, and keeps a time of its own.
        self.unit.zelda = file.is_some_and(|file| crate::PackHeader::parse(file).is_some_and(|h| file[h.at + 0x10..].starts_with(b"BS ZELDA")));
        self.commit();
    }

    /// The power coming on, or the reset button. The memory keeps what
    /// it held.
    pub fn power(&mut self) {
        self.written = POWER;
        self.irq_enable = false;
        self.commit();
        if let Some(pack) = &mut self.pack {
            pack.power();
        }
        self.unit.power();
    }

    pub fn set_rate(&mut self, rate: u32) {
        self.rate = rate as u64;
    }

    fn commit(&mut self) {
        self.set = self.written;
        if let Some(pack) = &mut self.pack {
            pack.set_writable(self.set & PACK_PIN != 0);
        }
    }

    /// Time passing, in ticks of the console's clock.
    pub fn run(&mut self, clocks: u64) {
        if let Some(pack) = &mut self.pack {
            pack.step(clocks, self.rate);
        }
    }

    /// Whether an address is one of the settings: `$00-$0F:5000-5FFF`.
    fn is_setting(addr: u32) -> bool {
        addr & 0xF0_F000 == 0x00_5000
    }

    /// Whether an address is among those the chip decides.
    fn is_wired(addr: u32) -> bool {
        let (bank, a) = ((addr >> 16) as u8, addr as u16);
        if bank & 0x40 == 0 { a >= 0x8000 || bank & 0x20 != 0 && a >= 0x6000 } else { bank & 0x7F < 0x7E || bank >= 0x80 }
    }

    /// What is at an address the chip decides, as the settings stand.
    fn at(&self, addr: u32) -> At {
        let r = self.set;
        let on = |bit: u16| r & bit != 0;
        let high = addr & 0x80_0000 != 0;
        // Each test below is of the lower half of the banks, with the
        // upper half's settings looked at for the upper half.
        let a = addr & 0x7F_FFFF;
        let lo = (a & 0x3F_0000) >> 1 | a & 0x7FFF;
        if on(if high { ROM_HIGH } else { ROM_LOW }) && a & 0x40_8000 == 0x00_8000 {
            return At::Rom(lo as usize);
        }
        let hirom = on(MAPPING);
        if on(if high { PSRAM_HIGH } else { PSRAM_LOW }) {
            let place = (r & PSRAM_PLACE) >> 5;
            if !hirom {
                let there = match place {
                    0 => a & 0x70_8000 == 0x00_8000,
                    1 => a & 0x70_8000 == 0x20_8000,
                    2 => a & 0x70_0000 == 0x40_0000,
                    _ => a & 0x70_0000 == 0x60_0000,
                };
                // And always in the lower half of `$70` and on.
                if there || a & 0x70_8000 == 0x70_0000 {
                    return At::Psram(((a & 0x0F_0000) >> 1 | a & 0x7FFF) as usize);
                }
            } else {
                let place = place as u32;
                if a & 0x78_8000 == place << 20 | 0x8000 || a & 0x78_0000 == 0x40_0000 | place << 20 {
                    return At::Psram((a & 0x07_FFFF) as usize);
                }
                if a & 0x60_E000 == 0x20_6000 {
                    return At::Psram(((a & 0x3F_0000) >> 3 | a & 0x1FFF) as usize);
                }
            }
        }
        if on(if high { EX_HIGH } else { EX_LOW }) {
            let second = on(EX_PLACE);
            let there = if !hirom {
                if second { a & 0x60_0000 == 0x40_0000 } else { a & 0x60_8000 == 0x00_8000 }
            } else if second {
                a & 0x70_8000 == 0x20_8000 || a & 0x70_0000 == 0x60_0000
            } else {
                a & 0x70_8000 == 0x00_8000 || a & 0x70_0000 == 0x40_0000
            };
            if there {
                return At::Nothing;
            }
        }
        // The pack is wherever nothing else is.
        if self.pack.is_some() && (a & 0x40_8000 == 0x00_8000 || a & 0x40_0000 != 0) {
            return At::Pack(if hirom { a & 0x3F_FFFF } else { lo });
        }
        At::Nothing
    }

    /// The console's read, if the address is the board's: `mdr` is what
    /// the bus last carried, `now` the time in seconds since 1970.
    pub fn read(&mut self, addr: u32, rom: &[u8], ram: &[u8], mdr: u8, now: u64) -> Option<u8> {
        let (bank, a) = ((addr >> 16) as u8, addr as u16);
        if bank & 0x40 == 0 && BaseUnit::has(a) {
            return self.unit.read(a, now);
        }
        if Self::is_setting(addr) {
            let bit = match bank & 15 {
                1 => self.irq_enable,
                n @ 2..=13 => self.set & (1 << n) != 0,
                _ => false,
            };
            return Some((bit as u8) << 7);
        }
        // The save memory: 4 KiB in each of eight banks.
        if (0x10..=0x17).contains(&bank) && a & 0xF000 == 0x5000 {
            return Some(ram.get((bank as usize & 7) << 12 | a as usize & 0xFFF).copied().unwrap_or(mdr));
        }
        if !Self::is_wired(addr) {
            return None;
        }
        Some(match self.at(addr) {
            // A download started without the cartridge's file has no
            // ROM to find.
            At::Rom(_) if rom.is_empty() => mdr,
            At::Rom(at) => rom[Cart::mirror(at, rom.len())],
            At::Psram(at) => self.psram[at & (PSRAM - 1)],
            At::Pack(at) => self.pack.as_ref().map_or(mdr, |pack| pack.read(at, mdr)),
            At::Nothing => mdr,
        })
    }

    /// The console's write: whether the address was the board's.
    pub fn write(&mut self, addr: u32, value: u8, ram: &mut [u8]) -> bool {
        let (bank, a) = ((addr >> 16) as u8, addr as u16);
        if bank & 0x40 == 0 && BaseUnit::has(a) {
            self.unit.write(a, value);
            return true;
        }
        if Self::is_setting(addr) {
            let on = value & 0x80 != 0;
            match bank & 15 {
                1 => self.irq_enable = on,
                n @ 2..=13 => self.written = self.written & !(1 << n) | (on as u16) << n,
                14 if on => self.commit(),
                _ => {}
            }
            return true;
        }
        if (0x10..=0x17).contains(&bank) && a & 0xF000 == 0x5000 {
            if let Some(byte) = ram.get_mut((bank as usize & 7) << 12 | a as usize & 0xFFF) {
                *byte = value;
            }
            return true;
        }
        if !Self::is_wired(addr) {
            return false;
        }
        match self.at(addr) {
            At::Psram(at) => self.psram[at & (PSRAM - 1)] = value,
            At::Pack(at) if self.set & PACK_WRITES != 0 => {
                if let Some(pack) = &mut self.pack {
                    pack.write(at, value);
                }
            }
            _ => {}
        }
        true
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u16(self.written);
        w.u16(self.set);
        w.bool(self.irq_enable);
        w.bytes(&self.psram);
        self.unit.save_state(w);
        if let Some(pack) = &self.pack {
            pack.save_state(w);
        }
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.written = r.u16()?;
        self.set = r.u16()?;
        self.irq_enable = r.bool()?;
        r.bytes_into(&mut self.psram)?;
        self.unit.load_state(r)?;
        if let Some(pack) = &mut self.pack {
            pack.load_state(r, &self.pack_file)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A board whose ROM says in each byte where it is, with a pack that
    /// does the same another way.
    fn board() -> (Bsx, Vec<u8>, Vec<u8>) {
        let rom: Vec<u8> = (0..0x10_0000u32).map(|i| (i >> 15) as u8).collect();
        let pack: Vec<u8> = (0..0x10_0000u32).map(|i| 0x80 | (i >> 16) as u8).collect();
        let mut bsx = Bsx::new(21_477_272);
        bsx.set_pack(Some(&pack));
        (bsx, rom, vec![0; 0x8000])
    }

    /// Write the settings whose bits are in `value`, and have them hold.
    fn set(bsx: &mut Bsx, value: u16) {
        for n in 2..=13u32 {
            bsx.write(n << 16 | 0x5000, ((value >> n & 1) as u8) << 7, &mut []);
        }
        bsx.write(0x0E_5000, 0x80, &mut []);
    }

    fn read(bsx: &mut Bsx, rom: &[u8], addr: u32) -> Option<u8> {
        bsx.read(addr, rom, &[], 0xEE, 0)
    }

    #[test]
    fn at_power_on_the_rom_is_under_both_halves() {
        let (mut bsx, rom, _) = board();
        assert_eq!((read(&mut bsx, &rom, 0x00_8000), read(&mut bsx, &rom, 0x1F_FFFF), read(&mut bsx, &rom, 0x9F_8000)), (Some(0), Some(31), Some(31)));
        // Past its megabyte it comes round again.
        assert_eq!(read(&mut bsx, &rom, 0x20_8000), Some(0));
        // The memory is at `$70`, the second slot's nothing at `$60`,
        // and the pack is what's left: `$40` and `$C0` on.
        bsx.write(0x70_1234, 0x5A, &mut []);
        assert_eq!((read(&mut bsx, &rom, 0x70_1234), bsx.psram[0x1234]), (Some(0x5A), 0x5A));
        assert_eq!(read(&mut bsx, &rom, 0x60_0000), Some(0xEE));
        assert_eq!((read(&mut bsx, &rom, 0x45_0000), read(&mut bsx, &rom, 0xC5_0000), read(&mut bsx, &rom, 0xE5_0000)), (Some(0x85), Some(0x85), Some(0x85)));
        // The memory's small window is in the lower half only.
        assert_eq!((read(&mut bsx, &rom, 0x20_6000).is_some(), read(&mut bsx, &rom, 0xA0_6000), read(&mut bsx, &rom, 0x1F_6000)), (true, Some(0xEE), None));
    }

    #[test]
    fn the_console_keeps_its_own_addresses() {
        let (mut bsx, rom, mut ram) = board();
        for addr in [0x00_0000, 0x00_2100, 0x00_4200, 0x00_6000, 0x7E_0000, 0x7F_FFFF, 0x10_4FFF, 0x18_5000] {
            assert_eq!(read(&mut bsx, &rom, addr), None, "{addr:06X}");
            assert!(!bsx.write(addr, 0, &mut ram), "{addr:06X}");
        }
        // `$FE` and `$FF` are the board's, where `$7E` and `$7F` aren't.
        assert!(read(&mut bsx, &rom, 0xFE_0000).is_some());
    }

    #[test]
    fn a_setting_holds_only_once_it_is_committed() {
        let (mut bsx, rom, _) = board();
        bsx.write(0x07_5000, 0x00, &mut []);
        assert_eq!((read(&mut bsx, &rom, 0x07_5000), read(&mut bsx, &rom, 0x00_8000)), (Some(0x80), Some(0)));
        // A commit wants bit 7.
        bsx.write(0x0E_5000, 0x7F, &mut []);
        assert_eq!(read(&mut bsx, &rom, 0x07_5000), Some(0x80));
        bsx.write(0x0E_5000, 0x80, &mut []);
        // With the ROM gone from the lower half the pack is there, laid
        // out as a HiROM.
        assert_eq!((read(&mut bsx, &rom, 0x07_5000), read(&mut bsx, &rom, 0x03_8000), read(&mut bsx, &rom, 0x83_8000)), (Some(0x00), Some(0x83), Some(3)));
        // The reset button puts the settings back.
        bsx.power();
        assert_eq!(read(&mut bsx, &rom, 0x00_8000), Some(0));
    }

    #[test]
    fn the_memory_is_where_the_settings_say() {
        let (mut bsx, rom, _) = board();
        for (i, byte) in bsx.psram.iter_mut().enumerate() {
            *byte = 0x40 | (i >> 15) as u8;
        }
        // As a LoROM, in the first of the four places and both halves,
        // with the ROM out of its way.
        set(&mut bsx, PSRAM_LOW | PSRAM_HIGH);
        assert_eq!((read(&mut bsx, &rom, 0x00_8000), read(&mut bsx, &rom, 0x0F_8000), read(&mut bsx, &rom, 0x8F_FFFF), read(&mut bsx, &rom, 0x72_0000)), (Some(0x40), Some(0x4F), Some(0x4F), Some(0x42)));
        // Past it is the pack, as a LoROM too.
        assert_eq!(read(&mut bsx, &rom, 0x12_8000), Some(0x89));
        // As a HiROM in the third place: `$20-$27` and `$60-$67`.
        set(&mut bsx, MAPPING | PSRAM_LOW | 2 << 5);
        assert_eq!((read(&mut bsx, &rom, 0x21_8000), read(&mut bsx, &rom, 0x67_0000), read(&mut bsx, &rom, 0x28_8000)), (Some(0x43), Some(0x4E), Some(0x88)));
        // And its window: 8 KiB of each bank from `$20`, one after another.
        assert_eq!((read(&mut bsx, &rom, 0x24_6000), read(&mut bsx, &rom, 0x3F_7FFF)), (Some(0x49), Some(0x4F)));
    }

    #[test]
    fn the_pack_is_written_only_when_the_settings_allow() {
        let (mut bsx, rom, _) = board();
        // The command to show what the chip is, with writes off: memory
        // still.
        bsx.write(0xC0_0000, 0x90, &mut []);
        assert_eq!(read(&mut bsx, &rom, 0xC0_0000), Some(0x80));
        set(&mut bsx, POWER | PACK_WRITES);
        bsx.write(0xC0_0000, 0x90, &mut []);
        assert_eq!(read(&mut bsx, &rom, 0xC0_0000), Some(0xB0));
        bsx.write(0xC0_0000, 0xFF, &mut []);
        // A locked block refuses a write until the pin is held too.
        bsx.write(0xC0_0000, 0x10, &mut []);
        bsx.write(0xC1_0000, 0x00, &mut []);
        bsx.write(0xC0_0000, 0xFF, &mut []);
        assert_eq!(read(&mut bsx, &rom, 0xC1_0000), Some(0x81));
        set(&mut bsx, POWER | PACK_WRITES | PACK_PIN);
        bsx.write(0xC0_0000, 0x10, &mut []);
        bsx.write(0xC1_0000, 0x00, &mut []);
        bsx.write(0xC0_0000, 0xFF, &mut []);
        assert_eq!(read(&mut bsx, &rom, 0xC1_0000), Some(0x00));
    }

    #[test]
    fn a_download_starts_as_the_cartridge_would_leave_it() {
        let pack: Vec<u8> = (0..0x10_0000u32).map(|i| 0x80 | (i >> 15) as u8).collect();
        // Run where it is, as a LoROM: the pack under both halves, the
        // memory at `$70`, and the pack closed to writes.
        let mut bsx = Bsx::started(21_477_272, &pack, false, false, 0);
        // Until the hand-over the board is as the power leaves it.
        assert_eq!((bsx.settings(), bsx.at(0x00_8000)), (POWER, At::Rom(0)));
        bsx.hand_over();
        assert_eq!((read(&mut bsx, &[], 0x00_FFFC), read(&mut bsx, &[], 0x81_8000), bsx.at(0x70_0000), bsx.at(0x60_0000)), (Some(0x80), Some(0x81), At::Psram(0), At::Psram(0)));
        bsx.write(0x00_8000, 0x90, &mut []);
        assert_eq!(read(&mut bsx, &[], 0x00_8000), Some(0x80));
        // As a HiROM.
        let mut bsx = Bsx::started(21_477_272, &pack, true, false, 0);
        bsx.hand_over();
        assert_eq!((read(&mut bsx, &[], 0x00_FFFC), read(&mut bsx, &[], 0xC1_0000), bsx.at(0x70_0000)), (Some(0x81), Some(0x82), At::Psram(0)));
        // Copied: the memory has it, under both halves, and a change to
        // it lasts until the reset button.
        let mut bsx = Bsx::started(21_477_272, &pack, false, true, 0);
        bsx.hand_over();
        assert_eq!((read(&mut bsx, &[], 0x00_FFFC), read(&mut bsx, &[], 0x8F_8000), bsx.at(0x00_8000)), (Some(0x80), Some(0x8F), At::Psram(0)));
        bsx.write(0x00_8000, 0x12, &mut []);
        assert_eq!(read(&mut bsx, &[], 0x80_8000), Some(0x12));
        bsx.power();
        bsx.hand_over();
        assert_eq!(read(&mut bsx, &[], 0x80_8000), Some(0x80));
        let mut bsx = Bsx::started(21_477_272, &pack, true, true, 0);
        bsx.hand_over();
        assert_eq!((read(&mut bsx, &[], 0x00_FFFC), read(&mut bsx, &[], 0xC7_0000), read(&mut bsx, &[], 0x40_0000)), (Some(0x81), Some(0x8E), Some(0x80)));
        // A download that has the pack's third, fourth and seventh
        // blocks is copied as those three, one after another.
        let mut other = Bsx::started(21_477_272, &pack, true, true, 0b0100_1100);
        other.hand_over();
        assert_eq!([0x40_0000, 0x42_0000, 0x44_0000, 0x46_0000].map(|a| read(&mut other, &[], a)), [Some(0x88), Some(0x8C), Some(0x98), Some(0x00)]);
        // The cartridge's ROM, switched in with no file for it, is
        // nothing.
        for n in [7u32, 14] {
            bsx.write(n << 16 | 0x5000, 0x80, &mut []);
        }
        assert_eq!(read(&mut bsx, &[], 0x10_8000), Some(0xEE));
    }

    #[test]
    fn with_no_pack_nothing_answers_there() {
        let (mut bsx, rom, _) = board();
        bsx.set_pack(None);
        assert_eq!((read(&mut bsx, &rom, 0xC5_0000), bsx.write(0xC5_0000, 0, &mut [])), (Some(0xEE), true));
    }

    #[test]
    fn the_save_memory_is_4_kib_in_each_of_eight_banks() {
        let (mut bsx, rom, mut ram) = board();
        assert!(bsx.write(0x10_5000, 0x11, &mut ram) && bsx.write(0x17_5FFF, 0x22, &mut ram));
        assert_eq!((ram[0], ram[0x7FFF], bsx.read(0x17_5FFF, &rom, &ram, 0, 0)), (0x11, 0x22, Some(0x22)));
    }

    #[test]
    fn a_state_puts_the_board_back() {
        let (mut bsx, rom, _) = board();
        set(&mut bsx, MAPPING | PSRAM_LOW | PACK_WRITES | PACK_PIN);
        bsx.write(0x40_0010, 0x99, &mut []);
        bsx.write(0x03_5000, 0, &mut []);
        bsx.write(0x00_2188, 0x33, &mut []);
        bsx.write(0xC0_0000, 0x10, &mut []);
        bsx.write(0xC2_0000, 0x0F, &mut []);
        let mut w = StateWriter::new();
        bsx.save_state(&mut w);
        let bytes = w.into_bytes();
        let (mut other, ..) = board();
        other.load_state(&mut StateReader::new(&bytes)).unwrap();
        assert!(other.written == bsx.written && other.set == bsx.set && other.psram == bsx.psram && other.unit == bsx.unit);
        other.write(0xC0_0000, 0xFF, &mut []);
        assert_eq!((read(&mut other, &rom, 0x40_0010), read(&mut other, &rom, 0xC2_0000), read(&mut other, &rom, 0x00_2188)), (Some(0x99), Some(0x02), Some(0x33)));
    }
}
