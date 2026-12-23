//! The boards: which part of the game's memory the console sees where, and
//! the scanline counters some of them have.
//!
//! A board only decides. It fills in [`Banks`], a table of where each
//! window points, whenever one of its registers changes; the cartridge
//! reads through the table, so a memory access costs the same on every
//! board.

use tessera_core::{StateError, StateReader, StateWriter};

use crate::cartridge::{Header, Mirroring};

/// Set in a [`Banks::chr`] bank that is CHR RAM on a board with both.
pub const CHR_RAM: u32 = 0x8000_0000;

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
    /// The kilobyte of nametable RAM each nametable shows.
    pub nametables: [u8; 4],
    /// The 8 KiB bank of cartridge RAM at 0x6000.
    pub ram: u32,
    pub ram_read: bool,
    pub ram_write: bool,
    /// The pattern tables answer (some boards switch them off as copy
    /// protection).
    pub chr_on: bool,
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
        }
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
}

impl Latch {
    /// Writes reach the register through the ROM, which answers at the same
    /// time: the register gets both values ANDed.
    fn has_bus_conflicts(self, header: &Header) -> bool {
        match self {
            // NES 2.0 says so for these; 0 is "not known".
            Latch::Uxrom | Latch::Cnrom | Latch::Axrom => header.submapper == 2,
            Latch::Cprom | Latch::ColorDreams | Latch::UxromInverted => true,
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
            _ => regs[0] = v,
        }
    }

    fn map(self, regs: &[u8; 3], header: &Header, b: &mut Banks) {
        let v = regs[0] as u32;
        let last_16k = (header.prg_rom / 0x4000).max(1) as u32 - 1;
        let single = |upper: bool| {
            if upper {
                Mirroring::SingleUpper.pages()
            } else {
                Mirroring::SingleLower.pages()
            }
        };
        match self {
            Latch::Nrom => {}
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
}

impl Mmc1 {
    fn new() -> Self {
        Self {
            shift: 0,
            count: 0,
            control: 0x0C,
            chr: [0; 2],
            prg: 0,
            last_write: u64::MAX,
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
        let row = if half == 0 && !self.mmc4 { 0x0FFF } else { 0x0FF8 };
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
        }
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

    fn write(&mut self, addr: u16, v: u8) {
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
    fn ppu_address(&mut self, addr: u16, dot: u64) {
        let high = addr & 0x1000 != 0;
        if high && !self.a12 && dot.wrapping_sub(self.a12_fell) >= A12_LOW_DOTS {
            self.clock_irq();
        }
        if !high && self.a12 {
            self.a12_fell = dot;
        }
        self.a12 = high;
    }

    fn clock_irq(&mut self) {
        let was = self.irq_counter;
        let reload = std::mem::take(&mut self.irq_reload);
        if was == 0 || reload {
            self.irq_counter = self.irq_latch;
        } else {
            self.irq_counter -= 1;
        }
        if self.irq_counter == 0 && self.irq_enabled && (!self.rev_a || was != 0 || reload) {
            self.irq = true;
        }
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        let r = self.regs.map(u32::from);
        let banks = (header.prg_rom / 0x2000).max(2) as u32;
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
                    Mmc3Kind::Mmc6 => {}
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
                    *page = (b.chr[table] >> 7 & 1) as u8;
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
                let page = |r: u32| (r >> 5 & 1) as u8;
                b.nametables = [page(r[0]), page(r[0]), page(r[1]), page(r[1])];
                b.chr = b.chr.map(|c| c & 0x1F);
            }
            Mmc3Kind::Namco76 => {
                for slot in 0..4 {
                    b.chr_2k(slot, r[2 + slot]);
                }
            }
            _ => {}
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
                0x8 => self.regs[0] = v & 0x0F,
                0x9 => {
                    self.horizontal = Some(v & 1 != 0);
                    self.regs[3] = (self.regs[3] & 0x0F) | (v & 2) << 3;
                    self.regs[4] = (self.regs[4] & 0x0F) | (v & 4) << 2;
                }
                0xA => self.regs[1] = v & 0x0F,
                0xC => self.regs[2] = v & 0x0F,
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

#[derive(Debug, Clone, PartialEq, Eq)]
enum Chip {
    Latch(Latch, [u8; 3]),
    Mmc1(Mmc1),
    Mmc2(Mmc2),
    Mmc3(Mmc3),
    Simple(Simple),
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
}

impl Board {
    /// The board of a mapper number, or `None` for one that isn't done yet.
    pub fn new(header: &Header) -> Option<Self> {
        let latch = |l: Latch| {
            // CNROM's protected boards want no particular bank at first.
            Chip::Latch(l, [0; 3])
        };
        let mmc3 = |kind| Chip::Mmc3(Mmc3::new(kind, kind == Mmc3Kind::Mmc3 && header.submapper == 4));
        let simple = |vrc1| {
            Chip::Simple(Simple {
                vrc1,
                regs: [0; 8],
                horizontal: None,
            })
        };
        let chip = match header.mapper {
            0 => latch(Latch::Nrom),
            1 | 155 => Chip::Mmc1(Mmc1::new()),
            2 => latch(Latch::Uxrom),
            3 => latch(Latch::Cnrom),
            4 if header.submapper == 1 => mmc3(Mmc3Kind::Mmc6),
            4 => mmc3(Mmc3Kind::Mmc3),
            7 => latch(Latch::Axrom),
            9 => Chip::Mmc2(Mmc2::new(false)),
            10 => Chip::Mmc2(Mmc2::new(true)),
            11 => latch(Latch::ColorDreams),
            13 => latch(Latch::Cprom),
            33 => simple(false),
            // Two unrelated boards share the number.
            34 if header.submapper == 1 || header.submapper == 0 && header.chr_rom > 0x2000 => {
                latch(Latch::Nina001)
            }
            34 => latch(Latch::Bnrom),
            66 => latch(Latch::Gxrom),
            70 => latch(Latch::Bandai70),
            71 => latch(Latch::Camerica),
            75 | 151 => simple(true),
            76 => mmc3(Mmc3Kind::Namco76),
            78 => latch(Latch::Irem78),
            79 => latch(Latch::Nina003),
            87 => latch(Latch::Jaleco87),
            88 => mmc3(Mmc3Kind::Namco88),
            89 => latch(Latch::Sunsoft89),
            93 => latch(Latch::Sunsoft93),
            94 => latch(Latch::Un1rom),
            95 => mmc3(Mmc3Kind::Namco95),
            118 => mmc3(Mmc3Kind::Txsrom),
            119 => mmc3(Mmc3Kind::Tqrom),
            140 => latch(Latch::Jaleco140),
            152 => latch(Latch::Bandai152),
            154 => mmc3(Mmc3Kind::Namco154),
            180 => latch(Latch::UxromInverted),
            184 => latch(Latch::Sunsoft184),
            185 => latch(Latch::CnromProtected),
            206 => mmc3(Mmc3Kind::Namco108),
            232 => latch(Latch::CamericaQuattro),
            _ => return None,
        };
        let watches_ppu = matches!(&chip, Chip::Mmc3(m) if !m.is_108());
        let bus_conflicts = matches!(&chip, Chip::Latch(l, _) if l.has_bus_conflicts(header));
        let mut board = Self {
            watches_ppu,
            watches_fetches: matches!(chip, Chip::Mmc2(_)),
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
        }
    }

    /// Whether a write reaches one of the board's registers.
    pub fn answers(&self, addr: u16) -> bool {
        match &self.chip {
            Chip::Latch(l, _) => l.answers(addr),
            _ => addr >= 0x8000,
        }
    }

    /// `cycle` is the CPU cycle, which MMC1 needs to ignore the second of
    /// two writes in a row.
    pub fn write(&mut self, header: &Header, addr: u16, v: u8, cycle: u64) {
        match &mut self.chip {
            Chip::Latch(l, regs) => l.write(regs, header, addr, v),
            Chip::Mmc1(m) => m.write(addr, v, cycle),
            Chip::Mmc2(m) => m.write(addr, v),
            Chip::Mmc3(m) => m.write(addr, v),
            Chip::Simple(m) => m.write(addr, v),
        }
        self.map(header);
    }

    pub fn ppu_address(&mut self, addr: u16, dot: u64) {
        if let Chip::Mmc3(m) = &mut self.chip {
            m.ppu_address(addr, dot);
        }
    }

    /// A pattern byte was read. `true` if that changed the banks.
    pub fn fetched(&mut self, header: &Header, addr: u16) -> bool {
        let Chip::Mmc2(m) = &mut self.chip else {
            return false;
        };
        let changed = m.fetched(addr);
        if changed {
            self.map(header);
        }
        changed
    }

    pub fn irq(&self) -> bool {
        matches!(&self.chip, Chip::Mmc3(m) if m.irq)
    }

    /// MMC6's own RAM, a kilobyte at 0x7000 in two halves that are switched
    /// apart: whether `addr` can be read and written. `None` on every other
    /// board.
    pub fn mmc6_ram(&self, addr: u16) -> Option<(bool, bool)> {
        let Chip::Mmc3(m) = &self.chip else {
            return None;
        };
        if m.kind != Mmc3Kind::Mmc6 {
            return None;
        }
        if addr < 0x7000 {
            return Some((false, false));
        }
        let bits = if addr & 0x200 != 0 { m.ram >> 6 } else { m.ram >> 4 };
        let read = bits & 2 != 0;
        Some((read, read && bits & 1 != 0))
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
            }
            Chip::Simple(m) => {
                w.bytes(&m.regs);
                side(w, m.horizontal);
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
            }
            Chip::Simple(m) => {
                r.bytes_into(&mut m.regs)?;
                m.horizontal = side(r)?;
            }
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
        assert_eq!(c.cpu_read(0x7FFD), Some(1), "the RAM underneath gets it too");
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
    fn every_board_starts_and_round_trips() {
        for mapper in 0..=255 {
            let Ok(mut c) = Cartridge::from_bytes(&rom(mapper, 8, 16, 2)) else {
                continue;
            };
            for (i, addr) in (0x4100..=0xFFFFu16).step_by(0x3FD).enumerate() {
                c.cpu_write(addr, (i * 37) as u8 & 0x7F, i as u64 * 9);
                c.ppu_address(if i % 2 == 0 { 0 } else { 0x1000 }, i as u64 * 50);
            }
            let mut w = StateWriter::new();
            c.save(&mut w);
            let state = w.into_bytes();
            let mut again = Cartridge::from_bytes(&rom(mapper, 8, 16, 2)).unwrap();
            again.load(&mut StateReader::new(&state)).unwrap();
            assert_eq!(prg(&c), prg(&again), "mapper {mapper}");
            assert_eq!(chr(&c), chr(&again), "mapper {mapper}");
            assert_eq!(pages(&c), pages(&again), "mapper {mapper}");
            assert_eq!(c.irq(), again.irq(), "mapper {mapper}");
        }
    }
}
