//! The recompiler against the interpreter: random programs run on both from
//! the same start must leave the same CPU, the same memory, the same
//! instruction cache, and the same bus accesses at the same times.
//!
//! The bus here is a small machine of its own, close to the PlayStation's
//! in what matters to the CPU: an instruction cache of 256 four-word lines,
//! reads and fetches that cost cycles, devices caught up every 64 cycles,
//! and an interrupt line they raise, which a register acknowledges.

use tessera_cpu::mips::{Cpu, MipsBus};
use tessera_jit::mips::{Jit, JitBus};

const RAM: usize = 0x1_0000;
const CODE: u32 = 0x8000_1000;
const DATA: u32 = 0x8000_8000;
const ACK: u32 = 0x1F80_1070;

#[derive(Clone, PartialEq, Debug)]
struct Line {
    tag: u32,
    valid: u8,
    data: [u32; 4],
}

#[derive(Clone, PartialEq, Debug)]
struct Bus {
    ram: Vec<u8>,
    icache: Vec<Line>,
    pending: u32,
    clock: u64,
    owed: u32,
    batches: u64,
    line: bool,
    /// Every access and catch-up: (clock, kind, address, value).
    log: Vec<(u64, char, u32, u32)>,
}

fn physical(addr: u32) -> u32 {
    if addr >= 0x8000_0000 { addr & 0x1FFF_FFFF } else { addr }
}

impl Bus {
    fn new() -> Self {
        Self {
            ram: vec![0; RAM],
            icache: vec![Line { tag: 0xFFFF_FFFF, valid: 0, data: [0; 4] }; 256],
            pending: 0,
            clock: 0,
            owed: 0,
            batches: 0,
            line: false,
            log: Vec::new(),
        }
    }

    fn word(&self, phys: u32) -> u32 {
        let at = phys as usize & (RAM - 4);
        u32::from_le_bytes(self.ram[at..at + 4].try_into().unwrap())
    }

    fn read(&mut self, addr: u32, size: u32) -> u32 {
        let phys = physical(addr);
        let value = if phys == ACK {
            self.pending += 5;
            self.line as u32
        } else if phys < 0x0080_0000 {
            self.pending += 2;
            let at = phys as usize & (RAM - 1);
            (0..size).fold(0, |v, i| v | (self.ram[(at + i as usize) & (RAM - 1)] as u32) << (8 * i))
        } else {
            0
        };
        self.log.push((self.clock, 'r', addr, value));
        value
    }

    fn write(&mut self, addr: u32, size: u32, value: u32) {
        let phys = physical(addr);
        self.log.push((self.clock, 'w', addr, value));
        self.pending += 1;
        if phys == ACK {
            self.line = false;
        } else if phys < 0x0080_0000 {
            let at = phys as usize & (RAM - 1);
            for i in 0..size as usize {
                self.ram[(at + i) & (RAM - 1)] = (value >> (8 * i)) as u8;
            }
        }
    }

    fn cached(addr: u32) -> bool {
        addr < 0xA000_0000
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
        if !Self::cached(addr) {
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
        std::mem::take(&mut self.pending)
    }
    fn interrupts(&mut self) -> u8 {
        self.line as u8
    }
}

impl JitBus for Bus {
    fn cycles_to_catch_up(&self) -> u32 {
        64 - self.owed
    }
    fn tick(&mut self, cycles: u32) {
        self.clock += cycles as u64;
        self.owed += cycles;
        if self.owed >= 64 {
            self.owed = 0;
            self.batches += 1;
            if self.batches.is_multiple_of(5) {
                self.line = true;
            }
            self.log.push((self.clock, 'c', 0, self.batches as u32));
        }
    }
    fn code_word(&self, addr: u32) -> Option<u32> {
        let phys = physical(addr);
        if !Self::cached(addr) || phys >= 0x0080_0000 {
            return None;
        }
        let line = &self.icache[(addr >> 4 & 0xFF) as usize];
        let word = (addr >> 2 & 3) as usize;
        Some(if line.tag == phys >> 12 && line.valid & 1 << word != 0 { line.data[word] } else { self.word(phys) })
    }
    fn cache_holds(&self, addr: u32, words: &[u32]) -> bool {
        let line = &self.icache[(addr >> 4 & 0xFF) as usize];
        let first = (addr >> 2 & 3) as usize;
        line.tag == physical(addr) >> 12
            && words.iter().enumerate().all(|(i, &w)| line.valid & 1 << (first + i) != 0 && line.data[first + i] == w)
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

/// Registers: 1 to 23 are the program's; 24 and 25 hold status values to
/// move into SR; 26 and 27 belong to the exception handler; 28 points at
/// data, 29 at the code, 30 at the acknowledge register; 31 links.
fn instruction(r: &mut Rng, at: u32, len: u32) -> u32 {
    let dst = |r: &mut Rng| 1 + r.below(23);
    let any = |r: &mut Rng| r.below(32);
    let (rs, rt, rd) = (any(r), any(r), dst(r));
    let imm = r.next() & 0xFFFF;
    let special = |funct: u32, rs: u32, rt: u32, rd: u32, sa: u32| rs << 21 | rt << 16 | rd << 11 | sa << 6 | funct;
    let itype = |op: u32, rs: u32, rt: u32, imm: u32| op << 26 | rs << 21 | rt << 16 | (imm & 0xFFFF);
    // A short branch within the program.
    let offset = |r: &mut Rng| {
        let i = (at - CODE) / 4;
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
            // the code (which the cache doesn't see) or at the acknowledge.
            let op = [0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x28, 0x29, 0x2A, 0x2B, 0x2E][r.below(12) as usize];
            let (base, off) = match r.below(20) {
                0 => (29, r.below(len * 4)),
                1 => (30, 0x1070),
                _ => (28, r.below(256)),
            };
            itype(op, base, if op >= 0x28 { any(r) } else { dst(r) }, off)
        }
        70..=89 => match r.below(9) {
            0..=3 => itype(4 + r.below(4), rs, rt, offset(r)),
            4 | 5 => itype(1, rs, [0, 1, 0x10, 0x11][r.below(4) as usize], offset(r)),
            6 => (2 + r.below(2)) << 26 | (CODE + 4 * r.below(len)) >> 2 & 0x03FF_FFFF,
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
    for i in 0..len {
        let at = CODE + 4 * i;
        let w = instruction(&mut r, at, len);
        bus.write(at, 4, w);
    }
    for at in (DATA..DATA + 512).step_by(4) {
        let v = r.next();
        bus.write(at, 4, v);
    }
    bus.log.clear();
    bus.pending = 0;
    let mut cpu = Cpu { pc: CODE, ..Cpu::default() };
    for reg in &mut cpu.regs[1..24] {
        *reg = r.next();
    }
    cpu.regs[24] = 0;
    cpu.regs[25] = 0x0000_0401;
    cpu.regs[28] = DATA;
    cpu.regs[29] = CODE;
    cpu.regs[30] = 0x1F80_0000;
    (cpu, bus)
}

/// `TESSERA_JIT_SEEDS` runs more programs than the 200 CI runs.
#[test]
fn random_programs_run_as_on_the_interpreter() {
    let Ok(mut jit) = Jit::<Bus>::new(&[]) else { return };
    let seeds = std::env::var("TESSERA_JIT_SEEDS").map_or(200, |n| n.parse().expect("a number"));
    for seed in 0..seeds {
        let len = 16 + (seed as u32 * 37) % 200;
        let (mut a, mut abus) = machine(seed, len);
        let (mut b, mut bbus) = (a.clone(), abus.clone());
        // After each block, the interpreter runs to the same cycle, and
        // the two must agree there.
        let mut limit = 0;
        for _ in 0..40 {
            limit += 1000;
            while b.cycles < limit {
                let (start, before) = (b.clone(), b.cycles);
                jit.step(&mut b, &mut bbus, limit);
                while a.cycles < b.cycles {
                    let before = a.cycles;
                    a.step(&mut abus);
                    abus.tick((a.cycles - before) as u32);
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
