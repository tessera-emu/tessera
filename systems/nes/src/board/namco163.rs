//! Namco's 163 (19), with its wavetable sound, and the 175 and 340 (210)
//! that came without. Behavior checked against Mesen's (GPL-3.0,
//! github.com/SourMesen/Mesen2).

use tessera_core::StateError;

use super::chip::{Chip, Io, PULSE, RamAt};
use super::{Banks, VRAM, last_8k};
use crate::cartridge::{Header, Mirroring};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    N163,
    N175,
    N340,
}

#[derive(Debug, Clone)]
pub struct Namco163 {
    kind: Kind,
    prg: [u8; 3],
    chr: [u8; 12],
    /// Keep the pattern tables' two halves from showing nametable RAM.
    rom_only: [bool; 2],
    mirroring: u8,
    protect: u8,
    /// Bit 15 runs it; it stops at 0x7FFF with an interrupt.
    counter: u16,
    irq: bool,
    /// Waves, and the voices' registers in the upper half. With a battery
    /// some games save here.
    ram: [u8; 128],
    at: u8,
    advance: bool,
    silent: bool,
    wait: u8,
    voice: u8,
    out: [i32; 8],
    /// How loud a step of the output is; boards differ.
    gain: f32,
}

impl Namco163 {
    pub fn new(header: &Header) -> Self {
        let kind = match (header.mapper, header.submapper) {
            (19, _) => Kind::N163,
            (_, 1) => Kind::N175,
            (_, 2) => Kind::N340,
            // Not said: the 175 is the one with RAM.
            _ if header.battery => Kind::N175,
            _ => Kind::N340,
        };
        Self {
            kind,
            prg: [0, 1, 2],
            chr: std::array::from_fn(|i| if i < 8 { i as u8 } else { 0xE0 | i as u8 & 1 }),
            rom_only: [false; 2],
            mirroring: 0,
            protect: 0,
            counter: 0,
            irq: false,
            ram: [0; 128],
            at: 0,
            advance: false,
            silent: false,
            wait: 0,
            voice: 7,
            out: [0; 8],
            // NES 2.0's submappers: 12, 17 and 19 dB over a pulse channel,
            // for one voice from 0 to 15 at volume 15. The games measured
            // are around 18.
            gain: PULSE / 225.0
                * match header.submapper {
                    2 => 0.0,
                    3 => 3.98,
                    4 => 7.08,
                    5 => 8.91,
                    _ => 7.94,
                },
        }
    }

    fn voices(&self) -> u8 {
        (self.ram[0x7F] >> 4 & 7) + 1
    }

    fn data(&mut self, write: Option<u8>) -> u8 {
        let at = self.at as usize & 0x7F;
        if let Some(v) = write {
            self.ram[at] = v;
        }
        if self.advance {
            self.at = (self.at + 1) & 0x7F;
        }
        self.ram[at]
    }

    /// The chip works out one voice at a time, 15 cycles each.
    fn step_voice(&mut self) {
        let voice = self.voice as usize & 7;
        let r = &mut self.ram[0x40 + voice * 8..][..8];
        let freq = u32::from_le_bytes([r[0], r[2], r[4] & 3, 0]);
        let length = (256 - (r[4] as u32 & 0xFC)) << 16;
        let phase = (u32::from_le_bytes([r[1], r[3], r[5], 0]) + freq) % length;
        [r[1], r[3], r[5], _] = phase.to_le_bytes();
        let (start, volume) = (r[6], r[7] as i32 & 0x0F);
        let sample = ((phase >> 16) as u8).wrapping_add(start);
        let pair = self.ram[sample as usize / 2];
        let level = if sample & 1 != 0 {
            pair >> 4
        } else {
            pair & 0x0F
        };
        self.out[voice] = (level as i32 - 8) * volume;
        self.voice = if voice as u8 <= 8 - self.voices() {
            7
        } else {
            voice as u8 - 1
        };
    }
}

impl Chip for Namco163 {
    fn answers(&self, addr: u16) -> bool {
        addr >= 0x8000 || self.kind == Kind::N163 && (0x4800..0x6000).contains(&addr)
    }

    fn reads(&self) -> bool {
        self.kind == Kind::N163
    }

    fn read(&mut self, addr: u16, _: u8) -> Option<u8> {
        match addr & 0xF800 {
            0x4800 => Some(self.data(None)),
            0x5000 => Some(self.counter as u8),
            0x5800 => Some((self.counter >> 8) as u8),
            _ => None,
        }
    }

    fn write(&mut self, _: &Header, addr: u16, v: u8) -> bool {
        let n163 = self.kind == Kind::N163;
        match addr & 0xF800 {
            0x4800 => {
                self.data(Some(v));
                return false;
            }
            0x5000 => {
                self.counter = self.counter & 0xFF00 | v as u16;
                self.irq = false;
                return false;
            }
            0x5800 => {
                self.counter = self.counter & 0x00FF | (v as u16) << 8;
                self.irq = false;
                return false;
            }
            0xC000 if self.kind == Kind::N175 => self.protect = v,
            a @ 0x8000..=0xD800 => self.chr[(a as usize - 0x8000) >> 11] = v,
            0xE000 => {
                self.prg[0] = v & 0x3F;
                self.mirroring = v >> 6;
                self.silent = v & 0x40 != 0;
            }
            0xE800 => {
                self.prg[1] = v & 0x3F;
                self.rom_only = [v & 0x40 != 0, v & 0x80 != 0];
            }
            0xF000 => self.prg[2] = v & 0x3F,
            _ if n163 => {
                self.protect = v;
                self.at = v & 0x7F;
                self.advance = v & 0x80 != 0;
                return false;
            }
            _ => {}
        }
        true
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        let p = self.prg.map(u32::from);
        b.prg = [p[0], p[1], p[2], last_8k(header)];
        let n163 = self.kind == Kind::N163;
        let bank = |v: u8, vram: bool| {
            if vram && v >= 0xE0 {
                VRAM | v as u32 & 1
            } else {
                v as u32
            }
        };
        b.chr = std::array::from_fn(|i| bank(self.chr[i], n163 && !self.rom_only[i / 4]));
        match self.kind {
            Kind::N163 => b.nametables = std::array::from_fn(|i| bank(self.chr[8 + i], true)),
            Kind::N175 => {}
            Kind::N340 => {
                b.nametables = match self.mirroring {
                    0 => Mirroring::SingleLower,
                    1 => Mirroring::Vertical,
                    2 => Mirroring::Horizontal,
                    _ => Mirroring::SingleUpper,
                }
                .pages();
            }
        }
        if self.kind == Kind::N175 {
            b.ram_write = self.protect & 1 != 0;
        }
    }

    /// Each two kilobytes of RAM can be written with its bit clear and 0x40
    /// set.
    fn ram(&self, addr: u16) -> Option<RamAt> {
        (self.kind == Kind::N163).then(|| RamAt {
            at: addr as usize & 0x1FFF,
            read: true,
            write: self.protect & 0xF0 == 0x40 && self.protect & 1 << (addr >> 11 & 3) == 0,
        })
    }

    fn clocked(&self) -> bool {
        self.kind == Kind::N163
    }

    fn clock(&mut self) -> bool {
        if self.counter & 0x8000 != 0 && self.counter != 0xFFFF {
            self.counter += 1;
            self.irq |= self.counter == 0xFFFF;
        }
        if !self.silent {
            self.wait += 1;
            if self.wait >= 15 {
                self.wait = 0;
                self.step_voice();
            }
        }
        false
    }

    fn irq(&self) -> bool {
        self.irq
    }

    fn sounds(&self) -> bool {
        self.kind == Kind::N163 && self.gain > 0.0
    }

    fn sound_steady(&self) -> u32 {
        if self.silent {
            u32::MAX
        } else {
            14u32.saturating_sub(self.wait as u32)
        }
    }

    /// The chip sends its voices out in turn, too fast to hear one by one.
    fn sound(&self) -> f32 {
        let voices = self.voices() as usize;
        let sum: i32 = self.out[8 - voices..].iter().sum();
        sum as f32 / voices as f32 * self.gain
    }

    fn kept(&self) -> &[u8] {
        if self.kind == Kind::N163 {
            &self.ram
        } else {
            &[]
        }
    }

    fn kept_mut(&mut self) -> &mut [u8] {
        if self.kind == Kind::N163 {
            &mut self.ram
        } else {
            &mut []
        }
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.bytes(&mut self.prg)?;
        io.bytes(&mut self.chr)?;
        let [low, high] = &mut self.rom_only;
        io.bools([
            low,
            high,
            &mut self.irq,
            &mut self.advance,
            &mut self.silent,
        ])?;
        io.u8s([
            &mut self.mirroring,
            &mut self.protect,
            &mut self.at,
            &mut self.wait,
            &mut self.voice,
        ])?;
        io.u16s([&mut self.counter])?;
        io.bytes(&mut self.ram)?;
        for v in &mut self.out {
            io.i32(v)?;
            *v = (*v).clamp(-120, 105);
        }
        Ok(())
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}
