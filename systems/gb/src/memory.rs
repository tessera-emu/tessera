//! The Game Boy memory map: cartridge, RAM, and the I/O registers that
//! exist so far (joypad, serial, timer, interrupt flags, PPU, OAM DMA, APU,
//! boot ROM overlay).

use tessera_core::{Bus, StateError, StateReader, StateWriter};
use tessera_cpu::sm83::irq;

use crate::apu::Apu;
use crate::cartridge::Cartridge;
use crate::ppu::Ppu;
use crate::timer::Timer;

pub(crate) struct Memory {
    pub cart: Option<Cartridge>,
    pub ppu: Ppu,
    pub apu: Apu,
    pub wram: Box<[u8; 0x2000]>,
    /// Backing store for I/O registers without dedicated logic yet.
    io: [u8; 0x80],
    pub hram: [u8; 0x7F],
    ie: u8,
    iflag: u8,
    timer: Timer,
    /// Which joypad row the game selected (bits 4-5 of 0xFF00).
    joyp_select: u8,
    /// Pressed buttons, active-high: low nibble = Right Left Up Down,
    /// high nibble = A B Select Start.
    pub joypad: u8,
    /// Bytes the game sent over the link cable. Test ROMs print results here.
    pub serial_out: Vec<u8>,
    /// Total T-cycles elapsed; mirrors the scheduler's clock.
    pub cycle: u64,
    /// Boot ROM overlaid on 0x0000-0x00FF until the game writes 0xFF50.
    boot_rom: Option<Box<[u8; 256]>>,
    boot_mapped: bool,
}

impl Memory {
    pub fn new(cart: Option<Cartridge>) -> Self {
        Self {
            cart,
            ppu: Ppu::new(),
            apu: Apu::post_boot(),
            wram: Box::new([0; 0x2000]),
            io: [0; 0x80],
            hram: [0; 0x7F],
            ie: 0,
            iflag: 0xE1,
            timer: Timer::post_boot(),
            joyp_select: 0x30,
            joypad: 0,
            serial_out: Vec::new(),
            cycle: 0,
            boot_rom: None,
            boot_mapped: false,
        }
    }

    /// Power-on state for running a boot ROM: everything off and zeroed, as
    /// the boot ROM expects to find it.
    pub fn with_boot_rom(cart: Option<Cartridge>, boot: Box<[u8; 256]>) -> Self {
        let mut m = Self::new(cart);
        m.apu = Apu::new();
        m.timer = Timer::default();
        m.ppu.write(0xFF40, 0);
        m.ppu.write(0xFF47, 0);
        // Turning the LCD off presents a blank frame; not wanted at power-on.
        m.ppu.take_frame_ready();
        m.iflag = 0xE0;
        m.boot_rom = Some(boot);
        m.boot_mapped = true;
        m
    }

    pub fn request_interrupt(&mut self, mask: u8) {
        self.iflag |= mask;
    }

    /// Advance hardware that runs alongside the CPU.
    pub fn tick(&mut self, cycles: u64) {
        self.cycle += cycles;
        if self.timer.tick(cycles) {
            self.request_interrupt(irq::TIMER);
        }
        let frame_steps = self.timer.take_apu_events();
        self.apu.tick(cycles, frame_steps);
        let irqs = self.ppu.tick(cycles);
        self.request_interrupt(irqs);
        if let Some(cart) = &mut self.cart {
            cart.tick(cycles);
        }
    }

    /// OAM DMA: copy 160 bytes from `page << 8` into OAM. Done instantly;
    /// the real transfer takes 640 cycles and blocks most of the bus, which
    /// games work around by running from HRAM, so instant is safe.
    fn oam_dma(&mut self, page: u8) {
        let base = (page as u64) << 8;
        for i in 0..0xA0 {
            self.ppu.oam[i] = self.peek8(base + i as u64);
        }
    }

    fn read_joyp(&self) -> u8 {
        let mut pressed = 0;
        if self.joyp_select & 0x10 == 0 {
            pressed |= self.joypad & 0x0F; // d-pad row
        }
        if self.joyp_select & 0x20 == 0 {
            pressed |= self.joypad >> 4; // button row
        }
        0xC0 | self.joyp_select | (!pressed & 0x0F)
    }

    pub fn save(&self, w: &mut StateWriter) {
        self.ppu.save(w);
        w.bytes(&self.wram[..]);
        w.bytes(&self.io);
        w.bytes(&self.hram);
        w.u8(self.ie);
        w.u8(self.iflag);
        w.u8(self.joyp_select);
        self.timer.save(w);
        self.apu.save(w);
        w.bool(self.boot_mapped);
        w.u64(self.cycle);
        if let Some(c) = &self.cart {
            c.save(w);
        }
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.ppu.load(r)?;
        r.bytes_into(&mut self.wram[..])?;
        r.bytes_into(&mut self.io)?;
        r.bytes_into(&mut self.hram)?;
        self.ie = r.u8()?;
        self.iflag = r.u8()?;
        self.joyp_select = r.u8()?;
        self.timer.load(r)?;
        self.apu.load(r)?;
        self.boot_mapped = r.bool()? && self.boot_rom.is_some();
        self.cycle = r.u64()?;
        if let Some(c) = &mut self.cart {
            c.load(r)?;
        }
        Ok(())
    }
}

impl Bus for Memory {
    fn read8(&mut self, addr: u64) -> u8 {
        self.peek8(addr)
    }

    fn peek8(&self, addr: u64) -> u8 {
        let a = addr as u16;
        if self.boot_mapped
            && a < 0x100
            && let Some(boot) = &self.boot_rom
        {
            return boot[a as usize];
        }
        match a {
            0x0000..=0x7FFF | 0xA000..=0xBFFF => self.cart.as_ref().map_or(0xFF, |c| c.read(a)),
            0x8000..=0x9FFF => self.ppu.vram[(a - 0x8000) as usize],
            0xC000..=0xDFFF => self.wram[(a - 0xC000) as usize],
            0xE000..=0xFDFF => self.wram[(a - 0xE000) as usize], // echo RAM
            0xFE00..=0xFE9F => self.ppu.oam[(a - 0xFE00) as usize],
            0xFEA0..=0xFEFF => 0xFF,
            0xFF00 => self.read_joyp(),
            0xFF02 => self.io[0x02] | 0x7E,
            0xFF04..=0xFF07 => self.timer.read(a),
            0xFF0F => self.iflag | 0xE0,
            0xFF10..=0xFF3F => self.apu.read(a),
            0xFF40..=0xFF45 | 0xFF47..=0xFF4B => self.ppu.read(a),
            0xFF01..=0xFF7F => self.io[(a - 0xFF00) as usize],
            0xFF80..=0xFFFE => self.hram[(a - 0xFF80) as usize],
            0xFFFF => self.ie,
        }
    }

    fn write8(&mut self, addr: u64, value: u8) {
        let a = addr as u16;
        match a {
            0x0000..=0x7FFF | 0xA000..=0xBFFF => {
                if let Some(c) = self.cart.as_mut() {
                    c.write(a, value)
                }
            }
            0x8000..=0x9FFF => self.ppu.vram[(a - 0x8000) as usize] = value,
            0xC000..=0xDFFF => self.wram[(a - 0xC000) as usize] = value,
            0xE000..=0xFDFF => self.wram[(a - 0xE000) as usize] = value,
            0xFE00..=0xFE9F => self.ppu.oam[(a - 0xFE00) as usize] = value,
            0xFEA0..=0xFEFF => {}
            0xFF00 => self.joyp_select = value & 0x30,
            0xFF02 => {
                // Transfer requested with the internal clock. With no link
                // partner the transfer "completes" instantly; the byte is
                // captured and the received byte reads 0xFF.
                if value & 0x81 == 0x81 {
                    self.serial_out.push(self.io[0x01]);
                    self.io[0x01] = 0xFF;
                    self.io[0x02] = value & 0x7F;
                    self.request_interrupt(irq::SERIAL);
                } else {
                    self.io[0x02] = value;
                }
            }
            0xFF04..=0xFF07 => {
                if self.timer.write(a, value) {
                    self.request_interrupt(irq::TIMER);
                }
            }
            0xFF0F => self.iflag = value & 0x1F,
            0xFF10..=0xFF3F => self.apu.write(a, value),
            0xFF50 => {
                if value != 0 {
                    self.boot_mapped = false;
                }
            }
            0xFF40..=0xFF45 | 0xFF47..=0xFF4B => {
                let irqs = self.ppu.write(a, value);
                self.request_interrupt(irqs);
            }
            0xFF46 => {
                self.io[0x46] = value;
                self.oam_dma(value);
            }
            0xFF01..=0xFF7F => self.io[(a - 0xFF00) as usize] = value,
            0xFF80..=0xFFFE => self.hram[(a - 0xFF80) as usize] = value,
            0xFFFF => self.ie = value,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joypad_rows_are_active_low() {
        let mut m = Memory::new(None);
        m.joypad = 0b0001_0001; // Right + A
        m.write8(0xFF00, 0x20); // select d-pad row (bit 4 low)
        assert_eq!(m.read8(0xFF00) & 0x0F, 0b1110);
        m.write8(0xFF00, 0x10); // select button row (bit 5 low)
        assert_eq!(m.read8(0xFF00) & 0x0F, 0b1110);
        m.write8(0xFF00, 0x30); // neither row
        assert_eq!(m.read8(0xFF00) & 0x0F, 0x0F);
    }

    #[test]
    fn serial_transfer_captures_byte_and_raises_irq() {
        let mut m = Memory::new(None);
        m.write8(0xFF0F, 0);
        m.write8(0xFF01, b'P');
        m.write8(0xFF02, 0x81);
        assert_eq!(m.serial_out, b"P");
        assert_eq!(m.read8(0xFF02) & 0x80, 0);
        assert_eq!(m.read8(0xFF0F) & irq::SERIAL, irq::SERIAL);
    }

    #[test]
    fn ly_follows_the_clock() {
        let mut m = Memory::new(None);
        m.tick(crate::CYCLES_PER_LINE * 144);
        assert_eq!(m.read8(0xFF44), 144);
        m.tick(crate::CYCLES_PER_LINE * 10);
        assert_eq!(m.read8(0xFF44), 0);
    }

    #[test]
    fn oam_dma_copies_160_bytes() {
        let mut m = Memory::new(None);
        for i in 0..0xA0 {
            m.write8(0xC100 + i, i as u8);
        }
        m.write8(0xFF46, 0xC1);
        assert_eq!(m.read8(0xFE00), 0);
        assert_eq!(m.read8(0xFE9F), 0x9F);
    }
}
