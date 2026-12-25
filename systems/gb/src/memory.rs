//! The Game Boy memory map: cartridge, RAM, and the I/O registers that
//! exist so far (joypad, serial, timer, interrupt flags, PPU, OAM DMA, APU,
//! boot ROM overlay), and in CGB mode the Color's: WRAM and VRAM banks,
//! the speed switch, palettes and HDMA.

use tessera_core::{Bus, StateError, StateReader, StateWriter};
use tessera_cpu::sm83::irq;

use crate::apu::Apu;
use crate::cartridge::Cartridge;
use crate::ppu::Ppu;
use crate::sgb::Sgb;
use crate::timer::Timer;
use crate::{SCREEN_H, SCREEN_W};

/// CPU clocks an HDMA or GDMA transfer takes besides its blocks: an M-cycle,
/// at either speed. The Color's boot ROM hands off when it should with it.
const HDMA_SETUP: u64 = 4;

// What touched OAM (0xFE00-0xFEFF) in an M-cycle, for the OAM corruption
// bug: a read, or a write or an address from the CPU's increment/decrement
// unit (which act alike). A read in the same M-cycle wins.
const OAM_BUG_READ: u8 = 1;
const OAM_BUG_WRITE: u8 = 2;

pub(crate) struct Memory {
    pub cart: Option<Cartridge>,
    pub ppu: Ppu,
    pub apu: Apu,
    /// 8 banks of 4 KiB: bank 0 at 0xC000, the bank SVBK picks (1-7) at
    /// 0xD000. The DMG only has the first two.
    pub wram: Box<[u8; 0x8000]>,
    wram_bank: u8,
    /// CGB mode, and its double speed (CPU and timer run twice as fast as
    /// the PPU and APU).
    pub cgb: bool,
    /// Game Boy Color hardware: in CGB mode, or running an original game in
    /// its DMG compatibility mode (`cgb` off). The OAM bug, the APU's quirks
    /// and the locked Color registers go by the hardware.
    pub color_hw: bool,
    pub double_speed: bool,
    /// KEY1 bit 0: the next STOP switches speed.
    speed_armed: bool,
    /// A CPU cycle left over from halving in double speed.
    half_cycle: u64,
    /// APU cycles not run yet (see `flush_apu`).
    apu_pending: u64,
    oam_dma: OamDma,
    /// HDMA: source, destination (in VRAM), blocks left minus one, and
    /// whether an HBlank transfer is running.
    hdma_src: u16,
    hdma_dst: u16,
    hdma_left: u8,
    hdma_active: bool,
    /// CPU clocks the CPU must sit out for HDMA and GDMA copies (see
    /// `take_cpu_stall`).
    cpu_stall: u64,
    /// What touched OAM in the current M-cycle (`OAM_BUG_*`), for the DMG's
    /// OAM corruption bug; applied when the M-cycle ends.
    oam_bug: u8,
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
    /// On a Super Game Boy, its Super Nintendo side.
    pub sgb: Option<Box<Sgb>>,
    /// Bytes the game sent over the link cable. Test ROMs print results here.
    pub serial_out: Vec<u8>,
    /// Bits left in a serial transfer on the internal clock (0: none).
    serial_bits: u8,
    /// A cable joins it to another Game Boy ([`crate::Linked`], which
    /// carries the bits): clock edges wait in `link_edges` for it.
    pub linked: bool,
    pub link_edges: u32,
    /// Total T-cycles elapsed; mirrors the scheduler's clock.
    pub cycle: u64,
    /// Boot ROM overlaid on the cartridge until the game writes 0xFF50: the
    /// DMG's 256 bytes at 0x0000-0x00FF, or the Color's 2,304 at
    /// 0x0000-0x00FF and 0x0200-0x08FF (the header shows through between).
    boot_rom: Option<Box<[u8]>>,
    boot_mapped: bool,
}

/// Work RAM as it is when the power comes on: not cleared, so never all
/// zeros (BullyGB checks). What's there differs from one console to the
/// next and a little from one start to the next; here it's the same
/// made-up bytes every time, so two machines started alike stay alike.
fn power_on_ram() -> Box<[u8; 0x8000]> {
    let mut ram = Box::new([0; 0x8000]);
    // xorshift32, from a fixed seed.
    let mut x = 0x7E55_E2A1u32;
    for b in ram.iter_mut() {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        *b = (x >> 24) as u8;
    }
    ram
}

impl Memory {
    pub fn new(cart: Option<Cartridge>) -> Self {
        Self {
            cart,
            ppu: Ppu::new(),
            apu: Apu::post_boot(),
            wram: power_on_ram(),
            wram_bank: 1,
            cgb: false,
            color_hw: false,
            double_speed: false,
            speed_armed: false,
            half_cycle: 0,
            apu_pending: 0,
            oam_dma: OamDma::default(),
            hdma_src: 0,
            hdma_dst: 0,
            hdma_left: 0x7F,
            hdma_active: false,
            cpu_stall: 0,
            oam_bug: 0,
            io: [0; 0x80],
            hram: [0; 0x7F],
            ie: 0,
            iflag: 0xE1,
            timer: Timer::post_boot(),
            // Both rows selected, as the boot ROM leaves P1 (it reads 0xCF).
            joyp_select: 0x00,
            joypad: 0,
            sgb: None,
            serial_out: Vec::new(),
            serial_bits: 0,
            linked: false,
            link_edges: 0,
            cycle: 0,
            boot_rom: None,
            boot_mapped: false,
        }
    }

    /// The Nintendo logo and the ® as the boot ROM leaves them in VRAM:
    /// tiles 1-24 from the cartridge header's logo, each bit doubled across
    /// and down, tile 0x19 the ®, and on a DMG the map rows that showed them
    /// (a Color's boot ROM clears its map). Some games and Mealybug Tearoom's
    /// tests draw them.
    pub fn boot_logo(&mut self) {
        const REGISTERED: [u8; 8] = [0x3C, 0x42, 0xB9, 0xA5, 0xB9, 0xA5, 0x42, 0x3C];
        let Some(cart) = &self.cart else { return };
        let vram = &mut self.ppu.vram;
        let double = |n: u8| (0..4).fold(0u8, |a, i| a | ((n >> i & 1) * 3) << (2 * i));
        for i in 0..48 {
            let byte = cart.read(0x104 + i as u16);
            for (j, n) in [byte >> 4, byte & 0xF].into_iter().enumerate() {
                let at = 0x10 + i * 8 + j * 4;
                vram[at] = double(n);
                vram[at + 2] = double(n);
            }
        }
        for (i, b) in REGISTERED.into_iter().enumerate() {
            vram[0x190 + i * 2] = b;
        }
        if self.color_hw {
            return;
        }
        for i in 0..12 {
            vram[0x1904 + i] = 1 + i as u8;
            vram[0x1924 + i] = 13 + i as u8;
        }
        vram[0x1910] = 0x19;
    }

    /// Power-on state for running a boot ROM, on a Color (`color`) or a DMG:
    /// everything off and zeroed, as the boot ROM expects to find it.
    pub fn with_boot_rom(cart: Option<Cartridge>, boot: Box<[u8]>, color: bool) -> Self {
        let mut m = Self::new(cart);
        m.set_cgb(color);
        m.apu = Apu::new();
        m.apu.cgb = color;
        m.timer = Timer::power_on();
        m.ppu.write(0xFF40, 0);
        m.ppu.write(0xFF47, 0);
        // Turning the LCD off presents a blank frame; not wanted at power-on.
        m.ppu.take_frame_ready();
        m.iflag = 0xE0;
        m.boot_rom = Some(boot);
        m.boot_mapped = true;
        m
    }

    /// Whether the boot ROM is still mapped (the game hasn't started).
    pub fn boot_mapped(&self) -> bool {
        self.boot_mapped
    }

    pub fn request_interrupt(&mut self, mask: u8) {
        self.iflag |= mask;
    }

    /// Put the system in CGB mode (a Color game, on a Color), or not (an
    /// original game on an original Game Boy).
    pub fn set_cgb(&mut self, on: bool) {
        self.cgb = on;
        self.ppu.cgb = on;
        self.color_hw = on;
        self.apu.cgb = on;
        self.ppu.color_hw = on;
    }

    /// A Color running an original game: its DMG compatibility mode, as the
    /// Color's boot ROM leaves it (KEY0 bit 2). The Color's banks stay at
    /// their first, its palette RAM is locked and colors the four shades.
    pub fn set_dmg_compat(&mut self) {
        // It leaves neither button row selected: P1 reads 0xFF.
        self.joyp_select = 0x30;
        self.set_cgb(false);
        self.color_hw = true;
        self.apu.cgb = true;
        self.ppu.color_hw = true;
        self.wram_bank = 1;
        self.ppu.vram_bank = 0;
        self.ppu.set_boot_colors(Some(self.ppu.boot_palettes()));
    }

    /// Set the timer's internal counter (DIV is its high byte).
    pub fn set_div_counter(&mut self, counter: u16) {
        self.timer.set_counter(counter);
    }

    /// Whether this is a Color in DMG compatibility mode.
    pub fn dmg_compat(&self) -> bool {
        self.color_hw && !self.cgb
    }

    /// 0xFF4C-0xFF7F outside CGB mode. An original Game Boy has nothing
    /// there. A Color in DMG compatibility mode locks most of its registers
    /// (Mooneye's `boot_hwio-C` and `unused_hwio-C`): VBK reads 0xFE, the
    /// palette index registers read back, and 0xFF72-0xFF77 work as in CGB
    /// mode except 0xFF74.
    fn read_compat(&self, a: u16) -> u8 {
        if !self.color_hw {
            return 0xFF;
        }
        match a {
            0xFF4F => 0xFE,
            0xFF68 | 0xFF6A => self.ppu.compat_palette_index(a),
            0xFF72 | 0xFF73 => self.io[(a - 0xFF00) as usize],
            0xFF75 => 0x8F | self.io[0x75] & 0x70,
            0xFF76 => self.apu.pcm12(),
            0xFF77 => self.apu.pcm34(),
            _ => 0xFF,
        }
    }

    fn write_compat(&mut self, a: u16, value: u8) {
        if self.color_hw && matches!(a, 0xFF72 | 0xFF73 | 0xFF75) {
            self.io[(a - 0xFF00) as usize] = value;
        }
    }

    /// The CPU ran STOP: on a Color with KEY1 armed, switch speed.
    pub fn stop(&mut self) {
        if self.cgb && self.speed_armed {
            self.speed_armed = false;
            self.double_speed = !self.double_speed;
            self.timer.double_speed = self.double_speed;
        }
    }

    /// Advance hardware that runs alongside the CPU by `cycles` CPU clocks.
    pub fn tick(&mut self, cycles: u64) {
        // The M-cycle that just ran touched OAM: on a DMG in mode 2, that
        // corrupts the row the PPU is reading. A Color doesn't have the bug.
        if self.oam_bug != 0 {
            let touched = std::mem::take(&mut self.oam_bug);
            if !self.color_hw {
                self.ppu.oam_bug(touched & OAM_BUG_READ != 0);
            }
        }
        // OAM DMA runs at CPU speed, a byte per M-cycle.
        if self.oam_dma.busy() {
            for _ in 0..cycles / 4 {
                self.oam_dma_cycle();
            }
        }
        if self.timer.tick(cycles) {
            self.request_interrupt(irq::TIMER);
        }
        self.serial_clock();
        // Everything else runs on real time, which double speed halves.
        let real = if self.double_speed {
            let t = cycles + self.half_cycle;
            self.half_cycle = t & 1;
            t / 2
        } else {
            cycles
        };
        self.cycle += real;
        // The APU runs in batches: its output only has to be exact where
        // the CPU can see it (flush_apu), and at frame-sequencer steps.
        let frame_steps = self.timer.take_apu_events();
        if frame_steps > 0 {
            self.flush_apu();
            self.apu.tick(real, frame_steps);
        } else {
            self.apu_pending += real;
            if self.apu_pending >= 128 {
                self.flush_apu();
            }
        }
        let irqs = self.ppu.tick(real);
        self.request_interrupt(irqs);
        if self.ppu.take_hblank() && self.hdma_active {
            self.cpu_stall += HDMA_SETUP;
            self.hdma_block();
        }
        if let Some(cart) = &mut self.cart {
            cart.tick(real);
        }
    }

    /// Run the APU cycles held back by `tick`. Called before the CPU
    /// touches a sound register and at the end of each frame.
    pub fn flush_apu(&mut self) {
        let cycles = std::mem::take(&mut self.apu_pending);
        if cycles > 0 {
            self.apu.tick(cycles, 0);
        }
    }

    /// Shift a running serial transfer by the clock edges since the last
    /// call: 8192 Hz, or 262144 Hz with the Color's fast clock (SC bit 1).
    /// Both come from the counter DIV is part of, so they line up with it
    /// (Mooneye's `boot_sclk_align`).
    fn serial_clock(&mut self) {
        let (slow, fast) = self.timer.take_serial_edges();
        // One waiting for another's clock doesn't run on its own.
        if self.serial_bits == 0 || self.io[0x02] & 0x01 == 0 {
            return;
        }
        let edges = if self.cgb && self.io[0x02] & 0x02 != 0 { fast } else { slow };
        if self.linked {
            self.link_edges += edges;
            return;
        }
        for _ in 0..edges {
            self.link_shift(true);
        }
    }

    /// The bit next out of the serial port.
    pub fn link_out(&self) -> bool {
        self.io[0x01] & 0x80 != 0
    }

    /// What the other Game Boy reads when it gives the clock: the bit next
    /// out, or 0 with no transfer waiting for a clock (as in SameBoy).
    pub fn link_answer(&self) -> bool {
        self.io[0x02] & 0x81 == 0x80 && self.link_out()
    }

    /// Shift a bit in, on this Game Boy's own clock. The eighth ends the
    /// transfer.
    pub fn link_shift(&mut self, bit: bool) {
        if self.serial_bits == 0 {
            return;
        }
        self.io[0x01] = self.io[0x01] << 1 | u8::from(bit);
        self.serial_bits -= 1;
        if self.serial_bits == 0 {
            self.io[0x02] &= 0x7F;
            self.request_interrupt(irq::SERIAL);
        }
    }

    /// The other Game Boy's clock shifts a bit in, if a transfer waits for
    /// it.
    pub fn link_clocked(&mut self, bit: bool) {
        if self.io[0x02] & 0x81 == 0x80 {
            // It began to wait before there was a cable.
            if self.serial_bits == 0 {
                self.serial_bits = 8;
            }
            self.link_shift(bit);
        }
    }

    /// CPU clocks to sit out for HDMA and GDMA copies since the last call.
    /// The run loop spends them after the current instruction.
    pub fn take_cpu_stall(&mut self) -> u64 {
        std::mem::take(&mut self.cpu_stall)
    }

    /// Whether an HDMA or GDMA copy left CPU clocks to sit out.
    #[inline]
    pub fn cpu_stalled(&self) -> bool {
        self.cpu_stall != 0
    }

    /// Move one 16-byte block of an HDMA or GDMA into VRAM. The CPU is
    /// stopped meanwhile: 8 M-cycles in normal speed, and the same real
    /// time (16 M-cycles) in double speed. Each transfer (a whole GDMA, or
    /// an HDMA's block) adds `HDMA_SETUP`. The copy itself happens at once.
    fn hdma_block(&mut self) {
        self.cpu_stall += if self.double_speed { 64 } else { 32 };
        for _ in 0..16 {
            let v = self.peek8(self.hdma_src as u64);
            let at = self.ppu.vram_bank as usize * 0x2000 + (self.hdma_dst & 0x1FFF) as usize;
            self.ppu.catch_up();
            self.ppu.vram[at] = v;
            self.hdma_src = self.hdma_src.wrapping_add(1);
            self.hdma_dst = (self.hdma_dst + 1) & 0x1FFF;
        }
        if self.hdma_left == 0 {
            self.hdma_active = false;
            self.hdma_left = 0x7F;
        } else {
            self.hdma_left -= 1;
        }
    }

    fn write_hdma5(&mut self, value: u8) {
        if self.hdma_active && value & 0x80 == 0 {
            // Stops an HBlank transfer; FF55 shows what was left.
            self.hdma_active = false;
            return;
        }
        self.hdma_left = value & 0x7F;
        if value & 0x80 != 0 {
            self.hdma_active = true;
        } else {
            // General-purpose DMA: all at once.
            self.cpu_stall += HDMA_SETUP;
            let blocks = self.hdma_left as usize + 1;
            for _ in 0..blocks {
                self.hdma_block();
            }
        }
    }

    fn wram_index(&self, a: u16) -> usize {
        match a & 0x1FFF {
            o @ 0x0000..=0x0FFF => o as usize,
            o => self.wram_bank as usize * 0x1000 + (o - 0x1000) as usize,
        }
    }

    /// One M-cycle of OAM DMA: copy a byte, then start a transfer whose
    /// setup cycle is over.
    fn oam_dma_cycle(&mut self) {
        let dma = self.oam_dma;
        if dma.active {
            let i = dma.index as u16;
            self.ppu.catch_up();
            self.ppu.oam[i as usize] = self.peek8((dma.source + i) as u64);
            self.oam_dma.index += 1;
            self.oam_dma.active = self.oam_dma.index < 0xA0;
        }
        if dma.start_in > 0 {
            self.oam_dma.start_in -= 1;
            if self.oam_dma.start_in == 0 {
                self.oam_dma.active = true;
                self.oam_dma.source = dma.start_source;
                self.oam_dma.index = 0;
            }
        }
    }

    /// The byte OAM DMA has on the bus this M-cycle, if the CPU's access to
    /// `a` is on the same bus: the CPU reads that byte and not its own, and
    /// its write is lost (BullyGB's DMA bus conflict test). The cartridge
    /// and work RAM share one bus on a Game Boy; a Color has work RAM on its
    /// own. Video RAM is apart on both, and 0xFE00 up isn't on a bus the
    /// transfer uses, which is why games wait it out in high RAM.
    fn dma_on_bus(&self, a: u16) -> Option<u8> {
        let dma = &self.oam_dma;
        if !dma.active || a >= 0xFE00 {
            return None;
        }
        let bus = |a: u16| match a {
            0x8000..=0x9FFF => 1,
            0xC000..=0xFFFF if self.color_hw => 2,
            _ => 0,
        };
        let from = dma.source.wrapping_add(dma.index as u16);
        (bus(a) == bus(from)).then(|| self.peek8(from as u64))
    }

    fn read_joyp(&self) -> u8 {
        // A Super Game Boy reads back which joypad is next with neither row
        // selected, and only the first has anyone on it.
        let player = self.sgb.as_ref().map_or(0, |s| s.player());
        if self.joyp_select == 0x30 || player != 0 {
            return 0xC0 | self.joyp_select | if self.joyp_select == 0x30 { 0x0F - player } else { 0x0F };
        }
        let mut pressed = 0;
        if self.joyp_select & 0x10 == 0 {
            pressed |= self.joypad & 0x0F; // d-pad row
        }
        if self.joyp_select & 0x20 == 0 {
            pressed |= self.joypad >> 4; // button row
        }
        0xC0 | self.joyp_select | (!pressed & 0x0F)
    }

    /// The registers as a Super Game Boy's boot ROM leaves them, where they
    /// aren't a Game Boy's.
    pub fn power_on_sgb(&mut self) {
        self.apu = Apu::post_boot_sgb();
        self.joyp_select = 0x30;
    }

    /// Make this a Super Game Boy, or a plain Game Boy.
    pub fn set_sgb(&mut self, on: bool) {
        self.sgb = on.then(|| Box::new(Sgb::new(self.cart.as_ref())));
        self.ppu.shades_out = on.then(|| Box::new([0; (SCREEN_W * SCREEN_H) as usize]));
    }

    pub fn save(&self, w: &mut StateWriter) {
        self.ppu.save(w);
        w.bytes(&self.wram[..]);
        w.u8(self.wram_bank);
        w.bool(self.cgb);
        w.bool(self.double_speed);
        w.bool(self.speed_armed);
        w.u64(self.half_cycle);
        w.u16(self.hdma_src);
        w.u16(self.hdma_dst);
        w.u8(self.hdma_left);
        w.bool(self.hdma_active);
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
        let dma = &self.oam_dma;
        w.bool(dma.active);
        w.u16(dma.source);
        w.u8(dma.index);
        w.u8(dma.start_in);
        w.u16(dma.start_source);
        w.u8(self.serial_bits);
        w.bool(self.color_hw);
        w.bool(self.sgb.is_some());
        if let Some(sgb) = &self.sgb {
            sgb.save(w);
        }
    }

    /// `version` 4 states are from before CGB support.
    pub fn load(&mut self, r: &mut StateReader, version: u16, as_saved: bool) -> Result<(), StateError> {
        self.ppu.load(r, version)?;
        if version < 5 {
            r.bytes_into(&mut self.wram[..0x2000])?;
            // Before CGB support every game ran as on a DMG, Color games
            // included: carry on as one, at normal speed, whatever mode
            // this machine powered on in.
            self.set_cgb(false);
            self.wram_bank = 1;
            self.double_speed = false;
            self.speed_armed = false;
            self.half_cycle = 0;
            self.hdma_left = 0x7F;
            self.hdma_active = false;
            self.timer.double_speed = false;
        } else {
            r.bytes_into(&mut self.wram[..])?;
            self.wram_bank = r.u8()?.clamp(1, 7);
            self.cgb = r.bool()?;
            self.double_speed = r.bool()?;
            self.speed_armed = r.bool()?;
            self.half_cycle = r.u64()?;
            self.hdma_src = r.u16()?;
            self.hdma_dst = r.u16()?;
            self.hdma_left = r.u8()?;
            self.hdma_active = r.bool()?;
            self.timer.double_speed = self.double_speed;
        }
        r.bytes_into(&mut self.io)?;
        r.bytes_into(&mut self.hram)?;
        self.ie = r.u8()?;
        self.iflag = r.u8()?;
        self.joyp_select = r.u8()?;
        self.timer.load(r, version)?;
        self.apu.load(r)?;
        self.apu_pending = 0;
        self.boot_mapped = r.bool()? && self.boot_rom.is_some();
        self.cycle = r.u64()?;
        if let Some(c) = &mut self.cart {
            c.load(r, version, as_saved)?;
        }
        self.oam_dma = OamDma::default();
        if version >= 7 {
            let dma = &mut self.oam_dma;
            dma.active = r.bool()?;
            dma.source = r.u16()?;
            dma.index = r.u8()?.min(0x9F);
            dma.start_in = r.u8()?.min(2);
            dma.start_source = r.u16()?;
            self.serial_bits = r.u8()?.min(8);
            self.color_hw = r.bool()? || self.cgb;
        } else {
            self.color_hw = self.cgb;
        }
        let sgb = version >= 8 && r.bool()?;
        self.set_sgb(sgb);
        if let Some(sgb) = &mut self.sgb {
            sgb.load(r)?;
        }
        self.ppu.color_hw = self.color_hw;
        self.apu.cgb = self.color_hw;
        Ok(())
    }
}

/// OAM DMA (FF46): 160 bytes into OAM, one per M-cycle, starting two
/// M-cycles after the write (Mooneye's `oam_dma_start`). While it runs, the CPU reads 0xFF from OAM and
/// its writes there are lost, and it shares the transfer's bus
/// (`Memory::dma_on_bus`). Writing FF46 again restarts it; the old
/// transfer goes on until the new one starts.
#[derive(Debug, Clone, Copy, Default)]
struct OamDma {
    active: bool,
    source: u16,
    /// The next byte to copy.
    index: u8,
    /// M-cycles until a new transfer, from `start_source`, takes over (0:
    /// none coming).
    start_in: u8,
    start_source: u16,
}

impl OamDma {
    fn busy(&self) -> bool {
        self.active || self.start_in > 0
    }
}

impl Bus for Memory {
    fn read8(&mut self, addr: u64) -> u8 {
        if (0xFF10..=0xFF3F).contains(&addr) {
            self.flush_apu();
        }
        if addr & 0xFF00 == 0xFE00 {
            self.oam_bug |= OAM_BUG_READ;
        }
        if self.oam_dma.active
            && let Some(byte) = self.dma_on_bus(addr as u16)
        {
            return byte;
        }
        self.peek8(addr)
    }

    fn tick(&mut self, cycles: u32) {
        Memory::tick(self, cycles as u64);
    }

    #[inline]
    fn idu(&mut self, addr: u16) {
        if addr & 0xFF00 == 0xFE00 {
            self.oam_bug |= OAM_BUG_WRITE;
        }
    }

    fn peek8(&self, addr: u64) -> u8 {
        let a = addr as u16;
        if self.boot_mapped
            && let Some(boot) = &self.boot_rom
            && (a < 0x100 || (0x200..boot.len() as u16).contains(&a))
        {
            return boot[a as usize];
        }
        match a {
            0x0000..=0x7FFF | 0xA000..=0xBFFF => self.cart.as_ref().map_or(0xFF, |c| c.read(a)),
            0x8000..=0x9FFF if self.ppu.vram_read_blocked() => 0xFF,
            0x8000..=0x9FFF => self.ppu.vram[self.ppu.vram_index(a)],
            0xC000..=0xFDFF => self.wram[self.wram_index(a)], // 0xE000 up: echo RAM
            0xFE00..=0xFE9F if self.oam_dma.active || self.ppu.oam_read_blocked() => 0xFF,
            0xFE00..=0xFE9F => self.ppu.oam[(a - 0xFE00) as usize],
            0xFEA0..=0xFEFF => 0xFF,
            0xFF00 => self.read_joyp(),
            0xFF02 => self.io[0x02] | 0x7E,
            // Unused on every model.
            0xFF03 | 0xFF08..=0xFF0E => 0xFF,
            0xFF04..=0xFF07 => self.timer.read(a),
            0xFF0F => self.iflag | 0xE0,
            0xFF10..=0xFF3F => self.apu.read(a),
            0xFF40..=0xFF45 | 0xFF47..=0xFF4B => self.ppu.read(a),
            // The Color's registers; a DMG reads 0xFF there.
            0xFF4C..=0xFF7F if !self.cgb => self.read_compat(a),
            // KEY0: written by the boot ROM, then locked.
            0xFF4C => 0xFF,
            0xFF4D => 0x7E | (self.double_speed as u8) << 7 | self.speed_armed as u8,
            // Nothing there on a Color either, and the boot ROM's switch reads
            // nothing back (BullyGB).
            0xFF4E | 0xFF50 | 0xFF57..=0xFF67 | 0xFF6D..=0xFF6F | 0xFF71 | 0xFF78..=0xFF7F => 0xFF,
            0xFF4F | 0xFF68..=0xFF6C => self.ppu.read(a),
            0xFF51..=0xFF54 => 0xFF,
            0xFF55 => (!self.hdma_active as u8) << 7 | self.hdma_left,
            // Infrared: no light received.
            0xFF56 => self.io[0x56] & 0xC1 | 0x3E,
            0xFF70 => 0xF8 | self.wram_bank,
            0xFF75 => 0x8F | self.io[0x75] & 0x70,
            0xFF76 => self.apu.pcm12(),
            0xFF77 => self.apu.pcm34(),
            0xFF01..=0xFF7F => self.io[(a - 0xFF00) as usize],
            0xFF80..=0xFFFE => self.hram[(a - 0xFF80) as usize],
            0xFFFF => self.ie,
        }
    }

    fn write8(&mut self, addr: u64, value: u8) {
        let a = addr as u16;
        if a & 0xFF00 == 0xFE00 {
            self.oam_bug |= OAM_BUG_WRITE;
        }
        if self.oam_dma.active && self.dma_on_bus(a).is_some() {
            return;
        }
        match a {
            0x0000..=0x7FFF | 0xA000..=0xBFFF => {
                if let Some(c) = self.cart.as_mut() {
                    c.write(a, value)
                }
            }
            0x8000..=0x9FFF if self.ppu.vram_write_blocked() => {}
            0x8000..=0x9FFF => {
                let at = self.ppu.vram_index(a);
                self.ppu.vram[at] = value;
            }
            0xC000..=0xFDFF => {
                let at = self.wram_index(a);
                self.wram[at] = value;
            }
            0xFE00..=0xFE9F if self.oam_dma.active || self.ppu.oam_write_blocked() => {}
            0xFE00..=0xFE9F => self.ppu.oam[(a - 0xFE00) as usize] = value,
            0xFEA0..=0xFEFF => {}
            0xFF00 => {
                if let Some(sgb) = &mut self.sgb {
                    sgb.joypad_write(self.joyp_select, value);
                }
                self.joyp_select = value & 0x30;
            }
            0xFF02 => {
                // A transfer on the internal clock shifts a bit out at each
                // serial clock edge (serial_clock). The byte is captured as
                // it starts; with no link partner, 1s shift in.
                self.io[0x02] = value;
                if value & 0x81 == 0x81 {
                    if !self.linked {
                        self.serial_out.push(self.io[0x01]);
                    }
                    self.serial_bits = 8;
                } else if value & 0x80 != 0 && self.linked {
                    // Waits for the other's clock.
                    self.serial_bits = 8;
                } else {
                    self.serial_bits = 0;
                }
            }
            0xFF04..=0xFF07 => {
                self.timer.write(a, value);
            }
            0xFF0F => self.iflag = value & 0x1F,
            0xFF10..=0xFF3F => {
                self.flush_apu();
                self.apu.write(a, value);
            }
            0xFF50 => {
                if value != 0 && self.boot_mapped {
                    self.boot_mapped = false;
                    // The Color's boot ROM set KEY0 for an original game.
                    if self.cgb && self.io[0x4C] & 0x04 != 0 {
                        self.set_dmg_compat();
                    }
                }
            }
            0xFF40..=0xFF45 | 0xFF47..=0xFF4B => {
                let irqs = self.ppu.write(a, value);
                self.request_interrupt(irqs);
            }
            0xFF46 => {
                self.io[0x46] = value;
                // Pages 0xE0 up read the RAM 0x2000 below, as the echo does.
                let page = if value >= 0xE0 { value - 0x20 } else { value };
                self.oam_dma.start_source = (page as u16) << 8;
                self.oam_dma.start_in = 2;
            }
            0xFF4C..=0xFF7F if !self.cgb => self.write_compat(a, value),
            0xFF4C if !self.boot_mapped => {}
            0xFF4D => self.speed_armed = value & 1 != 0,
            0xFF4F | 0xFF68..=0xFF6C => {
                self.ppu.write(a, value);
            }
            0xFF51 => self.hdma_src = (self.hdma_src & 0x00FF) | (value as u16) << 8,
            0xFF52 => self.hdma_src = (self.hdma_src & 0xFF00) | (value & 0xF0) as u16,
            0xFF53 => self.hdma_dst = (self.hdma_dst & 0x00FF) | ((value & 0x1F) as u16) << 8,
            0xFF54 => self.hdma_dst = (self.hdma_dst & 0xFF00) | (value & 0xF0) as u16,
            0xFF55 => self.write_hdma5(value),
            0xFF70 => self.wram_bank = (value & 7).max(1),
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
    fn boot_logo_doubles_the_header_logo() {
        let mut rom = vec![0u8; 0x8000];
        rom[0x104..0x108].copy_from_slice(&[0xCE, 0xED, 0x66, 0x66]); // the logo's start
        rom[0x14D] = rom[0x134..0x14D].iter().fold(0u8, |a, &b| a.wrapping_sub(b).wrapping_sub(1));
        let mut m = Memory::new(Some(Cartridge::from_bytes(rom).unwrap()));
        m.boot_logo();
        // Tile 1 as the DMG's boot ROM leaves it: each nibble's bits doubled,
        // each row twice, low plane only.
        assert_eq!(m.ppu.vram[0x10..0x18], [0xF0, 0, 0xF0, 0, 0xFC, 0, 0xFC, 0]);
        assert_eq!(m.ppu.vram[0x190..0x194], [0x3C, 0, 0x42, 0]);
        assert_eq!(m.ppu.vram[0x1904..0x1911], [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 0x19]);
    }

    /// Fill OAM with 0..160, wait for a line's OAM scan, put 0xFE00 on the
    /// bus from the increment unit (INC DE with DE = 0xFE00) and return OAM.
    fn oam_after_inc_de(cgb: bool) -> Vec<u8> {
        let mut m = Memory::new(None);
        m.set_cgb(cgb);
        for (i, b) in m.ppu.oam.iter_mut().enumerate() {
            *b = i as u8;
        }
        while !(m.read8(0xFF44) == 2 && m.read8(0xFF41) & 3 == 2) {
            m.tick(4);
        }
        m.idu(0xFE00);
        m.tick(4);
        m.ppu.oam.to_vec()
    }

    #[test]
    fn oam_bug_corrupts_the_row_being_scanned_on_a_dmg() {
        let oam = oam_after_inc_de(false);
        let changed: Vec<usize> = (0..20).filter(|r| (0..8).any(|i| oam[r * 8 + i] != (r * 8 + i) as u8)).collect();
        let [row] = changed[..] else { panic!("one row changes, not {changed:?}") };
        assert!(row >= 1, "never row 0");
        // Its last three words are the preceding row's.
        let prev: Vec<u8> = (2..8).map(|i| ((row - 1) * 8 + i) as u8).collect();
        assert_eq!(oam[row * 8 + 2..row * 8 + 8], prev[..]);
        let untouched: Vec<u8> = (0..160).map(|i| i as u8).collect();
        assert_eq!(oam_after_inc_de(true), untouched, "the Color doesn't have the bug");
    }

    #[test]
    fn serial_transfer_captures_byte_and_raises_irq() {
        let mut m = Memory::new(None);
        m.write8(0xFF0F, 0);
        m.write8(0xFF01, b'P');
        m.write8(0xFF02, 0x81);
        assert_eq!(m.serial_out, b"P");
        // 8 bits at 8192 Hz: 4096 clocks, give or take where the clock is.
        m.tick(4096 - 512);
        assert_eq!(m.read8(0xFF02) & 0x80, 0x80);
        assert_eq!(m.read8(0xFF0F) & irq::SERIAL, 0);
        m.tick(512);
        assert_eq!(m.read8(0xFF02) & 0x80, 0);
        assert_eq!(m.read8(0xFF01), 0xFF);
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

    fn cgb() -> Memory {
        let mut m = Memory::new(None);
        m.set_cgb(true);
        m
    }

    #[test]
    fn dmg_hides_the_color_registers() {
        let mut m = Memory::new(None);
        m.write8(0xFF70, 3);
        assert_eq!((m.read8(0xFF70), m.read8(0xFF4F), m.read8(0xFF4D)), (0xFF, 0xFF, 0xFF));
        m.write8(0xD000, 7);
        assert_eq!(m.read8(0xF000), 7, "echo RAM");
    }

    #[test]
    fn cgb_banks_wram_and_vram() {
        let mut m = cgb();
        m.write8(0xD000, 1);
        m.write8(0xFF70, 5);
        assert_eq!(m.read8(0xFF70), 0xFD);
        m.write8(0xD000, 5);
        m.write8(0xFF70, 0); // 0 selects bank 1
        assert_eq!(m.read8(0xD000), 1);
        m.write8(0xFF70, 5);
        assert_eq!(m.read8(0xD000), 5);
        assert_eq!(m.read8(0xF000), 5, "echo RAM follows the bank");

        m.write8(0x8000, 0xAA);
        m.write8(0xFF4F, 1);
        assert_eq!((m.read8(0xFF4F), m.read8(0x8000)), (0xFF, 0x00));
        m.write8(0x8000, 0xBB);
        m.write8(0xFF4F, 0);
        assert_eq!(m.read8(0x8000), 0xAA);
    }

    #[test]
    fn speed_switch_halves_real_time() {
        let mut m = cgb();
        m.stop();
        assert_eq!(m.read8(0xFF4D) & 0x80, 0, "STOP without KEY1 armed does nothing");
        m.write8(0xFF4D, 1);
        m.stop();
        assert_eq!(m.read8(0xFF4D), 0xFE, "double speed, disarmed");
        let before = m.cycle;
        m.tick(8);
        assert_eq!(m.cycle - before, 4, "the PPU sees half the cycles");
    }

    #[test]
    fn gdma_and_hdma_copy_into_vram() {
        let mut m = cgb();
        for i in 0..0x40 {
            m.write8(0xC000 + i, i as u8);
        }
        m.write8(0xFF51, 0xC0);
        m.write8(0xFF52, 0x00);
        m.write8(0xFF53, 0x01);
        m.write8(0xFF54, 0x00);
        m.write8(0xFF55, 0x01); // GDMA, 2 blocks
        assert_eq!((m.read8(0x8100), m.read8(0x811F), m.read8(0x8120)), (0, 0x1F, 0));
        assert_eq!(m.read8(0xFF55), 0xFF, "done");
        assert_eq!(m.take_cpu_stall(), HDMA_SETUP + 2 * 32, "8 M-cycles per block, and one to set up");

        m.write8(0xFF51, 0xC0);
        m.write8(0xFF52, 0x20);
        m.write8(0xFF53, 0x02);
        m.write8(0xFF54, 0x00);
        m.write8(0xFF55, 0x81); // HDMA, 2 blocks, one per HBlank
        assert_eq!(m.read8(0xFF55), 0x01, "active, 2 blocks left");
        m.tick(crate::CYCLES_PER_LINE);
        assert_eq!((m.read8(0x8200), m.read8(0x8210)), (0x20, 0));
        assert_eq!(m.read8(0xFF55), 0x00);
        assert_eq!(m.take_cpu_stall(), HDMA_SETUP + 32, "one block per HBlank");
        m.tick(crate::CYCLES_PER_LINE);
        assert_eq!(m.read8(0x8210), 0x30);
        assert_eq!(m.read8(0xFF55), 0xFF);
    }

    #[test]
    fn oam_dma_copies_160_bytes() {
        let mut m = Memory::new(None);
        // LCD off, so the PPU doesn't block OAM.
        m.write8(0xFF40, 0);
        for i in 0..0xA0 {
            m.write8(0xC100 + i, i as u8);
        }
        m.write8(0xFE00, 0x55);
        m.write8(0xFF46, 0xC1);
        // Two setup M-cycles, then 160 M-cycles with OAM blocked.
        m.tick(4);
        assert_eq!(m.read8(0xFE00), 0x55, "OAM is still open in the second");
        m.tick(4);
        m.tick(4 * 159);
        assert_eq!(m.read8(0xFE00), 0xFF);
        m.tick(4);
        assert_eq!(m.read8(0xFE00), 0);
        assert_eq!(m.read8(0xFE9F), 0x9F);
    }

    /// While OAM DMA copies from work RAM, a Game Boy's CPU reads the byte
    /// being copied from anywhere on that bus, and can't write there; high
    /// RAM and video RAM are as ever. A Color has work RAM on a bus of its
    /// own.
    #[test]
    fn oam_dma_shares_its_bus_with_the_cpu() {
        for color in [false, true] {
            let mut rom = vec![0x11u8; 0x8000];
            rom[0x147] = 0;
            let mut m = Memory::new(Some(Cartridge::from_bytes(rom).unwrap()));
            if color {
                m.set_cgb(true);
            }
            m.write8(0xFF40, 0);
            for i in 0..0xA0 {
                m.write8(0xC100 + i, 0xA0u8.wrapping_add(i as u8));
            }
            m.write8(0xD000, 0x77);
            m.write8(0x8000, 0x66);
            m.write8(0xFF80, 0x55);
            m.write8(0xFF46, 0xC1);
            m.tick(8);
            // The first byte is on the bus.
            let (cart, ram) = if color { (0x11, 0x77) } else { (0xA0, 0xA0) };
            assert_eq!(m.read8(0x0150), cart, "the cartridge, color {color}");
            assert_eq!(m.read8(0xD000), if color { 0xA0 } else { ram }, "work RAM, color {color}");
            assert_eq!(m.read8(0x8000), 0x66, "video RAM");
            assert_eq!(m.read8(0xFF80), 0x55, "high RAM");
            m.write8(0xD000, 0x99);
            m.write8(0xFF80, 0x44);
            m.tick(4);
            // And then the second.
            assert_eq!(m.read8(0xD001), 0xA1);
            m.tick(4 * 160);
            assert_eq!(m.read8(0xD000), 0x77, "the write was lost");
            assert_eq!(m.read8(0xFF80), 0x44);
            assert_eq!(m.read8(0x0150), 0x11);
        }
    }

    /// Nothing answers at the gaps between a Color's registers, whatever
    /// was written there.
    #[test]
    fn a_colors_unused_registers_read_ff() {
        let mut m = Memory::new(None);
        m.set_cgb(true);
        for a in [0xFF4E, 0xFF50, 0xFF57, 0xFF67, 0xFF6D, 0xFF71, 0xFF78, 0xFF7F] {
            m.write8(a, 0);
            assert_eq!(m.read8(a), 0xFF, "{a:04X}");
        }
        // These are real.
        m.write8(0xFF72, 0x12);
        assert_eq!(m.read8(0xFF72), 0x12);
    }

    #[test]
    fn work_ram_starts_uncleared_and_the_same_each_time() {
        let (a, b) = (Memory::new(None), Memory::new(None));
        assert_eq!(a.wram, b.wram);
        let zeros = a.wram.iter().filter(|&&b| b == 0).count();
        assert!(zeros < 0x8000 / 64, "{zeros} zeros");
    }
}
