//! Boards built around a copy of the MMC3: collections with a register that
//! picks each game's part of the ROM, and bootlegs that shuffle the chip's
//! registers or answer copy protection. Behavior from Mesen's (GPL-3.0,
//! github.com/SourMesen/Mesen2), whose code they're tested against.

use super::chip::{RamAt, Window};
use super::{Banks, CHR_RAM, Mmc3, Mmc3Kind, PRG_OFF, PRG_RAM, arrangement};
use crate::cartridge::Header;

/// Several scramble the number of the register to write next like this.
const SCRAMBLED: [u8; 8] = [0, 3, 1, 5, 6, 7, 2, 4];

/// How 215 can scramble the register numbers and the addresses.
const NUMBERS_215: [[u8; 8]; 8] = [
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 2, 6, 1, 7, 3, 4, 5],
    [0, 5, 4, 1, 7, 2, 6, 3],
    [0, 6, 3, 7, 5, 2, 4, 1],
    [0, 2, 5, 3, 6, 1, 7, 4],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
];
const ADDRESSES_215: [[u8; 8]; 8] = [
    [0, 1, 2, 3, 4, 5, 6, 7],
    [3, 2, 0, 4, 1, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [5, 0, 1, 2, 3, 7, 6, 4],
    [3, 1, 0, 5, 2, 4, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
    [0, 1, 2, 3, 4, 5, 6, 7],
];

/// What 208's copy protection turns a byte into depends on another: each
/// bit of the answer in a row of eight by bits 0 to 2, then 3 to 7.
fn protection_208(n: u8) -> u8 {
    let bit = |i: u8| n >> i & 1;
    let (low, middle) = (n & 7, bit(3));
    if bit(6) == 0 {
        // Two pairs of lines, each on until its own bits say otherwise.
        let mut v = 0x59;
        if middle == 1 {
            v &= !(bit(0) << 4 | bit(1) << 6);
            if bit(4) == 1 {
                v &= !8;
            }
            if bit(7) == 1 {
                v &= !1;
            }
        }
        v
    } else if middle == 0 {
        (low & 1) << 4 | (low >> 1 & 1) << 6 | bit(4) << 3 | bit(7)
    } else {
        0
    }
}

pub fn supports(mapper: u16) -> bool {
    matches!(
        mapper,
        12 | 14
            | 37
            | 44
            | 45
            | 47
            | 49
            | 52
            | 74
            | 91
            | 114
            | 121
            | 123
            | 126
            | 134
            | 165
            | 182
            | 187
            | 189
            | 191
            | 192
            | 194..=199 | 205 | 208 | 215 | 217 | 219 | 245 | 249 | 254 | 258
    )
}

pub fn answers(mapper: u16, addr: u16) -> bool {
    let page = addr >> 12;
    match mapper {
        91 => matches!(page, 6 | 7),
        _ if addr >= 0x8000 => true,
        12 => addr < 0x6000,
        37 | 45 | 47 | 49 | 52 | 126 | 205 => page >= 6,
        114 | 215 => page >= 5,
        121 | 258 => page == 5,
        123 => page == 5 && addr & 0x800 != 0,
        134 => addr == 0x6001,
        187 => matches!(addr, 0x5000 | 0x6000),
        189 => addr >= 0x4120,
        196 => page == 6,
        208 => page == 5 || addr & 0x0800 != 0 && matches!(page, 4 | 6),
        217 => matches!(addr, 0x5000 | 0x5001 | 0x5007),
        249 => addr == 0x5000,
        _ => false,
    }
}

pub fn reads(mapper: u16) -> bool {
    matches!(mapper, 121 | 187 | 198 | 208 | 254 | 258)
}

/// The registers a board starts with, besides the MMC3's.
pub fn outer(mapper: u16, header: &Header) -> [u8; 16] {
    let mut o = [0; 16];
    let set: &[u8] = match mapper {
        45 => &[0, 0, 0x0F],
        121 => &[0, 0, 0, 0x80],
        198 => &[0, 1, 0, 0],
        199 => &[0xFE, 0xFF, 1, 3],
        208 => &[0, 0, 0, 0, 0, 3],
        215 => &[0, 3],
        217 => &[0, 0xFF, 3],
        219 => &[0, 0, 0, 0xFC, 0xFD, 0xFE, 0xFF, 0, 1, 2, 3, 4, 5, 6, 7],
        _ => &[],
    };
    o[..set.len()].copy_from_slice(set);
    if mapper == 198 {
        let banks = header.prg_rom / 0x2000;
        (o[2], o[3]) = (banks.wrapping_sub(2) as u8, banks.wrapping_sub(1) as u8);
    }
    o
}

impl Mmc3 {
    fn ram_writes(&self) -> bool {
        self.ram & 0xC0 == 0x80
    }

    /// The registers of 121 that answer copy protection.
    fn protect_121(&mut self) {
        let o = &mut self.outer;
        match o[5] & 0x3F {
            0x20 | 0x29 | 0x2B | 0x3C | 0x3F => (o[7], o[0]) = (1, o[6]),
            0x26 => (o[7], o[0]) = (0, o[6]),
            0x2C => {
                o[7] = 1;
                if o[6] != 0 {
                    o[0] = o[6];
                }
            }
            0x28 => (o[7], o[1]) = (0, o[6]),
            0x2A => (o[7], o[2]) = (0, o[6]),
            0x2F => {}
            _ => o[5] = 0,
        }
    }

    pub fn write_clone(&mut self, mapper: u16, addr: u16, v: u8) {
        if addr < 0x8000 {
            self.write_outer(mapper, addr, v);
            return;
        }
        let reg = addr & 0xE001;
        match mapper {
            14 => {
                if addr == 0xA131 {
                    self.outer[11] = v;
                }
                if self.outer[11] & 2 != 0 {
                    return self.write_mmc3(addr, v);
                }
                // A VRC2.
                match addr {
                    0xB000..=0xEFFF => {
                        let slot = (addr >> 12) as usize - 0xB;
                        let r = &mut self.outer[slot * 2 + (addr as usize >> 1 & 1)];
                        *r = if addr & 1 == 0 {
                            *r & 0xF0 | v & 0x0F
                        } else {
                            *r & 0x0F | v << 4
                        };
                    }
                    _ => match addr & 0xF003 {
                        0x8000 => self.outer[8] = v,
                        0x9000 => self.outer[10] = v,
                        0xA000 => self.outer[9] = v,
                        _ => {}
                    },
                }
                self.horizontal = Some(self.outer[10] & 1 != 0);
            }
            44 => {
                if reg == 0xA001 {
                    self.outer[0] = (v & 7).min(6);
                }
                self.write_mmc3(addr, v);
            }
            91 => {}
            114 => match reg {
                0x8001 => self.write_mmc3(0xA000, v),
                0xA000 => {
                    self.write_mmc3(0x8000, v & 0xC0 | SCRAMBLED[v as usize & 7]);
                    self.outer[1] = 1;
                }
                0xA001 => self.irq_latch = v,
                0xC000 => {
                    if std::mem::take(&mut self.outer[1]) != 0 {
                        self.write_mmc3(0x8001, v);
                    }
                }
                0xC001 => self.irq_reload = true,
                0x8000 => {}
                _ => self.write_mmc3(addr, v),
            },
            121 if addr < 0xA000 => {
                if addr & 3 == 3 {
                    self.outer[5] = v;
                    self.protect_121();
                    self.write_mmc3(0x8000, v);
                } else if addr & 1 != 0 {
                    // Six bits, back to front.
                    self.outer[6] = v.reverse_bits() >> 2;
                    if self.outer[7] == 0 {
                        self.protect_121();
                    }
                    self.write_mmc3(0x8001, v);
                } else {
                    self.write_mmc3(0x8000, v);
                }
            }
            123 if reg == 0x8000 => {
                self.write_mmc3(reg, v & 0xC0 | SCRAMBLED[v as usize & 7]);
            }
            182 => match reg {
                0x8001 => self.write_mmc3(0xA000, v),
                0xA000 => self.write_mmc3(0x8000, v & 0xF8 | SCRAMBLED[v as usize & 7]),
                0xC000 => self.write_mmc3(0x8001, v),
                0xC001 => {
                    self.write_mmc3(0xC000, v);
                    self.write_mmc3(0xC001, v);
                }
                0xE000 | 0xE001 => self.write_mmc3(reg, v),
                _ => {}
            },
            187 => {
                if addr == 0x8000 {
                    self.outer[1] = 1;
                }
                if addr != 0x8001 || self.outer[1] == 1 {
                    self.write_mmc3(addr, v);
                }
            }
            196 => {
                let mut low = addr >> 2 | addr >> 3;
                if addr < 0xC000 {
                    low |= addr >> 1;
                }
                self.write_mmc3(addr & 0xFFFE | low & 1, v);
            }
            198 => {
                let n = self.select as usize & 7;
                if addr == 0x8001 && n >= 6 {
                    self.outer[n - 6] = v & if v >= 0x40 { 0x4F } else { 0x3F };
                }
                self.write_mmc3(addr, v);
            }
            199 if addr == 0x8001 && self.select & 8 != 0 => {
                self.outer[self.select as usize & 3] = v;
            }
            199 => {
                if reg == 0xA000 {
                    self.outer[4] = v & 3;
                }
                self.write_mmc3(addr, v);
            }
            215 => {
                let table = self.outer[2] as usize & 7;
                let n = ADDRESSES_215[table][(addr >> 12 & 6 | addr & 1) as usize];
                let v = if n == 0 {
                    v & 0xC0 | NUMBERS_215[table][v as usize & 7]
                } else {
                    v
                };
                self.write_mmc3(0x8000 | (n as u16 & 6) << 12 | n as u16 & 1, v);
            }
            217 => self.write_217(reg, v),
            219 if addr < 0xA000 => self.write_219(addr & 3, v),
            254 => {
                match addr {
                    0x8000 => self.outer[0] = 0xFF,
                    0xA001 => self.outer[1] = v,
                    _ => {}
                }
                self.write_mmc3(addr, v);
            }
            _ => self.write_mmc3(addr, v),
        }
    }

    fn write_217(&mut self, reg: u16, v: u8) {
        let scrambled = self.outer[2] != 0;
        // A bank set directly stays until the chip next sets its own.
        if matches!(reg, 0x8000 | 0x8001 | 0xA000 | 0xA001) {
            let sets = match reg {
                0x8000 | 0xA001 => !scrambled,
                0x8001 => true,
                _ => false,
            };
            if sets {
                self.outer[5] = 0;
            }
        }
        match reg {
            0x8000 => self.write_mmc3(if scrambled { 0xC000 } else { reg }, v),
            0x8001 if scrambled => {
                self.outer[3] = 1;
                let n = [0, 6, 3, 7, 5, 2, 4, 1][v as usize & 7];
                self.write_mmc3(0x8000, v & 0xC0 | n);
            }
            0xA000 if scrambled => {
                let free = self.outer[0] & 0x80 == 0 || self.select & 7 < 6;
                if self.outer[3] != 0 && free {
                    self.outer[3] = 0;
                    self.outer[5] = 0;
                    self.write_mmc3(0x8001, v);
                }
            }
            0xA001 if scrambled => self.horizontal = Some(v & 1 != 0),
            _ => self.write_mmc3(reg, v),
        }
    }

    fn write_219(&mut self, reg: u16, v: u8) {
        let o = &mut self.outer;
        match reg {
            0 => (o[0], o[1]) = (0, v),
            1 => {
                if (0x23..=0x26).contains(&o[0]) {
                    let bank = (v & 0x20) >> 5 | (v & 0x10) >> 3 | (v & 8) >> 1 | (v & 4) << 1;
                    o[3 + (0x26 - o[0]) as usize] = bank;
                }
                let (slot, low) = match o[1] {
                    0x08 | 0x0A | 0x0E | 0x12 | 0x16 | 0x1A | 0x1E => {
                        o[2] = v << 4;
                        return;
                    }
                    0x09 => (0, v >> 1 & 0x0E),
                    0x0B => (1, v >> 1 | 1),
                    0x0C | 0x0D => (2, v >> 1 & 0x0E),
                    0x0F => (3, v >> 1 | 1),
                    n @ (0x10 | 0x11 | 0x14 | 0x15 | 0x18 | 0x19 | 0x1C | 0x1D) => {
                        ((n as usize - 0x10) / 4 + 4, v >> 1 & 0x0F)
                    }
                    _ => return,
                };
                o[7 + slot] = o[2] | low;
            }
            2 => (o[0], o[1]) = (v, 0),
            _ => {}
        }
    }

    fn write_outer(&mut self, mapper: u16, addr: u16, v: u8) {
        let writes = self.ram_writes();
        let o = &mut self.outer;
        match mapper {
            37 if writes => o[0] = v & 7,
            47 if writes => o[0] = v & 1,
            49 if writes => o[0] = v,
            52 if writes && o[0] & 0x80 == 0 => o[0] = v,
            37 | 47 | 49 | 52 => {}
            45 if o[3] & 0x40 == 0 => {
                o[o[4] as usize & 3] = v;
                o[4] = (o[4] + 1) & 3;
            }
            45 => {}
            91 => match addr & 0x7003 {
                n @ 0x6000..=0x6003 => o[n as usize & 3] = v,
                n @ (0x7000 | 0x7001) => o[4 + (n as usize & 1)] = v & 0x0F,
                0x7002 => self.write_mmc3(0xE000, v),
                _ => {
                    self.write_mmc3(0xC000, 7);
                    self.write_mmc3(0xC001, v);
                    self.write_mmc3(0xE001, v);
                }
            },
            121 => {
                o[4] = [0x83, 0x83, 0x42, 0][v as usize & 3];
                if addr & 0x5180 == 0x5180 {
                    o[3] = v;
                }
            }
            123 => o[addr as usize & 1] = v,
            126 => {
                let n = addr as usize & 3;
                if matches!(n, 1 | 2) || o[3] & 0x80 == 0 {
                    o[n] = v;
                }
            }
            196 => (o[0], o[1]) = (1, v & 0x0F | v >> 4),
            205 => o[0] = v & 3,
            208 => match addr {
                0x5000..=0x57FF => o[4] = v,
                0x5800..=0x5FFF => o[addr as usize & 3] = v ^ protection_208(o[4]),
                _ => o[5] = v & 1 | v >> 3 & 2,
            },
            215 => match addr {
                0x5000 => o[0] = v,
                0x5001 => o[1] = v,
                0x5007 => o[2] = v,
                _ => {}
            },
            217 => match addr {
                0x5000 => {
                    o[0] = v;
                    o[5] = v & 0x80;
                    o[6] = (v & 0x0F | o[1] << 4 & 0x30) << 1;
                    // It goes by the block of the moment.
                    o[7] = o[1];
                }
                0x5001 => {
                    if o[1] != v {
                        o[5] = 0;
                    }
                    o[1] = v;
                }
                _ => o[2] = v,
            },
            258 => {
                if addr & 7 == 0 {
                    o[0] = v;
                }
            }
            _ => o[0] = v,
        }
    }

    /// What the copy protection of some answers.
    pub fn read_clone(&self, mapper: u16, addr: u16, open_bus: u8) -> Option<u8> {
        let o = &self.outer;
        match mapper {
            121 if addr >> 12 == 5 => Some(o[4]),
            187 if addr >> 12 == 5 => Some([0x83, 0x83, 0x42, 0][o[1] as usize & 3]),
            208 if (0x5800..0x6000).contains(&addr) => Some(o[addr as usize & 3]),
            258 if addr >> 12 == 5 => {
                Some(open_bus | [0, 0, 0, 1, 2, 4, 0x0F, 0][addr as usize & 7])
            }
            _ => None,
        }
    }

    /// 198 has four kilobytes of RAM from 0x5000 on, again and again.
    pub fn window(&self, addr: u16) -> Option<Window> {
        let shown = self.kind == Mmc3Kind::Clone(198) && (0x5000..0x8000).contains(&addr);
        shown.then_some(Window::Ram(RamAt {
            at: addr as usize & 0xFFF,
            read: true,
            write: true,
        }))
    }

    pub fn map_clone(&self, mapper: u16, header: &Header, b: &mut Banks) {
        let o = self.outer.map(u32::from);
        let r = self.regs.map(u32::from);
        // Which of the MMC3's six CHR registers, in pairs, a slot shows.
        let flip = (self.select as usize & 0x80) >> 5;
        let prg_mode = (self.select as usize & 0x40) >> 5;
        let mut prg = |f: &dyn Fn(u32) -> u32| b.prg = b.prg.map(f);
        match mapper {
            37 => prg(&|p| match o[0] {
                0..=2 => p & 7,
                3 => p & 7 | 8,
                7 => p & 7 | 0x20,
                _ => p & 0x0F | 0x10,
            }),
            44 => prg(&|p| p & if o[0] < 6 { 0x0F } else { 0x1F } | o[0] << 4),
            45 => prg(&|p| p & (0x3F ^ o[3] & 0x3F) | o[1]),
            47 => prg(&|p| p & 0x0F | o[0] << 4),
            49 if o[0] & 1 != 0 => prg(&|p| p & 0x0F | (o[0] >> 6) << 4),
            49 => b.prg_32k(o[0] >> 4 & 3),
            52 if o[0] & 8 != 0 => prg(&|p| p & 0x0F | (o[0] & 7) << 4),
            52 => prg(&|p| p & 0x1F | (o[0] & 6) << 4),
            91 => {
                b.prg[..2].copy_from_slice(&o[4..6]);
                (b.prg[2], b.prg[3]) = (0xFFFE, 0xFFFF);
            }
            114 if o[0] & 0x80 != 0 => {
                b.prg_16k(0, o[0] & 0x0F);
                b.prg_16k(1, o[0] & 0x0F);
            }
            121 => {
                let half = (o[3] & 0x80) >> 2;
                prg(&|p| p & 0x1F | half);
                if o[5] & 0x3F != 0 {
                    b.prg[1..].copy_from_slice(&[o[2] | half, o[1] | half, o[0] | half]);
                }
            }
            123 if o[0] & 0x40 != 0 => {
                let bank = o[0] & 5 | (o[0] & 8) >> 2 | (o[0] & 0x20) >> 2;
                if o[0] & 2 != 0 {
                    b.prg_32k(bank >> 1);
                } else {
                    b.prg_16k(0, bank);
                    b.prg_16k(1, bank);
                }
            }
            126 => {
                let reg = o[0];
                let mask = !reg >> 2 & 0x10 | 0x0F;
                let base = (reg & (6 | (reg & 0x40) >> 6)) << 4 | (reg & 0x10) << 3;
                prg(&|p| p & mask | base);
                let first = b.prg[prg_mode];
                match o[3] & 3 {
                    0 => {}
                    3 => b.prg = [first, first + 1, first + 2, first + 3],
                    _ => b.prg = [first, first + 1, first, first + 1],
                }
            }
            134 => prg(&|p| p & 0x1F | (o[0] & 2) << 4),
            187 if o[0] & 0x80 == 0 => prg(&|p| p & 0x3F),
            187 => {
                let bank = o[0] & 0x1F;
                b.prg = match o[0] & 0x60 {
                    0x60 => std::array::from_fn(|i| bank & 0x1C | i as u32),
                    0x20 => std::array::from_fn(|i| (bank & 0x1E) << 1 | i as u32),
                    _ => std::array::from_fn(|i| bank << 1 | i as u32 & 1),
                };
            }
            189 => b.prg_32k((o[0] | o[0] >> 4) & 7),
            196 if o[0] != 0 => b.prg_32k(o[1]),
            198 => b.prg.copy_from_slice(&o[..4]),
            199 => b.prg[2..].copy_from_slice(&o[..2]),
            205 => prg(&|p| p & if o[0] <= 1 { 0x1F } else { 0x0F } | o[0] << 4),
            208 => b.prg_32k(o[5]),
            215 => {
                let block = (o[1] & 3) << 4;
                let half = if o[0] & 0x40 != 0 { o[1] & 0x10 } else { 0 };
                if o[0] & 0x80 == 0 {
                    let mask = if o[0] & 0x40 != 0 { 0x0F } else { 0x1F };
                    prg(&|p| block << 1 | p & mask | half);
                } else {
                    let bank = if o[0] & 0x40 != 0 {
                        block | o[0] & 7 | half >> 1
                    } else {
                        block | o[0] & 0x0F
                    };
                    let odd = if o[0] & 0x20 != 0 { 3 } else { 1 };
                    b.prg = std::array::from_fn(|i| (bank << 1) + (i as u32 & odd));
                }
            }
            217 => {
                let place = |p: u32, block: u32| {
                    (block << 5 & 0x60)
                        | if block & 8 != 0 {
                            p & 0x1F
                        } else {
                            p & 0x0F | block & 0x10
                        }
                };
                if o[5] != 0 {
                    b.prg = std::array::from_fn(|i| place(o[6] + (i as u32 & 1), o[7]));
                } else {
                    prg(&|p| place(p, o[1]));
                }
            }
            219 => b.prg.copy_from_slice(&o[3..7]),
            245 => {
                let half = if r[0] & 2 != 0 { 0x40 } else { 0 };
                let large = header.prg_rom / 0x2000 >= 0x40;
                prg(&|p| {
                    if p >= 0x100 && !large {
                        p
                    } else {
                        p & 0x3F | half
                    }
                });
            }
            249 if o[0] & 2 != 0 => prg(&|p| {
                if p < 0x20 {
                    p & 1 | p >> 3 & 2 | p >> 1 & 4 | p << 2 & 0x18
                } else {
                    scramble_249(p - 0x20)
                }
            }),
            258 if o[0] & 0x80 != 0 => {
                let bank = o[0] & 7;
                if o[0] & 0x20 != 0 {
                    b.prg_32k(bank >> 1);
                } else {
                    b.prg_16k(0, bank);
                    b.prg_16k(1, bank);
                }
            }
            258 => prg(&|p| p & 0x0F),
            _ => {}
        }
        // What's left of the banks counted from the end.
        let count = (header.prg_rom / 0x2000).max(2) as u32;
        for p in &mut b.prg {
            if *p >= 0xFF00 && *p & (PRG_RAM | PRG_OFF) == 0 {
                *p = (count + (*p & 0xFF)).wrapping_sub(0x100) % count;
            }
        }

        let mut chr = |f: &dyn Fn(usize, u32) -> u32| {
            b.chr = std::array::from_fn(|slot| f(slot, b.chr[slot]));
        };
        let ram = |first: u32, last: u32| {
            move |_: usize, c: u32| {
                if (first..=last).contains(&c) {
                    CHR_RAM | (c - first)
                } else {
                    c
                }
            }
        };
        let far = |slot: usize, c: u32| if slot ^ flip < 4 { c | 0x100 } else { c };
        match mapper {
            12 => chr(&|slot, c| c | (o[0] >> (slot & 4) & 1) << 8),
            14 => chr(&|slot, c| c | (o[11] >> [3, 3, 5, 7][(slot ^ flip) / 2] & 1) << 8),
            37 => chr(&|_, c| if o[0] >= 4 { c | 0x80 } else { c }),
            44 => chr(&|_, c| c & if o[0] < 6 { 0x7F } else { 0xFF } | o[0] << 7),
            45 if header.chr_rom > 0 => {
                let mask = 0xFF >> (0x0F - (o[2] & 0x0F));
                chr(&|_, c| c & mask | o[0] | (o[2] & 0xF0) << 4);
            }
            47 => chr(&|_, c| c & 0x7F | o[0] << 7),
            49 => chr(&|_, c| c & 0x7F | (o[0] >> 6) << 7),
            52 if o[0] & 0x40 != 0 => {
                chr(&|_, c| c & 0x7F | (o[0] & 4 | o[0] >> 4 & 3) << 7);
            }
            52 => chr(&|_, c| c & 0xFF | (o[0] & 4 | o[0] >> 4 & 2) << 7),
            74 => chr(&ram(8, 9)),
            191 => chr(&ram(0x80, 0xFF)),
            192 => chr(&ram(8, 0x0B)),
            194 => chr(&ram(0, 1)),
            195 => chr(&ram(0, 3)),
            91 => {
                for (slot, &bank) in o[..4].iter().enumerate() {
                    b.chr_2k(slot, bank);
                }
            }
            121 if header.prg_rom == header.chr_rom => {
                chr(&|_, c| c | (o[3] & 0x80) << 1);
            }
            121 | 187 => chr(&far),
            126 => {
                let reg = o[0];
                let base = !reg & 0x80 & o[2] | reg << 4 & 0x80 & reg | (reg << 3 & 0x100);
                let base = base | reg << 5 & 0x200;
                if o[3] & 0x10 != 0 {
                    chr(&|slot, _| base | (o[2] & 0x0F) << 3 | slot as u32);
                } else {
                    let mask = if reg & 0x80 != 0 { 0x7F } else { 0xFF };
                    chr(&|_, c| base | c & mask);
                }
            }
            134 => chr(&|_, c| c & 0xFF | (o[0] & 0x20) << 3),
            165 => {
                for (half, reg) in [[r[0] & !1, r[1] & !1], [r[2], r[4]]]
                    .into_iter()
                    .enumerate()
                {
                    let bank = reg[self.outer[half] as usize & 1];
                    b.chr_4k(half, bank >> 2);
                    if bank == 0 {
                        for c in &mut b.chr[half * 4..][..4] {
                            *c |= CHR_RAM;
                        }
                    }
                }
            }
            197 => {
                let (first, second, third) = if flip == 0 {
                    (r[0] & !1, r[2], r[3])
                } else {
                    (r[2], r[0] & !1, r[0] & !1)
                };
                b.chr_2k(0, first);
                b.chr_2k(1, first + 1);
                b.chr_2k(2, second);
                b.chr_2k(3, third);
            }
            198 if header.chr_rom == 0 && r[..2].iter().all(|r| r & !1 == 0) => {
                if r[2..6].iter().all(|&r| r == 0) {
                    b.chr_8k(0);
                }
            }
            199 => {
                b.chr[..4].copy_from_slice(&[r[0] & !1, o[2], r[1] & !1, o[3]]);
                b.chr = b.chr.map(|c| if c < 8 { c | CHR_RAM } else { c });
            }
            205 => chr(&|_, c| {
                let c = if o[0] >= 2 { c & 0x7F | 0x100 } else { c };
                c | (o[0] & 1) << 7
            }),
            215 => {
                let base = (o[1] & 0x0C) << 6;
                if o[0] & 0x40 != 0 {
                    chr(&|_, c| base | c & 0x7F | (o[1] & 0x20) << 2);
                } else {
                    chr(&|_, c| base | c);
                }
            }
            217 => chr(&|_, c| {
                let c = if o[1] & 8 == 0 {
                    o[1] << 3 & 0x80 | c & 0x7F
                } else {
                    c
                };
                o[1] << 8 & 0x300 | c
            }),
            219 => b.chr.copy_from_slice(&o[7..15]),
            245 if header.chr_rom == 0 => {
                b.chr_4k(0, (flip != 0) as u32);
                b.chr_4k(1, (flip == 0) as u32);
            }
            249 if o[0] & 2 != 0 => chr(&|_, c| scramble_249(c)),
            _ => {}
        }

        match mapper {
            14 if o[11] & 2 == 0 => {
                let count = (header.prg_rom / 0x2000).max(2) as u32;
                b.prg = [o[8], o[9], count - 2, count - 1];
                b.chr.copy_from_slice(&o[..8]);
            }
            199 if self.horizontal.is_some() => b.nametables = arrangement(self.outer[4]),
            _ => {}
        }
    }

    /// 165 picks between two CHR registers for each half by the tile last
    /// drawn from it, as the MMC2 does. `true` if the banks changed.
    pub fn fetched_165(&mut self, addr: u16) -> bool {
        if !matches!(addr & 0x0FF8, 0xFD0 | 0xFE8) {
            return false;
        }
        let latch = &mut self.outer[addr as usize >> 12 & 1];
        let which = (addr & 8 != 0) as u8;
        std::mem::replace(latch, which) != which
    }
}

fn scramble_249(bank: u32) -> u32 {
    bank & 3
        | bank >> 1 & 4
        | bank >> 4 & 8
        | bank >> 2 & 0x10
        | bank << 3 & 0x20
        | bank << 2 & 0xC0
}
