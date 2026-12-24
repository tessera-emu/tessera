//! The boards: which part of the game's memory the console sees where, and
//! the scanline counters some of them have.
//!
//! A board only decides. It fills in [`Banks`], a table of where each
//! window points, whenever one of its registers changes; the cartridge
//! reads through the table, so a memory access costs the same on every
//! board.

mod bandai;
mod chip;
mod clones;
mod combined;
mod extras;
pub mod fds;
mod flash;
mod konami;
mod mmc5;
mod multi;
mod namco163;
mod opll;
mod others;
mod sunsoft;

use tessera_core::{StateError, StateReader, StateWriter};

pub use chip::{Fetch, Window};
use chip::{Io, RamAt};

use crate::cartridge::{Header, Mirroring};

/// Set in a [`Banks::chr`] bank that is CHR RAM on a board with both.
pub const CHR_RAM: u32 = 0x8000_0000;
/// Set in a CHR or nametable bank that is the console's nametable RAM.
pub const VRAM: u32 = 0x4000_0000;
/// Set in a [`Banks::prg`] bank that is cartridge RAM.
pub const PRG_RAM: u32 = 0x8000_0000;
/// A [`Banks::prg`] bank where nothing answers.
pub const PRG_OFF: u32 = 0x4000_0000;
/// Set in [`Banks::ram`] when that window shows ROM.
pub const PRG_ROM: u32 = 0x8000_0000;

/// PPU dots the pattern table line (A12) has to have been low before a rise
/// counts, on the boards that count scanlines with it. The chip wants the
/// CPU's clock to fall three times meanwhile. The nine dots from the end of
/// one line's fetches to the next line's first pattern aren't enough.
const A12_LOW_DOTS: u64 = 10;

/// Where every window points, as bank numbers. The cartridge wraps them to
/// the size of what's there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Banks {
    /// 8 KiB banks at 0x8000, 0xA000, 0xC000 and 0xE000.
    pub prg: [u32; 4],
    /// 1 KiB banks from 0x0000 to 0x1FFF.
    pub chr: [u32; 8],
    /// The kilobyte each nametable shows: nametable RAM with [`VRAM`], a
    /// CHR bank without.
    pub nametables: [u32; 4],
    /// The 8 KiB bank of cartridge RAM at 0x6000.
    pub ram: u32,
    pub ram_read: bool,
    pub ram_write: bool,
    /// The pattern tables answer (some boards switch them off as copy
    /// protection).
    pub chr_on: bool,
    /// CHR RAM can be written.
    pub chr_write: bool,
}

impl Banks {
    fn new(header: &Header) -> Self {
        Self {
            prg: [0, 1, 2, 3],
            chr: [0, 1, 2, 3, 4, 5, 6, 7],
            nametables: header.mirroring.pages(),
            ram: 0,
            ram_read: true,
            ram_write: true,
            chr_on: true,
            chr_write: true,
        }
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        for bank in self
            .prg
            .iter_mut()
            .chain(&mut self.chr)
            .chain(&mut self.nametables)
            .chain([&mut self.ram])
        {
            io.u32(bank)?;
        }
        io.bools([
            &mut self.ram_read,
            &mut self.ram_write,
            &mut self.chr_on,
            &mut self.chr_write,
        ])
    }

    fn prg_32k(&mut self, bank: u32) {
        self.prg = [bank * 4, bank * 4 + 1, bank * 4 + 2, bank * 4 + 3];
    }

    /// `slot` 0 is 0x8000, 1 is 0xC000.
    fn prg_16k(&mut self, slot: usize, bank: u32) {
        self.prg[slot * 2] = bank * 2;
        self.prg[slot * 2 + 1] = bank * 2 + 1;
    }

    fn chr_8k(&mut self, bank: u32) {
        for (i, b) in self.chr.iter_mut().enumerate() {
            *b = bank * 8 + i as u32;
        }
    }

    fn chr_4k(&mut self, slot: usize, bank: u32) {
        for i in 0..4 {
            self.chr[slot * 4 + i] = bank * 4 + i as u32;
        }
    }

    fn chr_2k(&mut self, slot: usize, bank: u32) {
        self.chr[slot * 2] = bank * 2;
        self.chr[slot * 2 + 1] = bank * 2 + 1;
    }
}

/// The last 8 KiB bank of the game's ROM.
fn last_8k(header: &Header) -> u32 {
    (header.prg_rom / 0x2000).max(2) as u32 - 1
}

/// The last 16 KiB bank.
fn last_16k(header: &Header) -> u32 {
    (header.prg_rom / 0x4000).max(1) as u32 - 1
}

/// The four nametable arrangements, in the order most chips number them.
fn arrangement(n: u8) -> [u32; 4] {
    match n & 3 {
        0 => Mirroring::Vertical,
        1 => Mirroring::Horizontal,
        2 => Mirroring::SingleLower,
        _ => Mirroring::SingleUpper,
    }
    .pages()
}

/// A register that has no say until it's first written.
fn sync_option(io: &mut Io, v: &mut Option<u8>) -> Result<(), StateError> {
    let (mut set, mut value) = (v.is_some(), v.unwrap_or(0));
    io.bools([&mut set])?;
    io.u8s([&mut value])?;
    *v = set.then_some(value);
    Ok(())
}

/// Boards made of ordinary logic chips: a write sets one register, and
/// that's all there is to them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Latch {
    Nrom,
    Uxrom,
    /// UN1ROM (Senjou no Ookami): UxROM with the bank in bits 2 to 4.
    Un1rom,
    /// Crazy Climber: the first bank fixed, the switched one at 0xC000.
    UxromInverted,
    Cnrom,
    /// CNROM whose pattern tables only answer to the right number.
    CnromProtected,
    Axrom,
    ColorDreams,
    /// Videomation: 16 KiB of CHR RAM, its second half switched.
    Cprom,
    Bnrom,
    /// NINA-001: three registers at the top of cartridge RAM.
    Nina001,
    /// NINA-003 and 006, with the register below cartridge RAM.
    Nina003,
    Gxrom,
    Camerica,
    /// Quattro cartridges: a 64 KiB block, then the bank inside it.
    CamericaQuattro,
    Bandai70,
    /// Bandai's with the nametable picked by bit 7.
    Bandai152,
    /// Holy Diver and Uchuusen Cosmo Carrier.
    Irem78,
    Jaleco87,
    Jaleco140,
    Sunsoft89,
    Sunsoft93,
    Sunsoft184,
    /// Jaleco's JF-13 (86), without its speech.
    Jaleco86,
    /// JF-17 and JF-19 (72, 92): a bank is taken as its bit rises.
    Jaleco72,
    Jaleco92,
    /// Napoleon Senki (77): mostly CHR RAM, which also holds nametables.
    Irem77,
    /// Kaiketsu Yanchamaru (97): the fixed bank comes first.
    Irem97,
    /// Karaoke Studio (188), without the microphone.
    Bandai188,
}

impl Latch {
    /// Writes reach the register through the ROM, which answers at the same
    /// time: the register gets both values ANDed.
    fn has_bus_conflicts(self, header: &Header) -> bool {
        match self {
            // NES 2.0 says so for these; 0 is "not known".
            Latch::Uxrom | Latch::Cnrom | Latch::Axrom => header.submapper == 2,
            Latch::Cprom
            | Latch::ColorDreams
            | Latch::UxromInverted
            | Latch::Jaleco72
            | Latch::Jaleco92
            | Latch::Irem77
            | Latch::Bandai188 => true,
            _ => false,
        }
    }

    /// Where the register is.
    fn answers(self, addr: u16) -> bool {
        match self {
            Latch::Nrom => false,
            Latch::Nina001 => (0x7FFD..=0x7FFF).contains(&addr),
            Latch::Nina003 => addr & 0xE100 == 0x4100,
            Latch::Jaleco87 | Latch::Jaleco140 | Latch::Sunsoft184 => {
                (0x6000..0x8000).contains(&addr)
            }
            Latch::Jaleco86 => (0x6000..0x7000).contains(&addr),
            _ => addr >= 0x8000,
        }
    }

    fn write(self, regs: &mut [u8; 3], header: &Header, addr: u16, v: u8) {
        match self {
            Latch::Nina001 => regs[addr as usize - 0x7FFD] = v,
            // Fire Hawk's nametable register; the others don't have one.
            Latch::Camerica if addr < 0xA000 => {
                if header.submapper == 1 {
                    regs[1] = 0x80 | v;
                }
            }
            Latch::Camerica if addr < 0xC000 => {}
            Latch::CamericaQuattro if addr < 0xC000 => regs[1] = v,
            Latch::Jaleco72 | Latch::Jaleco92 => {
                let rose = v & !regs[0];
                if rose & 0x80 != 0 {
                    regs[1] = v & 0x0F;
                }
                if rose & 0x40 != 0 {
                    regs[2] = v & 0x0F;
                }
                regs[0] = v;
            }
            _ => regs[0] = v,
        }
    }

    fn map(self, regs: &[u8; 3], header: &Header, b: &mut Banks) {
        let v = regs[0] as u32;
        let last_16k = last_16k(header);
        let single = |upper: bool| {
            if upper {
                Mirroring::SingleUpper.pages()
            } else {
                Mirroring::SingleLower.pages()
            }
        };
        match self {
            Latch::Nrom => {
                if header.low_rom().is_some() {
                    b.prg = [2, 3, 4, 5];
                    b.ram = PRG_ROM | 1;
                }
            }
            Latch::Uxrom => {
                b.prg_16k(0, v);
                b.prg_16k(1, last_16k);
            }
            Latch::Un1rom => {
                b.prg_16k(0, v >> 2 & 7);
                b.prg_16k(1, last_16k);
            }
            Latch::UxromInverted => {
                b.prg_16k(0, 0);
                b.prg_16k(1, v);
            }
            Latch::Cnrom => b.chr_8k(v),
            Latch::CnromProtected => {
                b.chr_on = match header.submapper {
                    s @ 4..=7 => v & 3 == s as u32 - 4,
                    // Which number is right depends on the game, and this
                    // header doesn't say: these two are always wrong.
                    _ => v & 0x0F != 0 && v != 0x13,
                };
            }
            Latch::Axrom => {
                b.prg_32k(v & 0x0F);
                b.nametables = single(v & 0x10 != 0);
            }
            Latch::ColorDreams => {
                b.prg_32k(v & 3);
                b.chr_8k(v >> 4);
            }
            Latch::Cprom => b.chr_4k(1, v & 3),
            Latch::Bnrom => b.prg_32k(v),
            Latch::Nina001 => {
                b.prg_32k(v & 1);
                b.chr_4k(0, regs[1] as u32 & 0x0F);
                b.chr_4k(1, regs[2] as u32 & 0x0F);
            }
            Latch::Nina003 => {
                b.prg_32k(v >> 3 & 1);
                b.chr_8k(v & 7);
            }
            Latch::Gxrom => {
                b.prg_32k(v >> 4 & 3);
                b.chr_8k(v & 3);
            }
            Latch::Camerica => {
                b.prg_16k(0, v & 0x0F);
                b.prg_16k(1, last_16k);
                if regs[1] & 0x80 != 0 {
                    b.nametables = single(regs[1] & 0x10 != 0);
                }
            }
            Latch::CamericaQuattro => {
                let block = (regs[1] as u32 >> 3 & 3) * 4;
                b.prg_16k(0, block + (v & 3));
                b.prg_16k(1, block + 3);
            }
            Latch::Bandai70 | Latch::Bandai152 => {
                b.prg_16k(0, v >> 4 & if self == Latch::Bandai70 { 0x0F } else { 7 });
                b.prg_16k(1, last_16k);
                b.chr_8k(v & 0x0F);
                if self == Latch::Bandai152 {
                    b.nametables = single(v & 0x80 != 0);
                }
            }
            Latch::Irem78 => {
                b.prg_16k(0, v & 7);
                b.prg_16k(1, last_16k);
                b.chr_8k(v >> 4);
                let bit = v & 8 != 0;
                // Two games, two boards: Holy Diver picks between the usual
                // arrangements (which its old headers flag as four-screen).
                b.nametables = if header.submapper == 3
                    || header.submapper == 0 && header.mirroring == Mirroring::FourScreen
                {
                    if bit {
                        Mirroring::Vertical.pages()
                    } else {
                        Mirroring::Horizontal.pages()
                    }
                } else {
                    single(bit)
                };
            }
            Latch::Jaleco87 => b.chr_8k((v & 1) << 1 | (v >> 1 & 1)),
            Latch::Jaleco140 => {
                b.prg_32k(v >> 4 & 3);
                b.chr_8k(v & 0x0F);
            }
            Latch::Sunsoft89 => {
                b.prg_16k(0, v >> 4 & 7);
                b.prg_16k(1, last_16k);
                b.chr_8k((v >> 4 & 8) | (v & 7));
                b.nametables = single(v & 8 != 0);
            }
            Latch::Sunsoft93 => {
                b.prg_16k(0, v >> 4 & 7);
                b.prg_16k(1, last_16k);
                b.chr_on = v & 1 != 0;
            }
            Latch::Sunsoft184 => {
                b.chr_4k(0, v & 7);
                // The chip's top bit for this one is always set.
                b.chr_4k(1, (v >> 4 & 7) | 4);
            }
            Latch::Jaleco86 => {
                b.prg_32k(v >> 4 & 3);
                b.chr_8k(v & 3 | v >> 4 & 4);
            }
            Latch::Jaleco72 => {
                b.prg_16k(0, regs[1] as u32 & 7);
                b.prg_16k(1, last_16k);
                b.chr_8k(regs[2] as u32);
            }
            Latch::Jaleco92 => {
                b.prg_16k(0, 0);
                b.prg_16k(
                    1,
                    if regs[0] == 0 {
                        last_16k
                    } else {
                        regs[1] as u32
                    },
                );
                b.chr_8k(regs[2] as u32);
            }
            Latch::Irem77 => {
                b.prg_32k(v & 0x0F);
                b.chr_2k(0, v >> 4);
                for (i, bank) in b.chr[2..].iter_mut().enumerate() {
                    *bank = CHR_RAM | i as u32;
                }
                b.nametables = Mirroring::FourScreen.pages();
            }
            Latch::Irem97 => {
                b.prg_16k(0, last_16k);
                b.prg_16k(1, v & 0x0F);
                b.nametables = match v >> 6 {
                    0 => single(false),
                    1 => arrangement(1),
                    2 => arrangement(0),
                    _ => single(true),
                };
            }
            Latch::Bandai188 => {
                // Bit 4 picks between the machine and a cartridge in it.
                b.prg_16k(0, v & 7 | (!v & 0x10) >> 1);
                if v & 0x10 == 0 && header.prg_rom < 0x40000 {
                    b.prg[0] = PRG_OFF;
                    b.prg[1] = PRG_OFF;
                }
                b.prg_16k(1, 7);
                b.nametables = arrangement((v >> 5 & 1) as u8);
            }
        }
    }
}

/// Nintendo's MMC1: five writes shift a register in, a bit at a time.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mmc1 {
    shift: u8,
    count: u8,
    control: u8,
    chr: [u8; 2],
    prg: u8,
    /// The cycle of the last write: the second of two in a row is ignored.
    last_write: u64,
    event: Option<Event>,
}

/// What the Nintendo World Championships cartridge (105) adds: a clock
/// that ends the game, set by switches.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Event {
    clock: u32,
    /// The clock's register has been set and cleared, which lets the game
    /// have all its banks.
    unlocked: bool,
    irq: bool,
}

/// Six minutes and a quarter, in CPU cycles: the switches as the contest
/// had them.
const EVENT_CYCLES: u32 = 0x2800_0000;

impl Mmc1 {
    fn new() -> Self {
        Self {
            shift: 0,
            count: 0,
            control: 0x0C,
            chr: [0; 2],
            prg: 0,
            last_write: u64::MAX,
            event: None,
        }
    }

    fn clock(&mut self) {
        if let Some(e) = &mut self.event {
            if self.chr[0] & 0x10 != 0 {
                *e = Event {
                    unlocked: true,
                    ..Event::default()
                };
            } else {
                e.clock = e.clock.wrapping_add(1);
                e.irq |= e.clock == EVENT_CYCLES;
            }
        }
    }

    fn write(&mut self, addr: u16, v: u8, cycle: u64) {
        let in_a_row = self.last_write != u64::MAX && cycle == self.last_write.wrapping_add(1);
        self.last_write = cycle;
        if in_a_row {
            return;
        }
        if v & 0x80 != 0 {
            self.shift = 0;
            self.count = 0;
            self.control |= 0x0C;
            return;
        }
        self.shift |= (v & 1) << self.count;
        self.count += 1;
        if self.count == 5 {
            match (addr >> 13) & 3 {
                0 => self.control = self.shift,
                1 => self.chr[0] = self.shift,
                2 => self.chr[1] = self.shift,
                _ => self.prg = self.shift,
            }
            self.shift = 0;
            self.count = 0;
        }
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        b.nametables = match self.control & 3 {
            0 => Mirroring::SingleLower,
            1 => Mirroring::SingleUpper,
            2 => Mirroring::Vertical,
            _ => Mirroring::Horizontal,
        }
        .pages();
        let chr0 = self.chr[0] as u32;
        if self.control & 0x10 == 0 {
            b.chr_8k(chr0 >> 1);
        } else {
            b.chr_4k(0, chr0);
            b.chr_4k(1, self.chr[1] as u32);
        }
        // SEROM and its like have no PRG banks.
        if header.submapper != 5 {
            // 512 KiB boards (SUROM) pick the half with CHR bank 0's bit 4.
            let half = if header.prg_rom > 0x40000 {
                chr0 & 0x10
            } else {
                0
            };
            let last = (header.prg_rom.min(0x40000) / 0x4000).max(1) as u32 - 1;
            let bank = self.prg as u32 & 0x0F;
            let (low, high) = match (self.control >> 2) & 3 {
                0 | 1 => (bank & !1, bank | 1),
                2 => (0, bank),
                _ => (bank, last),
            };
            b.prg_16k(0, half + (low & last));
            b.prg_16k(1, half + (high & last));
        }
        if let Some(e) = &self.event {
            b.chr_8k(0);
            if !e.unlocked {
                b.prg_32k(0);
            } else if chr0 & 8 == 0 {
                b.prg_32k(chr0 >> 1 & 3);
            } else {
                // The second chip, eight 16 KiB banks up.
                let bank = self.prg as u32 & 7;
                let (low, high) = match (self.control >> 2) & 3 {
                    0 | 1 => (bank & !1, bank | 1),
                    2 => (0, bank),
                    _ => (bank, 7),
                };
                b.prg_16k(0, 8 + low);
                b.prg_16k(1, 8 + high);
            }
        }
        // More than 8 KiB of RAM is switched by the CHR register too.
        b.ram = match header.prg_ram {
            0x8000.. => chr0 >> 2 & 3,
            0x4000.. => chr0 >> 3 & 1,
            _ => 0,
        };
        // MMC1A, mapper 155, can't switch the RAM off.
        let on = header.mapper == 155 || self.prg & 0x10 == 0;
        b.ram_read = on;
        b.ram_write = on;
    }
}

/// MMC2 (Punch-Out!!) and MMC4: each half of the pattern tables has two
/// banks, and drawing tile 0xFD or 0xFE switches between them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mmc2 {
    mmc4: bool,
    prg: u8,
    /// For the halves 0x0000 and 0x1000: the banks after 0xFD and 0xFE.
    chr: [[u8; 2]; 2],
    /// Which of the two each half shows (0 is 0xFD's).
    latch: [u8; 2],
    horizontal: Option<bool>,
}

impl Mmc2 {
    fn new(mmc4: bool) -> Self {
        Self {
            mmc4,
            prg: 0,
            chr: [[0; 2]; 2],
            latch: [1; 2],
            horizontal: None,
        }
    }

    fn write(&mut self, addr: u16, v: u8) {
        match addr >> 12 {
            0xA => self.prg = v & 0x0F,
            r @ 0xB..=0xE => {
                let i = r as usize - 0xB;
                self.chr[i / 2][i % 2] = v & 0x1F;
            }
            0xF => self.horizontal = Some(v & 1 != 0),
            _ => {}
        }
    }

    /// The latches flip after the fetch that reads the tile's second plane.
    fn fetched(&mut self, addr: u16) -> bool {
        let half = (addr >> 12 & 1) as usize;
        // MMC2's first latch looks at the address's low bits too.
        let row = if half == 0 && !self.mmc4 {
            0x0FFF
        } else {
            0x0FF8
        };
        let latch = match addr & row {
            0x0FD8 => 0,
            0x0FE8 => 1,
            _ => return false,
        };
        let changed = self.latch[half] != latch;
        self.latch[half] = latch;
        changed
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        if self.mmc4 {
            b.prg_16k(0, self.prg as u32);
            b.prg_16k(1, (header.prg_rom / 0x4000).max(1) as u32 - 1);
        } else {
            let banks = (header.prg_rom / 0x2000).max(4) as u32;
            b.prg = [self.prg as u32, banks - 3, banks - 2, banks - 1];
        }
        for half in 0..2 {
            b.chr_4k(half, self.chr[half][self.latch[half] as usize] as u32);
        }
        if let Some(horizontal) = self.horizontal {
            b.nametables = if horizontal {
                Mirroring::Horizontal.pages()
            } else {
                Mirroring::Vertical.pages()
            };
        }
    }
}

/// How the MMC3's relatives differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mmc3Kind {
    Mmc3,
    /// StarTropics' chip: a kilobyte of RAM of its own.
    Mmc6,
    /// TxSROM (118): the CHR banks' top bit picks the nametable.
    Txsrom,
    /// TQROM (119): CHR bank bit 6 picks CHR RAM.
    Tqrom,
    /// Namco's earlier 108 (206): banks only, nothing else.
    Namco108,
    /// 88 and 154: the 0x1000 half uses the second 64 KiB of CHR.
    Namco88,
    Namco154,
    /// Dragon Buster (95): nametables from a CHR bank bit.
    Namco95,
    /// Megami Tensei (76): four 2 KiB CHR banks.
    Namco76,
    /// Taito's TC0690 (48): the TC0190's registers with MMC3's counter.
    Tc0690,
    /// An unlicensed board (115) that can hold PRG banks of its own.
    Outer115,
    /// Jncota's KT-008 (224): a register for the ROM's second half.
    Jncota224,
    /// Nitra's (250): the registers take their values from the address.
    Nitra250,
    /// Flash cartridges (268) that reissues and collections come on, with
    /// registers from this address to pick each game's part of the ROM.
    Coolboy(u16),
    /// The boards in `clones`, by mapper number.
    Clone(u16),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Mmc3 {
    kind: Mmc3Kind,
    /// The older revision, which doesn't repeat its interrupt when the
    /// counter is reloaded with 0.
    rev_a: bool,
    select: u8,
    regs: [u8; 8],
    horizontal: Option<bool>,
    ram: u8,
    irq_latch: u8,
    irq_counter: u8,
    irq_reload: bool,
    irq_enabled: bool,
    irq: bool,
    a12: bool,
    a12_fell: u64,
    /// TC0690's interrupt comes some CPU cycles late.
    irq_in: u8,
    /// The boards' own registers: two on most, four on 268's.
    outer: [u8; 16],
}

impl Mmc3 {
    fn new(kind: Mmc3Kind, rev_a: bool) -> Self {
        Self {
            kind,
            rev_a,
            select: 0,
            regs: [0, 2, 4, 5, 6, 7, 0, 1],
            horizontal: None,
            // Not known at power-on; games that never set it expect RAM.
            ram: if kind == Mmc3Kind::Mmc6 { 0xF0 } else { 0x80 },
            irq_latch: 0,
            irq_counter: 0,
            irq_reload: false,
            irq_enabled: false,
            irq: false,
            a12: false,
            a12_fell: 0,
            irq_in: 0,
            outer: [0; 16],
        }
    }

    /// TC0690's registers. Later boards (submapper 1) run their interrupt
    /// a little differently.
    fn write_tc0690(&mut self, header: &Header, addr: u16, v: u8) {
        match addr & 0xE003 {
            0x8000 => self.regs[6] = v & 0x3F,
            0x8001 => self.regs[7] = v & 0x3F,
            a @ 0x8002..=0x8003 => self.regs[a as usize & 1] = v,
            a @ 0xA000..=0xA003 => self.regs[2 + (a as usize & 3)] = v,
            0xC000 => {
                self.irq = false;
                self.irq_latch = (!v).wrapping_add((header.submapper == 1) as u8);
            }
            0xC001 => {
                self.irq = false;
                self.irq_counter = 0;
                self.irq_reload = true;
            }
            0xC002 => self.irq_enabled = true,
            0xC003 => {
                self.irq_enabled = false;
                self.irq = false;
            }
            0xE000 => self.horizontal = Some(v & 0x40 != 0),
            _ => {}
        }
    }

    fn clock(&mut self) {
        if self.irq_in > 0 {
            self.irq_in -= 1;
            self.irq |= self.irq_in == 0;
        }
    }

    /// How many registers of its own the board has.
    fn outers(&self) -> usize {
        match self.kind {
            Mmc3Kind::Coolboy(_) => 4,
            Mmc3Kind::Clone(_) => 16,
            _ => 2,
        }
    }

    fn starts_over(&self) -> bool {
        matches!(self.kind, Mmc3Kind::Clone(_))
    }

    /// `true` if the banks changed, which they don't.
    fn after_read(&mut self, addr: u16, v: &mut u8) -> bool {
        // 254 flips bits of its RAM until the game has unlocked it.
        if self.kind == Mmc3Kind::Clone(254)
            && self.outer[0] == 0
            && (0x6000..0x8000).contains(&addr)
        {
            *v ^= self.outer[1];
        }
        false
    }

    fn is_108(&self) -> bool {
        matches!(
            self.kind,
            Mmc3Kind::Namco108
                | Mmc3Kind::Namco88
                | Mmc3Kind::Namco154
                | Mmc3Kind::Namco95
                | Mmc3Kind::Namco76
        )
    }

    fn write(&mut self, header: &Header, addr: u16, v: u8) {
        if self.kind == Mmc3Kind::Tc0690 {
            return self.write_tc0690(header, addr, v);
        }
        if let Mmc3Kind::Clone(mapper) = self.kind {
            return self.write_clone(mapper, addr, v);
        }
        if addr < 0x8000 {
            match self.kind {
                // Locked, but for one mode that keeps its banks open.
                Mmc3Kind::Coolboy(_) if self.outer[3] & 0x90 == 0x80 => {}
                Mmc3Kind::Coolboy(_) => self.outer[addr as usize & 3] = v,
                _ => self.outer[addr as usize & 1] = v,
            }
            return;
        }
        let (addr, v) = if self.kind == Mmc3Kind::Nitra250 {
            (addr & 0xE000 | addr >> 10 & 1, addr as u8)
        } else {
            (addr, v)
        };
        if self.is_108() {
            if self.kind == Mmc3Kind::Namco154 {
                self.horizontal = Some(v & 0x40 != 0);
            }
            match addr & 0xE001 {
                0x8000 => self.select = v & 7,
                0x8001 => self.regs[self.select as usize] = v & 0x3F,
                _ => {}
            }
            return;
        }
        self.write_mmc3(addr, v);
    }

    /// The chip's own registers.
    fn write_mmc3(&mut self, addr: u16, v: u8) {
        match addr & 0xE001 {
            0x8000 => {
                // MMC6 can't have its RAM set up while bit 5 is clear.
                if self.kind == Mmc3Kind::Mmc6 && v & 0x20 == 0 {
                    self.ram = 0;
                }
                self.select = v;
            }
            0x8001 => self.regs[self.select as usize & 7] = v,
            0xA000 => self.horizontal = Some(v & 1 != 0),
            0xA001 => {
                if self.kind != Mmc3Kind::Mmc6 || self.select & 0x20 != 0 {
                    self.ram = v;
                }
            }
            0xC000 => self.irq_latch = v,
            0xC001 => {
                self.irq_counter = 0;
                self.irq_reload = true;
            }
            0xE000 => {
                self.irq_enabled = false;
                self.irq = false;
            }
            _ => self.irq_enabled = true,
        }
    }

    /// The PPU put `addr` on its bus.
    #[inline]
    fn ppu_address(&mut self, header: &Header, addr: u16, dot: u64) {
        if self.a12_rose(addr, dot) {
            self.clock_irq(header);
        }
    }

    /// Whether A12 rose, after being low long enough to count.
    #[inline]
    fn a12_rose(&mut self, addr: u16, dot: u64) -> bool {
        let high = addr & 0x1000 != 0;
        let rose = high && !self.a12 && dot.wrapping_sub(self.a12_fell) >= A12_LOW_DOTS;
        if !high && self.a12 {
            self.a12_fell = dot;
        }
        self.a12 = high;
        rose
    }

    /// The counter can't step more than once in [`A12_LOW_DOTS`].
    fn quiet_dots(&self) -> u32 {
        if self.irq && self.kind != Mmc3Kind::Tc0690 {
            return u32::MAX;
        }
        self.dots_to_count()
    }

    /// The same with an interrupt already asked for, on boards that ask some
    /// cycles after the count: one on its way could outlast the one before.
    fn dots_to_count(&self) -> u32 {
        if !self.irq_enabled {
            return u32::MAX;
        }
        let steps = if self.irq_counter == 0 || self.irq_reload {
            self.irq_latch as u32 + 1
        } else {
            self.irq_counter as u32
        };
        1 + (steps - 1) * A12_LOW_DOTS as u32
    }

    fn clock_irq(&mut self, header: &Header) {
        if self.count() {
            if self.kind == Mmc3Kind::Tc0690 {
                self.irq_in = if header.submapper == 1 { 6 } else { 22 };
            } else {
                self.irq = true;
            }
        }
    }

    /// The counter goes on. `true` if it asks for an interrupt.
    fn count(&mut self) -> bool {
        let was = self.irq_counter;
        let reload = std::mem::take(&mut self.irq_reload);
        if was == 0 || reload {
            self.irq_counter = self.irq_latch;
        } else {
            self.irq_counter -= 1;
        }
        self.irq_counter == 0 && self.irq_enabled && (!self.rev_a || was != 0 || reload)
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        let r = self.regs.map(u32::from);
        let banks = match self.kind {
            // The last of whatever part is picked.
            Mmc3Kind::Coolboy(_) | Mmc3Kind::Clone(_) => 0x1_0000,
            _ => (header.prg_rom / 0x2000).max(2) as u32,
        };
        b.prg = [r[6], r[7], banks - 2, banks - 1];
        // The 2 KiB banks ignore their low bit.
        b.chr = [
            r[0] & !1,
            r[0] | 1,
            r[1] & !1,
            r[1] | 1,
            r[2],
            r[3],
            r[4],
            r[5],
        ];
        if !self.is_108() {
            if self.select & 0x40 != 0 {
                b.prg.swap(0, 2);
            }
            if self.select & 0x80 != 0 {
                b.chr.rotate_left(4);
            }
            if header.nes2 {
                match self.kind {
                    // The two halves of its kilobyte are on their own bits;
                    // the cartridge asks `mmc6_ram` for them.
                    Mmc3Kind::Mmc6 | Mmc3Kind::Tc0690 => {}
                    _ => {
                        b.ram_read = self.ram & 0x80 != 0;
                        b.ram_write = self.ram & 0xC0 == 0x80;
                    }
                }
            }
        }
        if header.mirroring != Mirroring::FourScreen
            && let Some(horizontal) = self.horizontal
        {
            b.nametables = match (self.kind, horizontal) {
                (Mmc3Kind::Namco154, true) => Mirroring::SingleUpper,
                (Mmc3Kind::Namco154, false) => Mirroring::SingleLower,
                (_, true) => Mirroring::Horizontal,
                (_, false) => Mirroring::Vertical,
            }
            .pages();
        }
        match self.kind {
            Mmc3Kind::Txsrom => {
                for (table, page) in b.nametables.iter_mut().enumerate() {
                    *page = VRAM | b.chr[table] >> 7 & 1;
                }
                b.chr = b.chr.map(|c| c & 0x7F);
            }
            Mmc3Kind::Tqrom => {
                b.chr = b.chr.map(|c| {
                    if c & 0x40 != 0 {
                        CHR_RAM | (c & 0x3F)
                    } else {
                        c
                    }
                });
            }
            Mmc3Kind::Namco88 | Mmc3Kind::Namco154 => {
                for c in &mut b.chr[4..] {
                    *c |= 0x40;
                }
            }
            Mmc3Kind::Namco95 => {
                let page = |r: u32| VRAM | r >> 5 & 1;
                b.nametables = [page(r[0]), page(r[0]), page(r[1]), page(r[1])];
                b.chr = b.chr.map(|c| c & 0x1F);
            }
            Mmc3Kind::Namco76 => {
                for slot in 0..4 {
                    b.chr_2k(slot, r[2 + slot]);
                }
            }
            Mmc3Kind::Tc0690 => {
                // These count in 2 KiB, unlike MMC3's.
                b.chr_2k(0, r[0]);
                b.chr_2k(1, r[1]);
            }
            Mmc3Kind::Outer115 => {
                let [prg, chr, ..] = self.outer.map(u32::from);
                b.chr = b.chr.map(|c| c | (chr & 1) << 8);
                if prg & 0x80 != 0 {
                    if prg & 0x20 != 0 {
                        b.prg_32k(prg >> 1 & 7);
                    } else {
                        b.prg_16k(0, prg & 0x0F);
                        b.prg_16k(1, prg & 0x0F);
                    }
                }
            }
            Mmc3Kind::Jncota224 => {
                let half = (self.outer[0] as u32 & 4) << 4;
                b.prg = b.prg.map(|p| p & 0x3F | half);
            }
            Mmc3Kind::Coolboy(_) => self.map_coolboy(b),
            Mmc3Kind::Clone(mapper) => self.map_clone(mapper, header, b),
            _ => {}
        }
    }

    /// As in Mesen, whose version is from FCEUX's (GPL-2.0 or later).
    fn map_coolboy(&self, b: &mut Banks) {
        let [r0, r1, r2, r3, ..] = self.outer.map(u32::from);
        // Bits off in the mask come from the board's registers.
        let mask = (0x3F | r1 & 0x40 | (r1 & 0x20) << 2) ^ (r0 & 0x40) >> 2 ^ (r1 & 0x80) >> 2;
        let base = (r0 & 7 | (r1 & 0x10) >> 1 | (r1 & 0x0C) << 2 | (r0 & 0x30) << 2) << 4;
        let odd = r3 & 0x40 != 0;
        let single = r3 & 0x10 != 0;
        for (slot, bank) in b.prg.iter_mut().enumerate() {
            let slot = slot as u32;
            if odd && *bank >= 0xFE && self.select & 0x40 != 0 && slot & 1 != 0 {
                *bank = 0;
            }
            *bank = if single {
                let mask = mask & 0xF0;
                let inner = if r1 & 2 != 0 {
                    r3 & 0x0C | slot & 2
                } else {
                    r3 & 0x0E
                };
                base & !mask | *bank & mask | inner | slot & 1
            } else {
                base & !mask | *bank & mask
            };
        }
        let mask = 0xFF ^ r0 & 0x80;
        let base = (r0 & 8) << 4 & !mask;
        let flip = (self.select as usize & 0x80) >> 5;
        for (slot, bank) in b.chr.iter_mut().enumerate() {
            let which = slot ^ flip;
            if single {
                if odd && matches!(which, 1 | 3) {
                    *bank &= 0x7F;
                }
                *bank = *bank & 0x80 & mask | base | (r2 & 0x0F) << 3 | slot as u32;
            } else {
                if odd {
                    match which {
                        0 => *bank = self.regs[0] as u32,
                        2 => *bank = self.regs[1] as u32,
                        1 | 3 => *bank = 0,
                        _ => {}
                    }
                }
                *bank = *bank & mask | base;
            }
        }
    }
}

/// Taito's TC0190 (33) and Konami's VRC1 (75, and 151 in arcade machines):
/// a few plain bank registers.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Simple {
    vrc1: bool,
    regs: [u8; 8],
    horizontal: Option<bool>,
}

impl Simple {
    fn write(&mut self, addr: u16, v: u8) {
        if self.vrc1 {
            match addr >> 12 {
                // The chip has four bits for these; a later release of a game
                // in a larger ROM uses five.
                0x8 => self.regs[0] = v,
                0x9 => {
                    self.horizontal = Some(v & 1 != 0);
                    self.regs[3] = (self.regs[3] & 0x0F) | (v & 2) << 3;
                    self.regs[4] = (self.regs[4] & 0x0F) | (v & 4) << 2;
                }
                0xA => self.regs[1] = v,
                0xC => self.regs[2] = v,
                0xE => self.regs[3] = (self.regs[3] & 0x10) | (v & 0x0F),
                0xF => self.regs[4] = (self.regs[4] & 0x10) | (v & 0x0F),
                _ => {}
            }
            return;
        }
        match addr & 0xA003 {
            0x8000 => {
                self.regs[0] = v & 0x3F;
                self.horizontal = Some(v & 0x40 != 0);
            }
            0x8001 => self.regs[1] = v & 0x3F,
            a @ 0x8002..=0x8003 => self.regs[a as usize - 0x8000] = v,
            a @ 0xA000..=0xA003 => self.regs[4 + a as usize - 0xA000] = v,
            _ => {}
        }
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        let r = self.regs.map(u32::from);
        let banks = (header.prg_rom / 0x2000).max(2) as u32;
        if self.vrc1 {
            b.prg = [r[0], r[1], r[2], banks - 1];
            b.chr_4k(0, r[3]);
            b.chr_4k(1, r[4]);
        } else {
            b.prg = [r[0], r[1], banks - 2, banks - 1];
            b.chr_2k(0, r[2]);
            b.chr_2k(1, r[3]);
            b.chr[4..].copy_from_slice(&r[4..]);
        }
        if header.mirroring != Mirroring::FourScreen
            && let Some(horizontal) = self.horizontal
        {
            b.nametables = if horizontal {
                Mirroring::Horizontal.pages()
            } else {
                Mirroring::Vertical.pages()
            };
        }
    }
}

#[derive(Debug, Clone)]
enum Chip {
    Latch(Latch, [u8; 3]),
    Mmc1(Mmc1),
    Mmc2(Mmc2),
    Mmc3(Mmc3),
    Simple(Simple),
    Other(Box<dyn chip::Chip>),
}

#[derive(Debug, Clone)]
pub struct Board {
    chip: Chip,
    pub banks: Banks,
    /// The board watches the PPU's address bus.
    pub watches_ppu: bool,
    /// The board does something when a pattern is fetched.
    pub watches_fetches: bool,
    pub bus_conflicts: bool,
    /// It answers some CPU reads itself.
    pub reads: bool,
    /// It does something every CPU cycle.
    pub clocked: bool,
    pub sounds: bool,
    /// It answers the PPU's reads itself.
    pub fetches: bool,
}

impl Board {
    /// The board of a mapper number, or `None` for one that isn't done yet.
    pub fn new(header: &Header) -> Option<Self> {
        let latch = |l: Latch| {
            // CNROM's protected boards want no particular bank at first.
            Chip::Latch(l, [0; 3])
        };
        let mmc3 = |kind| {
            Chip::Mmc3(Mmc3::new(
                kind,
                kind == Mmc3Kind::Mmc3 && header.submapper == 4,
            ))
        };
        let simple = |vrc1| {
            Chip::Simple(Simple {
                vrc1,
                regs: [0; 8],
                horizontal: None,
            })
        };
        let chip = match header.mapper {
            0 | 474 => latch(Latch::Nrom),
            1 | 155 => Chip::Mmc1(Mmc1::new()),
            105 => Chip::Mmc1(Mmc1 {
                event: Some(Event::default()),
                ..Mmc1::new()
            }),
            2 => latch(Latch::Uxrom),
            3 => latch(Latch::Cnrom),
            4 if header.submapper == 1 => mmc3(Mmc3Kind::Mmc6),
            4 => mmc3(Mmc3Kind::Mmc3),
            5 => Chip::Other(Box::new(mmc5::Mmc5::new())),
            6 | 8 | 17 => Chip::Other(Box::new(extras::Ffe::new(header))),
            7 => latch(Latch::Axrom),
            9 => Chip::Mmc2(Mmc2::new(false)),
            10 => Chip::Mmc2(Mmc2::new(true)),
            11 | 144 => latch(Latch::ColorDreams),
            13 => latch(Latch::Cprom),
            15 | 120 | 244 => Chip::Other(Box::new(extras::Bootleg::new(header))),
            16 | 153 | 157 | 159 => Chip::Other(Box::new(bandai::Fcg::new(header))),
            18 => Chip::Other(Box::new(others::Ss88006::default())),
            20 => Chip::Other(Box::new(fds::Fds::new())),
            19 | 210 => Chip::Other(Box::new(namco163::Namco163::new(header))),
            21 | 22 | 23 | 25 | 27 => Chip::Other(Box::new(konami::Vrc4::new(header))),
            24 | 26 => Chip::Other(Box::new(konami::Vrc6::new(header))),
            28 => Chip::Other(Box::new(extras::Action53::default())),
            32 => Chip::Other(Box::new(others::IremG101::default())),
            33 => simple(false),
            n if clones::supports(n) => Chip::Mmc3(Mmc3 {
                outer: clones::outer(n, header),
                ..Mmc3::new(Mmc3Kind::Clone(n), matches!(n, 12 | 114))
            }),
            30 | 111 => Chip::Other(Box::new(flash::FlashBoard::new(header))),
            36 | 132 | 136 | 147 | 172 | 173 => {
                Chip::Other(Box::new(combined::Txc::new(header.mapper)))
            }
            90 | 209 | 211 => Chip::Other(Box::new(combined::Jy::new(header.mapper))),
            99 => Chip::Other(Box::new(extras::VsBoard::default())),
            116 => Chip::Other(Box::new(combined::Three::default())),
            163 => Chip::Other(Box::new(combined::Nanjing::default())),
            252 => Chip::Other(Box::new(konami::Waixing252::default())),
            176 => Chip::Other(Box::new(combined::Fk23c::new(header))),
            n if multi::supports(n) => Chip::Other(Box::new(multi::Multi::new(header))),
            // Two unrelated boards share the number.
            34 if header.submapper == 1 || header.submapper == 0 && header.chr_rom > 0x2000 => {
                latch(Latch::Nina001)
            }
            34 => latch(Latch::Bnrom),
            48 => mmc3(Mmc3Kind::Tc0690),
            64 | 158 => Chip::Other(Box::new(extras::Rambo1::new(header))),
            65 => Chip::Other(Box::new(others::IremH3001::new())),
            66 => latch(Latch::Gxrom),
            67 => Chip::Other(Box::new(sunsoft::Sunsoft3::default())),
            68 => Chip::Other(Box::new(sunsoft::Sunsoft4::default())),
            69 => Chip::Other(Box::new(sunsoft::Fme7::default())),
            70 => latch(Latch::Bandai70),
            71 => latch(Latch::Camerica),
            72 => latch(Latch::Jaleco72),
            73 => Chip::Other(Box::new(konami::Vrc3::default())),
            75 | 151 => simple(true),
            76 => mmc3(Mmc3Kind::Namco76),
            77 => latch(Latch::Irem77),
            78 => latch(Latch::Irem78),
            79 | 146 => latch(Latch::Nina003),
            80 | 82 | 207 | 552 => Chip::Other(Box::new(others::TaitoX1::new(header))),
            85 => Chip::Other(Box::new(konami::Vrc7::new())),
            86 => latch(Latch::Jaleco86),
            87 => latch(Latch::Jaleco87),
            88 => mmc3(Mmc3Kind::Namco88),
            89 => latch(Latch::Sunsoft89),
            92 => latch(Latch::Jaleco92),
            93 => latch(Latch::Sunsoft93),
            94 => latch(Latch::Un1rom),
            95 => mmc3(Mmc3Kind::Namco95),
            96 => Chip::Other(Box::new(extras::OekaKids::default())),
            97 => latch(Latch::Irem97),
            115 => mmc3(Mmc3Kind::Outer115),
            118 => mmc3(Mmc3Kind::Txsrom),
            119 => mmc3(Mmc3Kind::Tqrom),
            140 => latch(Latch::Jaleco140),
            152 => latch(Latch::Bandai152),
            154 => mmc3(Mmc3Kind::Namco154),
            180 => latch(Latch::UxromInverted),
            184 => latch(Latch::Sunsoft184),
            185 => latch(Latch::CnromProtected),
            188 => latch(Latch::Bandai188),
            193 => Chip::Other(Box::new(extras::Tc112::default())),
            206 => mmc3(Mmc3Kind::Namco108),
            224 => mmc3(Mmc3Kind::Jncota224),
            232 => latch(Latch::CamericaQuattro),
            250 => mmc3(Mmc3Kind::Nitra250),
            268 => mmc3(Mmc3Kind::Coolboy(if header.submapper & 1 == 0 {
                0x6000
            } else {
                0x5000
            })),
            446 if header.submapper == 3 => Chip::Other(Box::new(extras::Smd172b::new())),
            547 => Chip::Other(Box::new(extras::Vrc5::new())),
            _ => return None,
        };
        let watches_ppu = match &chip {
            Chip::Mmc3(m) => !m.is_108(),
            Chip::Other(c) => c.watches_ppu(),
            _ => false,
        };
        let bus_conflicts = match &chip {
            Chip::Latch(l, _) => l.has_bus_conflicts(header),
            Chip::Other(c) => c.bus_conflicts(),
            _ => false,
        };
        let other = match &chip {
            Chip::Other(c) => Some(c),
            _ => None,
        };
        let mut board = Self {
            reads: match &chip {
                Chip::Mmc3(m) => matches!(m.kind, Mmc3Kind::Clone(n) if clones::reads(n)),
                _ => other.is_some_and(|c| c.reads()),
            },
            sounds: other.is_some_and(|c| c.sounds()),
            fetches: other.is_some_and(|c| c.fetches()),
            clocked: match &chip {
                Chip::Other(c) => c.clocked(),
                Chip::Mmc1(m) => m.event.is_some(),
                Chip::Mmc3(m) => m.kind == Mmc3Kind::Tc0690,
                _ => false,
            },
            watches_ppu,
            watches_fetches: match &chip {
                Chip::Mmc3(m) => m.kind == Mmc3Kind::Clone(165),
                _ => matches!(chip, Chip::Mmc2(_)),
            },
            bus_conflicts,
            banks: Banks::new(header),
            chip,
        };
        board.map(header);
        Some(board)
    }

    fn map(&mut self, header: &Header) {
        let b = &mut self.banks;
        match &self.chip {
            Chip::Latch(l, regs) => l.map(regs, header, b),
            Chip::Mmc1(m) => m.map(header, b),
            Chip::Mmc2(m) => m.map(header, b),
            Chip::Mmc3(m) => m.map(header, b),
            Chip::Simple(m) => m.map(header, b),
            Chip::Other(c) => c.map(header, b),
        }
    }

    /// Whether a write reaches one of the board's registers.
    pub fn answers(&self, addr: u16) -> bool {
        match &self.chip {
            Chip::Latch(l, _) => l.answers(addr),
            Chip::Other(c) => c.answers(addr),
            Chip::Mmc3(Mmc3 {
                kind: Mmc3Kind::Clone(n),
                ..
            }) => clones::answers(*n, addr),
            Chip::Mmc3(m) => {
                addr >= 0x8000
                    || match m.kind {
                        Mmc3Kind::Outer115 => addr >= 0x6000,
                        Mmc3Kind::Jncota224 => addr == 0x5000,
                        Mmc3Kind::Coolboy(0x5000) => addr >> 12 == 5,
                        Mmc3Kind::Coolboy(at) => addr >= at,
                        _ => false,
                    }
            }
            _ => addr >= 0x8000,
        }
    }

    /// `cycle` is the CPU cycle, which MMC1 needs to ignore the second of
    /// two writes in a row. `true` if the banks may have changed.
    pub fn write(&mut self, header: &Header, addr: u16, v: u8, cycle: u64) -> bool {
        match &mut self.chip {
            Chip::Latch(l, regs) => l.write(regs, header, addr, v),
            Chip::Mmc1(m) => m.write(addr, v, cycle),
            Chip::Mmc2(m) => m.write(addr, v),
            Chip::Mmc3(m) => m.write(header, addr, v),
            Chip::Simple(m) => m.write(addr, v),
            Chip::Other(c) => {
                if !c.write(header, addr, v) {
                    return false;
                }
            }
        }
        self.map(header);
        true
    }

    fn other(&self) -> Option<&dyn chip::Chip> {
        match &self.chip {
            Chip::Other(c) => Some(c.as_ref()),
            _ => None,
        }
    }

    pub fn fds(&self) -> Option<&fds::Fds> {
        self.other().and_then(|c| c.fds())
    }

    pub fn fds_mut(&mut self) -> Option<&mut fds::Fds> {
        match &mut self.chip {
            Chip::Other(c) => c.fds_mut(),
            _ => None,
        }
    }

    /// The Disk System switched off and on, its disk left in. `false` on
    /// any other board.
    pub fn power_fds(&mut self, header: &Header) -> bool {
        let Some(fds) = self.fds_mut() else {
            return false;
        };
        fds.power();
        self.map(header);
        true
    }

    /// The board's own answer to a CPU read, if it has one.
    pub fn read(&mut self, addr: u16, open_bus: u8) -> Option<u8> {
        match &mut self.chip {
            Chip::Mmc3(m) => match m.kind {
                Mmc3Kind::Clone(n) => m.read_clone(n, addr, open_bus),
                _ => None,
            },
            Chip::Other(c) => c.read(addr, open_bus),
            _ => None,
        }
    }

    pub fn window(&self, addr: u16) -> Option<Window> {
        if let Chip::Mmc3(m) = &self.chip {
            return m.window(addr);
        }
        self.other().and_then(|c| c.window(addr))
    }

    /// `true` if the banks changed.
    pub fn after_read(&mut self, header: &Header, addr: u16, v: &mut u8) -> bool {
        let changed = match &mut self.chip {
            Chip::Mmc3(m) => m.after_read(addr, v),
            Chip::Other(c) => c.after_read(addr, v),
            _ => false,
        };
        if changed {
            self.map(header);
        }
        changed
    }

    pub fn insert(&mut self, prg: &[u8]) {
        if let Chip::Other(c) = &mut self.chip {
            c.insert(prg);
        }
    }

    /// See [`chip::Chip::resets`].
    pub fn resets(&self) -> Option<u8> {
        match &self.chip {
            Chip::Mmc3(m) => m.starts_over().then_some(0),
            _ => self.other().and_then(|c| c.resets()),
        }
    }

    pub fn set_resets(&mut self, header: &Header, n: u8) {
        if let Chip::Other(c) = &mut self.chip {
            c.set_resets(n);
            self.map(header);
        }
    }

    /// One CPU cycle, for the boards that are `clocked`. `true` if the
    /// banks changed.
    pub fn clock(&mut self, header: &Header, owed: bool) -> bool {
        let changed = match &mut self.chip {
            Chip::Other(c) if owed => c.clock_owed(),
            Chip::Other(c) => c.clock(),
            Chip::Mmc3(m) => {
                m.clock();
                false
            }
            Chip::Mmc1(m) => {
                m.clock();
                false
            }
            _ => false,
        };
        if changed {
            self.map(header);
        }
        changed
    }

    pub fn sound(&self) -> f32 {
        self.other().map_or(0.0, |c| c.sound())
    }

    pub fn sound_steady(&self) -> u32 {
        self.other().map_or(u32::MAX, |c| c.sound_steady())
    }

    /// The answer to a PPU read, on the boards with `fetches`, and whether
    /// the banks changed.
    pub fn fetch(&mut self, header: &Header, addr: u16) -> (Fetch, bool) {
        let Chip::Other(c) = &mut self.chip else {
            return (Fetch::Banks, false);
        };
        let (found, changed) = c.fetch(addr);
        if changed {
            self.map(header);
        }
        (found, changed)
    }

    /// `true` if a write to a nametable stays in the board.
    pub fn nametable_write(&mut self, addr: u16, v: u8) -> bool {
        match &mut self.chip {
            Chip::Other(c) => c.nametable_write(addr, v),
            _ => false,
        }
    }

    pub fn ppu_control(&mut self, v: u8) {
        if let Chip::Other(c) = &mut self.chip {
            c.ppu_control(v);
        }
    }

    /// The chip's own memory that a battery keeps.
    pub fn kept(&self) -> &[u8] {
        self.other().map_or(&[], |c| c.kept())
    }

    /// A write to `addr` can change what `kept` has.
    pub fn saves(&self, addr: u16) -> bool {
        self.other()
            .is_some_and(|c| !c.kept().is_empty() && c.saves(addr))
    }

    pub fn load_kept(&mut self, data: &[u8]) {
        if let Chip::Other(c) = &mut self.chip {
            let kept = c.kept_mut();
            let n = kept.len().min(data.len());
            kept[..n].copy_from_slice(&data[..n]);
            c.kept_loaded();
        }
    }

    /// `true` if the banks changed.
    #[inline]
    pub fn ppu_address(&mut self, header: &Header, addr: u16, dot: u64) -> bool {
        let changed = match &mut self.chip {
            Chip::Mmc3(m) => {
                m.ppu_address(header, addr, dot);
                false
            }
            Chip::Other(c) => c.ppu_address(addr, dot),
            _ => false,
        };
        if changed {
            self.map(header);
        }
        changed
    }

    /// A pattern byte was read. `true` if that changed the banks.
    pub fn fetched(&mut self, header: &Header, addr: u16) -> bool {
        let changed = match &mut self.chip {
            Chip::Mmc2(m) => m.fetched(addr),
            Chip::Mmc3(m) => m.fetched_165(addr),
            _ => false,
        };
        if changed {
            self.map(header);
        }
        changed
    }

    pub fn shows_ppu(&self, addr: u16) -> bool {
        matches!(&self.chip, Chip::Other(c) if c.shows_ppu(addr))
    }

    pub fn settle(&mut self, clocks: Option<u32>, held: u32) {
        if let Chip::Other(c) = &mut self.chip {
            c.settle(clocks, held);
        }
    }

    /// PPU dots that can go by before the board could ask for an interrupt
    /// because of them.
    pub fn quiet_dots(&self, drawing: bool) -> u32 {
        match &self.chip {
            Chip::Other(c) => c.quiet_dots(drawing),
            Chip::Mmc3(m) => m.quiet_dots(),
            _ => u32::MAX,
        }
    }

    pub fn irq(&self) -> bool {
        match &self.chip {
            Chip::Mmc3(m) => m.irq,
            Chip::Other(c) => c.irq(),
            Chip::Mmc1(m) => m.event.as_ref().is_some_and(|e| e.irq),
            _ => false,
        }
    }

    /// Where 0x6000 to 0x7FFF lands, on the boards that don't just switch
    /// 8 KiB banks there; `None` on the others.
    pub fn ram(&self, addr: u16) -> Option<RamAt> {
        let m = match &self.chip {
            Chip::Other(c) => return c.ram(addr),
            Chip::Mmc3(m) if m.kind == Mmc3Kind::Mmc6 => m,
            _ => return None,
        };
        // MMC6's own kilobyte at 0x7000, in two halves switched apart.
        let bits = match addr {
            ..0x7000 => 0,
            _ if addr & 0x200 != 0 => m.ram >> 6,
            _ => m.ram >> 4,
        };
        Some(RamAt {
            at: addr as usize & 0x3FF,
            read: bits & 2 != 0,
            write: bits & 3 == 3,
        })
    }

    pub fn save(&self, w: &mut StateWriter) {
        let side = |w: &mut StateWriter, s: Option<bool>| {
            w.u8(match s {
                None => 0,
                Some(false) => 1,
                Some(true) => 2,
            });
        };
        match &self.chip {
            Chip::Latch(_, regs) => w.bytes(regs),
            Chip::Mmc1(m) => {
                w.bytes(&[m.shift, m.count, m.control, m.chr[0], m.chr[1], m.prg]);
                w.u64(m.last_write);
                if let Some(e) = &m.event {
                    w.u32(e.clock);
                    w.bool(e.unlocked);
                    w.bool(e.irq);
                }
            }
            Chip::Mmc2(m) => {
                w.bytes(&[m.prg, m.chr[0][0], m.chr[0][1], m.chr[1][0], m.chr[1][1]]);
                w.bytes(&m.latch);
                side(w, m.horizontal);
            }
            Chip::Mmc3(m) => {
                w.u8(m.select);
                w.bytes(&m.regs);
                side(w, m.horizontal);
                w.bytes(&[m.ram, m.irq_latch, m.irq_counter]);
                for v in [m.irq_reload, m.irq_enabled, m.irq, m.a12] {
                    w.bool(v);
                }
                w.u64(m.a12_fell);
                w.u8(m.irq_in);
                w.bytes(&m.outer[..m.outers()]);
            }
            Chip::Simple(m) => {
                w.bytes(&m.regs);
                side(w, m.horizontal);
            }
            Chip::Other(c) => {
                // The same list of fields saves and loads, and wants to be
                // able to change them.
                let done = c.clone().sync(&mut Io::Save(w));
                debug_assert!(done.is_ok(), "writing can't fail");
            }
        }
    }

    pub fn load(&mut self, header: &Header, r: &mut StateReader) -> Result<(), StateError> {
        let side = |r: &mut StateReader| -> Result<Option<bool>, StateError> {
            Ok(match r.u8()? {
                0 => None,
                v => Some(v == 2),
            })
        };
        match &mut self.chip {
            Chip::Latch(_, regs) => r.bytes_into(regs)?,
            Chip::Mmc1(m) => {
                let mut v = [0; 6];
                r.bytes_into(&mut v)?;
                m.shift = v[0];
                m.count = v[1].min(4);
                m.control = v[2];
                m.chr = [v[3], v[4]];
                m.prg = v[5];
                m.last_write = r.u64()?;
                if let Some(e) = &mut m.event {
                    e.clock = r.u32()?;
                    e.unlocked = r.bool()?;
                    e.irq = r.bool()?;
                }
            }
            Chip::Mmc2(m) => {
                let mut v = [0; 7];
                r.bytes_into(&mut v)?;
                m.prg = v[0];
                m.chr = [[v[1], v[2]], [v[3], v[4]]];
                m.latch = [v[5] & 1, v[6] & 1];
                m.horizontal = side(r)?;
            }
            Chip::Mmc3(m) => {
                m.select = r.u8()?;
                r.bytes_into(&mut m.regs)?;
                m.horizontal = side(r)?;
                m.ram = r.u8()?;
                m.irq_latch = r.u8()?;
                m.irq_counter = r.u8()?;
                m.irq_reload = r.bool()?;
                m.irq_enabled = r.bool()?;
                m.irq = r.bool()?;
                m.a12 = r.bool()?;
                m.a12_fell = r.u64()?;
                m.irq_in = r.u8()?;
                let n = m.outers();
                r.bytes_into(&mut m.outer[..n])?;
            }
            Chip::Simple(m) => {
                r.bytes_into(&mut m.regs)?;
                m.horizontal = side(r)?;
            }
            Chip::Other(c) => c.sync(&mut Io::Load(r))?,
        }
        self.banks = Banks::new(header);
        self.map(header);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::cartridge::Cartridge;
    use crate::cartridge::tests::rom as ines;
    use tessera_core::{StateReader, StateWriter};

    /// `ines`, with each 8 KiB of PRG and 1 KiB of CHR holding its number.
    fn rom(mapper: u8, prg: u8, chr: u8, flags6: u8) -> Vec<u8> {
        let mut data = ines(mapper, prg, chr, flags6);
        let (head, body) = data.split_at_mut(16);
        let (p, c) = body.split_at_mut(head[4] as usize * 0x4000);
        for (i, bank) in p.chunks_mut(0x2000).enumerate() {
            bank.fill(i as u8);
        }
        for (i, bank) in c.chunks_mut(0x400).enumerate() {
            bank.fill(i as u8);
        }
        data
    }

    fn cart(mapper: u8, prg: u8, chr: u8) -> Cartridge {
        Cartridge::from_bytes(&rom(mapper, prg, chr, 0)).unwrap()
    }

    fn prg(c: &Cartridge) -> [u8; 4] {
        [0x8000, 0xA000, 0xC000, 0xE000].map(|a| c.cpu_read(a).unwrap())
    }

    fn chr(c: &Cartridge) -> [u8; 8] {
        std::array::from_fn(|i| c.chr_peek(i as u16 * 0x400))
    }

    fn pages(c: &Cartridge) -> [usize; 4] {
        std::array::from_fn(|i| c.nametable_index(0x2000 + i as u16 * 0x400) / 0x400)
    }

    #[test]
    fn mmc3_banks_both_ways() {
        let mut c = cart(4, 8, 16);
        for (r, v) in [10, 20, 30, 31, 32, 33, 3, 4].into_iter().enumerate() {
            c.cpu_write(0x8000, r as u8, 0);
            c.cpu_write(0x8001, v, 0);
        }
        assert_eq!(prg(&c), [3, 4, 14, 15]);
        assert_eq!(chr(&c), [10, 11, 20, 21, 30, 31, 32, 33]);
        c.cpu_write(0x8000, 0xC0, 0);
        assert_eq!(prg(&c), [14, 4, 3, 15]);
        assert_eq!(chr(&c), [30, 31, 32, 33, 10, 11, 20, 21]);
        c.cpu_write(0xA000, 0, 0);
        assert_eq!(pages(&c), [0, 1, 0, 1]);
        c.cpu_write(0xA000, 1, 0);
        assert_eq!(pages(&c), [0, 0, 1, 1]);
    }

    /// The PPU's address line A12, low long enough to count and high again.
    fn line(c: &mut Cartridge, dot: &mut u64) {
        c.ppu_address(0x0000, *dot);
        *dot += 200;
        c.ppu_address(0x1000, *dot);
        *dot += 141;
    }

    #[test]
    fn mmc3_counts_lines() {
        let mut c = cart(4, 8, 16);
        let mut dot = 1000;
        c.ppu_address(0x1000, 0);
        c.cpu_write(0xC000, 3, 0);
        c.cpu_write(0xC001, 0, 0);
        c.cpu_write(0xE001, 0, 0);
        for n in 0..3 {
            line(&mut c, &mut dot);
            assert!(!c.irq(), "after {n}");
        }
        line(&mut c, &mut dot);
        assert!(c.irq());
        c.cpu_write(0xE000, 0, 0);
        assert!(!c.irq());
        // Short dips, as between two sprites' fetches, don't count.
        c.cpu_write(0xC000, 1, 0);
        c.cpu_write(0xC001, 0, 0);
        c.cpu_write(0xE001, 0, 0);
        for _ in 0..20 {
            c.ppu_address(0x0000, dot);
            c.ppu_address(0x1000, dot + 4);
            dot += 8;
        }
        assert!(!c.irq());
    }

    /// The same with a NES 2.0 header: `prg` 16 KiB and `chr` 8 KiB banks.
    fn cart2(mapper: u16, submapper: u8, prg: u8, chr: u8, chr_ram: u8) -> Cartridge {
        let mut data = rom(mapper as u8, prg, chr, 0);
        data[7] |= 8;
        data[8] = submapper << 4 | (mapper >> 8) as u8;
        data[11] = chr_ram;
        Cartridge::from_bytes(&data).unwrap()
    }

    #[test]
    fn rambo1_counts_lines_or_cycles() {
        let mut c = cart(64, 8, 16);
        for (r, v) in [(6, 3), (7, 4), (15, 5), (0, 8), (8, 40)] {
            c.cpu_write(0x8000, 0x20 | r, 0);
            c.cpu_write(0x8001, v, 0);
        }
        assert_eq!(prg(&c), [3, 4, 5, 15]);
        assert_eq!(chr(&c)[..2], [8, 40]);
        c.cpu_write(0x8000, 0x40, 0);
        assert_eq!(prg(&c), [5, 3, 4, 15]);
        // Four lines for 2, and two cycles more.
        let mut dot = 1000;
        c.ppu_address(0x1000, 0);
        c.cpu_write(0xC000, 2, 0);
        c.cpu_write(0xC001, 0, 0);
        c.cpu_write(0xE001, 0, 0);
        for n in 0..4 {
            assert!(!c.irq(), "after {n}");
            line(&mut c, &mut dot);
        }
        c.clock(false);
        assert!(!c.irq());
        c.clock(false);
        assert!(c.irq());
        c.cpu_write(0xE000, 0, 0);
        c.cpu_write(0xC001, 1, 0);
        c.cpu_write(0xE001, 0, 0);
        let cycles = (1..100).find(|_| {
            c.clock(false);
            c.irq()
        });
        assert_eq!(cycles, Some(17));
    }

    #[test]
    fn oeka_kids_tiles_follow_the_nametable() {
        let mut c = cart(96, 8, 0);
        for bank in 0..4u8 {
            c.ppu_address(0x2000 | (bank as u16) << 8, 0);
            c.ppu_address(0x0000, 0);
            c.chr_write(0, 0x10 | bank);
        }
        c.ppu_address(0x2200, 0);
        assert_eq!(c.chr_read(0), 0x12);
        // Only the first of a tile's reads counts.
        c.ppu_address(0x23C0, 0);
        assert_eq!(c.chr_read(0), 0x12);
        assert_eq!(c.chr_read(0x1000), 0x13);
    }

    #[test]
    fn smd172b_becomes_an_h3001() {
        let mut c = cart2(446, 3, 64, 0, 0x0C);
        assert_eq!(prg(&c), [0, 1, 0x1E, 0x1F]);
        for (addr, v) in [(0x5001, 0x40), (0x5003, 0xE0), (0x5000, 0x81)] {
            c.cpu_write(addr, v, 0);
        }
        assert_eq!(prg(&c), [0x40, 0x41, 0x5E, 0x5F]);
        c.cpu_write(0x5001, 0, 0);
        c.cpu_write(0x8000, 5, 0);
        assert_eq!(prg(&c), [0x45, 0x41, 0x5E, 0x5F], "locked");
    }

    #[test]
    fn coolboy_picks_a_part_of_the_rom() {
        let mut c = cart2(268, 0, 64, 0, 0x0B);
        assert_eq!(prg(&c)[2..], [62, 63]);
        // Its second 128 KiB.
        c.cpu_write(0x6000, 0x41, 0);
        c.cpu_write(0x6001, 0x80, 0);
        c.cpu_write(0x6003, 0x80, 0);
        assert_eq!(prg(&c), [16, 17, 30, 31]);
        c.cpu_write(0x6000, 0, 0);
        assert_eq!(prg(&c), [16, 17, 30, 31], "locked");
    }

    #[test]
    fn vrc5_finds_kanji() {
        let mut c = cart2(547, 0, 40, 16, 7);
        assert_eq!(prg(&c), [0, 0, 0, 79]);
        c.cpu_write(0xD200, 0x42, 0);
        assert_eq!(prg(&c)[0], 0x12);
        // The first kanji, 0x3021 in JIS: its top right quarter.
        for (addr, v) in [(0xDB00, 1), (0xDC00, 0x21), (0xDD00, 0x30)] {
            c.cpu_write(addr, v, 0);
        }
        assert_eq!(
            [0xDC00, 0xDD00].map(|a| c.cpu_access(a, 0)),
            [Some(0x05), Some(0x50)]
        );
        // The second nametable's byte picks CHR ROM for the background only.
        c.cpu_write(0xDA00, 1, 0);
        c.nametable_write(0x2000, 0xC1);
        c.nametable_read(0x2000);
        c.nametable_read(0x23C0);
        assert_eq!(c.chr_read(0x0000), 2, "the ROM's third kilobyte");
        assert_eq!(c.chr_read(0x0008), 0xFF);
        c.nametable_read(0x2000);
        c.nametable_read(0x2000);
        assert_eq!(c.chr_read(0x0000), 0, "a sprite's, in RAM");
    }

    #[test]
    fn copier_games_find_the_trainer() {
        let mut data = rom(6, 16, 0, 4);
        data.splice(16..16, [0x4C; 512]);
        let mut c = Cartridge::from_bytes(&data).unwrap();
        assert_eq!(c.cpu_read(0x7000), Some(0x4C));
        c.cpu_write(0x8000, 3 << 2, 0);
        assert_eq!(prg(&c), [6, 7, 14, 15]);
        c.cpu_write(0x4502, 0xFE, 0);
        c.cpu_write(0x4503, 0xFF, 0);
        c.clock(false);
        assert!(!c.irq());
        c.clock(false);
        assert!(c.irq());
    }

    #[test]
    fn junk_that_looks_like_nes_2_is_an_old_header() {
        let mut data = rom(1, 16, 0, 0);
        data[7..16].copy_from_slice(b"\xC9\xC0\x90Ni0330");
        assert_eq!(Cartridge::from_bytes(&data).unwrap().header.mapper, 1);
    }

    #[test]
    fn mmc2_switches_when_it_draws_its_tiles() {
        let mut c = cart(9, 8, 16);
        c.cpu_write(0xA000, 5, 0);
        assert_eq!(prg(&c), [5, 13, 14, 15]);
        for (addr, v) in [(0xB000, 1), (0xC000, 2), (0xD000, 3), (0xE000, 4)] {
            c.cpu_write(addr, v, 0);
        }
        assert_eq!((c.chr_peek(0), c.chr_peek(0x1000)), (8, 16), "0xFE's");
        assert_eq!(c.chr_read(0x0FD8), 11, "the fetch itself sees the old bank");
        c.chr_read(0x1FDF);
        assert_eq!((c.chr_peek(0), c.chr_peek(0x1000)), (4, 12), "0xFD's");
        c.chr_read(0x0FE9);
        assert_eq!(c.chr_peek(0), 4, "MMC2's first latch wants 0xFE8 exactly");
        c.chr_read(0x0FE8);
        assert_eq!(c.chr_peek(0), 8);
    }

    #[test]
    fn plain_boards_switch() {
        let mut c = cart(7, 8, 0);
        c.cpu_write(0x8000, 0x12, 0);
        assert_eq!((prg(&c), pages(&c)), ([8, 9, 10, 11], [1; 4]));
        let mut c = cart(66, 8, 4);
        c.cpu_write(0x8000, 0x21, 0);
        assert_eq!((c.cpu_read(0x8000), c.chr_peek(0)), (Some(8), 8));
        let mut c = cart(71, 8, 0);
        c.cpu_write(0xC000, 3, 0);
        assert_eq!(prg(&c), [6, 7, 14, 15]);
        let mut c = cart(87, 2, 4);
        c.cpu_write(0x6000, 1, 0);
        assert_eq!(c.chr_peek(0), 16, "the two bits are swapped");
        let mut c = cart(34, 4, 8);
        c.cpu_write(0x7FFD, 1, 0);
        c.cpu_write(0x7FFE, 2, 0);
        assert_eq!((c.cpu_read(0x8000), c.chr_peek(0)), (Some(4), 8));
        assert_eq!(
            c.cpu_read(0x7FFD),
            Some(1),
            "the RAM underneath gets it too"
        );
    }

    #[test]
    fn tqrom_mixes_rom_and_ram() {
        let mut c = cart(119, 8, 8);
        c.cpu_write(0x8000, 2, 0);
        c.cpu_write(0x8001, 0x41, 0);
        c.chr_write(0x1000, 0x5A);
        assert_eq!(c.chr_peek(0x1000), 0x5A);
        c.cpu_write(0x8001, 9, 0);
        c.chr_write(0x1000, 0);
        assert_eq!(c.chr_peek(0x1000), 9, "ROM can't be written");
    }

    #[test]
    fn txsrom_picks_nametables_by_bank() {
        let mut c = cart(118, 8, 16);
        c.cpu_write(0x8000, 0, 0);
        c.cpu_write(0x8001, 0x80, 0);
        assert_eq!(pages(&c), [1, 1, 0, 0]);
    }

    #[test]
    fn vrc4_banks_and_counts() {
        let mut c = cart(23, 8, 16);
        c.cpu_write(0x8000, 5, 0);
        c.cpu_write(0xA000, 6, 0);
        assert_eq!(prg(&c), [5, 6, 14, 15]);
        c.cpu_write(0x9002, 2, 0);
        assert_eq!(prg(&c), [14, 6, 5, 15]);
        c.cpu_write(0xB002, 0x0A, 0);
        c.cpu_write(0xB003, 0x01, 0);
        assert_eq!(chr(&c)[1], 0x1A);
        // Count cycles from 0xFD: the third one is the overflow.
        for (addr, v) in [(0xF000, 0x0D), (0xF001, 0x0F), (0xF002, 6)] {
            c.cpu_write(addr, v, 0);
        }
        c.clock(false);
        c.clock(false);
        assert!(!c.irq());
        c.clock(false);
        assert!(c.irq());
        c.cpu_write(0xF003, 0, 0);
        assert!(!c.irq());
        // By lines, a step is 341 dots at three a cycle.
        c.cpu_write(0xF000, 0x0F, 0);
        c.cpu_write(0xF002, 2, 0);
        for _ in 0..113 {
            c.clock(false);
        }
        assert!(!c.irq());
        c.clock(false);
        assert!(c.irq());
    }

    #[test]
    fn fme7_shows_rom_or_ram_at_0x6000() {
        let mut c = cart(69, 8, 16);
        let set = |c: &mut Cartridge, r, v| {
            c.cpu_write(0x8000, r, 0);
            c.cpu_write(0xA000, v, 0);
        };
        set(&mut c, 8, 3);
        assert_eq!(c.cpu_read(0x6000), Some(3));
        c.cpu_write(0x6000, 9, 0);
        assert_eq!(c.cpu_read(0x6000), Some(3), "ROM can't be written");
        set(&mut c, 8, 0xC0);
        c.cpu_write(0x6000, 9, 0);
        assert_eq!(c.cpu_read(0x6000), Some(9));
        set(&mut c, 8, 0x40);
        assert_eq!(c.cpu_read(0x6000), None, "off");
    }

    #[test]
    fn namco163_shows_nametable_ram_as_patterns_and_keeps_its_own() {
        let mut data = rom(19, 8, 16, 2);
        data[7] |= 0x08;
        let mut c = Cartridge::from_bytes(&data).unwrap();
        c.cpu_write(0x8000, 0xE1, 0);
        c.vram[0x400] = 0x77;
        assert_eq!(c.chr_peek(0), 0x77);
        c.cpu_write(0xE800, 0x40, 0);
        assert_ne!(c.chr_peek(0), 0x77);
        c.cpu_write(0xF800, 0x85, 0);
        c.cpu_write(0x4800, 0x12, 0);
        c.cpu_write(0x4800, 0x34, 0);
        assert_eq!(c.battery()[5..7], [0x12, 0x34]);
        let mut again = Cartridge::from_bytes(&data).unwrap();
        again.load_battery(&c.battery()).unwrap();
        again.reset();
        again.cpu_write(0xF800, 0x06, 0);
        assert_eq!(again.cpu_access(0x4800, 0), Some(0x34));
    }

    #[test]
    fn mmc5_counts_lines_by_the_nametable_reads() {
        let mut c = cart(5, 8, 16);
        c.cpu_write(0x5203, 2, 0);
        c.cpu_write(0x5204, 0x80, 0);
        let mut lines = 0;
        while !c.irq() {
            // Three of the same nametable read, then the attributes.
            for addr in [0x2000, 0x2000, 0x2000, 0x23C0, 0x0000, 0x0008] {
                c.ppu_address(addr, 0);
                if addr < 0x2000 {
                    c.chr_read(addr);
                } else {
                    c.nametable_read(addr);
                }
                c.clock(false);
            }
            lines += 1;
            assert!(lines < 10);
        }
        assert_eq!(lines, 3, "the first is line 0");
        assert_eq!(c.cpu_access(0x5204, 0), Some(0x80 | 0x40));
        assert!(!c.irq(), "reading it answers it");
        c.cpu_write(0x5205, 200, 0);
        c.cpu_write(0x5206, 100, 0);
        let product = [0x5205, 0x5206].map(|a| c.cpu_access(a, 0).unwrap());
        assert_eq!(u16::from_le_bytes(product), 20_000);
    }

    #[test]
    fn nrom_368_has_rom_from_0x4800() {
        let mut data = rom(0, 3, 1, 0);
        for (i, page) in data[16..16 + 0xC000].chunks_mut(0x800).enumerate() {
            page.fill(i as u8);
        }
        let c = Cartridge::from_bytes(&data).unwrap();
        assert_eq!(c.cpu_read(0x47FF), None);
        for (addr, page) in [
            (0x4800, 1),
            (0x5FFF, 3),
            (0x6000, 4),
            (0x8000, 8),
            (0xFFFF, 23),
        ] {
            assert_eq!(c.cpu_read(addr), Some(page), "{addr:#X}");
        }
        let plain = Cartridge::from_bytes(&rom(0, 2, 1, 0)).unwrap();
        assert_eq!(plain.cpu_read(0x5000), None);
    }

    /// Every bank in every mode, by the table at
    /// nesdev.org/wiki/Action_53_mapper: `o` is a bit of the outer bank and
    /// `i` one of the inner.
    #[test]
    fn action_53_follows_the_published_table() {
        const TABLE: [(u8, &str, &str); 12] = [
            (0x00, "oooooooo0", "oooooooo1"),
            (0x08, "oooooooo0", "ooooooooi"),
            (0x0C, "ooooooooi", "oooooooo1"),
            (0x10, "oooooooi0", "oooooooi1"),
            (0x18, "oooooooo0", "oooooooii"),
            (0x1C, "oooooooii", "oooooooo1"),
            (0x20, "ooooooii0", "ooooooii1"),
            (0x28, "oooooooo0", "ooooooiii"),
            (0x2C, "ooooooiii", "oooooooo1"),
            (0x30, "oooooiii0", "oooooiii1"),
            (0x38, "oooooooo0", "oooooiiii"),
            (0x3C, "oooooiiii", "oooooooo1"),
        ];
        let bank = |row: &str, outer: u32, inner: u32| {
            let inner_bits = row.matches('i').count();
            let mut left = inner_bits;
            row.chars().enumerate().fold(0, |n, (at, c)| {
                let bit = match c {
                    'o' => outer >> (7 - at) & 1,
                    'i' => {
                        left -= 1;
                        inner >> left & 1
                    }
                    c => c as u32 - '0' as u32,
                };
                n << 1 | bit
            })
        };
        let mut data = rom(28, 32, 0, 0);
        for (i, bank) in data[16..16 + 32 * 0x4000].chunks_mut(0x4000).enumerate() {
            bank.fill(i as u8);
        }
        let mut c = Cartridge::from_bytes(&data).unwrap();
        assert_eq!(c.cpu_read(0xFFFF), Some(31), "it starts at the end");
        let set = |c: &mut Cartridge, reg, v| {
            c.cpu_write(0x5000, reg, 0);
            c.cpu_write(0x8000, v, 0);
        };
        for (mode, low, high) in TABLE {
            set(&mut c, 0x80, mode);
            for outer in 0..16 {
                set(&mut c, 0x81, outer);
                for inner in 0..16 {
                    set(&mut c, 0x01, inner);
                    let want = [low, high].map(|r| bank(r, outer as u32, inner as u32) as u8);
                    let got = [0x8000, 0xC000].map(|a| c.cpu_read(a).unwrap());
                    assert_eq!(got, want, "mode {mode:#X} outer {outer} inner {inner}");
                }
            }
        }
    }

    #[test]
    fn every_board_starts_and_round_trips() {
        for mapper in 0..=255 {
            let Ok(mut c) = Cartridge::from_bytes(&rom(mapper, 8, 16, 2)) else {
                continue;
            };
            for (i, addr) in (0x4100..=0xFFFFu16).step_by(0x3FD).enumerate() {
                c.cpu_write(addr, (i * 37) as u8 & 0x7F, i as u64 * 9);
                c.ppu_address(if i % 2 == 0 { 0 } else { 0x1000 }, i as u64 * 50);
                c.clock(false);
            }
            let mut w = StateWriter::new();
            c.save(&mut w);
            let state = w.into_bytes();
            let mut again = Cartridge::from_bytes(&rom(mapper, 8, 16, 2)).unwrap();
            again.load(&mut StateReader::new(&state)).unwrap();
            for addr in (0x6000..=0xFFFF).step_by(0x1000) {
                assert_eq!(c.cpu_read(addr), again.cpu_read(addr), "mapper {mapper}");
            }
            assert_eq!(chr(&c), chr(&again), "mapper {mapper}");
            assert_eq!(
                c.nametable_banks(),
                again.nametable_banks(),
                "mapper {mapper}"
            );
            assert_eq!(c.irq(), again.irq(), "mapper {mapper}");
        }
    }

    /// 45: four registers in turn, then the last one's bit 6 locks them. And
    /// 12's register is only below 0x6000, not where a game keeps its RAM.
    #[test]
    fn clones_keep_their_registers_apart() {
        let mut c = cart(45, 32, 32);
        for v in [0, 0x10, 0x0F, 0x70] {
            c.cpu_write(0x6000, v, 0);
        }
        assert_eq!(prg(&c), [0x10, 0x11, 0x1E, 0x1F]);
        c.cpu_write(0x6000, 0x80, 0);
        assert_eq!(chr(&c)[0], 0);

        let mut data = rom(12, 8, 64, 0);
        data[16 + 8 * 0x4000 + 0x100 * 0x400] = 0x77;
        let mut c = Cartridge::from_bytes(&data).unwrap();
        c.cpu_write(0x6000, 0x11, 0);
        assert_eq!(chr(&c)[0], 0);
        c.cpu_write(0x4100, 0x01, 0);
        assert_eq!(chr(&c)[0], 0x77);
    }

    /// The J.Y. chip counts down CPU cycles, eight at a time here.
    #[test]
    fn jy_counts_and_multiplies() {
        let mut c = cart(90, 8, 8);
        for (addr, v) in [(0xC001, 0x84), (0xC004, 7), (0xC005, 1), (0xC003, 0)] {
            c.cpu_write(addr, v, 0);
        }
        let cycles = (1..100).find(|_| {
            c.clock(false);
            c.irq()
        });
        assert_eq!(cycles, Some(16));
        c.cpu_write(0xC002, 0, 0);
        assert!(!c.irq());
        c.cpu_write(0x5800, 200, 0);
        c.cpu_write(0x5801, 3, 0);
        assert_eq!(
            [0x5800, 0x5801].map(|a| c.cpu_access(a, 0)),
            [Some(0x58), Some(2)]
        );
    }

    /// GTROM writes its own ROM, and that's its save.
    #[test]
    fn flash_is_written_erased_and_kept() {
        let mut c = cart(111, 2, 0);
        let command = |c: &mut Cartridge, last: &[(u16, u8)]| {
            for &(addr, v) in [(0xD555, 0xAA), (0xAAAA, 0x55)].iter().chain(last) {
                c.cpu_write(addr, v, 0);
            }
        };
        c.cpu_write(0x9000, 0, 0);
        assert_eq!(c.cpu_read(0xA000), Some(1), "no command came first");
        command(
            &mut c,
            &[
                (0xD555, 0x80),
                (0xD555, 0xAA),
                (0xAAAA, 0x55),
                (0xA000, 0x30),
            ],
        );
        assert_eq!(
            [0x9FFF, 0xA000, 0xAFFF, 0xB000].map(|a| c.cpu_access(a, 0)),
            [Some(0), Some(0xFF), Some(0xFF), Some(1)]
        );
        command(&mut c, &[(0xD555, 0xA0), (0xA123, 0x42)]);
        let mut w = StateWriter::new();
        c.save(&mut w);
        let mut again = cart(111, 2, 0);
        again.load(&mut StateReader::new(&w.into_bytes())).unwrap();
        assert_eq!(again.cpu_access(0xA123, 0), Some(0x42));
        assert_eq!(again.cpu_access(0xA124, 0), Some(0xFF));
    }
}
