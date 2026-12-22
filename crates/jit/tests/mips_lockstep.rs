//! The recompiler against the interpreter: random programs run on both from
//! the same start must leave the same CPU, the same memory, the same
//! instruction cache, and the same bus accesses at the same times.
//!
//! The bus here is a small machine of its own, close to the PlayStation's
//! in what matters to the CPU: an instruction cache of 256 four-word lines (a register turns it off and on),
//! a scratchpad, a write queue that loads wait for, a DMA transfer they
//! wait for too, reads and fetches that cost cycles, devices caught up
//! every 64 cycles, and an interrupt line they raise, which a register
//! acknowledges. RAM, ROM and scratchpad accesses leave no trace in the
//! log, since blocks make them themselves; the timing they leave behind
//! does.
//! A third of the programs run from ROM through KSEG1, fetched as the
//! PlayStation fetches its BIOS, at a cost a register sets. A status
//! register changes only as the devices are caught up, as the
//! PlayStation's GPU and controller status do at their events, for loops
//! that wait on it, which blocks skip turns of.

use tessera_cpu::mips::{Cpu, MipsBus};
use tessera_jit::mips::{Jit, JitBus};

const RAM: usize = 0x1_0000;
const CODE: u32 = 0x8000_1000;
const ROM: usize = 0x1_0000;
const ROM_CODE: u32 = 0xBFC0_1000;
/// Writing it sets what a fetch from ROM costs.
const ROM_DELAY: u32 = 0x1F80_1010;
const DATA: u32 = 0x8000_8000;
const ACK: u32 = 0x1F80_1070;
/// Writing it starts a "DMA transfer" of that many cycles.
const DMA: u32 = 0x1F80_1080;
/// Writing it turns the instruction cache off (low two bits set) or
/// on, as the PlayStation's cache control does.
const CACHE: u32 = 0x1F80_1090;
/// Reads the count of catch-ups.
const STATUS: u32 = 0x1F80_10A0;
const RAM_READ: u32 = 4;
const RAM_WRITE: u32 = 8;

#[derive(Clone, PartialEq, Debug)]
#[repr(C)]
struct Line {
    tag: u32,
    valid: u8,
    data: [u32; 4],
}

const _: () = {
    let l = tessera_jit::mips::CACHE_LINE;
    assert!(size_of::<Line>() == l.size as usize);
    assert!(std::mem::offset_of!(Line, tag) == l.tag as usize);
    assert!(std::mem::offset_of!(Line, valid) == l.valid as usize);
    assert!(std::mem::offset_of!(Line, data) == l.data as usize);
};

#[derive(Clone, PartialEq, Debug)]
struct Bus {
    ram: Vec<u8>,
    rom: Vec<u8>,
    rom_fetch: u32,
    cache_off: bool,
    scratchpad: Vec<u8>,
    icache: Vec<Line>,
    pending: u32,
    taken: u32,
    queue: u32,
    dma: u32,
    clock: u64,
    owed: u32,
    batches: u64,
    line: bool,
    /// Every access and catch-up: (clock, kind, address, value).
    log: Vec<(u64, char, u32, u32)>,
    /// Follow words through the CPU, as the PlayStation does for PGXP.
    follow: bool,
    /// The words followed: loaded or stored, where, what, and the register.
    words: Vec<(char, u32, u32, usize)>,
}

fn physical(addr: u32) -> u32 {
    if addr >= 0xC000_0000 { addr } else { addr & 0x1FFF_FFFF }
}

fn scratch(phys: u32) -> bool {
    (0x1F80_0000..0x1F80_0400).contains(&phys)
}

fn in_rom(phys: u32) -> bool {
    (0x1FC0_0000..0x1FC0_0000 + ROM as u32).contains(&phys)
}

impl Bus {
    fn new() -> Self {
        Self {
            ram: vec![0; RAM],
            rom: vec![0; ROM],
            rom_fetch: 6,
            cache_off: false,
            scratchpad: vec![0; 1024],
            icache: vec![Line { tag: 0xFFFF_FFFF, valid: 0, data: [0; 4] }; 256],
            pending: 0,
            taken: 0,
            queue: 0,
            dma: 0,
            clock: 0,
            owed: 0,
            batches: 0,
            line: false,
            log: Vec::new(),
            follow: false,
            words: Vec::new(),
        }
    }

    fn word(&self, phys: u32) -> u32 {
        let (mem, at) = if in_rom(phys) { (&self.rom, phys as usize & (ROM - 4)) } else { (&self.ram, phys as usize & (RAM - 4)) };
        u32::from_le_bytes(mem[at..at + 4].try_into().unwrap())
    }

    fn now(&self) -> u32 {
        1 + self.taken + self.pending
    }

    /// Loads wait for the write queue, then for DMA.
    fn drain(&mut self) {
        let wait = self.queue.saturating_sub(self.now());
        self.queue = 0;
        self.pending += wait;
        self.pending += std::mem::take(&mut self.dma);
    }

    fn read(&mut self, addr: u32, size: u32) -> u32 {
        let phys = physical(addr);
        if !scratch(phys) {
            self.drain();
        }
        let bytes = |mem: &[u8], at: usize| (0..size as usize).fold(0, |v, i| v | (mem[(at + i) % mem.len()] as u32) << (8 * i));
        if phys < 0x0080_0000 {
            self.pending += RAM_READ;
            return bytes(&self.ram, phys as usize);
        }
        if scratch(phys) {
            return bytes(&self.scratchpad, phys as usize & 0x3FF);
        }
        if in_rom(phys) {
            self.pending += self.rom_fetch;
            return bytes(&self.rom, phys as usize & (ROM - 1));
        }
        if let Some(value) = self.status(phys, size) {
            self.pending += 3;
            return value;
        }
        let value = match phys {
            ACK => {
                self.pending += 5;
                self.line as u32
            }
            DMA => self.dma,
            _ => 0,
        };
        self.log.push((self.clock, 'r', addr, value));
        value
    }

    fn write(&mut self, addr: u32, size: u32, value: u32) {
        let phys = physical(addr);
        if (0xA000_0000..0xC000_0000).contains(&addr) {
            self.drain();
        }
        let set = |mem: &mut [u8], at: usize| {
            let len = mem.len();
            for i in 0..size as usize {
                mem[(at + i) % len] = (value >> (8 * i)) as u8;
            }
        };
        if phys < 0x0080_0000 {
            // Into the write queue, four deep.
            let left = self.queue.saturating_sub(self.now());
            self.pending += left.saturating_sub(3 * RAM_WRITE);
            self.queue = self.queue.max(self.now()) + RAM_WRITE;
            return set(&mut self.ram, phys as usize);
        }
        if scratch(phys) {
            return set(&mut self.scratchpad, phys as usize & 0x3FF);
        }
        self.log.push((self.clock, 'w', addr, value));
        match phys {
            ACK => self.line = false,
            DMA => self.dma = value & 0xFF,
            ROM_DELAY => self.rom_fetch = 2 + (value & 15),
            CACHE => self.cache_off = value & 3 == 3,
            _ => {}
        }
    }

    fn cached(addr: u32) -> bool {
        addr < 0xA000_0000
    }

    fn followed(&mut self, kind: char, addr: u32, value: u32, reg: usize) {
        let phys = physical(addr);
        if self.follow && (phys < 0x0080_0000 || scratch(phys)) {
            self.words.push((kind, phys, value, reg));
        }
    }

    fn status(&self, phys: u32, size: u32) -> Option<u32> {
        (STATUS..STATUS + 4).contains(&phys).then(|| (self.batches as u32) >> (8 * (phys & 3)) & (u32::MAX >> (32 - 8 * size)))
    }
}

impl MipsBus for Bus {
    fn load8(&mut self, addr: u32) -> u8 {
        self.read(addr, 1) as u8
    }
    fn load16(&mut self, addr: u32) -> u16 {
        self.read(addr, 2) as u16
    }
    fn load32(&mut self, addr: u32) -> u32 {
        self.read(addr, 4)
    }
    fn load32_to(&mut self, addr: u32, reg: usize) -> u32 {
        let value = self.read(addr, 4);
        self.followed('l', addr, value, reg);
        value
    }
    fn store32_from(&mut self, addr: u32, value: u32, reg: usize) {
        self.followed('s', addr, value, reg);
        self.write(addr, 4, value)
    }
    fn store8(&mut self, addr: u32, value: u8) {
        self.write(addr, 1, value as u32)
    }
    fn store16(&mut self, addr: u32, value: u16) {
        self.write(addr, 2, value as u32)
    }
    fn store32(&mut self, addr: u32, value: u32) {
        self.write(addr, 4, value)
    }
    fn fetch(&mut self, addr: u32) -> u32 {
        let phys = physical(addr);
        if !Self::cached(addr) && in_rom(phys) {
            // As the PlayStation reads its BIOS: as a load.
            return self.read(addr, 4);
        }
        if !Self::cached(addr) || self.cache_off {
            self.pending += 4;
            return self.word(phys);
        }
        let (index, word) = ((addr >> 4 & 0xFF) as usize, (addr >> 2 & 3) as usize);
        let tag = phys >> 12;
        let line = &self.icache[index];
        if line.tag == tag && line.valid & 1 << word != 0 {
            return line.data[word];
        }
        if line.tag != tag {
            self.icache[index] = Line { tag, valid: 0, data: [0; 4] };
        }
        for w in word..4 {
            let value = self.word((phys & !0xF) + 4 * w as u32);
            let line = &mut self.icache[index];
            line.data[w] = value;
            line.valid |= 1 << w;
        }
        self.pending += 3 + (4 - word) as u32;
        self.log.push((self.clock, 'f', addr, 0));
        self.icache[index].data[word]
    }
    fn cache_store(&mut self, addr: u32, value: u32) {
        self.icache[(addr >> 4 & 0xFF) as usize].data[(addr >> 2 & 3) as usize] = value;
    }
    fn take_cycles(&mut self) -> u32 {
        self.taken += self.pending;
        std::mem::take(&mut self.pending)
    }
    fn interrupts(&mut self) -> u8 {
        self.line as u8
    }
}

impl JitBus for Bus {
    fn follows_words(&self) -> bool {
        self.follow
    }
    fn word_loaded(&mut self, phys: u32, value: u32, reg: usize) {
        self.followed('l', phys, value, reg);
    }
    fn word_stored(&mut self, phys: u32, value: u32, reg: usize) {
        self.followed('s', phys, value, reg);
    }
    fn cycles_to_catch_up(&self) -> u32 {
        64 - self.owed
    }
    fn tick(&mut self, cycles: u32) {
        self.clock += cycles as u64;
        self.taken = 0;
        self.queue = self.queue.saturating_sub(cycles);
        self.dma = self.dma.saturating_sub(cycles);
        self.owed += cycles;
        if self.owed >= 64 {
            self.owed = 0;
            self.batches += 1;
            // A transfer under way, or every third catch-up a device, has
            // the bus for a while: the CPU waits, and so does the write
            // queue.
            if self.dma > 0 || self.batches.is_multiple_of(3) {
                if self.queue > self.now() {
                    self.queue += 3;
                }
                self.pending += 3;
            }
            if self.batches.is_multiple_of(5) {
                self.line = true;
            }
            self.log.push((self.clock, 'c', 0, self.batches as u32));
        }
    }
    fn code_word(&self, addr: u32) -> Option<u32> {
        let phys = physical(addr);
        if !Self::cached(addr) || self.cache_off || phys >= 0x0080_0000 {
            return None;
        }
        let line = &self.icache[(addr >> 4 & 0xFF) as usize];
        let word = (addr >> 2 & 3) as usize;
        Some(if line.tag == phys >> 12 && line.valid & 1 << word != 0 { line.data[word] } else { self.word(phys) })
    }
    fn rom_word(&self, addr: u32) -> Option<u32> {
        (!Self::cached(addr) && addr < 0xC000_0000 && in_rom(physical(addr))).then(|| self.word(physical(addr)))
    }
    fn rom_fetch_cycles(&self) -> u32 {
        self.rom_fetch
    }
    fn cache_on(&self) -> bool {
        !self.cache_off
    }
    fn icache(&mut self) -> *mut u8 {
        self.icache.as_mut_ptr() as *mut u8
    }

    const RAM_READ: u32 = RAM_READ;
    const RAM_WRITE: u32 = RAM_WRITE;
    const RAM_MASK: u32 = RAM as u32 - 1;

    fn memory(&mut self) -> (*mut u8, *mut u8) {
        (self.ram.as_mut_ptr(), self.scratchpad.as_mut_ptr())
    }
    fn write_queue(&mut self) -> &mut u32 {
        &mut self.queue
    }
    fn dma_idle(&self) -> bool {
        self.dma == 0
    }
    fn give_back_cycles(&mut self, cycles: u32) {
        self.pending += cycles;
    }
    fn steady(&self, addr: u32, size: u32) -> Option<(u32, u32)> {
        let phys = physical(addr);
        if phys < 0x0080_0000 {
            let at = phys as usize & (RAM - 1);
            return Some(((0..size as usize).fold(0, |v, i| v | (self.ram[(at + i) % RAM] as u32) << (8 * i)), u32::MAX));
        }
        self.status(phys, size).map(|v| (v, u32::MAX))
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }
    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
}

/// Registers: 1 to 22 are the program's; 23 points at data through KSEG1;
/// 24 and 25 hold status values to move into SR; 26 and 27 belong to the
/// exception handler; 28 points at data, 29 at the code, 30 at the
/// scratchpad and registers; 31 links. The code starts at `code`.
fn instruction(r: &mut Rng, code: u32, at: u32, len: u32) -> u32 {
    let dst = |r: &mut Rng| 1 + r.below(22);
    let any = |r: &mut Rng| r.below(32);
    let (rs, rt, rd) = (any(r), any(r), dst(r));
    let imm = r.next() & 0xFFFF;
    let special = |funct: u32, rs: u32, rt: u32, rd: u32, sa: u32| rs << 21 | rt << 16 | rd << 11 | sa << 6 | funct;
    let itype = |op: u32, rs: u32, rt: u32, imm: u32| op << 26 | rs << 21 | rt << 16 | (imm & 0xFFFF);
    // A short branch within the program.
    let offset = |r: &mut Rng| {
        let i = (at - code) / 4;
        let to = (i as i32 + r.below(17) as i32 - 8).clamp(0, len as i32 - 1);
        (to - i as i32 - 1) as u32 & 0xFFFF
    };
    match r.below(100) {
        0..=29 => {
            const F: [u32; 21] =
                [0x00, 0x02, 0x03, 0x04, 0x06, 0x07, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x2A, 0x2B, 0x10, 0x12, 0x11, 0x13, 0x18];
            let f = F[r.below(F.len() as u32) as usize];
            let funct = if f == 0x18 { 0x18 + r.below(4) } else { f };
            let rd = if matches!(funct, 0x11 | 0x13 | 0x18..=0x1B) { 0 } else { rd };
            special(funct, rs, rt, rd, r.below(32))
        }
        30..=49 => itype([0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F][r.below(8) as usize], rs, dst(r), imm),
        50..=69 => {
            // Loads and stores at data, sometimes misaligned, sometimes into
            // the code (which the cache doesn't see), the scratchpad,
            // through KSEG1, or at a register.
            let op = [0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x28, 0x29, 0x2A, 0x2B, 0x2E][r.below(12) as usize];
            let (base, off) = match r.below(24) {
                0 => (29, r.below(len * 4)),
                1 => (30, 0x1070),
                2 => (30, 0x1080),
                20 => (30, 0x1010),
                21 => (30, 0x1090),
                22 | 23 => (30, 0x10A0 + r.below(4)),
                3..=6 => (30, r.below(0x400)),
                7 => (23, r.below(256)),
                _ => (28, r.below(256)),
            };
            itype(op, base, if op >= 0x28 { any(r) } else { dst(r) }, off)
        }
        70..=89 => match r.below(9) {
            0..=3 => itype(4 + r.below(4), rs, rt, offset(r)),
            4 | 5 => itype(1, rs, [0, 1, 0x10, 0x11][r.below(4) as usize], offset(r)),
            6 => (2 + r.below(2)) << 26 | (code + 4 * r.below(len)) >> 2 & 0x03FF_FFFF,
            7 => special(0x09, 31, 0, dst(r), 0),
            _ => special(0x08, 31, 0, 0, 0),
        },
        90..=93 => 0x4080_6000 | (24 + r.below(2)) << 16, // mtc0 r24/r25, sr
        94 => 0x4000_0000 | dst(r) << 16 | [12, 13, 14][r.below(3) as usize] << 11, // mfc0
        95 => 0x0000_000C, // syscall
        96 => 0x4200_0010, // rfe
        _ => 0,
    }
}

/// Acknowledge the interrupt and go on after the instruction that took it.
const HANDLER: [u32; 7] = [
    0x3C1B_1F80, // lui k1, 0x1F80
    0xAF60_1070, // sw zero, 0x1070(k1)
    0x401A_7000, // mfc0 k0, epc
    0x0000_0000,
    0x275A_0004, // addiu k0, k0, 4
    0x0340_0008, // jr k0
    0x4200_0010, // rfe
];

fn machine(seed: u64, len: u32) -> (Cpu, Bus) {
    let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut bus = Bus::new();
    for (i, w) in HANDLER.iter().enumerate() {
        bus.write(0x80 + 4 * i as u32, 4, *w);
    }
    let code = if seed % 3 == 1 { ROM_CODE } else { CODE };
    for i in 0..len {
        let at = code + 4 * i;
        let w = instruction(&mut r, code, at, len);
        if code == ROM_CODE {
            let at = physical(at) as usize & (ROM - 1);
            bus.rom[at..at + 4].copy_from_slice(&w.to_le_bytes());
        } else {
            bus.write(at, 4, w);
        }
    }
    for at in (DATA..DATA + 512).step_by(4) {
        let v = r.next();
        bus.write(at, 4, v);
    }
    bus.log.clear();
    bus.words.clear();
    bus.pending = 0;
    bus.queue = 0;
    let mut cpu = Cpu { pc: code, ..Cpu::default() };
    for reg in &mut cpu.regs[1..24] {
        *reg = r.next();
    }
    cpu.regs[23] = DATA + 0x2000_0000;
    cpu.regs[24] = 0;
    cpu.regs[25] = 0x0000_0401;
    cpu.regs[28] = DATA;
    cpu.regs[29] = code;
    cpu.regs[30] = 0x1F80_0000;
    (cpu, bus)
}

/// Wait until a bit of the status register changes, count, and wait
/// again, from RAM and from ROM: blocks skip turns of the waiting loop,
/// and must leave all as the interpreter does.
#[test]
fn waiting_loops_skipped_exactly() {
    let Ok(mut jit) = Jit::<Bus>::new(&[]) else { return };
    let program = [
        0x8FC1_10A0, // start: lw r1, STATUS(r30)
        0x0000_0000,
        0x3021_0010, // andi r1, r1, 16
        0x8FC2_10A0, // wait: lw r2, STATUS(r30)
        0x0000_0000,
        0x3042_0010, // andi r2, r2, 16
        0x1041_FFFC, // beq r2, r1, wait
        0x0000_0000,
        0x2463_0001, // addiu r3, r3, 1
        0x0800_0000, // j start
        0x0000_0000,
    ];
    for code in [CODE, ROM_CODE] {
        jit.clear();
        let mut bus = Bus::new();
        // Turns from ROM short enough to skip some between catch-ups.
        bus.rom_fetch = 2;
        for (i, &w) in program.iter().enumerate() {
            let w = if w == 0x0800_0000 { w | (code >> 2 & 0x03FF_FFFF) } else { w };
            let at = physical(code) as usize + 4 * i;
            if code == ROM_CODE {
                bus.rom[at & (ROM - 1)..][..4].copy_from_slice(&w.to_le_bytes());
            } else {
                bus.ram[at..at + 4].copy_from_slice(&w.to_le_bytes());
            }
        }
        let mut a = Cpu { pc: code, ..Cpu::default() };
        a.regs[30] = 0x1F80_0000;
        let (mut abus, mut b, mut bbus) = (bus.clone(), a.clone(), bus);
        let skipped = jit.stats.skipped;
        while b.cycles < 100_000 {
            let start = b.clone();
            jit.step(&mut b, &mut bbus, 100_000);
            while a.cycles < b.cycles {
                let before = a.cycles;
                a.step(&mut abus);
                abus.tick((a.cycles - before) as u32);
            }
            assert!(a == b && abus == bbus, "{code:08x}, the block at {:08x}\nstart {start:x?}\ninterpreter {a:x?}\nrecompiler {b:x?}", start.pc);
        }
        assert!(b.regs[3] > 80, "{:?}", b.regs[3]);
        eprintln!("{code:08x}: {} skipped", jit.stats.skipped - skipped);
        assert!(jit.stats.skipped > skipped + 100, "{:?}", jit.stats);
    }
}

/// Words to and from the scratchpad and RAM, each followed by the bus as on
/// the interpreter, from compiled blocks: random programs seldom show one
/// kind missing.
#[test]
fn followed_words_are_told_to_the_bus() {
    let Ok(mut jit) = Jit::<Bus>::new(&[]) else { return };
    let program: [u32; 8] = [
        0x2463_0001, // start: addiu r3, r3, 1
        0xAFC3_0010, // sw r3, 0x10(r30), the scratchpad
        0x8FC4_0010, // lw r4, 0x10(r30)
        0x0000_0000,
        0xAF84_0020, // sw r4, 0x20(r28), RAM
        0x8F85_0020, // lw r5, 0x20(r28)
        0x0800_0400, // j start
        0x0000_0000,
    ];
    let mut bus = Bus::new();
    bus.follow = true;
    for (i, &w) in program.iter().enumerate() {
        bus.ram[physical(CODE) as usize + 4 * i..][..4].copy_from_slice(&w.to_le_bytes());
    }
    let mut a = Cpu { pc: CODE, ..Cpu::default() };
    (a.regs[28], a.regs[30]) = (DATA, 0x1F80_0000);
    let (mut abus, mut b, mut bbus) = (bus.clone(), a.clone(), bus);
    while b.cycles < 2_000 {
        jit.step(&mut b, &mut bbus, 2_000);
    }
    while a.cycles < b.cycles {
        let before = a.cycles;
        a.step(&mut abus);
        abus.tick((a.cycles - before) as u32);
    }
    assert!(a == b && abus == bbus);
    let (n, data) = (b.regs[3] - 1, physical(DATA) + 0x20);
    for told in [('s', 0x1F80_0010, n, 3), ('l', 0x1F80_0010, n, 4), ('s', data, n, 4), ('l', data, n, 5)] {
        assert!(bbus.words.contains(&told), "{told:x?}");
    }
}

/// `TESSERA_JIT_SEEDS` runs more programs than the 200 CI runs.
#[test]
fn random_programs_run_as_on_the_interpreter() {
    let Ok(mut jit) = Jit::<Bus>::new(&[]) else { return };
    let seeds = std::env::var("TESSERA_JIT_SEEDS").map_or(200, |n| n.parse().expect("a number"));
    for seed in 0..seeds {
        let len = 16 + (seed as u32 * 37) % 200;
        let (mut a, mut abus) = machine(seed, len);
        // The second half with its words followed, compiled so.
        abus.follow = seed >= seeds / 2;
        if a.pc == ROM_CODE || seed == seeds / 2 {
            // A program of its own in ROM, which blocks don't check.
            jit.clear();
        }
        let (mut b, mut bbus) = (a.clone(), abus.clone());
        // After each block, the interpreter runs to the same cycle, and
        // the two must agree there.
        let mut limit = 0;
        for _ in 0..40 {
            limit += 1000;
            while b.cycles < limit {
                let (start, before, skipped) = (b.clone(), b.cycles, jit.stats.skipped);
                jit.step(&mut b, &mut bbus, limit);
                while a.cycles < b.cycles {
                    let before = a.cycles;
                    a.step(&mut abus);
                    abus.tick((a.cycles - before) as u32);
                }
                if jit.stats.skipped > skipped {
                    // The turns of a waiting loop it skipped followed the
                    // same words again.
                    assert!(bbus.words.len() <= abus.words.len());
                    bbus.words.clone_from(&abus.words);
                }
                if a != b || abus != bbus {
                    let first = abus.log.iter().zip(&bbus.log).position(|(x, y)| x != y);
                    let words: Vec<String> =
                        (0..12).map(|i| format!("{:08x}", abus.word(physical(start.pc) + 4 * i))).collect();
                    panic!(
                        "seed {seed}, the block at {:08x} from cycle {before}: the CPUs differ: {}\nstart       {start:x?}\ninterpreter {a:x?}\nrecompiler  {b:x?}\nfirst log difference at {first:?}: {:x?} / {:x?}\ncode {}",
                        start.pc,
                        a != b,
                        first.map(|i| abus.log[i]),
                        first.map(|i| bbus.log[i]),
                        words.join(" "),
                    );
                }
            }
        }
    }
    let s = jit.stats;
    assert!(s.blocks_run > 10 * s.compiled, "{s:?}");
    eprintln!("{s:?}");
}
