//! The CX4, in Mega Man X2 and X3: Hitachi's HG51B169, a 24-bit signal
//! processor at 20 MHz that runs programs out of the game's own ROM, a
//! page of 256 instructions at a time, with a table of 1,024 numbers of
//! its own to help with the trigonometry. The games draw their wireframes
//! and turn and scale their sprites with it.
//!
//! After bsnes's (`processor/hg51b` and `sfc/coprocessor/hitachidsp`,
//! GPL-3.0-or-later). bsnes runs the chip beside the console as a thread
//! that stops wherever the chip's clock passes the console's; here the
//! same stops are kept by doing the chip's work in pieces, each ending
//! where the chip spends time.

use tessera_core::{StateError, StateReader, StateWriter};

use crate::cart::Cart;

/// The chip's crystal.
const RATE: i64 = 20_000_000;
const M24: u32 = 0xFF_FFFF;
/// The table's file: 1,024 numbers of three bytes.
pub const TABLE_BYTES: usize = 0xC00;

/// The cartridge's memories, as the chip reaches them.
pub struct Mem<'a> {
    pub rom: &'a [u8],
    pub ram: &'a mut [u8],
}

/// What the chip does when it next has time.
#[derive(Clone, Copy, PartialEq)]
enum Task {
    /// Whatever its state calls for.
    Main,
    /// A timed pause is over.
    Wake,
    /// The byte of a page being loaded has been waited for.
    Load,
    /// A copy's byte has been waited for, to read and then to write.
    CopyRead,
    CopyWrite,
    /// The instruction fetched is to be carried out.
    Run,
}

/// What follows a page being found or loaded.
#[derive(Clone, Copy, PartialEq)]
enum Then {
    /// Nothing: the console asked for the page.
    Main,
    /// The next instruction is fetched from it.
    Fetch,
    /// The program ran onto it, before an instruction or after one that
    /// skips the next.
    Run,
    Skip,
}

#[derive(Clone)]
pub struct Cx4 {
    table: Vec<u32>,
    loaded: bool,
    /// The chip's own memory, which the console sees too.
    data: Vec<u8>,
    /// The two pages of program it holds.
    program: [[u16; 256]; 2],
    stack: [u32; 8],

    pb: u16,
    pc: u8,
    n: bool,
    z: bool,
    c: bool,
    v: bool,
    /// The chip's own word that it has finished.
    i: bool,
    a: u32,
    p: u16,
    mul: u64,
    mdr: u32,
    rom_buf: u32,
    ram_buf: u32,
    mar: u32,
    dpr: u32,
    gpr: [u32; 16],

    lock: bool,
    halt: bool,
    /// Whether finishing is kept from the console's interrupt line.
    irq_off: bool,
    one_rom: bool,
    vector: [u8; 32],
    wait_rom: u8,
    wait_ram: u8,
    suspend: bool,
    suspend_time: u8,
    cache_on: bool,
    page: usize,
    preload: bool,
    cache_lock: [bool; 2],
    cache_addr: [u32; 2],
    cache_base: u32,
    cache_pb: u16,
    cache_pc: u8,
    copy_on: bool,
    copy_source: u32,
    copy_target: u32,
    copy_length: u16,
    bus_on: bool,
    bus_reading: bool,
    bus_writing: bool,
    bus_pending: u8,
    bus_address: u32,

    /// The interrupt line to the console.
    line: bool,
    task: Task,
    then: Then,
    op: u16,
    load_at: u16,
    load_addr: u32,
    copy_at: u32,
    copy_byte: u8,
    /// How far ahead of the console the chip is, in ticks of the two
    /// clocks multiplied together.
    clock: i64,
    console_rate: i64,
}

impl Cx4 {
    pub fn new(console_rate: u32) -> Self {
        Self {
            table: vec![0; 1024],
            loaded: false,
            data: vec![0; 0xC00],
            program: [[0; 256]; 2],
            stack: [0; 8],
            pb: 0,
            pc: 0,
            n: false,
            z: false,
            c: false,
            v: false,
            i: false,
            a: 0,
            p: 0,
            mul: 0,
            mdr: 0,
            rom_buf: 0,
            ram_buf: 0,
            mar: 0,
            dpr: 0,
            gpr: [0; 16],
            lock: false,
            halt: true,
            irq_off: false,
            one_rom: true,
            vector: [0; 32],
            wait_rom: 3,
            wait_ram: 3,
            suspend: false,
            suspend_time: 0,
            cache_on: false,
            page: 0,
            preload: false,
            cache_lock: [false; 2],
            cache_addr: [0; 2],
            cache_base: 0,
            cache_pb: 0,
            cache_pc: 0,
            copy_on: false,
            copy_source: 0,
            copy_target: 0,
            copy_length: 0,
            bus_on: false,
            bus_reading: false,
            bus_writing: false,
            bus_pending: 0,
            bus_address: 0,
            line: false,
            task: Task::Main,
            then: Then::Main,
            op: 0,
            load_at: 0,
            load_addr: 0,
            copy_at: 0,
            copy_byte: 0,
            clock: 0,
            console_rate: console_rate as i64,
        }
    }

    pub fn loaded(&self) -> bool {
        self.loaded
    }

    /// Give the chip its table, from the file of it.
    pub fn set_table(&mut self, file: &[u8]) -> Result<(), String> {
        if file.len() != TABLE_BYTES {
            return Err(format!("cx4.rom is {} bytes, and the chip's table is {TABLE_BYTES}", file.len()));
        }
        for (word, &[a, b, c]) in self.table.iter_mut().zip(file.as_chunks().0) {
            *word = u32::from_le_bytes([a, b, c, 0]);
        }
        self.loaded = true;
        Ok(())
    }

    /// The power coming on, or the reset button: the registers start
    /// over, and the memories keep what they have.
    pub fn power(&mut self) {
        let mut fresh = Self::new(self.console_rate as u32);
        fresh.loaded = self.loaded;
        std::mem::swap(&mut fresh.table, &mut self.table);
        std::mem::swap(&mut fresh.data, &mut self.data);
        fresh.program = self.program;
        fresh.stack = self.stack;
        *self = fresh;
    }

    pub fn set_console_rate(&mut self, rate: u32) {
        self.console_rate = rate as i64;
    }

    /// Whether the chip is doing anything: an idle one stays as it is
    /// until the console writes to it.
    pub fn running(&self) -> bool {
        self.cache_on || self.copy_on || self.bus_pending != 0 || !self.halt
    }

    /// Whether the chip has the cartridge's bus, and the console finds
    /// nothing in the ROM.
    pub fn busy(&self) -> bool {
        self.cache_on || self.copy_on || self.bus_pending != 0
    }

    /// Whether the chip is asking the console for an interrupt.
    pub fn irq(&self) -> bool {
        self.line
    }

    /// The console's clock went on by this many ticks: catch up with it.
    pub fn run(&mut self, clocks: u64, m: &mut Mem) {
        if !self.loaded {
            return;
        }
        self.clock -= clocks as i64 * RATE;
        while self.clock < 0 {
            // With nothing to do, the time just passes.
            let idle = self.lock || if self.suspend { self.suspend_time == 0 } else { !self.cache_on && !self.copy_on && self.halt };
            if self.task == Task::Main && idle {
                let ticks = (-self.clock + self.console_rate - 1) / self.console_rate;
                self.step(ticks as u32, m);
            } else {
                self.piece(m);
            }
        }
    }

    /// One piece of work: up to where the chip next spends time.
    fn piece(&mut self, m: &mut Mem) {
        match std::mem::replace(&mut self.task, Task::Main) {
            Task::Main => {
                if self.lock {
                    self.step(1, m);
                } else if self.suspend {
                    if self.suspend_time == 0 {
                        return self.step(1, m);
                    }
                    self.task = Task::Wake;
                    self.step(self.suspend_time as u32, m);
                } else if self.cache_on {
                    self.find_page(Then::Main, m);
                } else if self.copy_on {
                    self.copy_at = 0;
                    self.copy(m);
                } else if self.halt {
                    self.step(1, m);
                } else {
                    self.find_page(Then::Fetch, m);
                }
            }
            Task::Wake => {
                self.suspend_time = 0;
                self.suspend = false;
            }
            Task::Load => {
                let value = self.read(self.load_addr, m) as u16;
                self.load_addr = (self.load_addr + 1) & M24;
                let word = &mut self.program[self.page][self.load_at as usize >> 1];
                *word = if self.load_at & 1 == 0 { value } else { *word | value << 8 };
                self.load_at += 1;
                if self.load_at < 512 {
                    self.load(m);
                } else {
                    self.cache_on = false;
                    self.found(self.then, true, m);
                }
            }
            Task::CopyRead => {
                self.copy_byte = self.read((self.copy_source + self.copy_at) & M24, m);
                self.task = Task::CopyWrite;
                self.step(self.wait((self.copy_target + self.copy_at) & M24), m);
            }
            Task::CopyWrite => {
                self.write((self.copy_target + self.copy_at) & M24, self.copy_byte, m);
                self.copy_at += 1;
                self.copy(m);
            }
            Task::Run => self.instruction(self.op, m),
        }
    }

    /// Time passing for the chip, and with it the wait for a byte it
    /// asked the cartridge for.
    fn step(&mut self, ticks: u32, m: &mut Mem) {
        if self.bus_on {
            if self.bus_pending as u32 > ticks {
                self.bus_pending -= ticks as u8;
            } else {
                self.bus_on = false;
                self.bus_pending = 0;
                if std::mem::take(&mut self.bus_reading) {
                    self.mdr = self.read(self.bus_address, m) as u32;
                }
                if std::mem::take(&mut self.bus_writing) {
                    self.write(self.bus_address, self.mdr as u8, m);
                }
            }
        }
        self.clock += ticks as i64 * self.console_rate;
    }

    /// The chip stops, and says so.
    fn stop(&mut self) {
        self.halt = true;
        if !self.irq_off {
            self.i = true;
            self.line = true;
        }
    }

    /// How long a byte takes to come from an address.
    fn wait(&self, addr: u32) -> u32 {
        if rom_at(addr).is_some() {
            1 + self.wait_rom as u32
        } else if ram_at(addr).is_some() {
            1 + self.wait_ram as u32
        } else {
            0
        }
    }

    // ---- the program's pages ----

    /// Find the page the program bank names among the two held, or load
    /// it.
    fn find_page(&mut self, then: Then, m: &mut Mem) {
        let addr = (self.cache_base + self.pb as u32 * 512) & M24;
        if !self.preload {
            if self.cache_addr[self.page] == addr {
                self.cache_on = false;
                return self.found(then, true, m);
            }
            self.page ^= 1;
            if self.cache_addr[self.page] == addr {
                self.cache_on = false;
                return self.found(then, true, m);
            }
            if self.cache_lock[self.page] {
                self.page ^= 1;
            }
            if self.cache_lock[self.page] {
                self.cache_on = false;
                return self.found(then, false, m);
            }
        }
        self.preload = false;
        self.cache_addr[self.page] = addr;
        (self.load_at, self.load_addr, self.then) = (0, addr, then);
        self.load(m);
    }

    /// Wait for the next byte of the page.
    fn load(&mut self, m: &mut Mem) {
        self.task = Task::Load;
        self.step(self.wait(self.load_addr), m);
    }

    fn found(&mut self, then: Then, ok: bool, m: &mut Mem) {
        match then {
            Then::Main => {}
            Then::Fetch => {
                if !ok {
                    return self.stop();
                }
                self.op = self.program[self.page][self.pc as usize];
                self.advance(Then::Run, m);
            }
            Then::Run | Then::Skip => {
                if !ok {
                    self.stop();
                }
                self.advanced(then, m);
            }
        }
    }

    /// On to the next instruction, which may be on the next page.
    fn advance(&mut self, then: Then, m: &mut Mem) {
        self.pc = self.pc.wrapping_add(1);
        if self.pc == 0 {
            if self.page == 1 {
                self.stop();
            } else {
                self.page = 1;
                if self.cache_lock[1] {
                    self.stop();
                } else {
                    self.pb = self.p;
                    return self.find_page(then, m);
                }
            }
        }
        self.advanced(then, m);
    }

    fn advanced(&mut self, then: Then, m: &mut Mem) {
        if then == Then::Run {
            self.task = Task::Run;
        }
        self.step(1, m);
    }

    /// The console's copy between the cartridge's memories.
    fn copy(&mut self, m: &mut Mem) {
        if self.copy_at >= self.copy_length as u32 {
            self.copy_on = false;
            return;
        }
        let (source, target) = ((self.copy_source + self.copy_at) & M24, (self.copy_target + self.copy_at) & M24);
        if rom_at(source).is_some() && rom_at(target).is_some() || ram_at(source).is_some() && ram_at(target).is_some() {
            self.lock = true;
            return;
        }
        self.task = Task::CopyRead;
        self.step(self.wait(source), m);
    }

    // ---- the chip's own reach into the cartridge ----

    fn read(&self, addr: u32, m: &Mem) -> u8 {
        if let Some(at) = rom_at(addr) {
            m.rom[Cart::mirror(at, m.rom.len())]
        } else if let Some(at) = ram_at(addr) {
            if m.ram.is_empty() { 0 } else { m.ram[Cart::mirror(at, m.ram.len())] }
        } else if addr & 0x40_E000 == 0x6000 {
            if addr & 0xC00 != 0xC00 { self.read_data(addr as u16) } else { self.read_io(addr as u16) }
        } else {
            0
        }
    }

    fn write(&mut self, addr: u32, value: u8, m: &mut Mem) {
        if rom_at(addr).is_some() {
        } else if let Some(at) = ram_at(addr) {
            if !m.ram.is_empty() {
                m.ram[Cart::mirror(at, m.ram.len())] = value;
            }
        } else if addr & 0x40_E000 == 0x6000 {
            if addr & 0xC00 != 0xC00 { self.write_data(addr as u16, value) } else { self.write_io(addr as u16, value) }
        }
    }

    // ---- what the console sees at $6000 to $7FFF ----

    /// The chip's memory, at $6000 to $6BFF and again at $7000.
    pub fn read_data(&self, addr: u16) -> u8 {
        self.data.get(addr as usize & 0xFFF).copied().unwrap_or(0)
    }

    pub fn write_data(&mut self, addr: u16, value: u8) {
        if let Some(byte) = self.data.get_mut(addr as usize & 0xFFF) {
            *byte = value;
        }
    }

    /// The registers, at $7C00 to $7FFF and again at $6C00.
    pub fn read_io(&self, addr: u16) -> u8 {
        let addr = 0x7C00 | addr & 0x3FF;
        match addr {
            0x7F40 => self.copy_source as u8,
            0x7F41 => (self.copy_source >> 8) as u8,
            0x7F42 => (self.copy_source >> 16) as u8,
            0x7F43 => self.copy_length as u8,
            0x7F44 => (self.copy_length >> 8) as u8,
            0x7F45 => self.copy_target as u8,
            0x7F46 => (self.copy_target >> 8) as u8,
            0x7F47 => (self.copy_target >> 16) as u8,
            0x7F48 => self.page as u8,
            0x7F49 => self.cache_base as u8,
            0x7F4A => (self.cache_base >> 8) as u8,
            0x7F4B => (self.cache_base >> 16) as u8,
            0x7F4C => self.cache_lock[0] as u8 | (self.cache_lock[1] as u8) << 1,
            0x7F4D => self.cache_pb as u8,
            0x7F4E => (self.cache_pb >> 8) as u8,
            0x7F4F => self.cache_pc,
            0x7F50 => self.wait_ram | self.wait_rom << 4,
            0x7F51 => self.irq_off as u8,
            0x7F52 => self.one_rom as u8,
            0x7F53..=0x7F57 | 0x7F59 | 0x7F5B..=0x7F5F => self.suspend as u8 | (self.i as u8) << 1 | (self.running() as u8) << 6 | (self.busy() as u8) << 7,
            0x7F60..=0x7F7F => self.vector[addr as usize & 0x1F],
            0x7F80..=0x7FAF | 0x7FC0..=0x7FEF => {
                let at = addr as usize & 0x3F;
                (self.gpr[at / 3] >> (at % 3 * 8)) as u8
            }
            _ => 0,
        }
    }

    pub fn write_io(&mut self, addr: u16, value: u8) {
        fn set(word: &mut u32, byte: u32, value: u8) {
            *word = *word & !(0xFF << (byte * 8)) | (value as u32) << (byte * 8);
        }
        let addr = 0x7C00 | addr & 0x3FF;
        match addr {
            0x7F40..=0x7F42 => set(&mut self.copy_source, addr as u32 - 0x7F40, value),
            0x7F43 => self.copy_length = self.copy_length & 0xFF00 | value as u16,
            0x7F44 => self.copy_length = self.copy_length & 0x00FF | (value as u16) << 8,
            0x7F45..=0x7F47 => {
                set(&mut self.copy_target, addr as u32 - 0x7F45, value);
                // The last byte of the three starts the copy.
                if addr == 0x7F47 && self.halt {
                    self.copy_on = true;
                }
            }
            0x7F48 => {
                self.page = value as usize & 1;
                if self.halt {
                    self.pb = self.cache_pb;
                    self.preload = true;
                    self.cache_on = true;
                }
            }
            0x7F49..=0x7F4B => set(&mut self.cache_base, addr as u32 - 0x7F49, value),
            0x7F4C => self.cache_lock = [value & 1 != 0, value & 2 != 0],
            0x7F4D => self.cache_pb = self.cache_pb & 0xFF00 | value as u16,
            0x7F4E => self.cache_pb = self.cache_pb & 0x00FF | (value as u16 & 0x7F) << 8,
            0x7F4F => {
                self.cache_pc = value;
                // And this starts the program.
                if self.halt {
                    self.halt = false;
                    self.pb = self.cache_pb;
                    self.pc = self.cache_pc;
                }
            }
            0x7F50 => (self.wait_ram, self.wait_rom) = (value & 7, value >> 4 & 7),
            0x7F51 => {
                self.irq_off = value & 1 != 0;
                if self.irq_off {
                    self.i = false;
                    self.line = false;
                }
            }
            0x7F52 => self.one_rom = value & 1 != 0,
            0x7F53 => {
                self.lock = false;
                self.halt = true;
            }
            0x7F55..=0x7F5C => {
                self.suspend = true;
                self.suspend_time = (addr - 0x7F55) as u8 * 32;
            }
            0x7F5D => self.suspend = false,
            // The line to the console stays as it is.
            0x7F5E => self.i = false,
            0x7F60..=0x7F7F => self.vector[addr as usize & 0x1F] = value,
            0x7F80..=0x7FAF | 0x7FC0..=0x7FEF => {
                let at = addr as usize & 0x3F;
                set(&mut self.gpr[at / 3], at as u32 % 3, value);
            }
            _ => {}
        }
    }

    // ---- the instructions ----

    fn read_register(&mut self, reg: u16) -> u32 {
        match reg & 0x7F {
            0x01 => (self.mul >> 24) as u32 & M24,
            0x02 => self.mul as u32 & M24,
            0x03 => self.mdr,
            0x08 => self.rom_buf,
            0x0C => self.ram_buf,
            0x13 => self.mar,
            0x1C => self.dpr,
            0x20 => self.pc as u32,
            0x28 => self.p as u32,
            n @ (0x2E | 0x2F) => {
                // Ask the cartridge for the byte at MAR: it comes later.
                (self.bus_on, self.bus_reading) = (true, true);
                self.bus_pending = if n == 0x2E { self.wait_rom } else { self.wait_ram };
                self.bus_address = self.mar;
                0
            }
            0x50 => 0x00_0000,
            0x51 => 0xFF_FFFF,
            0x52 => 0x00_FF00,
            0x53 => 0xFF_0000,
            0x54 => 0x00_FFFF,
            0x55 => 0xFF_FF00,
            0x56 => 0x80_0000,
            0x57 => 0x7F_FFFF,
            0x58 => 0x00_8000,
            0x59 => 0x00_7FFF,
            0x5A => 0xFF_7FFF,
            0x5B => 0xFF_FF7F,
            0x5C => 0x01_0000,
            0x5D => 0xFE_FFFF,
            0x5E => 0x00_0100,
            0x5F => 0x00_FEFF,
            n @ 0x60..=0x7F => self.gpr[n as usize & 15],
            _ => 0,
        }
    }

    fn write_register(&mut self, reg: u16, value: u32) {
        match reg & 0x7F {
            0x01 => self.mul = self.mul & 0xFF_FFFF | (value as u64) << 24,
            0x02 => self.mul = self.mul & !0xFF_FFFF | value as u64,
            0x03 => self.mdr = value,
            0x08 => self.rom_buf = value,
            0x0C => self.ram_buf = value,
            0x13 => self.mar = value,
            0x1C => self.dpr = value,
            0x20 => self.pc = value as u8,
            0x28 => self.p = value as u16 & 0x7FFF,
            n @ (0x2E | 0x2F) => {
                (self.bus_on, self.bus_writing) = (true, true);
                self.bus_pending = if n == 0x2E { self.wait_rom } else { self.wait_ram };
                self.bus_address = self.mar;
            }
            n @ 0x60..=0x7F => self.gpr[n as usize & 15] = value,
            _ => {}
        }
    }

    fn nz(&mut self, value: u32) -> u32 {
        let value = value & M24;
        self.n = value & 0x80_0000 != 0;
        self.z = value == 0;
        value
    }

    fn add(&mut self, x: u32, y: u32) -> u32 {
        let z = x + y;
        self.c = z > M24;
        self.v = !(x ^ y) & (x ^ z) & 0x80_0000 != 0;
        self.nz(z)
    }

    fn sub(&mut self, x: u32, y: u32) -> u32 {
        let z = x.wrapping_sub(y);
        self.c = x >= y;
        self.v = !(x ^ y) & (x ^ z) & 0x80_0000 != 0;
        self.nz(z)
    }

    fn data_at(addr: u32) -> usize {
        let addr = addr as usize & 0xFFF;
        if addr >= 0xC00 { addr - 0x400 } else { addr }
    }

    fn instruction(&mut self, op: u16, m: &mut Mem) {
        let imm = op as u32 & 0xFF;
        let sub = op >> 8 & 3;
        // The second operand: a register's value, or the number in the
        // instruction, by the instruction's lowest bit of six.
        let operand = |chip: &mut Self| if op & 0x400 == 0 { chip.read_register(op) } else { imm };
        // The accumulator, shifted as the arithmetic asks.
        let shifted = (self.a << [0, 1, 8, 16][sub as usize]) & M24;
        match op >> 10 {
            // Jumps and calls, on a flag or always; the far ones change
            // the page too.
            n @ (0x02..=0x06 | 0x0A..=0x0E) => {
                let take = match n & 7 {
                    2 => true,
                    3 => self.z,
                    4 => self.c,
                    5 => self.n,
                    _ => self.v,
                };
                if take {
                    if n >= 0x0A {
                        self.stack.copy_within(0..7, 1);
                        self.stack[0] = (self.pb as u32) << 8 | self.pc as u32;
                    }
                    if op & 0x200 != 0 {
                        self.pb = self.p;
                    }
                    self.pc = imm as u8;
                    self.step(2, m);
                }
            }
            // Wait for the byte asked of the cartridge.
            0x07 => {
                if self.bus_on {
                    self.step(self.bus_pending as u32, m);
                }
            }
            // Skip the next instruction on a flag.
            0x09 => {
                let flag = [self.v, self.c, self.z, self.n][sub as usize];
                if flag == (op & 1 != 0) {
                    self.advance(Then::Skip, m);
                }
            }
            0x0F => {
                let to = self.stack[0];
                self.stack.copy_within(1..8, 0);
                self.stack[7] = 0;
                self.pb = (to >> 8) as u16 & 0x7FFF;
                self.pc = to as u8;
                self.step(2, m);
            }
            0x10 => self.mar = (self.mar + 1) & M24,
            // Compare, either way round.
            0x12 | 0x13 => {
                let y = operand(self);
                self.sub(y, shifted);
            }
            0x14 | 0x15 => {
                let y = operand(self);
                self.sub(shifted, y);
            }
            // Sign-extend a byte or a word.
            0x16 if sub == 1 => self.a = self.nz(self.a as u8 as i8 as u32),
            0x16 if sub == 2 => self.a = self.nz(self.a as u16 as i16 as u32),
            // Loads.
            0x18 | 0x19 => {
                let value = if sub == 3 && op & 0x400 == 0 { self.gpr[op as usize & 15] } else { operand(self) };
                match sub {
                    0 => self.a = value,
                    1 => self.mdr = value,
                    2 => self.mar = value,
                    _ => self.p = value as u16 & 0x7FFF,
                }
            }
            // A byte of the chip's memory into the buffer.
            0x1A | 0x1B if sub < 3 => {
                let addr = if op & 0x400 == 0 { self.a } else { self.dpr + imm };
                let byte = self.data[Self::data_at(addr)] as u32;
                self.ram_buf = self.ram_buf & !(0xFF << (sub * 8)) | byte << (sub * 8);
            }
            0x1C => self.rom_buf = self.table[self.a as usize & 0x3FF],
            0x1D => self.rom_buf = self.table[op as usize & 0x3FF],
            0x1F if sub == 0 => self.p = self.p & 0x7F00 | imm as u16,
            0x1F if sub == 1 => self.p = self.p & 0x00FF | (imm as u16 & 0x7F) << 8,
            0x20 | 0x21 => {
                let y = operand(self);
                self.a = self.add(shifted, y);
            }
            0x22 | 0x23 => {
                let y = operand(self);
                self.a = self.sub(y, shifted);
            }
            0x24 | 0x25 => {
                let y = operand(self);
                self.a = self.sub(shifted, y);
            }
            0x26 | 0x27 => {
                let y = operand(self);
                let signed = |x: u32| ((x << 8) as i32 >> 8) as i64;
                self.mul = (signed(self.a) * signed(y)) as u64 & 0xFFFF_FFFF_FFFF;
            }
            0x28 | 0x29 => {
                let y = operand(self);
                self.a = self.nz(!shifted ^ y);
            }
            0x2A | 0x2B => {
                let y = operand(self);
                self.a = self.nz(shifted ^ y);
            }
            0x2C | 0x2D => {
                let y = operand(self);
                self.a = self.nz(shifted & y);
            }
            0x2E | 0x2F => {
                let y = operand(self);
                self.a = self.nz(shifted | y);
            }
            // Shifts and the turn, by up to 24 places.
            n @ 0x30..=0x37 => {
                let by = operand(self) & 31;
                let by = if by > 24 { 0 } else { by };
                let a = self.a as u64;
                let value = match n >> 1 & 3 {
                    0 => a >> by,
                    1 => (((self.a << 8) as i32 >> 8) >> by) as u64,
                    2 => a >> by | a << (24 - by),
                    _ => a << by,
                };
                self.a = self.nz(value as u32);
            }
            // Stores.
            0x38 if sub == 0 => self.write_register(op, self.a),
            0x38 if sub == 1 => self.write_register(op, self.mdr),
            // A byte of the buffer into the chip's memory.
            0x3A | 0x3B if sub < 3 => {
                let addr = if op & 0x400 == 0 { self.a } else { self.dpr + imm };
                self.data[Self::data_at(addr)] = (self.ram_buf >> (sub * 8)) as u8;
            }
            0x3C => std::mem::swap(&mut self.a, &mut self.gpr[op as usize & 15]),
            0x3E => (self.a, self.p, self.ram_buf, self.dpr) = (0, 0, 0, 0),
            0x3F => self.stop(),
            _ => {}
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.blob(&self.data);
        for page in &self.program {
            for &word in page {
                w.u16(word);
            }
        }
        for word in self.stack.iter().chain(&self.gpr).chain(&self.cache_addr) {
            w.u32(*word);
        }
        for word in [self.a, self.mdr, self.rom_buf, self.ram_buf, self.mar, self.dpr, self.cache_base, self.copy_source, self.copy_target, self.bus_address, self.load_addr, self.copy_at] {
            w.u32(word);
        }
        for word in [self.pb, self.p, self.cache_pb, self.copy_length, self.op, self.load_at] {
            w.u16(word);
        }
        w.u64(self.mul);
        for flag in [
            self.n, self.z, self.c, self.v, self.i, self.lock, self.halt, self.irq_off, self.one_rom, self.suspend, self.cache_on, self.preload,
            self.cache_lock[0], self.cache_lock[1], self.copy_on, self.bus_on, self.bus_reading, self.bus_writing, self.line,
        ] {
            w.bool(flag);
        }
        w.blob(&self.vector);
        w.blob(&[self.pc, self.wait_rom, self.wait_ram, self.suspend_time, self.page as u8, self.cache_pc, self.bus_pending, self.copy_byte, self.task as u8, self.then as u8]);
        w.u64(self.clock as u64);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let data = r.blob()?;
        if data.len() != self.data.len() {
            return Err(StateError::UnexpectedEof);
        }
        self.data.copy_from_slice(data);
        for page in &mut self.program {
            for word in page {
                *word = r.u16()?;
            }
        }
        for word in self.stack.iter_mut().chain(&mut self.gpr).chain(&mut self.cache_addr) {
            *word = r.u32()? & M24;
        }
        for word in [
            &mut self.a, &mut self.mdr, &mut self.rom_buf, &mut self.ram_buf, &mut self.mar, &mut self.dpr, &mut self.cache_base, &mut self.copy_source,
            &mut self.copy_target, &mut self.bus_address, &mut self.load_addr, &mut self.copy_at,
        ] {
            *word = r.u32()? & M24;
        }
        for word in [&mut self.pb, &mut self.p, &mut self.cache_pb, &mut self.copy_length, &mut self.op, &mut self.load_at] {
            *word = r.u16()?;
        }
        (self.pb, self.p, self.load_at) = (self.pb & 0x7FFF, self.p & 0x7FFF, self.load_at & 0x1FF);
        self.mul = r.u64()? & 0xFFFF_FFFF_FFFF;
        let [cache_lock_0, cache_lock_1] = &mut self.cache_lock;
        for flag in [
            &mut self.n, &mut self.z, &mut self.c, &mut self.v, &mut self.i, &mut self.lock, &mut self.halt, &mut self.irq_off, &mut self.one_rom,
            &mut self.suspend, &mut self.cache_on, &mut self.preload, cache_lock_0, cache_lock_1, &mut self.copy_on, &mut self.bus_on,
            &mut self.bus_reading, &mut self.bus_writing, &mut self.line,
        ] {
            *flag = r.bool()?;
        }
        self.vector = r.blob()?.try_into().map_err(|_| StateError::UnexpectedEof)?;
        let [pc, wait_rom, wait_ram, suspend_time, page, cache_pc, bus_pending, copy_byte, task, then]: [u8; 10] =
            r.blob()?.try_into().map_err(|_| StateError::UnexpectedEof)?;
        (self.pc, self.wait_rom, self.wait_ram, self.suspend_time) = (pc, wait_rom & 7, wait_ram & 7, suspend_time);
        (self.page, self.cache_pc, self.bus_pending, self.copy_byte) = (page as usize & 1, cache_pc, bus_pending & 15, copy_byte);
        self.task = [Task::Main, Task::Wake, Task::Load, Task::CopyRead, Task::CopyWrite, Task::Run][task as usize % 6];
        self.then = [Then::Main, Then::Fetch, Then::Run, Then::Skip][then as usize & 3];
        // Never more than a few of the console's cycles either way.
        let limit = 4096 * RATE;
        self.clock = (r.u64()? as i64).clamp(-limit, limit);
        Ok(())
    }
}

/// Where in the ROM one of the chip's addresses is: the upper halves of
/// banks $00 to $3F and $80 to $BF, and all of $C0 to $FF.
fn rom_at(addr: u32) -> Option<usize> {
    (addr & 0x40_8000 == 0x8000 || addr & 0xC0_0000 == 0xC0_0000).then_some(((addr as usize & 0x3F_0000) >> 1 | addr as usize & 0x7FFF) & 0x1F_FFFF)
}

/// Where in the save memory: the lower halves of banks $70 to $77.
fn ram_at(addr: u32) -> Option<usize> {
    (addr & 0xF8_8000 == 0x70_0000).then_some((addr as usize & 0x07_0000) >> 1 | addr as usize & 0x7FFF)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONSOLE: u32 = 21_477_272;

    /// A chip with a program at the start of a ROM, and the ROM.
    fn made(program: &[u16]) -> (Cx4, Vec<u8>) {
        let mut rom = vec![0xFF; 0x8000];
        for (i, word) in program.iter().enumerate() {
            rom[i * 2..i * 2 + 2].copy_from_slice(&word.to_le_bytes());
        }
        let mut chip = Cx4::new(CONSOLE);
        let table: Vec<u8> = (0..1024u32).flat_map(|n| [n as u8, (n >> 8) as u8, 0x12]).collect();
        chip.set_table(&table).unwrap();
        // Programs are found from $00:8000.
        chip.write_io(0x7F49, 0x00);
        chip.write_io(0x7F4A, 0x80);
        chip.write_io(0x7F4B, 0x00);
        (chip, rom)
    }

    fn start(chip: &mut Cx4) {
        chip.write_io(0x7F4D, 0);
        chip.write_io(0x7F4E, 0);
        chip.write_io(0x7F4F, 0);
    }

    fn run(chip: &mut Cx4, rom: &[u8], clocks: u64, at_a_time: u64) {
        let mut ram = [];
        for _ in 0..clocks / at_a_time {
            chip.run(at_a_time, &mut Mem { rom, ram: &mut ram });
        }
    }

    fn register(chip: &Cx4, n: u16) -> u32 {
        (0..3).fold(0, |value, byte| value | (chip.read_io(0x7F80 + n * 3 + byte) as u32) << (byte * 8))
    }

    #[test]
    fn a_program_runs_from_the_games_rom_and_says_when_it_is_done() {
        // A = 5; A = (A << 8) + $34; R0 = A; A = table[3]... and stop.
        let (mut chip, rom) = made(&[0x6405, 0x8634, 0xE060, 0x7403, 0x6008, 0xE061, 0xFC00]);
        assert_eq!(chip.read_io(0x7F5E) & 0xC0, 0, "it starts stopped");
        start(&mut chip);
        assert_eq!(chip.read_io(0x7F5E) & 0xC0, 0x40, "running, and not holding the bus");
        // Loading the page takes 512 bytes of four ticks each.
        run(&mut chip, &rom, 1000, 1000);
        assert!(!chip.irq());
        run(&mut chip, &rom, 2000, 2000);
        assert!(chip.irq());
        assert_eq!(chip.read_io(0x7F5E) & 0xC2, 0x02, "stopped, with its own flag up");
        assert_eq!(register(&chip, 0), 0x0534);
        assert_eq!(register(&chip, 1), 0x12_0003);
        // The console takes the request back.
        chip.write_io(0x7F51, 1);
        assert!(!chip.irq());
    }

    #[test]
    fn calls_skips_and_the_multiplier() {
        let (mut chip, rom) = made(&[
            0x64FF, // A = $FF
            0x5900, // sign-extend the byte: -1
            0x9C07, // multiply by 7
            0x6002, // A = the product's lower half
            0xE060, // R0 = A
            0x2807, // call 7
            0xFC00, // stop
            0x6403, // 7: A = 3
            0xE061, // R1 = A
            0x3C00, // and back
        ]);
        start(&mut chip);
        run(&mut chip, &rom, 4000, 4000);
        assert!(chip.irq());
        assert_eq!(register(&chip, 0), 0xFF_FFF9, "-7 in 24 bits");
        assert_eq!(register(&chip, 1), 3);
    }

    #[test]
    fn a_skip_passes_over_one_instruction() {
        // A = 0 with the zero flag from a compare; skip if zero; the
        // skipped load would make R0 nine.
        let (mut chip, rom) = made(&[0x6400, 0x5400, 0x2601, 0x6409, 0xE060, 0xFC00]);
        start(&mut chip);
        run(&mut chip, &rom, 4000, 4000);
        assert_eq!(register(&chip, 0), 0);
    }

    #[test]
    fn the_console_has_bytes_copied_into_the_chips_memory() {
        let (mut chip, mut rom) = made(&[]);
        rom[0x100..0x104].copy_from_slice(&[1, 2, 3, 4]);
        // Four bytes from $00:8100 to $00:6010.
        for (addr, value) in [(0x7F40, 0x00), (0x7F41, 0x81), (0x7F42, 0x00), (0x7F43, 4), (0x7F44, 0), (0x7F45, 0x10), (0x7F46, 0x60), (0x7F47, 0x00)] {
            chip.write_io(addr, value);
        }
        assert_eq!(chip.read_io(0x7F5E) & 0xC0, 0xC0, "it has the bus while it copies");
        run(&mut chip, &rom, 100, 1);
        assert_eq!(chip.read_io(0x7F5E) & 0xC0, 0);
        assert_eq!((0x6010..0x6014).map(|a| chip.read_data(a)).collect::<Vec<_>>(), [1, 2, 3, 4]);
        assert!(!chip.irq(), "a copy isn't a program finishing");
    }

    #[test]
    fn time_given_a_tick_at_a_time_or_all_at_once_is_the_same() {
        let program = [0x6405, 0x8634, 0xE060, 0x6220, 0x0802, 0xFC00];
        let (mut slow, rom) = made(&program);
        let (mut fast, _) = made(&program);
        start(&mut slow);
        start(&mut fast);
        for _ in 0..40 {
            run(&mut slow, &rom, 100, 1);
            run(&mut fast, &rom, 100, 100);
            assert_eq!((slow.pc, slow.pb, slow.a, slow.clock, slow.halt), (fast.pc, fast.pb, fast.a, fast.clock, fast.halt));
        }
    }

    #[test]
    fn a_state_saved_mid_page_goes_on_the_same() {
        let (mut chip, rom) = made(&[0x6405, 0x8634, 0xE060, 0xFC00]);
        start(&mut chip);
        run(&mut chip, &rom, 700, 7);
        let mut w = StateWriter::new();
        chip.save_state(&mut w);
        let bytes = w.into_bytes();
        let (mut other, _) = made(&[]);
        other.load_state(&mut StateReader::new(&bytes)).unwrap();
        run(&mut chip, &rom, 3000, 3);
        run(&mut other, &rom, 3000, 3);
        assert_eq!(register(&other, 0), 0x0534);
        assert_eq!((chip.clock, chip.irq()), (other.clock, other.irq()));
    }
}
