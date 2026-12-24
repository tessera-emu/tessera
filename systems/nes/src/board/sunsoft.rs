//! Sunsoft's third and fourth chips and the FME-7. Behavior checked against
//! Mesen's (GPL-3.0, github.com/SourMesen/Mesen2).

use tessera_core::StateError;

use super::chip::{Chip, Io, PULSE};
use super::{Banks, PRG_OFF, PRG_ROM, arrangement, last_8k, last_16k, sync_option};
use crate::cartridge::Header;

/// Sunsoft-3 (67): Fantasy Zone II.
#[derive(Debug, Clone, Default)]
pub struct Sunsoft3 {
    prg: u8,
    chr: [u8; 4],
    mirroring: Option<u8>,
    counter: u16,
    /// The counter's next write is its low byte.
    low: bool,
    enabled: bool,
    irq: bool,
}

impl Chip for Sunsoft3 {
    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        match addr & 0xF800 {
            a @ (0x8800 | 0x9800 | 0xA800 | 0xB800) => self.chr[(a as usize >> 12) - 8] = v,
            0xC800 => {
                self.counter = if self.low {
                    self.counter & 0xFF00 | v as u16
                } else {
                    self.counter & 0x00FF | (v as u16) << 8
                };
                self.low = !self.low;
            }
            0xD800 => {
                self.enabled = v & 0x10 != 0;
                self.low = false;
                self.irq = false;
            }
            0xE800 => self.mirroring = Some(v & 3),
            0xF800 => self.prg = v,
            _ => {}
        }
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        b.prg_16k(0, self.prg as u32);
        b.prg_16k(1, last_16k(header));
        for (slot, &bank) in self.chr.iter().enumerate() {
            b.chr_2k(slot, bank as u32);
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
            self.counter = self.counter.wrapping_sub(1);
            if self.counter == 0xFFFF {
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
        io.u8s([&mut self.prg])?;
        io.bytes(&mut self.chr)?;
        sync_option(io, &mut self.mirroring)?;
        io.u16s([&mut self.counter])?;
        io.bools([&mut self.low, &mut self.enabled, &mut self.irq])
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

/// How long the baseball game's little extra cartridge answers after being
/// asked, in CPU cycles.
const LICENSE_CYCLES: u32 = 1024 * 105;

/// Sunsoft-4 (68): After Burner's, which shows nametables from CHR ROM.
#[derive(Debug, Clone, Default)]
pub struct Sunsoft4 {
    prg: u8,
    chr: [u8; 4],
    tables: [u8; 2],
    control: u8,
    license: u32,
}

impl Chip for Sunsoft4 {
    fn answers(&self, addr: u16) -> bool {
        addr >= 0x6000
    }

    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        match addr >> 12 {
            0x6 | 0x7 => {
                let was = std::mem::replace(&mut self.license, LICENSE_CYCLES);
                return was == 0;
            }
            n @ 0x8..=0xB => self.chr[n as usize - 8] = v,
            n @ 0xC..=0xD => self.tables[n as usize - 0xC] = v | 0x80,
            0xE => self.control = v,
            _ => self.prg = v,
        }
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        let bank = self.prg as u32 & 7;
        // The baseball game's upper banks are in the extra cartridge.
        let banks = (header.prg_rom / 0x4000) as u32;
        b.prg_16k(0, bank);
        if self.prg & 8 == 0 && banks > 8 {
            if self.license == 0 {
                b.prg[0] = PRG_OFF;
                b.prg[1] = PRG_OFF;
            } else {
                b.prg_16k(0, 8 + bank % (banks - 8));
            }
        }
        b.prg_16k(1, 7);
        for (slot, &bank) in self.chr.iter().enumerate() {
            b.chr_2k(slot, bank as u32);
        }
        b.nametables = arrangement(self.control & 3);
        if self.control & 0x10 != 0 {
            b.nametables = b.nametables.map(|t| self.tables[t as usize & 1] as u32);
        }
        b.ram_read = self.prg & 0x10 != 0;
        b.ram_write = b.ram_read;
    }

    fn clocked(&self) -> bool {
        true
    }

    fn clock(&mut self) -> bool {
        if self.license == 0 {
            return false;
        }
        self.license -= 1;
        self.license == 0
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.u8s([&mut self.prg, &mut self.control])?;
        io.bytes(&mut self.chr)?;
        io.bytes(&mut self.tables)?;
        io.u32(&mut self.license)
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}

/// FME-7 (69), and the 5B with sound that only Gimmick! uses. Its three
/// square waves are here; the noise and envelope that game leaves alone
/// aren't.
#[derive(Debug, Clone, Default)]
pub struct Fme7 {
    command: u8,
    chr: [u8; 8],
    prg: [u8; 3],
    low: u8,
    mirroring: Option<u8>,
    counter: u16,
    counting: bool,
    enabled: bool,
    irq: bool,
    sound_reg: u8,
    sound: [u8; 16],
    timers: [u16; 3],
    steps: [u8; 3],
    half: bool,
}

impl Chip for Fme7 {
    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        match (addr & 0xE000, self.command) {
            (0x8000, _) => {
                self.command = v & 0x0F;
                return false;
            }
            (0xA000, r @ 0..=7) => self.chr[r as usize] = v,
            (0xA000, 8) => self.low = v,
            (0xA000, r @ 9..=11) => self.prg[r as usize - 9] = v & 0x3F,
            (0xA000, 12) => self.mirroring = Some(v & 3),
            (0xA000, 13) => {
                self.enabled = v & 1 != 0;
                self.counting = v & 0x80 != 0;
                self.irq = false;
            }
            (0xA000, 14) => self.counter = self.counter & 0xFF00 | v as u16,
            (0xA000, _) => self.counter = self.counter & 0x00FF | (v as u16) << 8,
            (0xC000, _) => {
                self.sound_reg = v;
                return false;
            }
            _ => {
                if let Some(r) = self.sound.get_mut(self.sound_reg as usize) {
                    *r = v;
                }
                return false;
            }
        }
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        let p = self.prg.map(u32::from);
        b.prg = [p[0], p[1], p[2], last_8k(header)];
        b.chr = self.chr.map(u32::from);
        // 0x6000 shows ROM or RAM, and the RAM can be off.
        let rom = self.low & 0x40 == 0;
        b.ram = self.low as u32 & 0x3F | if rom { PRG_ROM } else { 0 };
        b.ram_read = rom || self.low & 0x80 != 0;
        b.ram_write = !rom && self.low & 0x80 != 0;
        if let Some(m) = self.mirroring {
            b.nametables = arrangement(m);
        }
    }

    fn clocked(&self) -> bool {
        true
    }

    fn clock(&mut self) -> bool {
        if self.counting {
            self.counter = self.counter.wrapping_sub(1);
            self.irq |= self.counter == 0xFFFF && self.enabled;
        }
        self.half = !self.half;
        if self.half {
            for i in 0..3 {
                if self.timers[i] > 1 {
                    self.timers[i] -= 1;
                } else {
                    let r = &self.sound[i * 2..];
                    self.timers[i] = r[0] as u16 | (r[1] as u16 & 0x0F) << 8;
                    self.steps[i] = (self.steps[i] + 1) & 15;
                }
            }
        }
        false
    }

    fn irq(&self) -> bool {
        self.irq
    }

    fn sounds(&self) -> bool {
        true
    }

    fn sound_steady(&self) -> u32 {
        // A voice that's heard changes when its square wave turns over,
        // every eight steps.
        (0..3)
            .filter(|&i| self.sound[7] & 1 << i == 0 && self.sound[8 + i] & 0x0F != 0)
            .map(|i| {
                let r = &self.sound[i * 2..];
                let period = (r[0] as u32 | (r[1] as u32 & 0x0F) << 8).max(1);
                let steps = 8 - (self.steps[i] as u32 & 7);
                let ticks = (self.timers[i] as u32).max(1) + (steps - 1) * period;
                // The timers tick on every other clock.
                ticks * 2 - 1 - !self.half as u32
            })
            .min()
            .unwrap_or(u32::MAX)
    }

    fn sound(&self) -> f32 {
        // Steps of 3 dB.
        const LEVELS: [f32; 16] = [
            0., 1., 1., 2., 3., 5., 7., 11., 15., 22., 31., 44., 63., 89., 125., 177.,
        ];
        (0..3)
            .filter(|&i| self.sound[7] & 1 << i == 0 && self.steps[i] < 8)
            .map(|i| LEVELS[self.sound[8 + i] as usize & 0x0F])
            .sum::<f32>()
            * (0.861 * PULSE / LEVELS[12])
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.u8s([&mut self.command, &mut self.low, &mut self.sound_reg])?;
        io.bytes(&mut self.chr)?;
        io.bytes(&mut self.prg)?;
        sync_option(io, &mut self.mirroring)?;
        io.u16s([&mut self.counter])?;
        io.u16s(self.timers.each_mut())?;
        io.bytes(&mut self.sound)?;
        io.bytes(&mut self.steps)?;
        io.bools([
            &mut self.counting,
            &mut self.enabled,
            &mut self.irq,
            &mut self.half,
        ])
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}
