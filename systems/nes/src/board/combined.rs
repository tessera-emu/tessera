//! Unlicensed boards with more to them than banks: chips that answer copy
//! protection, and ones that are several licensed boards in one. Behavior
//! from Mesen's (GPL-3.0, github.com/SourMesen/Mesen2), whose code they're
//! tested against.

use tessera_core::StateError;

use super::chip::{Chip, Fetch, Io, RamAt, Window};
use super::{Banks, CHR_RAM, Mmc3, Mmc3Kind, arrangement};
use crate::cartridge::Header;

/// TXC's 05-00002-010 and Sachen's JV001: a counter with a scrambled way in
/// and out. 36, 132 and 173 have the first; 136, 147 and 172 the second.
#[derive(Debug, Clone)]
pub struct Txc {
    mapper: u16,
    jv001: bool,
    accumulator: u8,
    inverter: u8,
    staging: u8,
    output: u8,
    increase: bool,
    invert: bool,
    y: bool,
    /// 36's own register for CHR.
    chr: u8,
    /// 172's nametables follow `invert`, but not at once.
    vertical: Option<bool>,
}

impl Txc {
    pub fn new(mapper: u16) -> Self {
        let jv001 = matches!(mapper, 136 | 147 | 172);
        Self {
            mapper,
            jv001,
            accumulator: 0,
            inverter: 0,
            staging: 0,
            output: 0,
            increase: false,
            invert: jv001,
            y: false,
            chr: 0,
            vertical: None,
        }
    }

    fn mask(&self) -> u8 {
        if self.jv001 { 0x0F } else { 0x07 }
    }

    fn inverted(&self) -> u8 {
        if self.invert { 0xFF } else { 0 }
    }

    fn see(&mut self, v: u8) {
        self.y = !self.invert || v & 0x10 != 0;
    }

    /// How each board wires the chip's data lines.
    fn wired(&self, v: u8) -> u8 {
        match self.mapper {
            36 => v >> 4 & 3,
            136 => v & 0x3F,
            147 => v.rotate_right(2),
            172 => v.reverse_bits() >> 2,
            _ => v & 0x0F,
        }
    }
}

impl Chip for Txc {
    fn answers(&self, addr: u16) -> bool {
        addr >= 0x8000 || (if self.mapper == 36 { 0x4100 } else { 0x4020 }..0x6000).contains(&addr)
    }

    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        if self.mapper == 36 && addr & 0xF200 == 0x4200 {
            self.chr = v;
        }
        let (v, mask) = (self.wired(v), self.mask());
        if addr >= 0x8000 {
            let high = if self.jv001 {
                self.inverter & 0xF0
            } else {
                (self.inverter & 8) << 1
            };
            self.output = self.accumulator & 0x0F | high;
        } else {
            match addr & 0xE103 {
                0x4100 if self.increase => self.accumulator = self.accumulator.wrapping_add(1),
                0x4100 => {
                    self.accumulator =
                        (self.accumulator & !mask | self.staging & mask) ^ self.inverted();
                }
                0x4101 => self.invert = v & 1 != 0,
                0x4102 => (self.staging, self.inverter) = (v & mask, v & !mask),
                0x4103 => self.increase = v & 1 != 0,
                _ => {}
            }
        }
        self.see(v);
        if self.mapper == 172 && addr >= 0x8000 {
            self.vertical = Some(self.invert);
        }
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        let out = self.output as u32;
        let (prg, chr) = match self.mapper {
            36 => (out & 3, self.chr as u32),
            132 => (out >> 2 & 1, out & 3),
            147 => ((out & 0x20) >> 4 | out & 1, (out & 0x1E) >> 1),
            173 if header.chr_rom > 0x2000 => (0, out & 1 | (self.y as u32) << 1 | (out & 2) << 1),
            173 => {
                b.chr_on = self.y;
                (0, 0)
            }
            _ => (0, out),
        };
        b.prg_32k(prg);
        b.chr_8k(chr);
        if let Some(vertical) = self.vertical {
            b.nametables = arrangement(!vertical as u8);
        }
    }

    fn reads(&self) -> bool {
        true
    }

    fn read(&mut self, addr: u16, open_bus: u8) -> Option<u8> {
        if !(0x4020..0x6000).contains(&addr) || addr & 0x103 != 0x100 {
            return None;
        }
        let mask = self.mask();
        let v = self.accumulator & mask | (self.inverter ^ self.inverted()) & !mask;
        self.see(v);
        Some(match self.mapper {
            36 => open_bus & 0xCF | v << 4 & 0x30,
            136 => open_bus & 0xC0 | v & 0x3F,
            147 => v.rotate_left(2),
            172 => open_bus & 0xC0 | v.reverse_bits() >> 2,
            _ => open_bus & 0xF0 | v & 0x0F,
        })
    }

    fn after_read(&mut self, addr: u16, _: &mut u8) -> bool {
        let seen = addr < 0x6000;
        if seen && self.mapper == 172 {
            self.vertical = Some(self.invert);
        }
        seen
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.u8s([
            &mut self.accumulator,
            &mut self.inverter,
            &mut self.staging,
            &mut self.output,
            &mut self.chr,
        ])?;
        io.bools([&mut self.increase, &mut self.invert, &mut self.y])?;
        let mut set = self.vertical.is_some();
        let mut vertical = self.vertical.unwrap_or_default();
        io.bools([&mut set, &mut vertical])?;
        self.vertical = set.then_some(vertical);
        Ok(())
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

/// Nanjing's (163): the PPU's place in the picture picks the CHR bank, so a
/// board with no CHR ROM can show more tiles.
#[derive(Debug, Clone)]
pub struct Nanjing {
    /// 0x5000, 0x5100, 0x5200, 0x5300, and 0x5101.
    regs: [u8; 5],
    prg: u8,
    toggle: bool,
    half: u8,
    last: u16,
}

impl Default for Nanjing {
    fn default() -> Self {
        Self {
            regs: [0; 5],
            prg: 0,
            toggle: true,
            half: 0,
            last: 0,
        }
    }
}

impl Chip for Nanjing {
    fn answers(&self, addr: u16) -> bool {
        addr >> 12 == 5
    }

    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        if addr == 0x5101 {
            self.toggle ^= self.regs[4] != 0 && v == 0;
            self.regs[4] = v;
            return false;
        }
        match addr & 0x7300 {
            0x5100 => {
                if v == 6 {
                    self.prg = 3;
                }
                if v != 6 || addr != 0x5100 {
                    self.regs[1] = v;
                }
            }
            n => {
                self.regs[(n >> 8 & 3) as usize] = v;
                if n != 0x5300 {
                    self.prg = self.regs[0] & 0x0F | self.regs[2] << 4;
                }
            }
        }
        true
    }

    fn map(&self, _: &Header, b: &mut Banks) {
        b.prg_32k(self.prg as u32);
        if self.regs[0] & 0x80 != 0 {
            b.chr_4k(0, self.half as u32);
            b.chr_4k(1, self.half as u32);
        }
    }

    fn reads(&self) -> bool {
        true
    }

    fn read(&mut self, addr: u16, _: u8) -> Option<u8> {
        let [a, b, c, d, _] = self.regs;
        (addr >> 12 == 5).then_some(match addr & 0x7700 {
            0x5100 => a | b | d | !c,
            0x5500 if self.toggle => a | d,
            0x5500 => 0,
            _ => 4,
        })
    }

    /// Every address counts, so the PPU can't take a tile's in one go.
    fn fetches(&self) -> bool {
        true
    }

    fn watches_ppu(&self) -> bool {
        true
    }

    /// The chip holds on to A9 from when the PPU turns to the nametables:
    /// it's set in the picture's lower half.
    fn ppu_address(&mut self, addr: u16, _dot: u64) -> bool {
        let was = std::mem::replace(&mut self.last, addr);
        let begins = addr & 0x2000 != 0 && was & 0x2000 == 0;
        if begins {
            self.half = (addr >> 9) as u8 & 1;
        }
        begins
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.bytes(&mut self.regs)?;
        io.u8s([&mut self.prg, &mut self.half])?;
        io.bools([&mut self.toggle])?;
        io.u16s([&mut self.last])
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

fn sync_mmc3(m: &mut Mmc3, io: &mut Io) -> Result<(), StateError> {
    io.bytes(&mut m.regs)?;
    io.u8s([
        &mut m.select,
        &mut m.irq_latch,
        &mut m.irq_counter,
        &mut m.irq_in,
    ])?;
    let mut horizontal = m.horizontal.unwrap_or_default();
    io.bools([
        &mut m.irq_reload,
        &mut m.irq_enabled,
        &mut m.irq,
        &mut m.a12,
        &mut horizontal,
    ])?;
    m.horizontal = Some(horizontal);
    io.u64(&mut m.a12_fell)
}

/// 116: an MMC1, an MMC3 and a VRC2, whichever the game asks for.
#[derive(Debug, Clone)]
pub struct Three {
    mode: u8,
    vrc2_prg: [u8; 2],
    vrc2_chr: [u8; 8],
    vrc2_horizontal: bool,
    mmc3: Mmc3,
    mmc1: [u8; 4],
    shift: u8,
    shifted: u8,
}

impl Default for Three {
    fn default() -> Self {
        let mut mmc3 = Mmc3::new(Mmc3Kind::Mmc3, false);
        mmc3.horizontal = Some(false);
        (mmc3.regs[6], mmc3.regs[7]) = (0xFC, 0xFD);
        Self {
            mode: 0,
            vrc2_prg: [0, 1],
            vrc2_chr: [0xFF, 0xFF, 0xFF, 0xFF, 4, 5, 6, 7],
            vrc2_horizontal: false,
            mmc3,
            mmc1: [0x0C, 0, 0, 0],
            shift: 0,
            shifted: 0,
        }
    }
}

impl Chip for Three {
    fn answers(&self, addr: u16) -> bool {
        addr >= 0x8000 || addr & 0x4100 == 0x4100
    }

    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        match (addr, self.mode & 3) {
            (..0x8000, _) => {
                self.mode = v;
                if addr & 1 != 0 {
                    (self.mmc1[0], self.mmc1[3]) = (0x0C, 0);
                    (self.shift, self.shifted) = (0, 0);
                }
            }
            (0xB000..=0xE003, 0) => {
                let slot = (((addr & 2 | addr >> 10) >> 1) + 2) as usize & 7;
                let low = (addr & 1) << 2;
                let r = &mut self.vrc2_chr[slot];
                *r = *r & (0xF0 >> low) | (v & 0x0F) << low;
            }
            (_, 0) => match addr >> 12 {
                8 => self.vrc2_prg[0] = v,
                9 => self.vrc2_horizontal = v & 1 != 0,
                0xA => self.vrc2_prg[1] = v,
                _ => {}
            },
            (_, 1) => self.mmc3.write_mmc3(addr, v),
            _ if v & 0x80 != 0 => {
                self.mmc1[0] |= 0x0C;
                (self.shift, self.shifted) = (0, 0);
            }
            _ => {
                self.shift |= (v & 1) << self.shifted;
                self.shifted += 1;
                if self.shifted == 5 {
                    self.mmc1[(addr >> 13 & 3) as usize] = self.shift;
                    (self.shift, self.shifted) = (0, 0);
                }
            }
        }
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        let last = super::last_8k(header);
        match self.mode & 3 {
            0 => {
                let [first, second] = self.vrc2_prg.map(u32::from);
                b.prg = [first, second, last - 1, last];
                b.chr = self.vrc2_chr.map(u32::from);
                b.nametables = arrangement(self.vrc2_horizontal as u8);
            }
            1 => {
                self.mmc3.map(header, b);
                (b.ram_read, b.ram_write) = (true, true);
                b.nametables = arrangement(self.mmc3.horizontal.unwrap_or_default() as u8);
            }
            _ => {
                let [control, low, high, prg] = self.mmc1.map(u32::from);
                let bank = prg & 0x0F;
                match control >> 2 & 3 {
                    2 => {
                        b.prg_16k(0, 0);
                        b.prg_16k(1, bank);
                    }
                    3 => {
                        b.prg_16k(0, bank);
                        b.prg_16k(1, 0x0F);
                    }
                    _ => b.prg_32k(bank >> 1),
                }
                if control & 0x10 != 0 {
                    b.chr_4k(0, low);
                    b.chr_4k(1, high);
                } else {
                    b.chr_8k(low >> 1);
                }
                b.nametables = arrangement([2, 3, 0, 1][control as usize & 3]);
                return;
            }
        }
        let outer = (self.mode as u32 & 4) << 6;
        b.chr = b.chr.map(|c| c | outer);
    }

    fn watches_ppu(&self) -> bool {
        true
    }

    fn ppu_address(&mut self, addr: u16, dot: u64) -> bool {
        let rose = self.mmc3.a12_rose(addr, dot);
        if rose && self.mode & 3 == 1 {
            self.mmc3.irq |= self.mmc3.count();
        }
        false
    }

    fn quiet_dots(&self, _: bool) -> u32 {
        self.mmc3.quiet_dots()
    }

    fn irq(&self) -> bool {
        self.mmc3.irq
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.bytes(&mut self.vrc2_prg)?;
        io.bytes(&mut self.vrc2_chr)?;
        io.bytes(&mut self.mmc1)?;
        io.u8s([&mut self.mode, &mut self.shift, &mut self.shifted])?;
        self.shifted = self.shifted.min(4);
        io.bools([&mut self.vrc2_horizontal])?;
        sync_mmc3(&mut self.mmc3, io)
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

/// 176, the FK23C: an MMC3 with room for much larger ROMs, and modes for
/// the simple boards the rest of a collection's games were made for.
#[derive(Debug, Clone)]
pub struct Fk23c {
    /// 0x5010 to 0x5013. The parts of the PRG bank are put together in `prg`.
    regs: [u8; 4],
    prg: u16,
    mmc3: Mmc3,
    /// Eight more registers in the extended mode, of which four are used.
    more: [u8; 4],
    /// What was last written to 0xA001.
    config: u8,
    latch: u8,
    mirroring: u8,
}

impl Fk23c {
    pub fn new(header: &Header) -> Self {
        let mut mmc3 = Mmc3::new(Mmc3Kind::Mmc3, false);
        mmc3.regs = [0, 2, 4, 5, 6, 7, 0, 1];
        // A collection that starts from the ROM's second half.
        let second = header.prg_rom == 0x10_0000 && header.chr_rom == 0x10_0000;
        Self {
            regs: [0; 4],
            prg: if second { 0x20 } else { 0 },
            mmc3,
            more: [0xFE, 0xFF, 0xFF, 0xFF],
            config: 0,
            latch: 0,
            mirroring: 0,
        }
    }

    fn extended(&self) -> bool {
        self.regs[3] & 2 != 0
    }

    fn cnrom(&self) -> bool {
        self.regs[3] & 0x44 != 0
    }

    /// 0xA001 sets more than the MMC3's two bits.
    fn configures(&self) -> bool {
        self.config & 0x20 != 0
    }

    fn registers_on(&self) -> bool {
        !self.configures() || self.config & 0x40 != 0
    }
}

impl Chip for Fk23c {
    fn answers(&self, addr: u16) -> bool {
        addr >= 0x8000 || addr & 0xF010 == 0x5010 && self.registers_on()
    }

    fn write(&mut self, header: &Header, addr: u16, mut v: u8) -> bool {
        if addr < 0x8000 {
            self.regs[addr as usize & 3] = v;
            let v = v as u16;
            match addr & 3 {
                0 => self.prg = self.prg & !0x180 | (v & 0x80) << 1 | (v & 8) << 4,
                1 => self.prg = self.prg & !0x7F | v & 0x7F,
                2 => {
                    self.prg = self.prg & !0x200 | (v & 0x40) << 3;
                    self.latch = 0;
                }
                _ => {}
            }
            return true;
        }
        if self.cnrom() && !(0xA000..0xC000).contains(&addr) {
            self.latch = v & 3;
        }
        match addr & 0xE001 {
            0x8000 => {
                // The largest have two registers the other way around.
                if header.prg_rom == 0x100_0000 && matches!(v, 0x46 | 0x47) {
                    v ^= 1;
                }
                self.mmc3.select = v;
            }
            0x8001 => match self.mmc3.select as usize & if self.extended() { 0x0F } else { 7 } {
                n @ 0..=7 => self.mmc3.regs[n] = v,
                n @ 8..=11 => self.more[n - 8] = v,
                _ => {}
            },
            0xA000 => self.mirroring = v & 3,
            0xA001 => self.config = if v & 0x20 != 0 { v } else { v & 0xC0 },
            0xC001 => {
                self.mmc3.irq_counter = 0;
                self.mmc3.write_mmc3(addr, v);
            }
            _ => self.mmc3.write_mmc3(addr, v),
        }
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        let r = self.mmc3.regs.map(u32::from);
        let more = self.more.map(u32::from);
        let mode = self.regs[0] as u32;
        let prg = self.prg as u32;
        let swap = if self.mmc3.select & 0x40 != 0 { 2 } else { 0 };
        match mode & 7 {
            n @ 0..=2 => {
                let mask = if self.extended() { 0xFF } else { 0x3F >> n };
                let outer = if self.extended() {
                    prg << 1
                } else {
                    prg << 1 & !mask
                };
                let last = if self.extended() {
                    [more[0], more[1]]
                } else {
                    [0xFE, 0xFF]
                };
                b.prg[swap] = r[6] & mask | outer;
                b.prg[1] = r[7] & mask | outer;
                b.prg[2 ^ swap] = last[0] & mask | outer;
                b.prg[3] = last[1] & mask | outer;
            }
            3 => {
                b.prg_16k(0, prg);
                b.prg_16k(1, prg);
            }
            // 4; nothing is known to use the rest.
            _ => b.prg_32k(prg >> 1),
        }

        let base = self.regs[2] as u32;
        let half = mode & 0x10 != 0;
        if mode & 0x40 != 0 {
            let mask = match (self.cnrom(), half) {
                (false, _) => 0,
                (true, true) => 1,
                (true, false) => 3,
            };
            b.chr_8k(self.latch as u32 & mask | base);
        } else {
            let swap = if self.mmc3.select & 0x80 != 0 { 4 } else { 0 };
            let mask = match (self.extended(), half) {
                (false, true) => 0x7F,
                _ => 0xFF,
            };
            let outer = if self.extended() {
                base << 3
            } else {
                base << 3 & !mask
            };
            let banks = if self.extended() {
                [r[0], more[2], r[1], more[3], r[2], r[3], r[4], r[5]]
            } else {
                [
                    r[0] & !1,
                    r[0] | 1,
                    r[1] & !1,
                    r[1] | 1,
                    r[2],
                    r[3],
                    r[4],
                    r[5],
                ]
            };
            b.chr = std::array::from_fn(|slot| banks[slot ^ swap] & mask | outer);
        }
        let all = mode & 0x20 != 0 && header.chr_ram > 0;
        let first = self.configures() && self.config & 4 != 0;
        b.chr = b.chr.map(|c| {
            if all || first && c <= 7 {
                c | CHR_RAM
            } else {
                c
            }
        });

        let single = self.config & 8 != 0;
        b.nametables = arrangement(self.mirroring & if single { 3 } else { 1 });
        if self.configures() {
            b.ram = self.config as u32 & 3;
            (b.ram_read, b.ram_write) = (true, true);
        } else {
            b.ram = 0;
            b.ram_read = self.config & 0x80 != 0;
            b.ram_write = self.config & 0xC0 == 0x80;
        }
    }

    fn reads(&self) -> bool {
        true
    }

    /// The next bank of RAM, before the usual one.
    fn window(&self, addr: u16) -> Option<Window> {
        (self.configures() && addr < 0x6000).then(|| {
            let bank = (self.config as usize + 1) & 3;
            Window::Ram(RamAt {
                at: bank * 0x2000 + (addr as usize & 0x1FFF),
                read: true,
                write: addr < 0x5000 || !self.registers_on(),
            })
        })
    }

    fn resets(&self) -> Option<u8> {
        Some(0)
    }

    fn watches_ppu(&self) -> bool {
        true
    }

    fn ppu_address(&mut self, addr: u16, dot: u64) -> bool {
        if self.mmc3.a12_rose(addr, dot) && self.mmc3.count() {
            // It takes the chip two cycles.
            self.mmc3.irq_in = 2;
        }
        false
    }

    fn quiet_dots(&self, _: bool) -> u32 {
        self.mmc3.dots_to_count()
    }

    fn clocked(&self) -> bool {
        true
    }

    fn clock(&mut self) -> bool {
        self.mmc3.clock();
        false
    }

    fn irq(&self) -> bool {
        self.mmc3.irq
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.bytes(&mut self.regs)?;
        io.bytes(&mut self.more)?;
        io.u16s([&mut self.prg])?;
        io.u8s([&mut self.config, &mut self.latch, &mut self.mirroring])?;
        sync_mmc3(&mut self.mmc3, io)
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

/// J.Y. Company's chip (90, 209 and 211): banks of any size, nametables
/// from ROM, a multiplier, and a counter that can go by the CPU's clock or
/// what the PPU does. Where they differ this goes by FCEUmm's, whose authors
/// had the boards (GPL-2.0+, github.com/libretro/libretro-fceumm).
#[derive(Debug, Clone)]
pub struct Jy {
    mapper: u16,
    prg: [u8; 4],
    chr: [u16; 8],
    tables: [u16; 4],
    /// 0xD000 to 0xD003.
    mode: [u8; 4],
    /// Which CHR register each half goes by when the tiles drawn pick it.
    latch: [u8; 2],
    factors: [u8; 2],
    sum: u8,
    memory: u8,
    irq_control: u8,
    irq_enabled: bool,
    prescaler: u8,
    counter: u8,
    xor: u8,
    irq: bool,
    a12: bool,
}

impl Jy {
    pub fn new(mapper: u16) -> Self {
        Self {
            mapper,
            prg: [0; 4],
            chr: [0; 8],
            tables: [0; 4],
            mode: [0; 4],
            latch: [0, 4],
            factors: [0; 2],
            sum: 0,
            memory: 0,
            irq_control: 0,
            irq_enabled: false,
            prescaler: 0,
            counter: 0,
            xor: 0,
            irq: false,
            a12: false,
        }
    }

    fn prescaler_mask(&self) -> u8 {
        if self.irq_control & 4 != 0 { 7 } else { 0xFF }
    }

    fn tick(&mut self) {
        let down = match self.irq_control >> 6 {
            1 => false,
            2 => true,
            _ => return,
        };
        if !self.irq_enabled {
            return;
        }
        let mask = self.prescaler_mask();
        let step = if down { 0xFF } else { 1 };
        let next = self.prescaler.wrapping_add(step) & mask;
        self.prescaler = self.prescaler & !mask | next;
        let end = if down { mask } else { 0 };
        if next == end {
            // In a mode nothing uses, the counter stands still.
            if self.irq_control & 8 == 0 {
                self.counter = self.counter.wrapping_add(step);
            }
            self.irq |= self.counter == if down { 0xFF } else { 0 };
        }
    }

    /// The CHR bank a register picks, in kilobytes, with the part of the ROM
    /// it's in.
    fn chr_place(&self, bank: u16) -> u32 {
        let (bank, v) = (bank as u32, self.mode[3] as u32);
        let block = v << 6 & 0x600;
        if v & 0x20 != 0 {
            bank & 0x1FF | block
        } else {
            bank & 0xFF | block | v << 8 & 0x100
        }
    }

    /// The bank a register picks in units of the mode's size, its number
    /// not in kilobytes.
    fn chr_bank(&self, slot: usize) -> u32 {
        let shift = 3 - (self.mode[0] >> 3 & 3);
        let (bank, place) = (self.chr[slot], self.chr_place(self.chr[slot]));
        let mask = if self.mode[3] & 0x20 != 0 {
            0x1FF
        } else {
            0xFF
        };
        bank as u32 & mask >> shift | (place & !mask) >> shift
    }

    /// It picks CHR banks by the tile last drawn, as the MMC4 does.
    fn latches(&self) -> bool {
        self.mode[3] & 0x80 != 0 && self.mode[0] >> 3 & 3 == 1
    }

    /// Each nametable's own page, instead of an arrangement.
    fn own_tables(&self) -> bool {
        self.rom_tables() || self.mapper != 90 && self.mode[1] & 8 != 0
    }

    /// Nametables can come from ROM.
    fn rom_tables(&self) -> bool {
        self.mapper != 90 && self.mode[0] & 0x20 != 0
    }
}

impl Chip for Jy {
    fn answers(&self, addr: u16) -> bool {
        addr >= 0x8000 || addr >> 12 == 5
    }

    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        let n = addr as usize & 7;
        match addr >> 12 {
            5 if addr & 0x800 != 0 => {
                match n & 3 {
                    2 => self.sum = self.sum.wrapping_add(v),
                    3 => (self.memory, self.sum) = (v, 0),
                    n => self.factors[n] = v,
                }
                return false;
            }
            0xC => {
                match n {
                    0 | 2 | 3 => {
                        self.irq_enabled = n == 3 || n == 0 && v & 1 != 0;
                        if !self.irq_enabled {
                            (self.prescaler, self.irq) = (0, false);
                        }
                    }
                    1 => self.irq_control = v,
                    4 => self.prescaler = v ^ self.xor,
                    5 => self.counter = v ^ self.xor,
                    6 => self.xor = v,
                    _ => {}
                }
                return false;
            }
            _ if addr & 0x800 != 0 => return false,
            8 => self.prg[n & 3] = v,
            9 => self.chr[n] = self.chr[n] & 0xFF00 | v as u16,
            0xA => self.chr[n] = self.chr[n] & 0x00FF | (v as u16) << 8,
            0xB if n < 4 => self.tables[n] = self.tables[n] & 0xFF00 | v as u16,
            0xB => self.tables[n & 3] = self.tables[n & 3] & 0x00FF | (v as u16) << 8,
            0xD => self.mode[n & 3] = v,
            _ => return false,
        }
        true
    }

    fn map(&self, _: &Header, b: &mut Banks) {
        let mode = self.mode[0];
        let last = if mode & 4 != 0 { self.prg[3] } else { 0xFF };
        // The bits go the other way around in one mode.
        let bank = |v: u8| if mode & 3 == 3 { v.reverse_bits() >> 1 } else { v } as u32 & 0x3F;
        // Which 512 KiB of the PRG ROM.
        let block = (self.mode[3] as u32 & 6) << 5;
        let [p0, p1, p2, p3] = self.prg.map(bank);
        let low = match mode & 3 {
            0 => {
                b.prg_32k(bank(last) & 0x0F | block >> 2);
                p3 << 2 | 3
            }
            1 => {
                b.prg_16k(0, p1 & 0x1F | block >> 1);
                b.prg_16k(1, bank(last) & 0x1F | block >> 1);
                p3 << 1 | 1
            }
            _ => {
                b.prg = [p0, p1, p2, bank(last)].map(|p| p | block);
                p3
            }
        };
        if mode & 0x80 != 0 {
            b.ram = super::PRG_ROM | low & 0x3F | block;
        }
        let chr = |slot| self.chr_bank(slot);
        match mode >> 3 & 3 {
            0 => b.chr_8k(chr(0)),
            1 => {
                let latch = if self.latches() { self.latch } else { [0, 4] };
                b.chr_4k(0, chr(latch[0] as usize));
                b.chr_4k(1, chr(latch[1] as usize));
            }
            2 => (0..4).for_each(|i| b.chr_2k(i, chr(i * 2))),
            _ => b.chr = std::array::from_fn(chr),
        }
        b.nametables = if self.own_tables() {
            self.tables.map(|t| super::VRAM | t as u32 & 1)
        } else {
            arrangement(self.mode[1] & 3)
        };
    }

    fn reads(&self) -> bool {
        true
    }

    fn read(&mut self, addr: u16, open_bus: u8) -> Option<u8> {
        if addr >> 12 != 5 {
            return None;
        }
        let product = self.factors[0] as u16 * self.factors[1] as u16;
        match addr & 0x803 {
            // Two switches, both off.
            0 => Some(open_bus & 0x3F),
            0x800 => Some(product as u8),
            0x801 => Some((product >> 8) as u8),
            0x802 => Some(self.sum),
            0x803 => Some(self.memory),
            _ => None,
        }
    }

    fn clocked(&self) -> bool {
        true
    }

    /// ponytail: the counter can go by the CPU's writes too, which no game
    /// does, and which only the bus could tell it.
    fn clock(&mut self) -> bool {
        if self.irq_control & 3 == 0 {
            self.tick();
        }
        false
    }

    fn fetches(&self) -> bool {
        true
    }

    fn watches_ppu(&self) -> bool {
        true
    }

    fn ppu_address(&mut self, addr: u16, _: u64) -> bool {
        let high = addr & 0x1000 != 0;
        if high && !self.a12 && self.irq_control & 3 == 1 {
            self.tick();
        }
        self.a12 = high;
        false
    }

    fn fetch(&mut self, addr: u16) -> (Fetch, bool) {
        if self.irq_control & 3 == 2 {
            self.tick();
        }
        if addr >= 0x2000 {
            let table = self.tables[(addr >> 10 & 3) as usize];
            let rom = self.mode[0] & 0x40 != 0 || (table as u8 ^ self.mode[2]) & 0x80 != 0;
            return if self.rom_tables() && rom {
                let at = self.chr_place(table) as usize * 0x400 + (addr as usize & 0x3FF);
                (Fetch::Pattern(at), false)
            } else {
                (Fetch::Banks, false)
            };
        }
        if !self.latches() || !matches!(addr & 0xFF8, 0xFD8 | 0xFE8) {
            return (Fetch::Banks, false);
        }
        // This tile still comes from the bank it's in.
        let half = (addr >> 12) as usize;
        let was = self.latch[half];
        self.latch[half] = (addr >> 4 & (addr >> 10 & 4 | 2)) as u8;
        let at = self.chr_bank(was as usize) as usize * 0x1000 + (addr as usize & 0xFFF);
        (Fetch::Pattern(at), true)
    }

    fn quiet_dots(&self, _: bool) -> u32 {
        let watches = matches!(self.irq_control & 3, 1 | 2);
        if !watches || !self.irq_enabled || self.irq {
            return u32::MAX;
        }
        let mask = self.prescaler_mask() as u32;
        let (at, count) = (self.prescaler as u32 & mask, self.counter as u32);
        let (first, rounds) = match self.irq_control >> 6 {
            1 => (mask + 1 - at, 0x100 - count),
            2 => (at + 1, count + 1),
            _ => return u32::MAX,
        };
        let rounds = if self.irq_control & 8 != 0 { 1 } else { rounds };
        // A read takes two dots.
        1 + 2 * (first - 1 + (rounds - 1) * (mask + 1))
    }

    fn irq(&self) -> bool {
        self.irq
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.bytes(&mut self.prg)?;
        io.u16s(self.chr.each_mut())?;
        io.u16s(self.tables.each_mut())?;
        io.bytes(&mut self.mode)?;
        io.bytes(&mut self.latch)?;
        self.latch = self.latch.map(|l| l & 7);
        io.bytes(&mut self.factors)?;
        io.u8s([
            &mut self.sum,
            &mut self.memory,
            &mut self.irq_control,
            &mut self.prescaler,
            &mut self.counter,
            &mut self.xor,
        ])?;
        io.bools([&mut self.irq_enabled, &mut self.irq, &mut self.a12])
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fk23c_wants_its_lines_counted_with_an_interrupt_pending() {
        let rom = crate::cartridge::tests::rom(176, 2, 1, 0);
        let header = crate::cartridge::Cartridge::from_bytes(&rom).unwrap().header;
        let mut chip = Fk23c::new(&header);
        chip.write(&header, 0xC000, 3);
        chip.write(&header, 0xC001, 0);
        chip.write(&header, 0xE001, 0);
        chip.mmc3.irq = true;
        // A count left till after the game clears it would ask again.
        assert!(chip.quiet_dots(true) < 341);
        chip.write(&header, 0xE000, 0);
        assert_eq!(chip.quiet_dots(true), u32::MAX);
    }
}
