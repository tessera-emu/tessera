//! The Super FX: a second processor in the cartridge, the GSU, which draws
//! into the cartridge's RAM while the console's processor waits, and the
//! console then copies what it drew to the screen.
//!
//! The processor, its pixel plotting, its cache and its timing are ported
//! from bsnes (`processor/gsu` and `sfc/coprocessor/superfx`), GPL-3.0,
//! by Near and the bsnes team.

use tessera_core::{StateError, StateReader, StateWriter};

/// The chip's own crystal, in hertz.
const CRYSTAL: i64 = 21_440_000;

// The status register's bits.
const Z: u16 = 1 << 1;
const CY: u16 = 1 << 2;
const S: u16 = 1 << 3;
const OV: u16 = 1 << 4;
const G: u16 = 1 << 5;
const R: u16 = 1 << 6;
const ALT1: u16 = 1 << 8;
const ALT2: u16 = 1 << 9;
const B: u16 = 1 << 12;
const IRQ: u16 = 1 << 15;

/// What the console reads where the ROM's vectors are while the chip has
/// the ROM.
const VECTORS: [u8; 16] = [0x00, 0x01, 0x00, 0x01, 0x04, 0x01, 0x00, 0x01, 0x00, 0x01, 0x08, 0x01, 0x00, 0x01, 0x0C, 0x01];

/// Eight pixels waiting to be written as a row of a tile.
#[derive(Clone, Copy, Default)]
struct Pixels {
    offset: u16,
    pending: u8,
    data: [u8; 8],
}

/// The cartridge's memory, as the chip reaches it.
pub struct Memory<'a> {
    rom: &'a [u8],
    ram: &'a mut [u8],
}

impl<'a> Memory<'a> {
    pub fn new(rom: &'a [u8], ram: &'a mut [u8]) -> Self {
        Self { rom, ram }
    }

    fn read(&self, addr: u32) -> u8 {
        let addr = addr as usize;
        if addr & 0xE0_0000 == 0x60_0000 {
            return self.ram.get(addr & self.ram.len().wrapping_sub(1)).copied().unwrap_or(0);
        }
        let at = if addr & 0xC0_0000 == 0 { (addr & 0x3F_0000) >> 1 | addr & 0x7FFF } else { addr };
        self.rom.get(at & self.rom.len().wrapping_sub(1)).copied().unwrap_or(0)
    }

    fn write(&mut self, addr: u32, value: u8) {
        let at = addr as usize & self.ram.len().wrapping_sub(1);
        if let Some(b) = self.ram.get_mut(at) {
            *b = value;
        }
    }
}


/// Why a step of the chip's work broke off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// The chip's clock has passed the console's: the console goes first.
    Ahead,
    /// It reached for memory the console has (the RAM, or else the ROM).
    Waits(bool),
}

type Step<T = ()> = Result<T, Stop>;

// What a step did to memory, kept so that it can be gone through again
// up to where it broke off: a byte read, a write, or so many waits of six
// ticks for memory to be given back.
const READ: u32 = 0;
const WRITE: u32 = 1 << 30;
const WAIT: u32 = 2 << 30;
const KIND: u32 = 3 << 30;

#[derive(Clone)]
pub struct SuperFx {
    state: State,
    /// 512 bytes of the program, kept in the chip in rows of 16.
    cache: [u8; 512],
    // The chip's work goes in steps: an instruction with its fetch, or
    // six ticks of standing still. bsnes runs the chip as a thread of its
    // own, which stops wherever its clock passes the console's and goes
    // on from there. Here a step that stops is begun again from `start`
    // when its turn comes, going through what it already did without
    // doing it twice: `done` of its waits for time are behind it, and
    // `log` has what it read.
    start: State,
    /// A step broke off and is to be picked up.
    mid_step: bool,
    /// The step is one of standing still.
    idle_step: bool,
    /// The step is waiting for the console to give back the RAM (or the
    /// ROM).
    waiting: Option<bool>,
    done: u32,
    log: Vec<u32>,
    /// Where each fetch of the step found its byte: the cache's base, the
    /// program's bank, and whether the row was in the cache. The console
    /// can change all three while the step is broken off (stopping the
    /// chip clears the cache), and a fetch that began before that keeps
    /// to what it found.
    fetches: Vec<u32>,
    // While a step runs: how much of `done` and `log` is still to go
    // through, and whether memory is reached for whoever has it.
    again: u32,
    log_at: usize,
    fetch_at: usize,
    forced: bool,
    /// Whether the cartridge has a crystal for the chip. The first Super
    /// FX, the Mario Chip, runs off the console's clock.
    crystal: bool,
}

impl std::ops::Deref for SuperFx {
    type Target = State;

    fn deref(&self) -> &State {
        &self.state
    }
}

impl std::ops::DerefMut for SuperFx {
    fn deref_mut(&mut self) -> &mut State {
        &mut self.state
    }
}

/// All of the chip but its cache: small enough to keep a copy of, to go
/// back to when a step has to wait.
#[derive(Clone, Copy)]
pub struct State {
    r: [u16; 16],
    /// Whether the last instruction wrote R14 (the ROM pointer) or R15
    /// (the program counter).
    wrote_r14: bool,
    wrote_r15: bool,
    sfr: u16,
    pbr: u8,
    rombr: u8,
    rambr: bool,
    cbr: u16,
    scbr: u8,
    // The screen mode register: the screen's height, who has the ROM and
    // the RAM, and the colors' depth.
    height: u8,
    ron: bool,
    ran: bool,
    depth: u8,
    colr: u8,
    por: u8,
    bramr: bool,
    cfgr: u8,
    clsr: bool,
    /// The byte fetched ahead of the one being run.
    pipeline: u8,
    ramaddr: u16,
    // The ROM and RAM buffers: a read or write takes a few ticks to land.
    romcl: u32,
    romdr: u8,
    ramcl: u32,
    ramar: u16,
    ramdr: u8,
    sreg: usize,
    dreg: usize,
    cached: [bool; 32],
    pixels: [Pixels; 2],
    /// How far the chip is ahead of the console, in ticks of each one's
    /// clock times the other's rate: it runs while this is below zero.
    clock: i64,
    console_rate: i64,
    irq: bool,
}

impl SuperFx {
    pub fn new(console_rate: u32, crystal: bool) -> Self {
        let state = State {
            r: [0; 16],
            wrote_r14: false,
            wrote_r15: false,
            sfr: 0,
            pbr: 0,
            rombr: 0,
            rambr: false,
            cbr: 0,
            scbr: 0,
            height: 0,
            ron: false,
            ran: false,
            depth: 0,
            colr: 0,
            por: 0,
            bramr: false,
            cfgr: 0,
            clsr: false,
            pipeline: 0x01,
            ramaddr: 0,
            romcl: 0,
            romdr: 0,
            ramcl: 0,
            ramar: 0,
            ramdr: 0,
            sreg: 0,
            dreg: 0,
            cached: [false; 32],
            pixels: [Pixels { offset: 0xFFFF, pending: 0, data: [0; 8] }; 2],
            clock: 0,
            console_rate: console_rate as i64,
            irq: false,
        };
        Self { state, cache: [0; 512], start: state, mid_step: false, idle_step: false, waiting: None, done: 0, log: Vec::new(), fetches: Vec::new(), again: 0, log_at: 0, fetch_at: 0, forced: false, crystal }
    }

    /// The power coming on, or the reset button.
    pub fn power(&mut self) {
        *self = Self::new(self.console_rate as u32, self.crystal);
    }

    /// The console's clock changed with its region.
    pub fn set_console_rate(&mut self, rate: u32) {
        self.console_rate = rate as i64;
        self.start.console_rate = rate as i64;
    }

    /// Whether the chip is asking the console for an interrupt.
    pub fn irq(&self) -> bool {
        self.irq
    }

    /// Whether the console's reads of the ROM find the chip's vectors.
    pub fn has_rom(&self) -> bool {
        self.sfr & G != 0 && self.ron
    }

    /// Whether the console's reads of the RAM find nothing.
    pub fn has_ram(&self) -> bool {
        self.sfr & G != 0 && self.ran
    }

    pub fn vector(at: usize) -> u8 {
        VECTORS[at & 15]
    }

    /// The console's clock went on by this many ticks: catch up with it.
    pub fn run(&mut self, clocks: u64, m: &mut Memory) {
        self.clock -= clocks as i64 * if self.crystal { CRYSTAL } else { self.console_rate };
        while self.clock < 0 {
            if !self.mid_step && self.sfr & G == 0 && self.romcl == 0 && self.ramcl == 0 {
                // Standing still with nothing under way: as many times
                // six ticks as it takes to pass the console.
                let six = 6 * self.console_rate;
                self.clock += (-self.clock + six - 1) / six * six;
                return;
            }
            if let Some(ram) = self.waiting {
                if !self.has(ram) {
                    // Six ticks more of waiting.
                    if let Some(last) = self.log.last_mut() {
                        *last += 1;
                    }
                    self.clock += 6 * self.console_rate;
                    continue;
                }
                self.waiting = None;
            }
            if self.mid_step {
                let clock = self.clock;
                self.state = self.start;
                self.clock = clock;
            } else {
                self.start = self.state;
                self.idle_step = self.sfr & G == 0;
                self.log.clear();
                self.fetches.clear();
                self.done = 0;
            }
            self.again = self.done;
            self.log_at = 0;
            self.fetch_at = 0;
            match self.one_step(m) {
                Ok(()) => self.mid_step = false,
                Err(Stop::Ahead) => self.mid_step = true,
                Err(Stop::Waits(ram)) => {
                    self.mid_step = true;
                    self.waiting = Some(ram);
                }
            }
        }
    }

    /// An instruction with the fetch of the next, or six ticks of
    /// standing still.
    fn one_step(&mut self, m: &mut Memory) -> Step {
        if self.idle_step {
            return self.step(6, m);
        }
        let opcode = self.pipeline;
        self.pipeline = self.read_opcode(self.r[15], m)?;
        self.wrote_r15 = false;
        self.instruction(opcode, m)?;
        if std::mem::take(&mut self.wrote_r14) {
            self.update_rom_buffer();
        }
        if !std::mem::take(&mut self.wrote_r15) {
            self.r[15] = self.r[15].wrapping_add(1);
        }
        Ok(())
    }

    /// Whether the console has lent the chip the RAM (or the ROM).
    fn has(&self, ram: bool) -> bool {
        if ram { self.ran } else { self.ron }
    }

    /// Time going by: the chip stops here whenever it passes the console.
    fn step(&mut self, clocks: u32, m: &mut Memory) -> Step {
        self.buffers(clocks, m)?;
        if self.again > 0 {
            // It went by the first time through.
            self.again -= 1;
            return Ok(());
        }
        self.clock += clocks as i64 * self.console_rate;
        self.done += 1;
        if self.clock >= 0 { Err(Stop::Ahead) } else { Ok(()) }
    }

    /// The ROM and RAM buffers: a read or a write lands a few ticks after
    /// it was asked for.
    fn buffers(&mut self, clocks: u32, m: &mut Memory) -> Step {
        if self.romcl > 0 {
            self.romcl -= clocks.min(self.romcl);
            if self.romcl == 0 {
                self.sfr &= !R;
                self.romdr = self.read((self.rombr as u32) << 16 | self.r[14] as u32, m)?;
            }
        }
        if self.ramcl > 0 {
            self.ramcl -= clocks.min(self.ramcl);
            if self.ramcl == 0 {
                self.write(0x70_0000 + ((self.rambr as u32) << 16) + self.ramar as u32, self.ramdr, m)?;
            }
        }
        Ok(())
    }

    /// What `count` waits of six ticks did besides pass the time.
    fn waited(&mut self, count: u32, m: &mut Memory) {
        self.forced = true;
        for _ in 0..count.min(2) {
            let _ = self.buffers(6, m);
        }
        self.forced = false;
    }

    /// A read of the ROM or the RAM. The chip waits here while the
    /// console has the memory.
    fn read(&mut self, addr: u32, m: &mut Memory) -> Step<u8> {
        if addr & 0x80_0000 != 0 {
            return Ok(0);
        }
        if self.forced {
            return Ok(m.read(addr));
        }
        while let Some(&entry) = self.log.get(self.log_at) {
            match entry & KIND {
                READ => {
                    self.log_at += 1;
                    return Ok(entry as u8);
                }
                WAIT => {
                    self.log_at += 1;
                    self.waited(entry & !KIND, m);
                }
                _ => break,
            }
        }
        let ram = addr & 0xE0_0000 == 0x60_0000;
        if !self.has(ram) {
            self.log.truncate(self.log_at);
            self.log.push(WAIT);
            self.log_at = self.log.len();
            return Err(Stop::Waits(ram));
        }
        let value = m.read(addr);
        self.log.truncate(self.log_at);
        self.log.push(READ | value as u32);
        self.log_at = self.log.len();
        Ok(value)
    }

    /// A write to the RAM, which waits as a read does.
    fn write(&mut self, addr: u32, value: u8, m: &mut Memory) -> Step {
        if addr & 0xE0_0000 != 0x60_0000 {
            return Ok(());
        }
        if self.forced {
            m.write(addr, value);
            return Ok(());
        }
        while let Some(&entry) = self.log.get(self.log_at) {
            match entry & KIND {
                // Written the first time through.
                WRITE => {
                    self.log_at += 1;
                    return Ok(());
                }
                WAIT => {
                    self.log_at += 1;
                    self.waited(entry & !KIND, m);
                }
                _ => break,
            }
        }
        self.log.truncate(self.log_at);
        if !self.ran {
            self.log.push(WAIT);
            self.log_at = self.log.len();
            return Err(Stop::Waits(true));
        }
        m.write(addr, value);
        self.log.push(WRITE);
        self.log_at = self.log.len();
        Ok(())
    }

    /// A memory cycle: five ticks at the fast clock, six at the slow.
    fn access(&self) -> u32 {
        if self.clsr { 5 } else { 6 }
    }

    // ---- The buffers ----

    fn sync_rom_buffer(&mut self, m: &mut Memory) -> Step {
        if self.romcl > 0 {
            self.step(self.romcl, m)?;
        }
        Ok(())
    }

    fn read_rom_buffer(&mut self, m: &mut Memory) -> Step<u8> {
        self.sync_rom_buffer(m)?;
        Ok(self.romdr)
    }

    fn update_rom_buffer(&mut self) {
        self.sfr |= R;
        self.romcl = self.access();
    }

    fn sync_ram_buffer(&mut self, m: &mut Memory) -> Step {
        if self.ramcl > 0 {
            self.step(self.ramcl, m)?;
        }
        Ok(())
    }

    fn read_ram_buffer(&mut self, addr: u16, m: &mut Memory) -> Step<u8> {
        self.sync_ram_buffer(m)?;
        self.read(0x70_0000 + ((self.rambr as u32) << 16) + addr as u32, m)
    }

    fn write_ram_buffer(&mut self, addr: u16, value: u8, m: &mut Memory) -> Step {
        self.sync_ram_buffer(m)?;
        self.ramcl = self.access();
        self.ramar = addr;
        self.ramdr = value;
        Ok(())
    }

    // ---- The program ----

    fn read_opcode(&mut self, addr: u16, m: &mut Memory) -> Step<u8> {
        let found = match self.fetches.get(self.fetch_at) {
            Some(&found) => found,
            None => {
                let offset = addr.wrapping_sub(self.cbr) as usize;
                let hit = offset < 512 && self.cached[offset >> 4];
                let found = self.cbr as u32 | (self.pbr as u32) << 16 | (hit as u32) << 24;
                self.fetches.push(found);
                found
            }
        };
        self.fetch_at += 1;
        let (cbr, pbr, hit) = (found as u16, (found >> 16) as u8, found >> 24 != 0);
        let offset = addr.wrapping_sub(cbr) as usize;
        if offset < 512 {
            if !hit {
                let dp = offset & 0xFFF0;
                let sp = (pbr as u32) << 16 | (cbr.wrapping_add(dp as u16) & 0xFFF0) as u32;
                for i in 0..16 {
                    self.step(self.access(), m)?;
                    self.cache[dp + i] = self.read(sp + i as u32, m)?;
                }
                self.cached[offset >> 4] = true;
            } else {
                self.step(if self.clsr { 1 } else { 2 }, m)?;
            }
            return Ok(self.cache[offset]);
        }
        if pbr <= 0x5F {
            self.sync_rom_buffer(m)?;
        } else {
            self.sync_ram_buffer(m)?;
        }
        self.step(self.access(), m)?;
        self.read((self.pbr as u32) << 16 | addr as u32, m)
    }

    /// The next byte of the instruction being run.
    fn pipe(&mut self, m: &mut Memory) -> Step<u8> {
        let result = self.pipeline;
        self.r[15] = self.r[15].wrapping_add(1);
        self.pipeline = self.read_opcode(self.r[15], m)?;
        self.wrote_r15 = false;
        Ok(result)
    }

    fn flush_cache(&mut self) {
        self.cached = [false; 32];
    }

    // ---- Plotting ----

    fn color(&self, source: u8) -> u8 {
        if self.por & 0x04 != 0 {
            return self.colr & 0xF0 | source >> 4;
        }
        if self.por & 0x08 != 0 {
            return self.colr & 0xF0 | source & 0x0F;
        }
        source
    }

    fn plot(&mut self, x: u8, y: u8, m: &mut Memory) -> Step {
        if self.por & 0x01 == 0 {
            let clear = if self.depth == 3 && self.por & 0x08 == 0 { self.colr == 0 } else { self.colr & 0x0F == 0 };
            if clear {
                return Ok(());
            }
        }
        let mut color = self.colr;
        if self.por & 0x02 != 0 && self.depth != 3 {
            if (x ^ y) & 1 != 0 {
                color >>= 4;
            }
            color &= 0x0F;
        }
        let offset = ((y as u16) << 5) + (x as u16 >> 3);
        if offset != self.pixels[0].offset {
            self.flush_pixels(1, m)?;
            self.pixels[1] = self.pixels[0];
            self.pixels[0].pending = 0;
            self.pixels[0].offset = offset;
        }
        let x = (x & 7) ^ 7;
        self.pixels[0].data[x as usize] = color;
        self.pixels[0].pending |= 1 << x;
        if self.pixels[0].pending == 0xFF {
            self.flush_pixels(1, m)?;
            self.pixels[1] = self.pixels[0];
            self.pixels[0].pending = 0;
        }
        Ok(())
    }

    /// Where a tile's row is in the RAM, and how many bits a pixel has.
    fn tile_row(&self, x: u8, y: u8) -> (u32, u32) {
        let (x, y) = (x as u32, y as u32);
        let tile = match if self.por & 0x10 != 0 { 3 } else { self.height } {
            0 => ((x & 0xF8) << 1) + ((y & 0xF8) >> 3),
            1 => ((x & 0xF8) << 1) + ((x & 0xF8) >> 1) + ((y & 0xF8) >> 3),
            2 => ((x & 0xF8) << 1) + (x & 0xF8) + ((y & 0xF8) >> 3),
            _ => ((y & 0x80) << 2) + ((x & 0x80) << 1) + ((y & 0x78) << 1) + ((x & 0x78) >> 3),
        };
        let bpp = [2, 4, 4, 8][self.depth as usize];
        (0x70_0000 + tile * (bpp << 3) + ((self.scbr as u32) << 10) + (y & 7) * 2, bpp)
    }

    fn read_pixel(&mut self, x: u8, y: u8, m: &mut Memory) -> Step<u8> {
        self.flush_pixels(1, m)?;
        self.flush_pixels(0, m)?;
        let (addr, bpp) = self.tile_row(x, y);
        let x = (x & 7) ^ 7;
        let mut data = 0;
        for n in 0..bpp {
            let byte = ((n >> 1) << 4) + (n & 1);
            self.step(self.access(), m)?;
            data |= (self.read(addr + byte, m)? >> x & 1) << n;
        }
        Ok(data)
    }

    fn flush_pixels(&mut self, which: usize, m: &mut Memory) -> Step {
        let cache = self.pixels[which];
        if cache.pending == 0 {
            return Ok(());
        }
        let (addr, bpp) = self.tile_row((cache.offset << 3) as u8, (cache.offset >> 5) as u8);
        for n in 0..bpp {
            let byte = ((n >> 1) << 4) + (n & 1);
            let mut data = 0;
            for (x, pixel) in cache.data.iter().enumerate() {
                data |= (pixel >> n & 1) << x;
            }
            if cache.pending != 0xFF {
                self.step(self.access(), m)?;
                data &= cache.pending;
                data |= self.read(addr + byte, m)? & !cache.pending;
            }
            self.step(self.access(), m)?;
            self.write(addr + byte, data, m)?;
        }
        self.pixels[which].pending = 0;
        Ok(())
    }

    // ---- Instructions ----

    fn flag(&mut self, bit: u16, on: bool) {
        if on {
            self.sfr |= bit;
        } else {
            self.sfr &= !bit;
        }
    }

    fn alt1(&self) -> bool {
        self.sfr & ALT1 != 0
    }

    fn alt2(&self) -> bool {
        self.sfr & ALT2 != 0
    }

    fn carry(&self) -> u16 {
        (self.sfr & CY != 0) as u16
    }

    fn sr(&self) -> u16 {
        self.r[self.sreg]
    }

    fn set(&mut self, n: usize, value: u16) {
        self.r[n] = value;
        self.wrote_r14 |= n == 14;
        self.wrote_r15 |= n == 15;
    }

    /// Write the destination register, and the sign and zero flags from it.
    fn set_dr(&mut self, value: u16) {
        self.set(self.dreg, value);
    }

    fn sign_zero(&mut self, value: u16) {
        self.flag(S, value & 0x8000 != 0);
        self.flag(Z, value == 0);
    }

    fn result(&mut self, value: u16) {
        self.set_dr(value);
        self.sign_zero(value);
    }

    /// An instruction's end: the prefixes before it are used up.
    fn done(&mut self) {
        self.sfr &= !(B | ALT1 | ALT2);
        self.sreg = 0;
        self.dreg = 0;
    }

    /// The operand of an instruction that takes a register or, with ALT2,
    /// a number.
    fn operand(&self, n: usize) -> u16 {
        if self.alt2() { n as u16 } else { self.r[n] }
    }

    fn instruction(&mut self, opcode: u8, m: &mut Memory) -> Step {
        let n = (opcode & 15) as usize;
        match opcode {
            // STOP
            0x00 => {
                if self.cfgr & 0x80 == 0 {
                    self.sfr |= IRQ;
                    self.irq = true;
                }
                self.sfr &= !G;
                self.pipeline = 0x01;
                self.done();
            }
            // NOP
            0x01 => self.done(),
            // CACHE
            0x02 => {
                if self.cbr != self.r[15] & 0xFFF0 {
                    self.cbr = self.r[15] & 0xFFF0;
                    self.flush_cache();
                }
                self.done();
            }
            // LSR
            0x03 => {
                let sr = self.sr();
                self.flag(CY, sr & 1 != 0);
                self.result(sr >> 1);
                self.done();
            }
            // ROL
            0x04 => {
                let sr = self.sr();
                let value = sr << 1 | self.carry();
                self.flag(CY, sr & 0x8000 != 0);
                self.result(value);
                self.done();
            }
            // The branches, which leave the prefixes as they are.
            0x05..=0x0F => {
                let (s, ov, z, cy) = (self.sfr & S != 0, self.sfr & OV != 0, self.sfr & Z != 0, self.sfr & CY != 0);
                let take = match opcode {
                    0x05 => true,
                    0x06 => s == ov,
                    0x07 => s != ov,
                    0x08 => !z,
                    0x09 => z,
                    0x0A => !s,
                    0x0B => s,
                    0x0C => !cy,
                    0x0D => cy,
                    0x0E => !ov,
                    _ => ov,
                };
                let displacement = self.pipe(m)? as i8;
                if take {
                    self.set(15, self.r[15].wrapping_add(displacement as u16));
                }
            }
            // TO, or MOVE after WITH
            0x10..=0x1F => {
                if self.sfr & B == 0 {
                    self.dreg = n;
                } else {
                    self.set(n, self.sr());
                    self.done();
                }
            }
            // WITH
            0x20..=0x2F => {
                self.sreg = n;
                self.dreg = n;
                self.sfr |= B;
            }
            // STW, STB
            0x30..=0x3B => {
                self.ramaddr = self.r[n];
                let sr = self.sr();
                self.write_ram_buffer(self.ramaddr, sr as u8, m)?;
                if !self.alt1() {
                    self.write_ram_buffer(self.ramaddr ^ 1, (sr >> 8) as u8, m)?;
                }
                self.done();
            }
            // LOOP
            0x3C => {
                let value = self.r[12].wrapping_sub(1);
                self.set(12, value);
                self.sign_zero(value);
                if value != 0 {
                    self.set(15, self.r[13]);
                }
                self.done();
            }
            // ALT1, ALT2, ALT3
            0x3D => self.sfr = self.sfr & !B | ALT1,
            0x3E => self.sfr = self.sfr & !B | ALT2,
            0x3F => self.sfr = self.sfr & !B | ALT1 | ALT2,
            // LDW, LDB
            0x40..=0x4B => {
                self.ramaddr = self.r[n];
                let mut value = self.read_ram_buffer(self.ramaddr, m)? as u16;
                if !self.alt1() {
                    value |= (self.read_ram_buffer(self.ramaddr ^ 1, m)? as u16) << 8;
                }
                self.set_dr(value);
                self.done();
            }
            // PLOT, RPIX
            0x4C => {
                if !self.alt1() {
                    self.plot(self.r[1] as u8, self.r[2] as u8, m)?;
                    self.set(1, self.r[1].wrapping_add(1));
                } else {
                    let value = self.read_pixel(self.r[1] as u8, self.r[2] as u8, m)? as u16;
                    self.result(value);
                }
                self.done();
            }
            // SWAP
            0x4D => {
                self.result(self.sr().rotate_left(8));
                self.done();
            }
            // COLOR, CMODE
            0x4E => {
                if !self.alt1() {
                    self.colr = self.color(self.sr() as u8);
                } else {
                    self.por = self.sr() as u8 & 0x1F;
                }
                self.done();
            }
            // NOT
            0x4F => {
                self.result(!self.sr());
                self.done();
            }
            // ADD, ADC
            0x50..=0x5F => {
                let (sr, n) = (self.sr() as i32, self.operand(n) as i32);
                let r = sr + n + if self.alt1() { self.carry() as i32 } else { 0 };
                self.flag(OV, !(sr ^ n) & (n ^ r) & 0x8000 != 0);
                self.flag(S, r & 0x8000 != 0);
                self.flag(CY, r >= 0x1_0000);
                self.flag(Z, r as u16 == 0);
                self.set_dr(r as u16);
                self.done();
            }
            // SUB, SBC, CMP
            0x60..=0x6F => {
                let (alt1, alt2) = (self.alt1(), self.alt2());
                let sr = self.sr() as i32;
                let n = if !alt2 || alt1 { self.r[n] as i32 } else { n as i32 };
                let r = sr - n - if !alt2 && alt1 { 1 - self.carry() as i32 } else { 0 };
                self.flag(OV, (sr ^ n) & (sr ^ r) & 0x8000 != 0);
                self.flag(S, r & 0x8000 != 0);
                self.flag(CY, r >= 0);
                self.flag(Z, r as u16 == 0);
                if !alt2 || !alt1 {
                    self.set_dr(r as u16);
                }
                self.done();
            }
            // MERGE
            0x70 => {
                let value = self.r[7] & 0xFF00 | self.r[8] >> 8;
                self.set_dr(value);
                self.flag(OV, value & 0xC0C0 != 0);
                self.flag(S, value & 0x8080 != 0);
                self.flag(CY, value & 0xE0E0 != 0);
                self.flag(Z, value & 0xF0F0 != 0);
                self.done();
            }
            // AND, BIC
            0x71..=0x7F => {
                let n = self.operand(n);
                self.result(self.sr() & if self.alt1() { !n } else { n });
                self.done();
            }
            // MULT, UMULT
            0x80..=0x8F => {
                let (sr, n) = (self.sr(), self.operand(n));
                let value = if !self.alt1() { (sr as i8 as i16 * n as i8 as i16) as u16 } else { (sr & 0xFF) * (n & 0xFF) };
                self.result(value);
                self.done();
                if self.cfgr & 0x20 == 0 {
                    self.step(if self.clsr { 1 } else { 2 }, m)?;
                }
            }
            // SBK
            0x90 => {
                let sr = self.sr();
                self.write_ram_buffer(self.ramaddr, sr as u8, m)?;
                self.write_ram_buffer(self.ramaddr ^ 1, (sr >> 8) as u8, m)?;
                self.done();
            }
            // LINK
            0x91..=0x94 => {
                self.set(11, self.r[15].wrapping_add(n as u16));
                self.done();
            }
            // SEX
            0x95 => {
                self.result(self.sr() as i8 as u16);
                self.done();
            }
            // ASR, DIV2
            0x96 => {
                let sr = self.sr();
                self.flag(CY, sr & 1 != 0);
                // Dividing -1 by two gives 0, where the shift gives -1.
                let fix = (self.alt1() && sr == 0xFFFF) as u16;
                self.result(((sr as i16 >> 1) as u16).wrapping_add(fix));
                self.done();
            }
            // ROR
            0x97 => {
                let sr = self.sr();
                let value = self.carry() << 15 | sr >> 1;
                self.flag(CY, sr & 1 != 0);
                self.result(value);
                self.done();
            }
            // JMP, LJMP
            0x98..=0x9D => {
                if !self.alt1() {
                    self.set(15, self.r[n]);
                } else {
                    self.pbr = self.r[n] as u8 & 0x7F;
                    self.set(15, self.sr());
                    self.cbr = self.r[15] & 0xFFF0;
                    self.flush_cache();
                }
                self.done();
            }
            // LOB
            0x9E => {
                let value = self.sr() & 0xFF;
                self.set_dr(value);
                self.flag(S, value & 0x80 != 0);
                self.flag(Z, value == 0);
                self.done();
            }
            // FMULT, LMULT
            0x9F => {
                let product = (self.sr() as i16 as i32 * self.r[6] as i16 as i32) as u32;
                if self.alt1() {
                    self.set(4, product as u16);
                }
                self.result((product >> 16) as u16);
                self.flag(CY, product & 0x8000 != 0);
                self.done();
                self.step(if self.cfgr & 0x20 != 0 { 3 } else { 7 } * if self.clsr { 1 } else { 2 }, m)?;
            }
            // IBT, LMS, SMS
            0xA0..=0xAF => {
                if self.alt1() {
                    self.ramaddr = (self.pipe(m)? as u16) << 1;
                    let lo = self.read_ram_buffer(self.ramaddr, m)? as u16;
                    let hi = self.read_ram_buffer(self.ramaddr ^ 1, m)? as u16;
                    self.set(n, hi << 8 | lo);
                } else if self.alt2() {
                    self.ramaddr = (self.pipe(m)? as u16) << 1;
                    self.write_ram_buffer(self.ramaddr, self.r[n] as u8, m)?;
                    self.write_ram_buffer(self.ramaddr ^ 1, (self.r[n] >> 8) as u8, m)?;
                } else {
                    let value = self.pipe(m)? as i8 as u16;
                    self.set(n, value);
                }
                self.done();
            }
            // FROM, or MOVES after WITH
            0xB0..=0xBF => {
                if self.sfr & B == 0 {
                    self.sreg = n;
                } else {
                    let value = self.r[n];
                    self.result(value);
                    self.flag(OV, value & 0x80 != 0);
                    self.done();
                }
            }
            // HIB
            0xC0 => {
                let value = self.sr() >> 8;
                self.set_dr(value);
                self.flag(S, value & 0x80 != 0);
                self.flag(Z, value == 0);
                self.done();
            }
            // OR, XOR
            0xC1..=0xCF => {
                let n = self.operand(n);
                self.result(if !self.alt1() { self.sr() | n } else { self.sr() ^ n });
                self.done();
            }
            // INC
            0xD0..=0xDE => {
                let value = self.r[n].wrapping_add(1);
                self.set(n, value);
                self.sign_zero(value);
                self.done();
            }
            // GETC, RAMB, ROMB
            0xDF => {
                if !self.alt2() {
                    let byte = self.read_rom_buffer(m)?;
                    self.colr = self.color(byte);
                } else if !self.alt1() {
                    self.sync_ram_buffer(m)?;
                    self.rambr = self.sr() & 1 != 0;
                } else {
                    self.sync_rom_buffer(m)?;
                    self.rombr = self.sr() as u8 & 0x7F;
                }
                self.done();
            }
            // DEC
            0xE0..=0xEE => {
                let value = self.r[n].wrapping_sub(1);
                self.set(n, value);
                self.sign_zero(value);
                self.done();
            }
            // GETB, GETBH, GETBL, GETBS
            0xEF => {
                let byte = self.read_rom_buffer(m)? as u16;
                let sr = self.sr();
                let value = match (self.alt2(), self.alt1()) {
                    (false, false) => byte,
                    (false, true) => byte << 8 | sr & 0xFF,
                    (true, false) => sr & 0xFF00 | byte,
                    (true, true) => byte as u8 as i8 as u16,
                };
                self.set_dr(value);
                self.done();
            }
            // IWT, LM, SM
            0xF0..=0xFF => {
                if self.alt1() {
                    self.ramaddr = self.pipe(m)? as u16;
                    self.ramaddr |= (self.pipe(m)? as u16) << 8;
                    let lo = self.read_ram_buffer(self.ramaddr, m)? as u16;
                    let hi = self.read_ram_buffer(self.ramaddr ^ 1, m)? as u16;
                    self.set(n, hi << 8 | lo);
                } else if self.alt2() {
                    self.ramaddr = self.pipe(m)? as u16;
                    self.ramaddr |= (self.pipe(m)? as u16) << 8;
                    self.write_ram_buffer(self.ramaddr, self.r[n] as u8, m)?;
                    self.write_ram_buffer(self.ramaddr ^ 1, (self.r[n] >> 8) as u8, m)?;
                } else {
                    let lo = self.pipe(m)? as u16;
                    let hi = self.pipe(m)? as u16;
                    self.set(n, hi << 8 | lo);
                }
                self.done();
            }
        }
        Ok(())
    }

    // ---- The console's side ----

    /// A read of the chip's registers, at `$3000-$34FF`.
    pub fn read_io(&mut self, addr: u16) -> u8 {
        let value = self.read_register(addr);
        if self.mid_step {
            // What the read did, it did as well to the step that will be
            // gone through again.
            std::mem::swap(&mut self.state, &mut self.start);
            self.read_register(addr);
            std::mem::swap(&mut self.state, &mut self.start);
        }
        value
    }

    pub fn write_io(&mut self, addr: u16, value: u8) {
        self.write_register(addr, value);
        if self.mid_step {
            std::mem::swap(&mut self.state, &mut self.start);
            self.write_register(addr, value);
            std::mem::swap(&mut self.state, &mut self.start);
        }
    }

    fn read_register(&mut self, addr: u16) -> u8 {
        let addr = 0x3000 | addr & 0x3FF;
        match addr {
            0x3100..=0x32FF => self.cache[(addr - 0x3100).wrapping_add(self.cbr) as usize & 511],
            0x3000..=0x301F => (self.r[(addr as usize >> 1) & 15] >> ((addr & 1) << 3)) as u8,
            0x3030 => (self.sfr & 0x9F7E) as u8,
            0x3031 => {
                let value = ((self.sfr & 0x9F7E) >> 8) as u8;
                self.sfr &= !IRQ;
                self.irq = false;
                value
            }
            0x3034 => self.pbr,
            0x3036 => self.rombr,
            // The chip's version.
            0x303B => 0x04,
            0x303C => self.rambr as u8,
            0x303E => self.cbr as u8,
            0x303F => (self.cbr >> 8) as u8,
            _ => 0,
        }
    }

    fn write_register(&mut self, addr: u16, value: u8) {
        let addr = 0x3000 | addr & 0x3FF;
        match addr {
            0x3100..=0x32FF => {
                let at = (addr - 0x3100).wrapping_add(self.cbr) as usize & 511;
                self.cache[at] = value;
                if at & 15 == 15 {
                    self.cached[at >> 4] = true;
                }
            }
            0x3000..=0x301F => {
                let n = (addr as usize >> 1) & 15;
                let old = self.r[n];
                self.set(n, if addr & 1 == 0 { old & 0xFF00 | value as u16 } else { (value as u16) << 8 | old & 0xFF });
                if n == 14 {
                    self.update_rom_buffer();
                }
                // Writing the program counter's high byte starts it.
                if addr == 0x301F {
                    self.sfr |= G;
                }
            }
            0x3030 => {
                let running = self.sfr & G != 0;
                self.sfr = self.sfr & 0xFF00 | value as u16;
                if running && self.sfr & G == 0 {
                    self.cbr = 0;
                    self.flush_cache();
                }
            }
            0x3031 => self.sfr = (value as u16) << 8 | self.sfr & 0xFF,
            0x3033 => self.bramr = value & 1 != 0,
            0x3034 => {
                self.pbr = value & 0x7F;
                self.flush_cache();
            }
            0x3037 => self.cfgr = value & 0xA0,
            0x3038 => self.scbr = value,
            0x3039 => self.clsr = value & 1 != 0,
            0x303A => {
                self.height = (value >> 5 & 1) << 1 | value >> 2 & 1;
                self.ron = value & 0x10 != 0;
                self.ran = value & 0x08 != 0;
                self.depth = value & 3;
            }
            _ => {}
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        self.state.save(w);
        w.bytes(&self.cache);
        w.bool(self.mid_step);
        if self.mid_step {
            self.start.save(w);
            w.bool(self.idle_step);
            w.u8(match self.waiting {
                None => 0,
                Some(false) => 1,
                Some(true) => 2,
            });
            w.u32(self.done);
            w.u32(self.log.len() as u32);
            for &entry in &self.log {
                w.u32(entry);
            }
            w.u32(self.fetches.len() as u32);
            for &found in &self.fetches {
                w.u32(found);
            }
        }
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.state.load(r)?;
        r.bytes_into(&mut self.cache)?;
        self.mid_step = r.bool()?;
        self.waiting = None;
        self.log.clear();
        self.fetches.clear();
        if self.mid_step {
            self.start.load(r)?;
            self.idle_step = r.bool()?;
            self.waiting = match r.u8()? {
                0 => None,
                n => Some(n == 2),
            };
            self.done = r.u32()?;
            // A step reads and writes a few hundred bytes at the most.
            let count = r.u32()?.min(4096);
            for _ in 0..count {
                self.log.push(r.u32()?);
            }
            let count = r.u32()?.min(4096);
            for _ in 0..count {
                self.fetches.push(r.u32()?);
            }
        }
        Ok(())
    }
}

impl State {
    fn save(&self, w: &mut StateWriter) {
        for v in self.r {
            w.u16(v);
        }
        for v in [self.sfr, self.cbr, self.ramaddr, self.ramar, self.pixels[0].offset, self.pixels[1].offset] {
            w.u16(v);
        }
        for v in [self.pbr, self.rombr, self.scbr, self.height, self.depth, self.colr, self.por, self.cfgr, self.pipeline, self.romdr, self.ramdr, self.sreg as u8, self.dreg as u8, self.pixels[0].pending, self.pixels[1].pending] {
            w.u8(v);
        }
        for v in [self.wrote_r14, self.wrote_r15, self.rambr, self.ron, self.ran, self.bramr, self.clsr, self.irq] {
            w.bool(v);
        }
        w.u32(self.romcl);
        w.u32(self.ramcl);
        w.u64(self.clock as u64);
        for v in self.cached {
            w.bool(v);
        }
        w.bytes(&self.pixels[0].data);
        w.bytes(&self.pixels[1].data);
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let s = self;
        for v in &mut s.r {
            *v = r.u16()?;
        }
        let [pixels0, pixels1] = &mut s.pixels;
        for v in [&mut s.sfr, &mut s.cbr, &mut s.ramaddr, &mut s.ramar, &mut pixels0.offset, &mut pixels1.offset] {
            *v = r.u16()?;
        }
        let (mut sreg, mut dreg) = (0, 0);
        for v in [&mut s.pbr, &mut s.rombr, &mut s.scbr, &mut s.height, &mut s.depth, &mut s.colr, &mut s.por, &mut s.cfgr, &mut s.pipeline, &mut s.romdr, &mut s.ramdr, &mut sreg, &mut dreg, &mut pixels0.pending, &mut pixels1.pending] {
            *v = r.u8()?;
        }
        s.sreg = sreg as usize & 15;
        s.dreg = dreg as usize & 15;
        s.height &= 3;
        s.depth &= 3;
        for v in [&mut s.wrote_r14, &mut s.wrote_r15, &mut s.rambr, &mut s.ron, &mut s.ran, &mut s.bramr, &mut s.clsr, &mut s.irq] {
            *v = r.bool()?;
        }
        s.romcl = r.u32()?;
        s.ramcl = r.u32()?;
        s.clock = r.u64()? as i64;
        for v in &mut s.cached {
            *v = r.bool()?;
        }
        r.bytes_into(&mut s.pixels[0].data)?;
        r.bytes_into(&mut s.pixels[1].data)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run a program from the cache until it stops, and give the chip back.
    fn run(program: &[u8], setup: impl FnOnce(&mut SuperFx)) -> (SuperFx, Vec<u8>) {
        let rom = vec![0; 0x8000];
        let mut ram = vec![0; 0x8000];
        let mut fx = SuperFx::new(21_477_273, true);
        for (at, &byte) in program.iter().chain(&[0x00, 0x01]).enumerate() {
            fx.cache[at] = byte;
        }
        fx.cached = [true; 32];
        fx.write_io(0x303A, 0x18);
        setup(&mut fx);
        fx.write_io(0x301E, 0);
        fx.write_io(0x301F, 0);
        let mut m = Memory::new(&rom, &mut ram);
        for _ in 0..10_000 {
            fx.run(8, &mut m);
        }
        assert_eq!(fx.sfr & G, 0, "the program stopped");
        (fx, ram)
    }

    #[test]
    fn adds_with_the_carry_and_overflow_flags() {
        // IWT R1,#$7FFF; IWT R2,#1; WITH R1; ADD R2 (to R1)
        let (fx, _) = run(&[0xF1, 0xFF, 0x7F, 0xF2, 0x01, 0x00, 0x21, 0x52], |_| {});
        assert_eq!(fx.r[1], 0x8000);
        assert_eq!(fx.sfr & (OV | S | CY | Z), OV | S);
    }

    #[test]
    fn compares_without_storing() {
        // IBT R1,#5; IBT R2,#5; FROM R1; ALT3; CMP R2
        let (fx, _) = run(&[0xA1, 0x05, 0xA2, 0x05, 0xB1, 0x3F, 0x62], |_| {});
        assert_eq!(fx.r[0], 0);
        assert_eq!(fx.sfr & (Z | CY), Z | CY);
    }

    #[test]
    fn loops_until_r12_is_zero() {
        // IBT R12,#3; IWT R13,#5 (the INC's address); INC R1; LOOP; NOP
        let (fx, _) = run(&[0xAC, 0x03, 0xFD, 0x05, 0x00, 0xD1, 0x3C, 0x01], |_| {});
        // The byte after LOOP is run each time round as well: it was
        // already fetched.
        assert_eq!(fx.r[12], 0);
        assert_eq!(fx.r[1], 3);
    }

    #[test]
    fn stores_to_ram_a_few_ticks_later() {
        // IWT R1,#$1234; IWT R2,#$0100; FROM R1; STW (R2)
        let (_, ram) = run(&[0xF1, 0x34, 0x12, 0xF2, 0x00, 0x01, 0xB1, 0x32], |_| {});
        assert_eq!(ram[0x100..0x102], [0x34, 0x12]);
    }

    #[test]
    fn plots_a_row_of_a_tile() {
        // IBT R0,#3; COLOR; then PLOT eight times at (0,0) onward, and
        // RPIX, which writes out what the plots left waiting.
        let mut program = vec![0xA0, 0x03, 0x4E];
        program.extend([0x4C; 8]);
        program.extend([0x3D, 0x4C]);
        let (fx, ram) = run(&program, |_| {});
        assert_eq!(fx.r[1], 8);
        // Two bits a pixel: color 3 sets both planes of the row.
        assert_eq!(ram[..2], [0xFF, 0xFF]);
    }

    #[test]
    fn stopping_asks_for_an_interrupt_until_the_status_is_read() {
        let (mut fx, _) = run(&[], |_| {});
        assert!(fx.irq());
        assert_eq!(fx.read_io(0x3031) & 0x80, 0x80);
        assert!(!fx.irq());
        let (fx, _) = run(&[], |fx| fx.write_io(0x3037, 0x80));
        assert!(!fx.irq());
    }

    #[test]
    fn waits_for_memory_the_console_has() {
        // IWT R1,#$1234; IWT R2,#$0100; FROM R1; STW (R2); STOP; NOP
        let rom = vec![0; 0x8000];
        let mut ram = vec![0; 0x8000];
        let mut fx = SuperFx::new(21_477_273, true);
        let program = [0xF1, 0x34, 0x12, 0xF2, 0x00, 0x01, 0xB1, 0x32, 0x00, 0x01];
        fx.cache[..program.len()].copy_from_slice(&program);
        fx.cached = [true; 32];
        // The chip has the ROM and not the RAM.
        fx.write_io(0x303A, 0x10);
        fx.write_io(0x301F, 0);
        fx.run(10_000, &mut Memory::new(&rom, &mut ram));
        assert_eq!(ram[0x100..0x102], [0, 0]);
        assert_ne!(fx.sfr & G, 0, "still waiting to store");
        fx.write_io(0x303A, 0x18);
        fx.run(10_000, &mut Memory::new(&rom, &mut ram));
        assert_eq!(ram[0x100..0x102], [0x34, 0x12]);
        assert_eq!(fx.sfr & G, 0);
    }

    #[test]
    fn a_fetch_under_way_keeps_to_the_cache_when_the_console_stops_the_chip() {
        // IBT R1,#0; INC R1; BRA to the INC; NOP: all from the cache.
        let rom = vec![0; 0x8000];
        let mut ram = vec![0; 0x8000];
        let mut fx = SuperFx::new(21_477_273, true);
        let program = [0xA1, 0x00, 0xD1, 0x05, 0xFD, 0x01];
        fx.cache[..program.len()].copy_from_slice(&program);
        fx.cached = [true; 32];
        fx.write_io(0x303A, 0x18);
        fx.write_io(0x301F, 0);
        let mut m = Memory::new(&rom, &mut ram);
        fx.run(200, &mut m);
        // A tick at a time until a fetch is broken off part way.
        for _ in 0..8 {
            if fx.mid_step {
                break;
            }
            fx.run(1, &mut m);
        }
        assert!(fx.mid_step);
        // The stop empties the cache. The fetch already found its byte
        // there, and doesn't go and fill the row again from the ROM.
        fx.write_io(0x3030, 0);
        fx.run(1_000, &mut m);
        assert_eq!(fx.sfr & G, 0);
        assert!(!fx.mid_step);
        assert!(!fx.cached[0]);
    }

    #[test]
    fn a_state_saved_mid_program_carries_on_the_same() {
        let rom = vec![0; 0x8000];
        let (mut ram, mut ram2) = (vec![0; 0x8000], vec![0; 0x8000]);
        let mut fx = SuperFx::new(21_477_273, true);
        let program = [0xAC, 0x40, 0xFD, 0x05, 0x00, 0xD1, 0x3C, 0x01, 0xB1, 0x32, 0x00, 0x01];
        fx.cache[..program.len()].copy_from_slice(&program);
        fx.cached = [true; 32];
        fx.write_io(0x303A, 0x18);
        fx.write_io(0x301F, 0);
        fx.run(100, &mut Memory::new(&rom, &mut ram));
        let mut w = StateWriter::new();
        fx.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut other = SuperFx::new(21_477_273, true);
        other.load_state(&mut StateReader::new(&bytes)).unwrap();
        ram2.copy_from_slice(&ram);
        fx.run(5_000, &mut Memory::new(&rom, &mut ram));
        other.run(5_000, &mut Memory::new(&rom, &mut ram2));
        assert_eq!(fx.r, other.r);
        assert_eq!(fx.sfr, other.sfr);
        assert_eq!(ram, ram2);
        assert_eq!(fx.r[1], 0x40);
    }
}
