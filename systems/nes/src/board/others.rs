//! Taito's, Irem's and Jaleco's larger boards. Behavior checked against
//! Mesen's (GPL-3.0, github.com/SourMesen/Mesen2).

use tessera_core::StateError;

use super::chip::{Chip, Io, RamAt};
use super::{Banks, VRAM, last_8k, sync_option};
use crate::cartridge::{Header, Mirroring};

fn sides(horizontal: bool) -> [u32; 4] {
    if horizontal {
        Mirroring::Horizontal.pages()
    } else {
        Mirroring::Vertical.pages()
    }
}

/// Taito's X1-005 (80, and 207 with nametables from the CHR banks) and
/// X1-017 (82 and 552). Their registers are at the end of cartridge RAM,
/// which is in the chip and needs a password.
#[derive(Debug, Clone)]
pub struct TaitoX1 {
    mapper: u16,
    regs: [u8; 16],
}

impl TaitoX1 {
    pub fn new(header: &Header) -> Self {
        Self {
            mapper: header.mapper,
            regs: [0; 16],
        }
    }

    fn is_005(&self) -> bool {
        matches!(self.mapper, 80 | 207)
    }
}

impl Chip for TaitoX1 {
    fn answers(&self, addr: u16) -> bool {
        addr & 0xFFF0 == 0x7EF0
    }

    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        let reg = addr as usize & 0x0F;
        // The X1-005 has one register at both addresses of a pair.
        let reg = if self.is_005() && reg >= 6 {
            reg & !1
        } else {
            reg
        };
        self.regs[reg] = v;
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        let r = self.regs.map(u32::from);
        let last = last_8k(header);
        if self.is_005() {
            b.prg = [r[10], r[12], r[14], last];
            // The two larger banks count in single kilobytes.
            b.chr = [r[0], r[0] + 1, r[1], r[1] + 1, r[2], r[3], r[4], r[5]];
            b.nametables = if self.mapper == 207 {
                [r[0], r[0], r[1], r[1]].map(|v| VRAM | v >> 7)
            } else {
                sides(r[6] & 1 == 0)
            };
            return;
        }
        let bank = |v: u32| {
            if self.mapper == 82 {
                v >> 2
            } else {
                // The same six bits, as the chip has them: backwards.
                (v as u8 & 0x3F).reverse_bits() as u32 >> 2
            }
        };
        b.prg = [bank(r[10]), bank(r[11]), bank(r[12]), last];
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
        if r[6] & 2 != 0 {
            b.chr.rotate_left(4);
        }
        b.nametables = sides(r[6] & 1 == 0);
    }

    fn ram(&self, addr: u16) -> Option<RamAt> {
        let at = addr as usize & 0x1FFF;
        let on = if self.is_005() {
            addr >= 0x7F00 && self.regs[8] == 0xA3
        } else {
            match at >> 11 {
                0 => self.regs[7] == 0xCA,
                1 => self.regs[8] == 0x69,
                _ => at < 0x1400 && self.regs[9] == 0x84,
            }
        };
        Some(RamAt {
            at: if self.is_005() { at & 0x7F } else { at },
            read: on,
            write: on,
        })
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.bytes(&mut self.regs)
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

/// Irem's G-101 (32).
#[derive(Debug, Clone, Default)]
pub struct IremG101 {
    prg: [u8; 2],
    chr: [u8; 8],
    mode: Option<u8>,
}

impl Chip for IremG101 {
    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        match addr >> 12 {
            0x8 => self.prg[0] = v & 0x1F,
            0x9 => self.mode = Some(v & 3),
            0xA => self.prg[1] = v & 0x1F,
            0xB => self.chr[addr as usize & 7] = v,
            _ => {}
        }
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        let last = last_8k(header);
        b.prg = [self.prg[0] as u32, self.prg[1] as u32, last - 1, last];
        b.chr = self.chr.map(u32::from);
        // Major League's board has neither the mode nor two nametables.
        if header.submapper == 1 {
            b.nametables = Mirroring::SingleLower.pages();
        } else if let Some(mode) = self.mode {
            b.nametables = sides(mode & 1 != 0);
            if mode & 2 != 0 {
                b.prg.swap(0, 2);
            }
        }
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.bytes(&mut self.prg)?;
        io.bytes(&mut self.chr)?;
        sync_option(io, &mut self.mode)
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

/// Irem's H3001 (65).
#[derive(Debug, Clone)]
pub struct IremH3001 {
    prg: [u8; 3],
    chr: [u8; 8],
    horizontal: Option<u8>,
    counter: u16,
    reload: u16,
    enabled: bool,
    irq: bool,
}

impl IremH3001 {
    pub fn new() -> Self {
        Self {
            prg: [0, 1, 0xFE],
            chr: [0; 8],
            horizontal: None,
            counter: 0,
            reload: 0,
            enabled: false,
            irq: false,
        }
    }
}

impl Chip for IremH3001 {
    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        match addr {
            0x8000 => self.prg[0] = v,
            0xA000 => self.prg[1] = v,
            0xC000 => self.prg[2] = v,
            0x9001 => self.horizontal = Some(v >> 7),
            0x9003 => {
                self.enabled = v & 0x80 != 0;
                self.irq = false;
            }
            0x9004 => {
                self.counter = self.reload;
                self.irq = false;
            }
            0x9005 => self.reload = self.reload & 0x00FF | (v as u16) << 8,
            0x9006 => self.reload = self.reload & 0xFF00 | v as u16,
            0xB000..=0xB007 => self.chr[addr as usize & 7] = v,
            _ => {}
        }
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        let p = self.prg.map(u32::from);
        b.prg = [p[0], p[1], p[2], last_8k(header)];
        b.chr = self.chr.map(u32::from);
        if let Some(h) = self.horizontal {
            b.nametables = sides(h != 0);
        }
    }

    fn clocked(&self) -> bool {
        true
    }

    fn clock(&mut self) -> bool {
        if self.enabled {
            self.counter = self.counter.wrapping_sub(1);
            if self.counter == 0 {
                self.enabled = false;
                self.irq = true;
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
        sync_option(io, &mut self.horizontal)?;
        io.u16s([&mut self.counter, &mut self.reload])?;
        io.bools([&mut self.enabled, &mut self.irq])
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

/// Jaleco's SS 88006 (18): registers of four bits. The speech chip some of
/// its baseball games have beside it isn't here.
#[derive(Debug, Clone, Default)]
pub struct Ss88006 {
    prg: [u8; 3],
    chr: [u8; 8],
    mirroring: Option<u8>,
    reload: u16,
    counter: u16,
    control: u8,
    irq: bool,
}

impl Chip for Ss88006 {
    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        let v = v & 0x0F;
        let nibble = |r: &mut u8| {
            *r = if addr & 1 == 0 {
                *r & 0xF0 | v
            } else {
                *r & 0x0F | v << 4
            };
        };
        let second = (addr >> 1 & 1) as usize;
        match (addr >> 12, addr & 3) {
            (0x8, _) => nibble(&mut self.prg[second]),
            (0x9, 0 | 1) => nibble(&mut self.prg[2]),
            (n @ 0xA..=0xD, _) => nibble(&mut self.chr[(n as usize - 0xA) * 2 + second]),
            (0xE, n) => {
                self.reload = self.reload & !(0xF << (n * 4)) | (v as u16) << (n * 4);
            }
            (0xF, 0) => {
                self.counter = self.reload;
                self.irq = false;
            }
            (0xF, 1) => {
                self.control = v;
                self.irq = false;
            }
            (0xF, 2) => self.mirroring = Some(v & 3),
            _ => {}
        }
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        let p = self.prg.map(u32::from);
        b.prg = [p[0], p[1], p[2], last_8k(header)];
        b.chr = self.chr.map(u32::from);
        if let Some(m) = self.mirroring {
            // The first two are the other way around from most chips.
            b.nametables = super::arrangement(if m < 2 { m ^ 1 } else { m });
        }
    }

    fn clocked(&self) -> bool {
        true
    }

    fn clock(&mut self) -> bool {
        if self.control & 1 != 0 {
            // It can count with fewer of its bits.
            let mask = match self.control {
                8.. => 0x000F,
                4.. => 0x00FF,
                2.. => 0x0FFF,
                _ => 0xFFFF,
            };
            let next = self.counter.wrapping_sub(1) & mask;
            self.irq |= next == 0;
            self.counter = self.counter & !mask | next;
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
        io.u16s([&mut self.reload, &mut self.counter])?;
        io.u8s([&mut self.control])?;
        io.bools([&mut self.irq])
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}
