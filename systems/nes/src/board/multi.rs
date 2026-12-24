//! Unlicensed boards, collections of games, and bootlegs of disk games:
//! most are a register or two, and each has its own idea of which bits do
//! what. One type does for all of them, by mapper number, because all they
//! share is that a write moves some banks. Behavior from Mesen's (GPL-3.0,
//! github.com/SourMesen/Mesen2), whose code they're tested against.

use tessera_core::StateError;

use super::chip::{Chip, Io, RamAt, Window};
use super::{A12_LOW_DOTS, Banks, PRG_OFF, PRG_ROM, VRAM, arrangement, last_8k, last_16k};
use crate::cartridge::{Header, Mirroring};

/// The first 32 KiB of a Supervision 16-in-1 (53) with its menu in front
/// has this CRC-32.
const MENU_FIRST: u32 = 0x6379_4E25;

#[derive(Debug, Clone)]
pub struct Multi {
    mapper: u16,
    b: Banks,
    r: [u8; 16],
    /// Which register the next write is for, or a mode.
    select: u8,
    flags: u8,
    counter: u16,
    reload: u16,
    on: bool,
    irq: bool,
    a12: bool,
    a12_fell: u64,
    /// 53's menu comes first.
    menu_first: bool,
    has_chr_rom: bool,
}

impl Banks {
    /// One 16 KiB bank twice, or the pair it's in.
    fn prg_16k_or_pair(&mut self, alone: bool, bank: u32) {
        self.prg_16k(0, if alone { bank } else { bank & !1 });
        self.prg_16k(1, if alone { bank } else { bank | 1 });
    }

    fn prg_twice(&mut self, bank: u32) {
        self.prg_16k_or_pair(true, bank);
    }

    /// Horizontal, or else vertical.
    fn horizontal(&mut self, yes: bool) {
        self.nametables = arrangement(yes as u8);
    }
}

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0, |crc, &b| {
        (0..8).fold(crc ^ b as u32, |c, _| {
            c >> 1 ^ if c & 1 != 0 { 0xEDB8_8320 } else { 0 }
        })
    })
}

/// `reg` with its low or high four bits from `v`.
fn nibble(reg: &mut u8, high: bool, v: u32) {
    let v = v as u8 & 0x0F;
    *reg = if high {
        *reg & 0x0F | v << 4
    } else {
        *reg & 0xF0 | v
    };
}

pub fn supports(mapper: u16) -> bool {
    matches!(
        mapper,
        29 | 31
            | 38..=43
            | 46
            | 50
            | 51
            | 53
            | 54
            | 56..=58
            | 60..=63
            | 83
            | 103
            | 104
            | 106..=108
            | 112
            | 113
            | 117
            | 133
            | 137..=139
            | 141..=143
            | 145
            | 148..=150
            | 156
            | 162
            | 164
            | 166
            | 167
            | 170
            | 171
            | 175
            | 177..=179
            | 183
            | 190
            | 200..=204
            | 212..=214
            | 216
            | 218
            | 221
            | 222
            | 225..=231
            | 233..=236
            | 240..=243
            | 246
            | 255
    )
}

impl Multi {
    pub fn new(header: &Header) -> Self {
        let mut m = Self {
            mapper: header.mapper,
            b: Banks::new(header),
            r: [0; 16],
            select: 0,
            flags: 0,
            counter: 0,
            reload: 0,
            on: false,
            irq: false,
            a12: false,
            a12_fell: 0,
            menu_first: false,
            has_chr_rom: header.chr_rom > 0,
        };
        let last = last_8k(header);
        let last_16k = last_16k(header);
        let last_32k = last.saturating_sub(3) / 4;
        let b = &mut m.b;
        match m.mapper {
            29 => b.prg_16k(1, last_16k),
            31 => m.r[7] = 0xFF,
            40 => {
                b.ram = PRG_ROM | 6;
                b.prg = [4, 5, 0, 7];
            }
            42 => {
                b.ram = PRG_ROM;
                b.prg_32k(last_32k);
            }
            43 => {
                b.ram = PRG_ROM | 2;
                b.prg = [1, 0, 0, 9];
            }
            50 => {
                b.ram = PRG_ROM | 0x0F;
                b.prg = [8, 9, 0, 0x0B];
            }
            51 => {
                m.select = 1;
                m.map_51();
            }
            53 => m.map_53(),
            56 | 142 => b.prg = [0, 0, 0, last],
            57 | 60 | 200 | 202 | 203 | 212 | 214 | 229 | 231 => {
                b.prg_16k_or_pair(!matches!(m.mapper, 212 | 229), 0);
                if m.mapper == 212 {
                    b.prg_twice(0);
                }
            }
            63 => b.prg = [0, 1, 0, 1],
            83 => {
                b.prg = [0, 0, 0, last];
                m.map_83();
            }
            103 => b.prg_32k(last_32k),
            108 => {
                b.prg_32k(last_32k);
                b.ram = PRG_ROM | last;
            }
            104 => b.prg_16k(1, 0x0F),
            106 => b.prg = [last; 4],
            112 => {
                b.prg = [0, 0, last - 1, last];
                b.chr = [0, 1, 0, 1, 0, 0, 0, 0];
                b.horizontal(false);
            }
            117 => b.prg_32k(last_32k),
            137 => b.chr_4k(1, (header.chr_rom / 0x1000).max(1) as u32 - 1),
            // No RAM either.
            150 | 243 => {
                (b.ram_read, b.ram_write) = (false, false);
                m.map_sachen();
            }
            156 => {
                b.prg_16k(1, last_16k);
                b.chr = [0; 8];
                b.nametables = arrangement(2);
            }
            162 => {
                m.r = [0; 16];
                (m.r[0], m.r[3]) = (3, 7);
                m.map_162();
            }
            164 => {
                m.r[0] = 0x0F;
                b.prg_32k(0x0F);
            }
            166 | 167 => m.map_166(),
            175 => b.prg_twice(0),
            178 => m.map_178(),
            183 => {
                b.ram = PRG_ROM;
                b.prg[3] = last;
            }
            190 => {
                b.prg_twice(0);
                b.horizontal(false);
            }
            204 => b.prg_twice(0),
            218 => {
                // CHR is the console's nametable memory, wired like it.
                let line = match header.mirroring {
                    Mirroring::Vertical => 1,
                    Mirroring::Horizontal => 2,
                    Mirroring::SingleLower => 4,
                    _ => 8,
                };
                b.chr = std::array::from_fn(|i| VRAM | (i & line != 0) as u32);
            }
            221 => m.map_221(),
            222 => {
                b.prg[2] = last - 1;
                b.prg[3] = last;
            }
            227 => {
                b.prg = [0, 1, 0, 1];
                b.horizontal(false);
            }
            230 => m.map_230(),
            236 => m.map_236(),
            242 => b.horizontal(false),
            246 => b.prg[3] = 0xFF,
            _ => {}
        }
        // The boards whose arrangement is always their register's.
        if matches!(m.mapper, 41 | 57 | 63 | 204 | 212 | 228 | 229 | 234 | 255) {
            m.b.horizontal(false);
        }
        m
    }

    fn map_51(&mut self) {
        let (bank, mode) = (self.r[0] as u32, self.select as u32);
        if mode & 1 != 0 {
            self.b.prg_32k(bank);
            self.b.ram = PRG_ROM | 0x23 | bank << 2;
        } else {
            let low = bank << 2 | mode;
            self.b.prg = [low, low + 1, bank << 2 | 0x0E, bank << 2 | 0x0F];
            self.b.ram = PRG_ROM | 0x2F | bank << 2;
        }
        self.b.horizontal(mode == 3);
    }

    fn map_53(&mut self) {
        let [outer, inner] = [self.r[0] as u32, self.r[1] as u32];
        let block = outer << 3 & 0x78;
        let menu = self.menu_first as u32;
        self.b.ram = PRG_ROM | ((block << 1 | 0x0F) + 4 * menu);
        let banks = match (outer & 0x10 != 0, self.menu_first) {
            (true, _) => [(block | inner & 7) + 2 * menu, (block | 7) + 2 * menu],
            (false, true) => [0, 1],
            (false, false) => [0x80, 0x81],
        };
        self.b.prg_16k(0, banks[0]);
        self.b.prg_16k(1, banks[1]);
        self.b.horizontal(outer & 0x20 != 0);
    }

    fn map_83(&mut self) {
        let r = self.r.map(u32::from);
        let bank = r[15];
        self.b.nametables = arrangement(self.select & 3);
        if self.flags == 1 {
            for (slot, reg) in [0, 1, 6, 7].into_iter().enumerate() {
                self.b.chr_2k(slot, r[reg]);
            }
        } else {
            self.b.chr = std::array::from_fn(|i| r[i] | (bank & 0x30) << 4);
        }
        if self.select & 0x40 != 0 {
            self.b.prg_16k(0, bank & 0x3F);
            self.b.prg_16k(1, bank & 0x30 | 0x0F);
        }
    }

    fn map_162(&mut self) {
        let r = self.r.map(u32::from);
        let high = (r[2] & 0x0F) << 4;
        self.b.prg_32k(
            high | match r[3] & 5 {
                0 => r[0] & 0x0C | r[1] & 2,
                1 => r[0] & 0x0C,
                4 => r[0] & 0x0E | r[1] >> 1 & 1,
                _ => r[0] & 0x0F,
            },
        );
    }

    fn map_166(&mut self) {
        let r = self.r.map(u32::from);
        let other = self.mapper == 167;
        let bank = ((r[0] ^ r[1]) & 0x10) << 1 | (r[2] ^ r[3]);
        let banks = if r[1] & 8 != 0 {
            [bank & 0xFE | other as u32, bank & 0xFE | !other as u32]
        } else if r[1] & 4 != 0 {
            [0x1F, bank]
        } else {
            [bank, if other { 0x20 } else { 7 }]
        };
        self.b.prg_16k(0, banks[0]);
        self.b.prg_16k(1, banks[1]);
    }

    fn map_178(&mut self) {
        let r = self.r.map(u32::from);
        let bank = r[2] << 3 | r[1] & 7;
        match (r[0] & 2 != 0, r[0] & 4 != 0) {
            (true, odd) => {
                self.b.prg_16k(0, bank);
                let last = if odd { 6 | r[1] & 1 } else { 7 };
                self.b.prg_16k(1, r[2] << 3 | last);
            }
            (false, alone) => {
                self.b.prg_16k(0, bank);
                self.b.prg_16k(1, if alone { bank } else { bank + 1 });
            }
        }
        self.b.ram = r[3] & 3;
        self.b.horizontal(r[0] & 1 != 0);
    }

    fn map_221(&mut self) {
        let (mode, inner) = (self.reload as u32, self.r[0] as u32);
        let outer = (mode & 0xFC) >> 2;
        if mode & 2 == 0 {
            self.b.prg_twice(outer | inner);
        } else if mode & 0x100 != 0 {
            self.b.prg_16k(0, outer | inner);
            self.b.prg_16k(1, outer | 7);
        } else {
            let first = outer | inner & 6;
            self.b.prg_16k(0, first);
            self.b.prg_16k(1, first + 1);
        }
        self.b.horizontal(mode & 1 != 0);
    }

    fn map_226(&mut self) {
        let [a, b] = [self.r[0] as u32, self.r[1] as u32];
        let middle = if self.mapper == 233 {
            // The Reset button switches between two halves.
            (self.flags as u32 & 1) << 5
        } else {
            (a & 0x80) >> 2
        };
        let bank = a & 0x1F | middle | (b & 1) << 6;
        self.b.prg_16k_or_pair(a & 0x20 != 0, bank);
    }

    /// Contra, or the other 22 games, by the Reset button.
    fn map_230(&mut self) {
        let contra = self.flags & 1 == 0;
        let banks = if contra { [0, 7] } else { [8, 9] };
        self.b.prg_16k(0, banks[0]);
        self.b.prg_16k(1, banks[1]);
        self.b.horizontal(!contra);
    }

    fn map_234(&mut self) {
        let [a, b] = [self.r[0] as u32, self.r[1] as u32];
        if a & 0x40 != 0 {
            self.b.prg_32k(a & 0x0E | b & 1);
            self.b.chr_8k(a << 2 & 0x38 | b >> 4 & 7);
        } else {
            self.b.prg_32k(a & 0x0F);
            self.b.chr_8k(a << 2 & 0x3C | b >> 4 & 3);
        }
        self.b.horizontal(a & 0x80 != 0);
    }

    fn write_234(&mut self, addr: u16, v: u8) -> bool {
        match addr {
            // Set once, until the console is switched off.
            0xFF80..=0xFF9F if self.r[0] & 0x3F == 0 => self.r[0] = v,
            0xFFE8..=0xFFF8 => self.r[1] = v & 0x71,
            _ => return false,
        }
        self.map_234();
        true
    }

    fn map_236(&mut self) {
        let [outer, inner, chr] = [0, 1, 2].map(|i| self.r[i] as u32);
        let bank = outer | inner;
        match self.select {
            0x20 => self.b.prg_16k_or_pair(false, bank),
            0x30 => self.b.prg_twice(bank),
            _ => {
                self.b.prg_16k(0, bank);
                self.b.prg_16k(1, outer | 7);
            }
        }
        if self.has_chr_rom {
            self.b.chr_8k(chr);
        }
    }

    /// Sachen's 8259 in its four variants, and their 74LS374N: a register
    /// that says which of eight the next write is for.
    fn map_sachen(&mut self) {
        let r = self.r.map(u32::from);
        let b = &mut self.b;
        let tables = |t: [u32; 4]| t.map(|t| VRAM | t);
        let mode = self.r[7] >> 1 & 3;
        match self.mapper {
            150 | 243 => {
                b.chr_8k(if self.mapper == 150 {
                    (r[4] & 1) << 2 | r[6] & 3
                } else {
                    r[2] & 1 | (r[4] & 1) << 1 | (r[6] & 3) << 2
                });
                b.prg_32k(r[5] & 3);
                b.nametables = match mode {
                    0 => tables([0, 0, 0, 1]),
                    1 => arrangement(1),
                    2 => arrangement(0),
                    _ => arrangement(2),
                };
                return;
            }
            _ => b.prg_32k(r[5]),
        }
        let d = self.mapper == 137;
        let simple = r[7] & 1 != 0;
        b.nametables = match mode {
            _ if simple => arrangement(d as u8),
            0 | 1 => arrangement(mode ^ d as u8),
            2 => tables([0, 1, 1, 1]),
            _ => arrangement(2),
        };
        let reg = |i: usize| r[if simple { 0 } else { i }];
        if d {
            b.chr[0] = r[0];
            b.chr[1] = (r[4] & 1) << 4 | reg(1);
            b.chr[2] = (r[4] & 2) << 3 | reg(2);
            b.chr[3] = (r[4] & 4) << 2 | (r[6] & 1) << 3 | reg(3);
        } else if self.has_chr_rom {
            let (shift, low) = match self.mapper {
                141 => (1, [0, 1, 0, 1]),
                138 => (0, [0; 4]),
                _ => (2, [0, 1, 2, 3]),
            };
            for (slot, low) in low.into_iter().enumerate() {
                b.chr_2k(slot, (r[4] << 3 | reg(slot)) << shift | low);
            }
        }
    }

    fn write_counter(&mut self, high: bool, v: u8) {
        self.counter = if high {
            self.counter & 0x00FF | (v as u16) << 8
        } else {
            self.counter & 0xFF00 | v as u16
        };
    }

    /// The PPU's address line A12 rose.
    fn rose(&mut self) {
        match self.mapper {
            117 if self.on && self.flags != 0 && self.counter > 0 => {
                self.counter -= 1;
                if self.counter == 0 {
                    self.irq = true;
                    self.flags = 0;
                }
            }
            222 if self.counter > 0 => {
                self.counter += 1;
                if self.counter >= 240 {
                    self.irq = true;
                    self.counter = 0;
                }
            }
            _ => {}
        }
    }
}

impl Chip for Multi {
    fn answers(&self, addr: u16) -> bool {
        let high = addr >= 0x8000;
        match self.mapper {
            31 | 162 | 164 => addr >> 12 == 5,
            38 => addr >> 12 == 7,
            41 => high || (0x6000..0x6800).contains(&addr),
            43 => true,
            46 | 51 | 53 | 183 => addr >= 0x6000,
            50 | 240 => addr < 0x6000,
            83 => high || (0x5100..0x5104).contains(&addr),
            113 => addr & 0xE100 == 0x4100,
            133 => addr & 0x6100 == 0x4100,
            137..=139 | 141 | 150 | 243 => addr & 0xC100 == 0x4100,
            143 | 218 => false,
            145 => !high && addr & 0x4100 == 0x4100,
            156 => (0xC000..=0xC014).contains(&addr),
            170 => matches!(addr, 0x6502 | 0x7000),
            171 => addr >= 0xF000,
            178 => (0x4800..0x5000).contains(&addr),
            179 => high || addr >> 12 == 5,
            216 => high || addr == 0x5000,
            234 => matches!(addr, 0xFF80..=0xFF9F | 0xFFE8..=0xFFF8),
            246 => (0x6000..0x6800).contains(&addr),
            _ => high,
        }
    }

    fn bus_conflicts(&self) -> bool {
        matches!(self.mapper, 148 | 234)
    }

    fn write(&mut self, header: &Header, addr: u16, byte: u8) -> bool {
        let (a, v) = (addr as u32, byte as u32);
        let last = last_8k(header);
        let b = &mut self.b;
        match self.mapper {
            29 => {
                b.chr_8k(v & 3);
                b.prg_16k(0, v >> 2 & 7);
            }
            31 => self.r[addr as usize & 7] = byte,
            38 => {
                b.prg_32k(v & 3);
                b.chr_8k(v >> 2 & 3);
            }
            39 | 241 => b.prg_32k(v),
            40 => match a & 0xE000 {
                0x8000 => (self.counter, self.irq) = (0, false),
                0xA000 => self.counter = 4096,
                0xE000 => b.prg[2] = v,
                _ => {}
            },
            41 if a < 0x8000 => {
                self.r[0] = byte;
                self.select = addr as u8 & 7;
                self.r[1] = self.r[1] & 3 | (addr >> 1) as u8 & 0x0C;
                b.prg_32k(a & 7);
                b.chr_8k(self.r[1] as u32);
                b.horizontal(a & 0x20 != 0);
            }
            41 if self.select >= 4 => {
                self.r[1] = self.r[1] & 0x0C | byte & 3;
                b.chr_8k(self.r[1] as u32);
            }
            42 => match a & 0xE003 {
                0x8000 if self.has_chr_rom => b.chr_8k(v & 0x0F),
                0xE000 => b.ram = PRG_ROM | v & 0x0F,
                0xE001 => b.horizontal(v & 8 != 0),
                0xE002 => {
                    self.on = v == 2;
                    if !self.on {
                        (self.counter, self.irq) = (0, false);
                    }
                }
                _ => {}
            },
            43 => match a & 0xF1FF {
                0x4022 => b.prg[2] = [4, 3, 5, 3, 6, 3, 7, 3][v as usize & 7],
                0x4120 => {
                    let swap = v & 1 != 0;
                    b.ram = PRG_ROM | if swap { 0 } else { 2 };
                    b.prg[3] = if swap { 8 } else { 9 };
                }
                0x4122 | 0x8122 => {
                    self.on = v & 1 != 0;
                    (self.counter, self.irq) = (0, false);
                }
                _ => {}
            },
            46 => {
                self.r[(a >= 0x8000) as usize] = byte;
                let [low, high] = [self.r[0] as u32, self.r[1] as u32];
                b.prg_32k((low & 0x0F) << 1 | high & 1);
                b.chr_8k((low & 0xF0) >> 1 | (high & 0x70) >> 4);
            }
            50 => match a & 0x4120 {
                0x4020 => b.prg[2] = v & 8 | (v & 1) << 2 | (v & 6) >> 1,
                0x4120 => {
                    self.on = v & 1 != 0;
                    if !self.on {
                        (self.counter, self.irq) = (0, false);
                    }
                }
                _ => {}
            },
            51 => {
                match a {
                    ..0x8000 => self.select = byte >> 3 & 2 | byte >> 1 & 1,
                    0xC000..0xE000 => {
                        self.r[0] = byte & 0x0F;
                        self.select = byte >> 3 & 2 | self.select & 1;
                    }
                    _ => self.r[0] = byte & 0x0F,
                }
                self.map_51();
            }
            53 => {
                self.r[(a >= 0x8000) as usize] = byte;
                self.map_53();
            }
            54 | 201 => {
                b.prg_32k(a & 3);
                b.chr_8k(a & 7);
            }
            56 | 142 => match addr >> 12 {
                n @ 8..=0xB => {
                    let at = (n - 8) * 4;
                    self.reload = self.reload & !(0x0F << at) | (byte as u16 & 0x0F) << at;
                }
                0xC => {
                    self.flags = byte;
                    if byte & 2 != 0 {
                        self.counter = self.reload;
                    }
                    self.irq = false;
                }
                0xD => self.irq = false,
                0xE => self.select = (byte & 7).wrapping_sub(1),
                _ => {
                    match self.select {
                        n @ 0..=3 => {
                            let r = &mut self.r[n as usize];
                            *r = *r & 0x10 | byte & 0x0F;
                        }
                        4 => self.on = v & 4 != 0,
                        _ => {}
                    }
                    if self.mapper == 56 {
                        match a & 0xFC00 {
                            0xF000 => {
                                let r = &mut self.r[addr as usize & 3];
                                *r = *r & 0x0F | byte & 0x10;
                            }
                            0xF800 => b.horizontal(v & 1 == 0),
                            0xFC00 => b.chr[addr as usize & 7] = v,
                            _ => {}
                        }
                    }
                    let r = self.r.map(u32::from);
                    b.ram = if self.on { PRG_ROM | r[3] } else { 0 };
                    b.prg[..3].copy_from_slice(&r[..3]);
                }
            },
            57 => {
                self.r[(a & 0x0800 != 0) as usize] = byte;
                let [low, high] = [self.r[0] as u32, self.r[1] as u32];
                b.horizontal(high & 8 != 0);
                b.chr_8k((low & 0x40) >> 3 | (low | high) & 7);
                b.prg_16k_or_pair(high & 0x10 == 0, high >> 5 & 7);
            }
            58 => {
                b.prg_16k_or_pair(a & 0x40 != 0, a & 7);
                b.chr_8k(a >> 3 & 7);
                b.horizontal(a & 0x80 != 0);
            }
            61 => {
                b.prg_16k_or_pair(a & 0x10 != 0, (a & 0x0F) << 1 | a >> 5 & 1);
                b.horizontal(a & 0x80 != 0);
            }
            62 => {
                b.prg_16k_or_pair(a & 0x20 != 0, (a & 0x3F00) >> 8 | a & 0x40);
                b.chr_8k((a & 0x1F) << 2 | v & 3);
                b.horizontal(a & 0x80 != 0);
            }
            63 => {
                let block = a >> 1 & 0x1FC;
                let bank = |i: u32| block | if a & 2 != 0 { i } else { a >> 1 & 2 | i & 1 };
                b.prg = [bank(0), bank(1), bank(2), bank(3)];
                if a & 0x300 == 0x300 {
                    b.prg[..2].fill(PRG_OFF);
                }
                if a & 0x800 != 0 {
                    b.prg[3] = a & 0x7C | if a & 6 != 0 { 3 } else { 1 };
                }
                b.horizontal(a & 1 != 0);
            }
            83 => {
                match a {
                    ..0x8000 => {
                        self.r[11 + (addr as usize & 3)] = byte;
                        return false;
                    }
                    0x8300..=0x8302 => {
                        self.select &= 0xBF;
                        self.r[8 + (addr as usize & 3)] = byte;
                    }
                    0x8310..=0x8317 => {
                        self.r[addr as usize & 7] = byte;
                        if (0x8312..=0x8315).contains(&a) {
                            self.flags |= 2;
                        }
                    }
                    0x8000 | 0xB000 | 0xB0FF | 0xB1FF => {
                        self.flags |= (a == 0x8000) as u8;
                        self.r[15] = byte;
                        self.select |= 0x40;
                    }
                    0x8100 => self.select = byte | self.select & 0x40,
                    0x8200 => {
                        self.write_counter(false, byte);
                        self.irq = false;
                    }
                    0x8201 => {
                        self.on = self.select & 0x80 != 0;
                        self.write_counter(true, byte);
                    }
                    _ => {}
                }
                if self.select & 0x40 == 0 {
                    let r = self.r.map(u32::from);
                    self.b.prg = [r[8], r[9], r[10], last];
                }
                self.map_83();
            }
            103 => match addr >> 12 {
                8 => {
                    self.r[0] = byte & 0x0F;
                    if self.on {
                        b.ram = PRG_ROM | v & 0x0F;
                    }
                }
                0xE => b.horizontal(v & 8 != 0),
                0xF => {
                    self.on = v & 0x10 != 0;
                    b.ram = if self.on {
                        PRG_ROM | self.r[0] as u32
                    } else {
                        0
                    };
                }
                _ => {}
            },
            104 => {
                match a {
                    0xC000.. => self.r[0] = self.r[0] & 0xF0 | byte & 0x0F,
                    ..0xA000 if v & 8 != 0 => {
                        self.r[0] = self.r[0] & 0x0F | byte << 4 & 0x70;
                        b.prg_16k(1, v << 4 & 0x70 | 0x0F);
                    }
                    _ => {}
                }
                b.prg_16k(0, self.r[0] as u32);
            }
            106 => match addr as usize & 0x0F {
                n @ (0 | 2) => b.chr[n] = v & 0xFE,
                n @ (1 | 3) => b.chr[n] = v | 1,
                n @ 4..=7 => b.chr[n] = v,
                n @ (8 | 0x0B) => b.prg[n - 8] = v & 0x0F | 0x10,
                n @ (9 | 0x0A) => b.prg[n - 8] = v & 0x1F,
                0x0D => (self.on, self.counter, self.irq) = (false, 0, false),
                0x0E => self.write_counter(false, byte),
                0x0F => {
                    self.write_counter(true, byte);
                    self.on = true;
                }
                _ => {}
            },
            107 => {
                b.prg_32k(v >> 1);
                b.chr_8k(v);
            }
            108 => {
                if a & 0x9000 == 0x8000 || a >= 0xF000 {
                    b.ram = PRG_ROM | v;
                    b.chr_8k(v);
                } else {
                    b.chr_8k(v & 1);
                }
            }
            112 => {
                match a & 0xE001 {
                    0x8000 => self.select = byte & 7,
                    0xA000 => self.r[self.select as usize] = byte,
                    0xC000 => self.r[8] = byte,
                    0xE000 => b.horizontal(v & 1 != 0),
                    _ => {}
                }
                let r = self.r.map(u32::from);
                b.prg[..2].copy_from_slice(&r[..2]);
                b.chr_2k(0, r[2] >> 1);
                b.chr_2k(1, r[3] >> 1);
                if r[2] & 1 != 0 {
                    (b.chr[0], b.chr[1]) = (r[2], r[2] + 1);
                }
                if r[3] & 1 != 0 {
                    (b.chr[2], b.chr[3]) = (r[3], r[3] + 1);
                }
                for i in 0..4 {
                    b.chr[4 + i] = r[4 + i] | (r[8] >> (4 + i) & 1) << 8;
                }
            }
            113 => {
                b.prg_32k(v >> 3 & 7);
                b.chr_8k(v & 7 | v >> 3 & 8);
                b.horizontal(v & 0x80 == 0);
            }
            117 => match addr {
                0x8000..=0x8003 => b.prg[addr as usize & 3] = v,
                0xA000..=0xA007 => b.chr[addr as usize & 7] = v,
                0xC001 => self.reload = byte as u16,
                0xC002 => self.irq = false,
                0xC003 => (self.counter, self.flags) = (self.reload, 1),
                0xD000 => b.horizontal(v & 1 != 0),
                0xE000 => (self.on, self.irq) = (v & 1 != 0, false),
                _ => {}
            },
            133 => {
                b.prg_32k(v >> 2 & 1);
                b.chr_8k(v & 3);
            }
            137..=139 | 141 | 150 | 243 => {
                if a & 1 == 0 {
                    self.select = byte & 7;
                    return false;
                }
                self.r[self.select as usize] = byte & 7;
                self.map_sachen();
            }
            145 | 149 => b.chr_8k(v >> 7),
            148 => {
                b.prg_32k(v >> 3 & 1);
                b.chr_8k(v & 7);
            }
            156 => match a & 0x1F {
                n @ 0..=0x0F => {
                    let slot = (n & 3 | n >> 1 & 4) as usize;
                    self.r[slot + if n & 4 != 0 { 8 } else { 0 }] = byte;
                    b.chr[slot] = (self.r[slot + 8] as u32) << 8 | self.r[slot] as u32;
                }
                0x10 => b.prg_16k(0, v),
                0x14 => b.horizontal(v & 1 != 0),
                _ => {}
            },
            162 => {
                self.r[addr as usize >> 8 & 3] = byte;
                self.map_162();
            }
            164 => {
                match a & 0x7300 {
                    0x5000 => nibble(&mut self.r[0], false, v),
                    0x5100 => nibble(&mut self.r[0], true, v),
                    _ => {}
                }
                b.prg_32k(self.r[0] as u32);
            }
            166 | 167 => {
                let n = addr as usize >> 13 & 3;
                self.r[n] = byte & [0x10, 0x1C, 0x1F, 0x1F][n];
                self.map_166();
            }
            170 => self.r[0] = byte << 1 & 0x80,
            171 => match a & 0xF080 {
                0xF000 => b.chr_4k(0, v),
                _ => b.chr_4k(1, v),
            },
            175 => match addr {
                0x8000 => b.horizontal(v & 4 != 0),
                0xA000 => self.r[0] = byte & 0x0F,
                _ => {}
            },
            177 => {
                b.prg_32k(v);
                b.horizontal(v & 0x20 != 0);
            }
            178 => {
                self.r[addr as usize & 3] = byte;
                self.map_178();
            }
            179 if a >= 0x8000 => b.horizontal(v & 1 != 0),
            179 => b.prg_32k(v >> 1),
            183 => match a & 0xF80C {
                _ if a & 0xF800 == 0x6800 => b.ram = PRG_ROM | a & 0x3F,
                0xB000..=0xE00C => {
                    let slot = ((((a >> 11) - 6) | (a >> 3)) & 7) as usize;
                    nibble(&mut self.r[slot], a & 4 != 0, v);
                    b.chr[slot] = self.r[slot] as u32;
                }
                0x8800 => b.prg[0] = v,
                0xA800 => b.prg[1] = v,
                0xA000 => b.prg[2] = v,
                0x9800 => b.nametables = arrangement(byte),
                0xF000 => nibble(&mut self.r[8], false, v),
                0xF004 => nibble(&mut self.r[8], true, v),
                0xF008 => {
                    self.on = v > 0;
                    if !self.on {
                        self.counter = 0;
                    }
                    self.irq = false;
                }
                _ => {}
            },
            190 => match a {
                0x8000..=0x9FFF => b.prg_16k(0, v & 7),
                0xC000..=0xDFFF => b.prg_16k(0, v & 7 | 8),
                _ => b.chr_2k(addr as usize & 3, v),
            },
            200 => {
                b.prg_twice(a & 7);
                b.chr_8k(a & 7);
                b.horizontal(a & 8 == 0);
            }
            202 => {
                let bank = a >> 1 & 7;
                b.prg_16k(0, bank);
                b.prg_16k(1, if a & 9 == 9 { bank + 1 } else { bank });
                b.chr_8k(bank);
                b.horizontal(a & 1 != 0);
            }
            203 => {
                b.prg_twice(v >> 2);
                b.chr_8k(v & 3);
            }
            204 => {
                let pair = a & 6;
                let banks = if pair == 6 { [6, 7] } else { [pair | a & 1; 2] };
                b.prg_16k(0, banks[0]);
                b.prg_16k(1, banks[1]);
                b.chr_8k(banks[0]);
                b.horizontal(a & 0x10 != 0);
            }
            212 => {
                b.prg_16k_or_pair(a & 0x4000 == 0, a & 7);
                b.chr_8k(a & 7);
                b.horizontal(a & 8 != 0);
            }
            213 => {
                b.chr_8k(a >> 3 & 7);
                b.prg_32k(a >> 1 & 3);
            }
            214 => {
                b.chr_8k(a & 3);
                b.prg_twice(a >> 2 & 3);
            }
            216 => {
                b.prg_32k(a & 1);
                b.chr_8k(a >> 1 & 7);
            }
            221 => {
                if a & 0x4000 == 0 {
                    self.reload = addr;
                } else {
                    self.r[0] = addr as u8 & 7;
                }
                self.map_221();
            }
            222 => match a & 0xF003 {
                0x8000 => b.prg[0] = v,
                0x9000 => b.horizontal(v & 1 != 0),
                0xA000 => b.prg[1] = v,
                0xF000 => (self.counter, self.irq) = (byte as u16, false),
                n @ 0xB000..=0xE002 if n & 1 == 0 => {
                    b.chr[((n >> 12) as usize - 0xB) * 2 + (n >> 1 & 1) as usize] = v;
                }
                _ => {}
            },
            225 | 255 => {
                let high = a >> 8 & 0x40;
                b.prg_16k_or_pair(a & 0x1000 != 0, a >> 6 & 0x3F | high);
                b.chr_8k(a & 0x3F | high);
                b.horizontal(a & 0x2000 != 0);
            }
            226 | 233 => {
                self.r[addr as usize & 1] = byte;
                self.b.horizontal(self.r[0] & 0x40 == 0);
                self.map_226();
            }
            227 => {
                let bank = a >> 2 & 0x1F | (a & 0x100) >> 3;
                let (s, l) = (a & 1 != 0, a & 0x200 != 0);
                if a & 0x80 != 0 {
                    b.prg_16k_or_pair(!s, bank);
                } else {
                    b.prg_16k(0, if s { bank & 0x3E } else { bank });
                    b.prg_16k(1, if l { bank | 7 } else { bank & 0x38 });
                }
                b.horizontal(a & 2 != 0);
            }
            228 => {
                // The third of its chips isn't there.
                let chip = (a >> 11 & 3).min(2);
                b.prg_16k_or_pair(a & 0x20 != 0, a >> 6 & 0x1F | chip << 5);
                b.chr_8k((a & 0x0F) << 2 | v & 3);
                b.horizontal(a & 0x2000 != 0);
            }
            229 => {
                b.chr_8k(a & 0xFF);
                if a & 0x1E == 0 {
                    b.prg_32k(0);
                } else {
                    b.prg_twice(a & 0x1F);
                }
                b.horizontal(a & 0x20 != 0);
            }
            230 if self.flags & 1 == 0 => b.prg_16k(0, v & 7),
            230 => {
                b.prg_16k_or_pair(v & 0x20 != 0, (v & 0x1F) + 8);
                b.horizontal(v & 0x40 == 0);
            }
            231 => {
                let bank = a >> 5 & 1 | a & 0x1E;
                b.prg_16k(0, bank & 0x1E);
                b.prg_16k(1, bank);
                b.horizontal(a & 0x80 != 0);
            }
            234 => return self.write_234(addr, byte),
            235 => {
                b.nametables = arrangement(if a & 0x400 != 0 {
                    2
                } else {
                    (a >> 13 & 1) as u8
                });
                // Which of four chips are there goes by the size; `None`
                // where nothing answers.
                let chip = a >> 8 & 3;
                let block = match (header.prg_rom / 0x4000, chip) {
                    (_, 0) => Some(0),
                    (64, _) => None,
                    (128, 2) => Some(0x20),
                    (128, _) => None,
                    (256, 2) => Some(0x20),
                    (256, 3) => Some(0x40),
                    (256, _) => None,
                    (_, n) => Some(n << 5),
                };
                match block.map(|n| n | a & 0x1F) {
                    None => b.prg.fill(PRG_OFF),
                    Some(bank) if a & 0x800 != 0 => b.prg_twice(bank << 1 | a >> 12 & 1),
                    Some(bank) => b.prg_32k(bank),
                }
            }
            236 => {
                if a & 0x4000 != 0 {
                    self.select = addr as u8 & 0x30;
                    self.r[1] = addr as u8 & 7;
                } else {
                    b.horizontal(a & 0x20 != 0);
                    if self.has_chr_rom {
                        self.r[2] = addr as u8 & 7;
                    } else {
                        self.r[0] = (addr as u8 & 3) << 3;
                    }
                }
                self.map_236();
            }
            240 => {
                b.prg_32k(v >> 4);
                b.chr_8k(v & 0x0F);
            }
            242 => {
                b.prg_32k(a >> 3 & 0x0F);
                b.horizontal(a & 2 != 0);
            }
            246 => match addr as usize & 7 {
                n @ 0..=3 => b.prg[n] = v,
                n => b.chr_2k(n & 3, v),
            },
            _ => return false,
        }
        true
    }

    fn map(&self, _: &Header, b: &mut Banks) {
        b.clone_from(&self.b);
    }

    fn reads(&self) -> bool {
        matches!(
            self.mapper,
            31 | 43 | 83 | 103 | 143 | 150 | 170 | 175 | 212 | 216 | 234 | 236 | 243
        )
    }

    fn read(&mut self, addr: u16, open_bus: u8) -> Option<u8> {
        match (self.mapper, addr) {
            (83, 0x5000) => Some(open_bus & 0xFC),
            (83, 0x5100..=0x5103) => Some(self.r[11 + (addr as usize & 3)]),
            (143, 0x4100..=0x5FFF) => Some(!addr as u8 & 0x3F | 0x40),
            (150 | 243, 0x4100..=0x7FFF) if addr & 0xC101 == 0x4101 => {
                Some(open_bus & 0xF8 | self.r[self.select as usize] & 7)
            }
            (170, 0x7001 | 0x7777) => Some(self.r[0] | (addr >> 8) as u8 & 0x7F),
            (175, 0xFFFC) => {
                // The bank picked before takes over here.
                self.r[1] = self.r[0];
                None
            }
            (216, 0x5000) => Some(0),
            _ => None,
        }
    }

    fn after_read(&mut self, addr: u16, v: &mut u8) -> bool {
        match (self.mapper, addr) {
            (175, 0xFFFC) => {
                self.b.prg_twice(self.r[1] as u32);
                self.b.chr_8k(self.r[1] as u32);
                true
            }
            (212, 0x6000..=0x7FFF) => {
                *v |= if addr & 0x10 == 0 { 0x80 } else { 0 };
                false
            }
            (234, _) => self.write_234(addr, *v),
            _ => false,
        }
    }

    fn window(&self, addr: u16) -> Option<Window> {
        let at = addr as usize;
        match self.mapper {
            31 if at >= 0x8000 => {
                let bank = self.r[at >> 12 & 7] as usize;
                Some(Window::Rom(bank * 0x1000 + (at & 0xFFF)))
            }
            43 if at >> 12 == 5 => Some(Window::Rom(0x1_0000 + (at & 0xFFF))),
            // RAM takes writes even where ROM hides it.
            103 => match at {
                0x6000..0x8000 => Some(at - 0x6000),
                0xB800..0xD800 => Some(at - 0xB800 + 0x2000),
                _ => None,
            }
            .map(|at| {
                Window::Ram(RamAt {
                    at,
                    read: !self.on,
                    write: true,
                })
            }),
            175 if at >= 0x8000 => Some(Window::Rom(self.r[1] as usize * 0x4000 + (at & 0x3FFF))),
            // Four switches take the address's place.
            236 if at >= 0x8000 && self.select == 0x10 => {
                let bank = self.b.prg[at >> 13 & 3] as usize;
                Some(Window::Rom(bank * 0x2000 + (at & 0x1FF0)))
            }
            _ => None,
        }
    }

    fn insert(&mut self, prg: &[u8]) {
        if self.mapper == 53
            && let Some(menu) = prg.get(..0x8000)
        {
            self.menu_first = crc32(menu) == MENU_FIRST;
            self.map_53();
        }
    }

    fn resets(&self) -> Option<u8> {
        Some(match self.mapper {
            60 | 230 | 233 => self.flags,
            _ => 0,
        })
    }

    fn set_resets(&mut self, n: u8) {
        match self.mapper {
            60 => {
                self.flags = n & 3;
                self.b.prg_twice(n as u32 & 3);
                self.b.chr_8k(n as u32 & 3);
            }
            230 => {
                self.flags = n;
                self.map_230();
            }
            233 => {
                self.flags = n;
                self.map_226();
            }
            _ => {}
        }
    }

    fn clocked(&self) -> bool {
        matches!(self.mapper, 40 | 42 | 43 | 50 | 56 | 83 | 106 | 142 | 183)
    }

    fn clock(&mut self) -> bool {
        match self.mapper {
            40 if self.counter > 0 => {
                self.counter -= 1;
                self.irq |= self.counter == 0;
            }
            42 if self.on => {
                self.counter = (self.counter + 1) & 0x7FFF;
                self.irq = self.counter >= 0x6000;
            }
            43 | 50 if self.on => {
                self.counter += 1;
                if self.counter >= 0x1000 {
                    (self.on, self.irq) = (false, true);
                }
            }
            56 | 142 if self.flags & 2 != 0 => {
                self.counter = self.counter.wrapping_add(1);
                if self.counter == 0xFFFF {
                    self.counter = self.reload;
                    self.flags &= !2;
                    self.irq = true;
                }
            }
            83 if self.on => {
                self.counter = self.counter.wrapping_sub(1);
                if self.counter == 0 {
                    self.counter = 0xFFFF;
                    (self.on, self.irq) = (false, true);
                }
            }
            106 if self.on => {
                self.counter = self.counter.wrapping_add(1);
                if self.counter == 0 {
                    (self.on, self.irq) = (false, true);
                }
            }
            183 => {
                self.irq |= std::mem::take(&mut self.flags) != 0;
                self.counter += 1;
                if self.counter == 114 {
                    self.counter = 0;
                    if self.on {
                        self.r[8] = self.r[8].wrapping_add(1);
                        self.flags = (self.r[8] == 0) as u8;
                    }
                }
            }
            _ => {}
        }
        false
    }

    fn watches_ppu(&self) -> bool {
        matches!(self.mapper, 117 | 222)
    }

    fn ppu_address(&mut self, addr: u16, dot: u64) -> bool {
        let high = addr & 0x1000 != 0;
        if high && !self.a12 && dot.wrapping_sub(self.a12_fell) >= A12_LOW_DOTS {
            self.rose();
        }
        if !high && self.a12 {
            self.a12_fell = dot;
        }
        self.a12 = high;
        false
    }

    fn quiet_dots(&self, _drawing: bool) -> u32 {
        let steps = match self.mapper {
            117 if self.on && self.flags != 0 && self.counter > 0 => self.counter as u32,
            222 if self.counter > 0 => 240u32.saturating_sub(self.counter as u32).max(1),
            _ => return u32::MAX,
        };
        1 + (steps - 1) * A12_LOW_DOTS as u32
    }

    fn irq(&self) -> bool {
        self.irq
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        self.b.sync(io)?;
        io.bytes(&mut self.r)?;
        io.u8s([&mut self.select, &mut self.flags])?;
        io.u16s([&mut self.counter, &mut self.reload])?;
        io.bools([&mut self.on, &mut self.irq, &mut self.a12])?;
        io.u64(&mut self.a12_fell)?;
        // It indexes the registers.
        if matches!(self.mapper, 112 | 137..=139 | 141 | 150 | 243) {
            self.select &= 7;
        }
        Ok(())
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}
