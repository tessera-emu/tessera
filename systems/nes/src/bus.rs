//! The CPU's view of the console. Every access is one CPU cycle, and moves
//! the PPU three dots and the APU one cycle first, so the chips stay in
//! step without a scheduler.

use tessera_core::{Bus, StateError, StateReader, StateWriter};

use crate::apu::Apu;
use crate::cartridge::Cartridge;
use crate::ppu::Ppu;

pub struct NesBus {
    pub ram: [u8; 0x800],
    pub ppu: Ppu,
    pub apu: Apu,
    pub cart: Cartridge,
    /// Player 1's buttons, in the order the shift register sends them:
    /// A, B, Select, Start, Up, Down, Left, Right from bit 0.
    pub pad: u8,
    shift: u8,
    strobe: bool,
    /// The last value on the data bus; unmapped reads return it.
    open_bus: u8,
    /// CPU cycles since power-on.
    pub cycles: u64,
}

impl NesBus {
    pub fn new(cart: Cartridge) -> Self {
        Self {
            ram: [0; 0x800],
            ppu: Ppu::new(),
            apu: Apu::new(),
            cart,
            pad: 0,
            shift: 0,
            strobe: false,
            open_bus: 0,
            cycles: 0,
        }
    }

    /// One CPU cycle of the rest of the console.
    fn tick(&mut self) {
        self.cycles += 1;
        for _ in 0..3 {
            self.ppu.tick(&self.cart);
        }
        if let Some(addr) = self.apu.tick() {
            let byte = self.cart.cpu_read(addr).unwrap_or(self.open_bus);
            self.apu.dmc_fill(byte);
        }
    }

    pub fn irq(&self) -> bool {
        self.apu.irq()
    }

    /// OAM DMA: the CPU halts while 256 bytes are copied, a read and a
    /// write a cycle each, after one or two cycles of alignment.
    fn oam_dma(&mut self, page: u8) {
        self.tick();
        if self.cycles % 2 == 1 {
            self.tick();
        }
        for i in 0..256u16 {
            let v = self.read8(((page as u16) << 8 | i) as u64);
            self.tick();
            self.ppu.write_oam(v);
        }
    }

    fn read_pad(&mut self) -> u8 {
        if self.strobe {
            return (self.pad & 1) | (self.open_bus & 0xE0);
        }
        let bit = self.shift & 1;
        // After eight reads an official controller returns 1s.
        self.shift = (self.shift >> 1) | 0x80;
        bit | (self.open_bus & 0xE0)
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.bytes(&self.ram);
        w.u8(self.shift);
        w.bool(self.strobe);
        w.u8(self.open_bus);
        w.u64(self.cycles);
        self.ppu.save(w);
        self.apu.save(w);
        self.cart.save(w);
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes_into(&mut self.ram)?;
        self.shift = r.u8()?;
        self.strobe = r.bool()?;
        self.open_bus = r.u8()?;
        self.cycles = r.u64()?;
        self.ppu.load(r)?;
        self.apu.load(r)?;
        self.cart.load(r)
    }
}

impl Bus for NesBus {
    fn read8(&mut self, addr: u64) -> u8 {
        self.tick();
        let addr = addr as u16;
        let v = match addr {
            0x0000..=0x1FFF => self.ram[addr as usize & 0x7FF],
            0x2000..=0x3FFF => self.ppu.read_register(&self.cart, addr),
            0x4015 => self.apu.read_status() | (self.open_bus & 0x20),
            0x4016 => self.read_pad(),
            // No second controller: no data bits.
            0x4017 => self.open_bus & 0xE0,
            0x4000..=0x401F => self.open_bus,
            _ => self.cart.cpu_read(addr).unwrap_or(self.open_bus),
        };
        // 0x4015 doesn't drive the data bus.
        if addr != 0x4015 {
            self.open_bus = v;
        }
        v
    }

    fn write8(&mut self, addr: u64, v: u8) {
        self.tick();
        let addr = addr as u16;
        self.open_bus = v;
        match addr {
            0x0000..=0x1FFF => self.ram[addr as usize & 0x7FF] = v,
            0x2000..=0x3FFF => self.ppu.write_register(&mut self.cart, addr, v),
            0x4014 => self.oam_dma(v),
            0x4016 => {
                // The buttons are latched while the strobe is high and as it falls.
                let was = self.strobe;
                self.strobe = v & 1 != 0;
                if was || self.strobe {
                    self.shift = self.pad;
                }
            }
            0x4000..=0x4013 | 0x4015 | 0x4017 => self.apu.write(addr, v),
            0x4018..=0x401F => {}
            _ => {
                let cycle = self.cycles;
                self.cart.cpu_write(addr, v, cycle);
            }
        }
    }

    fn peek8(&self, addr: u64) -> u8 {
        let addr = addr as u16;
        match addr {
            0x0000..=0x1FFF => self.ram[addr as usize & 0x7FF],
            0x4015 => self.apu.peek_status(),
            0x2000..=0x401F => self.open_bus,
            _ => self.cart.cpu_read(addr).unwrap_or(self.open_bus),
        }
    }
}
