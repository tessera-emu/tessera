//! Konami's VRC chips from VRC2 on. Behavior checked against Mesen's
//! (GPL-3.0, github.com/SourMesen/Mesen2).

use tessera_chips::opll::{Kind, Opll};
use tessera_core::StateError;

use super::chip::{Chip, Io, PULSE};
use super::{Banks, VRAM, arrangement, last_8k, last_16k};
use crate::cartridge::Header;

/// The interrupt counter VRC4, 6 and 7 share: it counts CPU cycles, or
/// scanlines by dividing them.
#[derive(Debug, Clone, Default)]
struct VrcIrq {
    reload: u8,
    counter: u8,
    /// Dots left of the line.
    prescaler: u16,
    enabled: bool,
    enabled_after: bool,
    by_cycle: bool,
    irq: bool,
}

impl VrcIrq {
    fn control(&mut self, v: u8) {
        self.enabled_after = v & 1 != 0;
        self.enabled = v & 2 != 0;
        self.by_cycle = v & 4 != 0;
        self.irq = false;
        if self.enabled {
            self.counter = self.reload;
            self.prescaler = 341;
        }
    }

    fn acknowledge(&mut self) {
        self.irq = false;
        self.enabled = self.enabled_after;
    }

    fn clock(&mut self) {
        if !self.enabled {
            return;
        }
        if !self.by_cycle {
            if self.prescaler > 3 {
                self.prescaler -= 3;
                return;
            }
            self.prescaler += 341 - 3;
        }
        if self.counter == 0xFF {
            self.counter = self.reload;
            self.irq = true;
        } else {
            self.counter += 1;
        }
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.u8s([&mut self.reload, &mut self.counter])?;
        io.u16s([&mut self.prescaler])?;
        self.prescaler = self.prescaler.min(341);
        io.bools([
            &mut self.enabled,
            &mut self.enabled_after,
            &mut self.by_cycle,
            &mut self.irq,
        ])
    }
}

/// VRC2 and VRC4 (21, 22, 23, 25). The boards wire the chip's two register
/// lines to different address lines.
#[derive(Debug, Clone)]
pub struct Vrc4 {
    /// The address lines behind the chip's A0 and A1.
    lines: [u16; 2],
    vrc2: bool,
    /// VRC2a leaves the CHR banks' lowest bit out.
    half_chr: bool,
    prg: [u8; 2],
    swap: bool,
    chr: [u16; 8],
    mirroring: Option<u8>,
    /// VRC2's one bit of memory at 0x6000, on boards with no RAM there.
    bit: u8,
    has_bit: bool,
    irq: VrcIrq,
}

impl Vrc4 {
    pub fn new(header: &Header) -> Self {
        // With no submapper, the lines of every board of that number: no
        // game uses the ones it doesn't have.
        let lines = match (header.mapper, header.submapper) {
            (21, 1) => [0x02, 0x04],
            (21, 2) => [0x40, 0x80],
            (21, _) => [0x42, 0x84],
            (22, _) | (25, 1 | 3) => [0x02, 0x01],
            (25, 2) => [0x08, 0x04],
            (25, _) => [0x0A, 0x05],
            (23, 1 | 3) | (27, _) => [0x01, 0x02],
            (23, 2) => [0x04, 0x08],
            _ => [0x05, 0x0A],
        };
        let vrc2 = header.mapper == 22 || header.submapper == 3;
        Self {
            lines,
            vrc2,
            half_chr: header.mapper == 22,
            prg: [0, 1],
            swap: false,
            chr: std::array::from_fn(|i| i as u16),
            mirroring: None,
            bit: 0,
            has_bit: vrc2 && header.prg_ram == 0,
            irq: VrcIrq::default(),
        }
    }
}

impl Chip for Vrc4 {
    fn answers(&self, addr: u16) -> bool {
        addr >= 0x8000 || self.has_bit && (0x6000..0x7000).contains(&addr)
    }

    fn reads(&self) -> bool {
        self.has_bit
    }

    fn read(&mut self, addr: u16, open_bus: u8) -> Option<u8> {
        (0x6000..0x7000)
            .contains(&addr)
            .then_some(open_bus & 0xFE | self.bit)
    }

    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        if addr < 0x8000 {
            self.bit = v & 1;
            return false;
        }
        let line = |i: usize| (addr & self.lines[i] != 0) as usize;
        let reg = line(1) << 1 | line(0);
        match (addr >> 12, reg) {
            (0x8, _) => self.prg[0] = v & 0x1F,
            (0xA, _) => self.prg[1] = v & 0x1F,
            (0x9, _) if self.vrc2 => self.mirroring = Some(v & 1),
            (0x9, 0 | 1) => self.mirroring = Some(v & 3),
            (0x9, _) => self.swap = v & 2 != 0,
            (page @ 0xB..=0xE, _) => {
                let bank = &mut self.chr[(page as usize - 0xB) * 2 + (reg >> 1)];
                *bank = if reg & 1 == 0 {
                    *bank & 0x1F0 | v as u16 & 0x0F
                } else {
                    *bank & 0x00F | (v as u16 & 0x1F) << 4
                };
            }
            _ if self.vrc2 => return false,
            (_, 0) => self.irq.reload = self.irq.reload & 0xF0 | v & 0x0F,
            (_, 1) => self.irq.reload = self.irq.reload & 0x0F | v << 4,
            (_, 2) => self.irq.control(v),
            _ => self.irq.acknowledge(),
        }
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        let last = last_8k(header);
        b.prg = [self.prg[0] as u32, self.prg[1] as u32, last - 1, last];
        if self.swap {
            b.prg.swap(0, 2);
        }
        b.chr = self.chr.map(|c| c as u32 >> self.half_chr as u32);
        if let Some(m) = self.mirroring {
            b.nametables = arrangement(m);
        }
    }

    fn clocked(&self) -> bool {
        !self.vrc2
    }

    fn clock(&mut self) -> bool {
        self.irq.clock();
        false
    }

    fn irq(&self) -> bool {
        self.irq.irq
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.bytes(&mut self.prg)?;
        io.u16s(self.chr.each_mut())?;
        io.bools([&mut self.swap])?;
        super::sync_option(io, &mut self.mirroring)?;
        io.u8s([&mut self.bit])?;
        self.irq.sync(io)
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

/// Waixing's (252): VRC4's registers and counter, on lines of its own.
#[derive(Debug, Clone, Default)]
pub struct Waixing252 {
    prg: [u8; 2],
    chr: [u8; 8],
    irq: VrcIrq,
}

impl Chip for Waixing252 {
    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        let high = addr & 4 != 0;
        let nibble = |r: u8| {
            if high {
                r & 0x0F | v << 4
            } else {
                r & 0xF0 | v & 0x0F
            }
        };
        match addr >> 12 {
            8 => self.prg[0] = v,
            0xA => self.prg[1] = v,
            page @ 0xB..=0xE => {
                let r = &mut self.chr[(page as usize - 0xB) * 2 + (addr as usize >> 3 & 1)];
                *r = nibble(*r);
            }
            0xF => match addr >> 2 & 3 {
                0 | 1 => self.irq.reload = nibble(self.irq.reload),
                2 => self.irq.control(v),
                _ => self.irq.acknowledge(),
            },
            _ => {}
        }
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        let last = last_8k(header);
        b.prg = [self.prg[0] as u32, self.prg[1] as u32, last - 1, last];
        b.chr = self.chr.map(u32::from);
    }

    fn clocked(&self) -> bool {
        true
    }

    fn clock(&mut self) -> bool {
        self.irq.clock();
        false
    }

    fn irq(&self) -> bool {
        self.irq.irq
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.bytes(&mut self.prg)?;
        io.bytes(&mut self.chr)?;
        self.irq.sync(io)
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

/// VRC3 (73, Salamander): one PRG bank and a 16-bit cycle counter.
#[derive(Debug, Clone, Default)]
pub struct Vrc3 {
    prg: u8,
    reload: u16,
    counter: u16,
    enabled: bool,
    enabled_after: bool,
    short: bool,
    irq: bool,
}

impl Chip for Vrc3 {
    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        match addr >> 12 {
            n @ 0x8..=0xB => {
                let shift = (n - 8) * 4;
                self.reload = self.reload & !(0xF << shift) | (v as u16 & 0xF) << shift;
            }
            0xC => {
                self.enabled_after = v & 1 != 0;
                self.enabled = v & 2 != 0;
                self.short = v & 4 != 0;
                self.irq = false;
                if self.enabled {
                    self.counter = self.reload;
                }
            }
            0xD => {
                self.irq = false;
                self.enabled = self.enabled_after;
            }
            0xF => self.prg = v & 7,
            _ => {}
        }
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        b.prg_16k(0, self.prg as u32);
        b.prg_16k(1, last_16k(header));
    }

    fn clocked(&self) -> bool {
        true
    }

    fn clock(&mut self) -> bool {
        if self.enabled {
            // The short counter is the low byte alone.
            let mask = if self.short { 0x00FF } else { 0xFFFF };
            if self.counter & mask == mask {
                self.counter = self.counter & !mask | self.reload & mask;
                self.irq = true;
            } else {
                self.counter += 1;
            }
        }
        false
    }

    fn irq(&self) -> bool {
        self.irq
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.u8s([&mut self.prg])?;
        io.u16s([&mut self.reload, &mut self.counter])?;
        io.bools([
            &mut self.enabled,
            &mut self.enabled_after,
            &mut self.short,
            &mut self.irq,
        ])
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

/// One of VRC6's two pulses (sixteen steps, eight widths) or its sawtooth.
#[derive(Debug, Clone, Default)]
struct Vrc6Voice {
    control: u8,
    period: u16,
    enabled: bool,
    timer: u16,
    step: u8,
    sum: u8,
}

impl Vrc6Voice {
    fn write(&mut self, reg: u16, v: u8) {
        match reg {
            0 => self.control = v,
            1 => self.period = self.period & 0xF00 | v as u16,
            _ => {
                self.period = self.period & 0x0FF | (v as u16 & 0x0F) << 8;
                self.enabled = v & 0x80 != 0;
                if !self.enabled {
                    self.step = 0;
                    self.sum = 0;
                }
            }
        }
    }

    /// `true` when the voice takes a step.
    fn clock(&mut self, shift: u8) -> bool {
        if !self.enabled {
            return false;
        }
        if self.timer > 0 {
            self.timer -= 1;
            return false;
        }
        self.timer = self.period >> shift;
        true
    }

    fn pulse_level(&self) -> u8 {
        if self.enabled && (self.control & 0x80 != 0 || self.step <= self.control >> 4 & 7) {
            self.control & 0x0F
        } else {
            0
        }
    }

    /// Steps to a pulse's level changing, if it ever does as it's set.
    fn pulse_steps(&self) -> Option<u32> {
        if !self.enabled || self.control & 0x80 != 0 || self.control & 0x0F == 0 {
            return None;
        }
        let (step, duty) = (self.step as u32 & 15, self.control as u32 >> 4 & 7);
        Some(if step <= duty {
            duty + 1 - step
        } else {
            16 - step
        })
    }

    /// The accumulator is added to on every other step and cleared on the
    /// fourteenth.
    fn step_saw(&mut self) {
        self.step = (self.step + 1) % 14;
        if self.step == 0 {
            self.sum = 0;
        } else if self.step & 1 == 0 {
            self.sum = self.sum.wrapping_add(self.control & 0x3F);
        }
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.u8s([&mut self.control, &mut self.step, &mut self.sum])?;
        io.u16s([&mut self.period, &mut self.timer])?;
        io.bools([&mut self.enabled])
    }
}

/// VRC6 (24, and 26 with two address lines swapped).
#[derive(Debug, Clone, Default)]
pub struct Vrc6 {
    swapped: bool,
    prg: [u8; 2],
    chr: [u8; 8],
    mode: u8,
    irq: VrcIrq,
    voices: [Vrc6Voice; 3],
    /// 0x9003: halt, and playing 16 or 256 times as fast.
    speed: u8,
}

impl Vrc6 {
    pub fn new(header: &Header) -> Self {
        Self {
            swapped: header.mapper == 26,
            ..Self::default()
        }
    }
}

impl Chip for Vrc6 {
    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        let mut reg = addr & 3;
        if self.swapped {
            reg = (reg & 1) << 1 | reg >> 1;
        }
        match (addr >> 12, reg) {
            (0x8, _) => self.prg[0] = v & 0x0F,
            (0x9, 3) => {
                self.speed = v;
                return false;
            }
            (0xB, 3) => self.mode = v,
            (n @ 0x9..=0xB, _) => {
                self.voices[n as usize - 9].write(reg, v);
                return false;
            }
            (0xC, _) => self.prg[1] = v & 0x1F,
            (n @ 0xD..=0xE, _) => self.chr[(n as usize - 0xD) * 4 + reg as usize] = v,
            (_, 0) => self.irq.reload = v,
            (_, 1) => self.irq.control(v),
            (_, 2) => self.irq.acknowledge(),
            _ => {}
        }
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        b.prg_16k(0, self.prg[0] as u32);
        b.prg[2] = self.prg[1] as u32;
        b.prg[3] = last_8k(header);
        let r = self.chr.map(u32::from);
        // A register for two kilobytes: its low bit comes from the address,
        // or stays.
        let pair = |v: u32, high: u32| {
            if self.mode & 0x20 != 0 {
                v & !1 | high
            } else {
                v
            }
        };
        b.chr = match self.mode & 3 {
            0 => r,
            1 => std::array::from_fn(|i| pair(r[i / 2], i as u32 & 1)),
            _ => std::array::from_fn(|i| {
                if i < 4 {
                    r[i]
                } else {
                    pair(r[4 + (i - 4) / 2], i as u32 & 1)
                }
            }),
        };
        let (a, c) = (r[6], r[7]);
        let tables = match self.mode & 0x2F {
            0x20 | 0x27 => [a & !1, a | 1, c & !1, c | 1],
            0x23 | 0x24 => [a & !1, c & !1, a | 1, c | 1],
            0x28 | 0x2F => [a & !1, a & !1, c & !1, c & !1],
            0x2B | 0x2C => [a | 1, c | 1, a | 1, c | 1],
            mode => match mode & 7 {
                0 | 6 | 7 => [a, a, c, c],
                1 | 5 => [r[4], r[5], a, c],
                _ => [a, c, a, c],
            },
        };
        // Nametables from CHR ROM, or the console's by the lowest bit.
        b.nametables = if self.mode & 0x10 != 0 {
            tables
        } else {
            tables.map(|t| VRAM | t & 1)
        };
        b.ram_read = self.mode & 0x80 != 0;
        b.ram_write = b.ram_read;
    }

    fn clocked(&self) -> bool {
        true
    }

    fn clock(&mut self) -> bool {
        self.irq.clock();
        if self.speed & 1 == 0 {
            let shift = match self.speed & 6 {
                0 => 0,
                2 => 4,
                _ => 8,
            };
            for v in &mut self.voices[..2] {
                if v.clock(shift) {
                    v.step = (v.step + 1) & 15;
                }
            }
            if self.voices[2].clock(shift) {
                self.voices[2].step_saw();
            }
        }
        false
    }

    fn irq(&self) -> bool {
        self.irq.irq
    }

    fn sounds(&self) -> bool {
        true
    }

    fn sound_steady(&self) -> u32 {
        if self.speed & 1 != 0 {
            return u32::MAX;
        }
        let shift = match self.speed & 6 {
            0 => 0,
            2 => 4,
            _ => 8,
        };
        let [a, b, saw] = &self.voices;
        let saw_steps = match saw.step & 1 {
            _ if !saw.enabled || saw.control & 0x3F == 0 && saw.sum == 0 => None,
            // It adds on every other step.
            0 => Some(2),
            _ => Some(1),
        };
        [a.pulse_steps(), b.pulse_steps(), saw_steps]
            .into_iter()
            .zip(&self.voices)
            .filter_map(|(steps, v)| {
                let period = (v.period >> shift) as u32 + 1;
                Some(v.timer as u32 + (steps? - 1) * period)
            })
            .min()
            .unwrap_or(u32::MAX)
    }

    fn sound(&self) -> f32 {
        let [a, b, saw] = &self.voices;
        (a.pulse_level() + b.pulse_level() + (saw.sum >> 3)) as f32 * (1.023 * PULSE / 15.0)
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.bytes(&mut self.prg)?;
        io.bytes(&mut self.chr)?;
        io.u8s([&mut self.mode, &mut self.speed])?;
        self.irq.sync(io)?;
        for v in &mut self.voices {
            v.sync(io)?;
        }
        Ok(())
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

/// VRC7 (85): Lagrange Point's, with six FM voices; Tiny Toon Adventures 2
/// has the chip but not the sound.
#[derive(Debug, Clone)]
pub struct Vrc7 {
    prg: [u8; 3],
    chr: [u8; 8],
    control: u8,
    irq: VrcIrq,
    fm: Opll,
}

impl Vrc7 {
    pub fn new() -> Self {
        Self {
            prg: [0; 3],
            chr: [0; 8],
            control: 0,
            irq: VrcIrq::default(),
            fm: Opll::new(Kind::Vrc7),
        }
    }
}

impl Chip for Vrc7 {
    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        // 0x40 of the control register holds the sound in reset.
        let quiet = self.control & 0x40 != 0;
        match addr & 0xF030 {
            0x9010 => {
                if !quiet {
                    self.fm.select(v);
                }
                return false;
            }
            0x9030 => {
                if !quiet {
                    self.fm.write(v);
                }
                return false;
            }
            _ => {}
        }
        // Boards wire the second register of each pair to A3 or A4.
        let second = (addr & 0x18 != 0) as usize;
        match (addr >> 12, second) {
            (0x8, _) => self.prg[second] = v & 0x3F,
            (0x9, _) => self.prg[2] = v & 0x3F,
            (n @ 0xA..=0xD, _) => self.chr[(n as usize - 0xA) * 2 + second] = v,
            (0xE, 0) => {
                self.control = v;
                if v & 0x40 != 0 {
                    self.fm = Opll::new(Kind::Vrc7);
                }
            }
            (0xE, _) => self.irq.reload = v,
            (_, 0) => self.irq.control(v),
            _ => self.irq.acknowledge(),
        }
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        let p = self.prg.map(u32::from);
        b.prg = [p[0], p[1], p[2], last_8k(header)];
        b.chr = self.chr.map(u32::from);
        b.nametables = arrangement(self.control & 3);
        b.ram_read = self.control & 0x80 != 0;
        b.ram_write = b.ram_read;
    }

    fn clocked(&self) -> bool {
        true
    }

    fn clock(&mut self) -> bool {
        self.irq.clock();
        self.fm.clock();
        false
    }

    fn irq(&self) -> bool {
        self.irq.irq
    }

    fn sounds(&self) -> bool {
        true
    }

    fn sound(&self) -> f32 {
        self.fm.level()
    }

    fn sound_steady(&self) -> u32 {
        self.fm.steady()
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.bytes(&mut self.prg)?;
        io.bytes(&mut self.chr)?;
        io.u8s([&mut self.control])?;
        self.irq.sync(io)?;
        match io {
            Io::Save(w) => self.fm.save_state(w),
            Io::Load(r) => self.fm.load_state(r)?,
        }
        Ok(())
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_loud_against_a_pulse_as_measured() {
        // The nearest it has to a square wave, at full volume.
        let mut fm = Opll::new(Kind::Vrc7);
        let patch = [0x22, 0x21, 0x20, 0x07, 0xF0, 0xF0, 0x0F, 0x0F];
        let regs = (0..)
            .zip(patch)
            .chain([(0x30, 0), (0x10, 0x22), (0x20, 0x19)]);
        for (reg, v) in regs {
            fm.select(reg);
            fm.write(v);
        }
        let mut power = 0.0;
        for _ in 0..49_716 {
            (0..36).for_each(|_| fm.clock());
            power += fm.level() * fm.level();
        }
        let db = 20.0 * ((power / 49_716.0).sqrt() / (PULSE / 2.0)).log10();
        assert!((db - 11.3).abs() < 0.3, "{db} dB");
    }
}
