//! Boards with little in common: the Oeka Kids tablet's, Tengen's, one that
//! takes the part of others, and those of copiers and bootlegs. Behavior
//! checked against Mesen's (GPL-3.0, github.com/SourMesen/Mesen2), and 446
//! against FCEUmm's (GPL-2.0 or later, github.com/libretro/libretro-fceumm).

use tessera_core::StateError;

use super::chip::{Chip, Fetch, Io};
use super::others::IremH3001;
use super::{Banks, VRAM, arrangement, last_8k, sync_option};
use crate::cartridge::{Header, Mirroring};

/// Bandai's for the Oeka Kids tablet (96): the nametable being drawn picks
/// the bank its tiles come from.
#[derive(Debug, Clone, Default)]
pub struct OekaKids {
    reg: u8,
    inner: u8,
    last: u16,
}

impl Chip for OekaKids {
    fn write(&mut self, _: &Header, _: u16, v: u8) -> bool {
        self.reg = v;
        true
    }

    fn bus_conflicts(&self) -> bool {
        true
    }

    fn map(&self, _: &Header, b: &mut Banks) {
        b.prg_32k(self.reg as u32 & 3);
        let outer = self.reg as u32 & 4;
        b.chr_4k(0, outer | self.inner as u32);
        b.chr_4k(1, outer | 3);
    }

    /// Every address counts, so the PPU can't take a tile's in one go.
    fn fetches(&self) -> bool {
        true
    }

    fn watches_ppu(&self) -> bool {
        true
    }

    fn ppu_address(&mut self, addr: u16, _dot: u64) -> bool {
        let was = std::mem::replace(&mut self.last, addr);
        let begins = addr & 0x3000 == 0x2000 && was & 0x3000 != 0x2000;
        if begins {
            self.inner = (addr >> 8) as u8 & 3;
        }
        begins
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.u8s([&mut self.reg, &mut self.inner])?;
        io.u16s([&mut self.last])
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

/// The VS. System's (99): a line from the controllers' register, 0x4016,
/// picks the CHR bank, and in the one larger game the first PRG bank.
#[derive(Debug, Clone, Default)]
pub struct VsBoard {
    bank: u8,
}

impl Chip for VsBoard {
    fn answers(&self, addr: u16) -> bool {
        addr == 0x4016
    }

    fn write(&mut self, _: &Header, _: u16, v: u8) -> bool {
        self.bank = v >> 2 & 1;
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        b.prg_32k(0);
        if header.prg_rom > 0x8000 {
            b.prg[0] = (self.bank as u32) << 2;
        }
        b.chr_8k(self.bank as u32);
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.u8s([&mut self.bank])
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

/// Action 53 (28): homebrew's board for many small games in one cartridge,
/// each on the simple board it was made for.
#[derive(Debug, Clone)]
pub struct Action53 {
    select: u8,
    /// CHR, inner PRG, mode, outer PRG.
    regs: [u8; 4],
    /// Which nametable shows, in the modes with one.
    screen: u8,
}

impl Default for Action53 {
    fn default() -> Self {
        Self {
            select: 0,
            // It starts at the end of the ROM, where the menu is.
            regs: [0, 0, 0, 0xFF],
            screen: 0,
        }
    }
}

impl Chip for Action53 {
    fn answers(&self, addr: u16) -> bool {
        addr >= 0x8000 || addr >> 12 == 5
    }

    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        if addr < 0x8000 {
            self.select = v >> 6 & 2 | v & 1;
            return false;
        }
        match self.select {
            0 | 1 => self.screen = v >> 4 & 1,
            2 => self.screen = v & 1,
            _ => {}
        }
        self.regs[self.select as usize] = v;
        true
    }

    fn map(&self, _: &Header, b: &mut Banks) {
        let [chr, inner, mode, outer] = self.regs.map(u32::from);
        b.chr_8k(chr & 3);
        b.nametables = match mode & 3 {
            2 => arrangement(0),
            3 => arrangement(1),
            _ => arrangement(2 + self.screen),
        };
        let outer = outer << 1;
        // A game has 32 KiB, or two, four or eight times that.
        let size = (2 << (mode >> 4 & 3)) - 1;
        let bank = |inner: u32| outer & !size | inner & size;
        let banks = match mode >> 2 & 3 {
            0 | 1 => [bank(inner << 1), bank(inner << 1 | 1)],
            2 => [outer, bank(inner & 15)],
            _ => [bank(inner & 15), outer | 1],
        };
        b.prg_16k(0, banks[0]);
        b.prg_16k(1, banks[1]);
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.bytes(&mut self.regs)?;
        io.u8s([&mut self.select, &mut self.screen])?;
        self.select &= 3;
        Ok(())
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

/// PPU dots A12 has to have been low for the RAMBO-1.
const RAMBO_LOW_DOTS: u64 = 30;

/// Tengen's RAMBO-1 (64): an MMC3 with more banks, whose counter can also
/// go by the CPU's clock.
#[derive(Debug, Clone, Default)]
pub struct Rambo1 {
    select: u8,
    regs: [u8; 16],
    horizontal: Option<u8>,
    latch: u8,
    counter: u8,
    reload: bool,
    enabled: bool,
    irq: bool,
    /// CPU cycles until the interrupt.
    irq_in: u8,
    by_cpu: bool,
    /// One more step by the CPU's clock after it stops going by that.
    last_step: bool,
    prescaler: u8,
    a12: bool,
    a12_fell: u64,
    /// On 158 the top bit of the CHR banks picks the nametables' page.
    tables: Option<[u8; 4]>,
}

impl Rambo1 {
    pub fn new(header: &Header) -> Self {
        Self {
            tables: (header.mapper == 158).then_some(match header.mirroring {
                Mirroring::Horizontal => [0, 0, 1, 1],
                _ => [0, 1, 0, 1],
            }),
            ..Self::default()
        }
    }

    /// Steps from a reload to 0.
    fn full(&self) -> u8 {
        self.latch
            .saturating_add(if self.latch <= 1 { 1 } else { 2 })
    }

    fn step(&mut self, delay: u8) {
        if std::mem::take(&mut self.reload) {
            self.counter = self.full();
        } else if self.counter == 0 {
            self.counter = self.latch.saturating_add(1);
        }
        self.counter -= 1;
        if self.counter == 0 && self.enabled {
            self.irq_in = delay;
        }
    }
}

impl Chip for Rambo1 {
    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        match addr & 0xE001 {
            0x8000 => self.select = v,
            0x8001 => {
                self.regs[self.select as usize & 0x0F] = v;
                if let Some(t) = &mut self.tables {
                    let (which, page) = (self.select as usize & 7, v >> 7);
                    match (self.select & 0x80 != 0, which) {
                        (true, 2..=5) => t[which - 2] = page,
                        (false, 0 | 1) => t[which * 2..][..2].fill(page),
                        _ => {}
                    }
                }
            }
            0xA000 if self.tables.is_none() => self.horizontal = Some(v & 1),
            0xC000 => self.latch = v,
            0xC001 => {
                let by_cpu = v & 1 != 0;
                self.last_step |= self.by_cpu && !by_cpu;
                self.by_cpu = by_cpu;
                if by_cpu {
                    self.prescaler = 0;
                }
                self.reload = true;
            }
            0xE000 => (self.enabled, self.irq) = (false, false),
            0xE001 => self.enabled = true,
            _ => {}
        }
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        let r = self.regs.map(u32::from);
        b.prg = [r[6], r[7], r[15], last_8k(header)];
        if self.select & 0x40 != 0 {
            b.prg[..3].rotate_right(1);
        }
        b.chr = [r[0], r[0] + 1, r[1], r[1] + 1, r[2], r[3], r[4], r[5]];
        if self.select & 0x20 != 0 {
            (b.chr[1], b.chr[3]) = (r[8], r[9]);
        }
        if self.select & 0x80 != 0 {
            b.chr.rotate_left(4);
        }
        if let Some(h) = self.horizontal {
            b.nametables = arrangement(h);
        }
        if let Some(t) = self.tables {
            b.nametables = t.map(|page| VRAM | page as u32);
        }
    }

    fn watches_ppu(&self) -> bool {
        true
    }

    fn ppu_address(&mut self, addr: u16, dot: u64) -> bool {
        let high = addr & 0x1000 != 0;
        let low_for = dot.wrapping_sub(self.a12_fell);
        if high && !self.a12 && low_for >= RAMBO_LOW_DOTS && !self.by_cpu {
            self.step(2);
        }
        if !high && self.a12 {
            self.a12_fell = dot;
        }
        self.a12 = high;
        false
    }

    fn quiet_dots(&self, _drawing: bool) -> u32 {
        if !self.enabled || self.by_cpu {
            return u32::MAX;
        }
        let steps = if self.reload {
            self.full()
        } else if self.counter == 0 {
            self.latch.saturating_add(1)
        } else {
            self.counter
        };
        1 + (steps as u32 - 1) * RAMBO_LOW_DOTS as u32
    }

    fn clocked(&self) -> bool {
        true
    }

    fn clock(&mut self) -> bool {
        if self.irq_in > 0 {
            self.irq_in -= 1;
            self.irq |= self.irq_in == 0;
        }
        if self.by_cpu || self.last_step {
            self.prescaler = (self.prescaler + 1) & 3;
            if self.prescaler == 0 {
                self.step(1);
                self.last_step = false;
            }
        }
        false
    }

    fn irq(&self) -> bool {
        self.irq
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.bytes(&mut self.regs)?;
        sync_option(io, &mut self.horizontal)?;
        io.u8s([
            &mut self.select,
            &mut self.latch,
            &mut self.counter,
            &mut self.irq_in,
            &mut self.prescaler,
        ])?;
        io.bools([
            &mut self.reload,
            &mut self.enabled,
            &mut self.irq,
            &mut self.by_cpu,
            &mut self.last_step,
            &mut self.a12,
        ])?;
        let (mut low, mut high) = (self.a12_fell as u32, (self.a12_fell >> 32) as u32);
        io.u32(&mut low)?;
        io.u32(&mut high)?;
        self.a12_fell = (high as u64) << 32 | low as u64;
        if let Some(t) = &mut self.tables {
            io.bytes(t)?;
        }
        Ok(())
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

/// Mindkids' SMD172B (446), on Retro-Bit's cartridges: its own registers
/// pick a part of the ROM and the board to be. Only the H3001 (submapper
/// 3) is here.
#[derive(Debug, Clone)]
pub struct Smd172b {
    regs: [u8; 8],
    chip: IremH3001,
}

impl Smd172b {
    pub fn new() -> Self {
        Self {
            regs: [0; 8],
            chip: IremH3001::new(),
        }
    }

    fn locked(&self) -> bool {
        self.regs[0] & 0x80 != 0
    }
}

impl Chip for Smd172b {
    fn answers(&self, addr: u16) -> bool {
        addr >= 0x5000
    }

    fn write(&mut self, header: &Header, addr: u16, v: u8) -> bool {
        match (addr >> 12, self.locked()) {
            (5, false) => self.regs[addr as usize & 7] = v,
            (8.., true) => return self.chip.write(header, addr, v),
            _ => return false,
        }
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        let [_, low, high, mask, flags, protect, chr, _] = self.regs.map(u32::from);
        let prg = low | high << 8;
        b.nametables = arrangement((!flags & 1) as u8);
        b.chr_write = protect & 4 == 0;
        if !self.locked() {
            b.prg = [prg, prg + 1, 0x1E, 0x1F];
            b.chr_8k(chr);
            return;
        }
        self.chip.map(header, b);
        let inner = !mask & 0xFF;
        b.prg = b.prg.map(|p| p & inner | prg & !inner);
        let inner = !(flags << 2) & 0xE0 | 0x1F;
        b.chr = b.chr.map(|c| c & inner | (chr * 8) & !inner);
    }

    fn clocked(&self) -> bool {
        true
    }

    fn clock(&mut self) -> bool {
        self.chip.clock()
    }

    fn irq(&self) -> bool {
        self.chip.irq()
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.bytes(&mut self.regs)?;
        self.chip.sync(io)
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

/// Front Fareast's copiers (6, 8 and 17), which ran games changed to fit them.
#[derive(Debug, Clone)]
pub struct Ffe {
    /// 17 has banks of 8 KiB and 1 KiB; 6 has one register for both.
    small_banks: bool,
    /// 8 always has both banks in its register.
    both: bool,
    prg: [u8; 4],
    chr: [u8; 8],
    /// The register has a PRG bank in it too, where there's CHR ROM.
    shared: bool,
    mirroring: Option<u8>,
    counter: u16,
    enabled: bool,
    irq: bool,
}

impl Ffe {
    pub fn new(header: &Header) -> Self {
        let small_banks = header.mapper == 17;
        Self {
            small_banks,
            both: header.mapper == 8,
            prg: if small_banks {
                [0xFC, 0xFD, 0xFE, 0xFF]
            } else {
                [0; 4]
            },
            chr: [0, 1, 2, 3, 4, 5, 6, 7],
            shared: true,
            mirroring: None,
            counter: 0,
            enabled: false,
            irq: false,
        }
    }
}

impl Chip for Ffe {
    fn answers(&self, addr: u16) -> bool {
        (0x42FE..=0x4517).contains(&addr) || addr >= 0x8000 && !self.small_banks
    }

    fn write(&mut self, header: &Header, addr: u16, v: u8) -> bool {
        match addr {
            0x42FE => {
                self.shared = v & 0x80 == 0;
                self.mirroring = Some(2 | v >> 4 & 1);
            }
            0x42FF => self.mirroring = Some(v >> 4 & 1),
            0x4501 => (self.enabled, self.irq) = (false, false),
            0x4502 => {
                self.counter = self.counter & 0xFF00 | v as u16;
                self.irq = false;
            }
            0x4503 => {
                self.counter = self.counter & 0x00FF | (v as u16) << 8;
                (self.enabled, self.irq) = (true, false);
            }
            0x4504..=0x4507 if self.small_banks => self.prg[addr as usize & 3] = v,
            0x4510..=0x4517 if self.small_banks => self.chr[addr as usize & 7] = v,
            0x8000.. if self.both => {
                self.prg[0] = v >> 3;
                self.chr[0] = v & 7;
            }
            0x8000.. if header.chr_rom == 0 || self.shared => {
                self.prg[0] = v >> 2;
                self.chr[0] = v & 3;
            }
            0x8000.. => self.chr[0] = v,
            _ => return false,
        }
        true
    }

    fn map(&self, _: &Header, b: &mut Banks) {
        if self.small_banks {
            b.prg = self.prg.map(u32::from);
            b.chr = self.chr.map(u32::from);
        } else {
            b.prg_16k(0, self.prg[0] as u32);
            b.prg_16k(1, if self.both { 1 } else { 7 });
            b.chr_8k(self.chr[0] as u32);
        }
        if let Some(m) = self.mirroring {
            b.nametables = arrangement(m);
        }
    }

    fn clocked(&self) -> bool {
        true
    }

    fn clock(&mut self) -> bool {
        if self.enabled {
            self.counter = self.counter.wrapping_add(1);
            if self.counter == 0 {
                (self.enabled, self.irq) = (false, true);
            }
        }
        false
    }

    fn irq(&self) -> bool {
        self.irq
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.bytes(&mut self.prg)?;
        io.bytes(&mut self.chr)?;
        sync_option(io, &mut self.mirroring)?;
        io.u16s([&mut self.counter])?;
        io.bools([&mut self.shared, &mut self.enabled, &mut self.irq])
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

/// NTDEC's TC-112 (193): three CHR banks and a PRG bank.
#[derive(Debug, Clone, Default)]
pub struct Tc112 {
    regs: [u8; 4],
}

impl Chip for Tc112 {
    fn answers(&self, addr: u16) -> bool {
        (0x6000..0x8000).contains(&addr)
    }

    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        self.regs[addr as usize & 3] = v;
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        let r = self.regs.map(u32::from);
        let last = last_8k(header);
        b.prg = [r[3], last.saturating_sub(2), last - 1, last];
        for (slot, bank) in [r[0] >> 1, (r[0] >> 1) + 1, r[1] >> 1, r[2] >> 1]
            .into_iter()
            .enumerate()
        {
            b.chr_2k(slot, bank);
        }
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.bytes(&mut self.regs)
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

/// How the banks of bootlegs of one register (15, 120 and 244) follow it.
/// `addr` is the low bits of where it was last written.
#[derive(Debug, Clone, Default)]
pub struct Bootleg {
    mapper: u16,
    addr: u8,
    /// 244 tells its two by a bit of what's written.
    regs: [u8; 2],
}

impl Bootleg {
    pub fn new(header: &Header) -> Self {
        Self {
            mapper: header.mapper,
            ..Self::default()
        }
    }
}

impl Chip for Bootleg {
    fn answers(&self, addr: u16) -> bool {
        if self.mapper == 120 {
            addr == 0x41FF
        } else {
            addr >= 0x8000
        }
    }

    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        self.addr = addr as u8 & 3;
        self.regs[(self.mapper == 244 && v & 8 != 0) as usize] = v;
        true
    }

    fn map(&self, _: &Header, b: &mut Banks) {
        let v = self.regs[0] as u32;
        match self.mapper {
            15 => {
                let (bank, odd) = ((v & 0x7F) << 1, v >> 7);
                let half = bank | odd;
                b.prg = match self.addr {
                    0 => [0, 1, 2, 3].map(|n| (bank + n) ^ odd),
                    1 => [half, half + 1, half | 0x0E, (half | 0x0E) + 1],
                    2 => [half; 4],
                    _ => [half, half + 1, half, half + 1],
                };
                b.chr_write = matches!(self.addr, 1 | 2);
                b.nametables = arrangement((v >> 6 & 1) as u8);
            }
            120 => {
                b.prg_32k(2);
                b.ram = super::PRG_ROM | v;
            }
            _ => {
                // The lines are crossed in a way the game picks.
                const PRG: [[u8; 4]; 4] = [[0, 1, 2, 3], [3, 2, 1, 0], [0, 2, 1, 3], [3, 1, 2, 0]];
                const CHR: [[u8; 8]; 8] = [
                    [0, 1, 2, 3, 4, 5, 6, 7],
                    [0, 2, 1, 3, 4, 6, 5, 7],
                    [0, 1, 4, 5, 2, 3, 6, 7],
                    [0, 4, 1, 5, 2, 6, 3, 7],
                    [0, 4, 2, 6, 1, 5, 3, 7],
                    [0, 2, 4, 6, 1, 3, 5, 7],
                    [7, 6, 5, 4, 3, 2, 1, 0],
                    [7, 6, 5, 4, 3, 2, 1, 0],
                ];
                let [prg, chr] = self.regs.map(usize::from);
                b.prg_32k(PRG[prg >> 4 & 3][prg & 3] as u32);
                b.chr_8k(CHR[chr >> 4 & 7][chr & 7] as u32);
            }
        }
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.u8s([&mut self.addr])?;
        io.bytes(&mut self.regs)
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

/// Konami's VRC5 (547), in the QTa adapter: a second set of nametables says
/// for each tile where its pattern is, CHR RAM or a ROM of kanji.
#[derive(Debug, Clone)]
pub struct Vrc5 {
    regs: [u8; 16],
    counter: u16,
    enabled: bool,
    irq: bool,
    tiles: [u8; 0x800],
    /// Of the tile being drawn, and where in the nametables it is.
    tile: u8,
    last: u16,
    /// The patterns read now are the background's: after a tile and its
    /// attributes. Sprites' come after the same tile twice.
    background: bool,
}

/// Which 4 KiB of the kanji a character is in, by the column's top bits and
/// the row's.
const KANJI: [[u8; 8]; 4] = [
    [0; 8],
    [0x00, 0x00, 0x40, 0x10, 0x28, 0x00, 0x18, 0x30],
    [0x00, 0x00, 0x48, 0x18, 0x30, 0x08, 0x20, 0x38],
    [0x00, 0x00, 0x80, 0x20, 0x38, 0x10, 0x28, 0xB0],
];

impl Vrc5 {
    pub fn new() -> Self {
        Self {
            regs: [0; 16],
            counter: 0,
            enabled: false,
            irq: false,
            tiles: [0; 0x800],
            tile: 0,
            last: 0,
            background: false,
        }
    }

    fn at(&self, addr: u16) -> usize {
        let page = if self.regs[0xA] & 2 != 0 {
            addr >> 11 & 1
        } else {
            addr >> 10 & 1
        };
        (page << 10 | addr & 0x3FF) as usize
    }

    /// What it makes of a character's JIS code: its tile's number, and the
    /// byte for the second nametable.
    fn character(&self) -> [u8; 2] {
        let [part, column, row] = [0xB, 0xC, 0xD].map(|i| self.regs[i]);
        let page = KANJI[column as usize >> 5 & 3][row as usize >> 4 & 7];
        let mut bank = 0x40 | page & 0x3F | row >> 1 & 7 | (part & 4) << 5;
        if page & 0x40 != 0 {
            bank &= !4;
        } else if page & 0x80 != 0 {
            bank |= 4;
        }
        [row << 7 | (column & 0x1F) << 2 | part & 3, bank]
    }
}

impl Chip for Vrc5 {
    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        if addr >> 12 != 0xD {
            return false;
        }
        let reg = addr as usize >> 8 & 0x0F;
        self.regs[reg] = v;
        match reg {
            8 => {
                self.enabled = self.regs[9] & 1 != 0;
                self.irq = false;
            }
            9 => {
                self.enabled = v & 2 != 0;
                self.counter = u16::from_le_bytes([self.regs[6], self.regs[7]]);
                self.irq = false;
            }
            _ => {}
        }
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        // The adapter's 128 KiB, then the cartridge's.
        for slot in 0..3 {
            let v = self.regs[2 + slot] as u32;
            b.prg[slot] = if v & 0x40 != 0 {
                0x10 + (v & 0x3F)
            } else {
                v & 0x0F
            };
        }
        b.prg[3] = last_8k(header);
        b.chr_4k(0, self.regs[5] as u32 & 1);
        b.chr_4k(1, 1);
        b.chr = b.chr.map(|c| super::CHR_RAM | c);
        b.nametables = if self.regs[0xA] & 2 != 0 {
            Mirroring::Horizontal.pages()
        } else {
            Mirroring::Vertical.pages()
        };
    }

    fn ram(&self, addr: u16) -> Option<super::RamAt> {
        let v = self.regs[(addr >> 12 & 1) as usize] as usize;
        Some(super::RamAt {
            at: (v >> 2 & 2 | v & 1) * 0x1000 + (addr as usize & 0xFFF),
            read: true,
            write: true,
        })
    }

    fn reads(&self) -> bool {
        true
    }

    fn read(&mut self, addr: u16, _: u8) -> Option<u8> {
        match addr >> 8 {
            0xDC => Some(self.character()[0]),
            0xDD => Some(self.character()[1]),
            _ => None,
        }
    }

    fn fetches(&self) -> bool {
        true
    }

    fn fetch(&mut self, addr: u16) -> (Fetch, bool) {
        if addr >= 0x2000 {
            self.background = addr != self.last && addr & 0x3FF >= 0x3C0;
            if !self.background {
                self.tile = self.tiles[self.at(addr)];
            }
            self.last = addr;
            return (Fetch::Banks, false);
        }
        self.last = addr;
        let found = if !self.background {
            Fetch::Banks
        } else if self.tile & 0x40 == 0 {
            Fetch::Ram((self.tile as usize & 1) << 12 | addr as usize & 0xFFF)
        } else if addr & 8 != 0 {
            // The kanji have one plane; the other picks their colors.
            Fetch::Byte(if self.tile & 0x80 != 0 { 0xFF } else { 0 })
        } else {
            let at = (self.tile as usize & 0x3F) << 12 | addr as usize & 0xFFF;
            Fetch::Pattern((at & 7) << 1 | at >> 4 & 1 | at >> 1 & !0x0F)
        };
        (found, false)
    }

    fn nametable_write(&mut self, addr: u16, v: u8) -> bool {
        let second = self.regs[0xA] & 1 != 0;
        if second {
            self.tiles[self.at(addr)] = v;
        }
        second
    }

    fn clocked(&self) -> bool {
        true
    }

    fn clock(&mut self) -> bool {
        if self.enabled {
            self.counter = self.counter.wrapping_add(1);
            if self.counter == 0 {
                self.irq = true;
                self.counter = u16::from_le_bytes([self.regs[6], self.regs[7]]);
            }
        }
        false
    }

    fn irq(&self) -> bool {
        self.irq
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.bytes(&mut self.regs)?;
        io.bytes(&mut self.tiles)?;
        io.u16s([&mut self.counter, &mut self.last])?;
        io.u8s([&mut self.tile])?;
        io.bools([&mut self.enabled, &mut self.irq, &mut self.background])
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}
