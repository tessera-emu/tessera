//! Homebrew's boards that save in their own ROM, a flash chip: UNROM 512
//! (30) and GTROM (111). Behavior from Mesen's (GPL-3.0,
//! github.com/SourMesen/Mesen2) and nesdev's pages.

use std::sync::Arc;

use tessera_core::StateError;

use super::chip::{Chip, Io};
use super::{Banks, arrangement, last_16k};
use crate::cartridge::{Header, Mirroring};

const SECTOR: usize = 0x1000;

/// An SST39SF040, which takes a few writes in a row as a command.
#[derive(Debug, Clone, Default)]
struct Flash {
    /// As it was sold. States hold only the sectors that differ.
    original: Arc<[u8]>,
    data: Vec<u8>,
    /// How much of a command has come, and which: 0xA0 to write a byte,
    /// 0x80 to erase.
    step: u8,
    command: u8,
    /// It answers with who made it.
    identify: bool,
}

impl Flash {
    fn read(&self, at: usize) -> Option<u8> {
        if self.data.is_empty() {
            return None;
        }
        Some(match at & 0x1FF {
            0 if self.identify => 0xBF,
            1 if self.identify => 0xB7,
            _ if self.identify => 0xFF,
            _ => self.data[at % self.data.len()],
        })
    }

    fn write(&mut self, at: usize, v: u8) {
        let step = std::mem::take(&mut self.step);
        let unlocks = match step {
            0 | 3 => (at & 0x7FFF, v) == (0x5555, 0xAA),
            _ => (at & 0x7FFF, v) == (0x2AAA, 0x55),
        };
        match (step, self.command) {
            (3, 0xA0) => {
                if let Some(b) = self.data.get_mut(at) {
                    *b &= v;
                }
            }
            (0 | 1 | 3 | 4, _) if unlocks => self.step = step + 1,
            (0, _) if v == 0xF0 => self.identify = false,
            (2, _) if at & 0x7FFF == 0x5555 => match v {
                0x80 | 0xA0 => (self.step, self.command) = (3, v),
                0x90 => self.identify = true,
                0xF0 => self.identify = false,
                _ => {}
            },
            (5, _) if at & 0x7FFF == 0x5555 && v == 0x10 => self.data.fill(0xFF),
            (5, _) if v == 0x30 => {
                if let Some(s) = self.data.chunks_mut(SECTOR).nth(at / SECTOR) {
                    s.fill(0xFF);
                }
            }
            _ => {}
        }
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.u8s([&mut self.step, &mut self.command])?;
        io.bools([&mut self.identify])?;
        let Self { original, data, .. } = self;
        for (now, then) in data.chunks_mut(SECTOR).zip(original.chunks(SECTOR)) {
            let mut differs = now != then;
            io.bools([&mut differs])?;
            if differs {
                io.bytes(now)?;
            } else {
                now.copy_from_slice(then);
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct FlashBoard {
    gtrom: bool,
    /// The game can write the flash.
    writable: bool,
    conflicts: bool,
    /// The register's top bit picks the nametables: between the two single
    /// ones, or on submapper 3 between the two arrangements.
    switches: bool,
    reg: u8,
    flash: Flash,
}

impl FlashBoard {
    pub fn new(header: &Header) -> Self {
        let gtrom = header.mapper == 111;
        Self {
            gtrom,
            writable: gtrom || header.battery,
            conflicts: !gtrom
                && (header.submapper == 2 || header.submapper == 0 && !header.battery),
            switches: header.submapper == 3 || header.mirroring == Mirroring::SingleLower,
            // Submapper 3 starts with its nametables vertical.
            reg: if header.submapper == 3 { 0x80 } else { 0 },
            flash: Flash::default(),
        }
    }

    fn place(&self, addr: u16) -> usize {
        let at = addr as usize;
        if self.gtrom {
            (self.reg as usize & 0x0F) << 15 | at & 0x7FFF
        } else {
            (self.reg as usize & 0x1F) << 14 | at & 0x3FFF
        }
    }
}

impl Chip for FlashBoard {
    fn answers(&self, addr: u16) -> bool {
        addr >= 0x8000 || self.gtrom && matches!(addr >> 12, 5 | 7)
    }

    fn write(&mut self, header: &Header, addr: u16, v: u8) -> bool {
        let register = match self.gtrom {
            true => addr < 0x8000,
            // Submapper 4 has a light at 0x8000, which isn't shown.
            false if addr < 0xC000 => !self.writable && header.submapper != 4,
            false => true,
        };
        if register {
            self.reg = v;
        } else if self.writable {
            self.flash.write(self.place(addr), v);
        }
        register
    }

    fn saves(&self, addr: u16) -> bool {
        self.writable && addr >= 0x8000 && (self.gtrom || addr < 0xC000)
    }

    fn bus_conflicts(&self) -> bool {
        self.conflicts
    }

    fn map(&self, header: &Header, b: &mut Banks) {
        let v = self.reg as u32;
        if self.gtrom {
            b.prg_32k(v & 0x0F);
            b.chr_8k(v >> 4 & 1);
            // They're in the same RAM as the tiles.
            // ponytail: so are four more, where other boards mirror these.
            let first = if v & 0x20 != 0 { 24 } else { 16 };
            b.nametables = std::array::from_fn(|i| first + i as u32);
            return;
        }
        b.prg_16k(0, v & 0x1F);
        b.prg_16k(1, last_16k(header));
        b.chr_8k(v >> 5 & 3);
        let high = self.reg >> 7;
        if header.submapper == 3 {
            b.nametables = arrangement(1 - high);
        } else if self.switches {
            b.nametables = arrangement(2 + high);
        } else if header.mirroring == Mirroring::FourScreen && header.chr_ram >= 0x8000 {
            b.nametables = std::array::from_fn(|i| 24 + i as u32);
        }
    }

    fn reads(&self) -> bool {
        self.writable
    }

    fn read(&mut self, addr: u16, open_bus: u8) -> Option<u8> {
        match addr {
            0xC000.. if !self.gtrom => {
                let last = self.flash.data.len().saturating_sub(0x4000);
                self.flash.read(last + (addr as usize & 0x3FFF))
            }
            0x8000.. => self.flash.read(self.place(addr)),
            // Reading the register writes what's on the bus to it.
            _ if self.gtrom && matches!(addr >> 12, 5 | 7) => {
                self.reg = open_bus;
                None
            }
            _ => None,
        }
    }

    fn after_read(&mut self, addr: u16, _: &mut u8) -> bool {
        addr < 0x8000
    }

    fn insert(&mut self, prg: &[u8]) {
        if self.writable {
            self.flash.original = prg.into();
            self.flash.data = prg.to_vec();
        }
    }

    fn kept(&self) -> &[u8] {
        &self.flash.data
    }

    fn kept_mut(&mut self) -> &mut [u8] {
        &mut self.flash.data
    }

    fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.u8s([&mut self.reg])?;
        self.flash.sync(io)
    }

    fn boxed(&self) -> Box<dyn Chip> {
        Box::new(self.clone())
    }
}
