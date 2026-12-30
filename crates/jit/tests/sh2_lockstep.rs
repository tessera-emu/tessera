//! The SH-2's recompiler against its interpreter: random programs run on
//! both from the same start must leave the same processor, cache and
//! memory, and the same accesses to registers at the same cycles.
//!
//! The machine here is close to the 32X: memory that blocks reach
//! themselves, memory they ask for, and registers, one of which counts and
//! one of which lowers the interrupt line. Programs write over themselves,
//! and to the cache's insides and the chip's timers.

use tessera_core::StateWriter;
use tessera_cpu::sh7604::{Sh7604, System};
use tessera_jit::sh2::{Jit, JitBus, Ran};

const RAM: usize = 0x4_0000;
const CODE: u32 = 0x0600_1000;
const CART: u32 = 0x0200_0000;
const DATA: u32 = 0x0600_8000;
/// Instructions in a program.
const LENGTH: usize = 160;

#[derive(Clone, PartialEq)]
struct Board {
    ram: Vec<u8>,
    cart: Vec<u8>,
    now: u64,
    waits: u32,
    level: u8,
    stopped: bool,
    /// Accesses to registers: when, where, what.
    log: Vec<(u64, u32, u32)>,
}

impl Board {
    fn read(&mut self, addr: u32, size: usize) -> u32 {
        let at = addr as usize;
        let from = |m: &[u8]| (0..size).fold(0, |v, i| v << 8 | u32::from(m[(at + i) % m.len()]));
        match addr >> 25 & 3 {
            0 => {
                self.waits += 1;
                let v = if addr & 4 != 0 { self.now as u32 >> 6 } else { addr.wrapping_mul(0x9E37_79B1) };
                self.log.push((self.now, addr, v));
                v
            }
            3 => {
                self.waits += 9;
                from(&self.ram)
            }
            _ => {
                self.waits += 5;
                from(&self.cart)
            }
        }
    }

    fn write(&mut self, addr: u32, size: usize, v: u32) {
        let at = addr as usize;
        let memory = match addr >> 25 & 3 {
            0 => {
                self.log.push((self.now, addr | 1 << 31, v));
                self.level = if addr & 8 != 0 { 0 } else { self.level };
                self.stopped = true;
                return;
            }
            3 => &mut self.ram,
            1 => return self.waits += 3,
            _ => {
                self.waits += 3;
                &mut self.cart
            }
        };
        for i in 0..size {
            let len = memory.len();
            memory[(at + i) % len] = (v >> (8 * (size - 1 - i))) as u8;
        }
    }
}

impl System for Board {
    fn read8(&mut self, addr: u32) -> u8 {
        self.read(addr, 1) as u8
    }
    fn read16(&mut self, addr: u32) -> u16 {
        self.read(addr, 2) as u16
    }
    fn read32(&mut self, addr: u32) -> u32 {
        self.read(addr, 4)
    }
    fn write8(&mut self, addr: u32, v: u8) {
        self.write(addr, 1, v.into());
    }
    fn write16(&mut self, addr: u32, v: u16) {
        self.write(addr, 2, v.into());
    }
    fn write32(&mut self, addr: u32, v: u32) {
        self.write(addr, 4, v);
    }
    fn waits(&mut self) -> u32 {
        std::mem::take(&mut self.waits)
    }
    fn interrupt(&mut self) -> u8 {
        self.level
    }
}

impl JitBus for Board {
    const MEMORY: (u32, u32) = (0x1FFC_0000, 0x0600_0000);
    const MEMORY_SIZE: u32 = RAM as u32;
    const MEMORY_READ: u32 = 9;

    fn memory(&mut self) -> *mut u8 {
        self.ram.as_mut_ptr()
    }
    fn begin(&mut self, now: u64) {
        self.now = now;
        self.stopped = false;
    }
    fn plain(&self, addr: u32) -> bool {
        addr >> 25 & 3 != 0
    }
    fn code(&self, addr: u32) -> Option<u32> {
        let m = match addr >> 25 & 3 {
            0 => return None,
            3 => &self.ram,
            _ => &self.cart,
        };
        let at = addr as usize % m.len();
        Some(u32::from_be_bytes(m.get(at..at + 4)?.try_into().unwrap()))
    }
    fn stopped(&self) -> bool {
        self.stopped
    }
    fn turn(&mut self, _: &mut Sh7604, time: u64) -> bool {
        time.is_multiple_of(5)
    }
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }
    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
    fn pick(&mut self, from: &[u32]) -> u32 {
        from[self.below(from.len() as u32) as usize]
    }
}

/// Registers 0 to 7 are numbers, 8 to 12 point to memory of all kinds, 13
/// into the program, 15 is the stack.
fn instruction(r: &mut Random) -> u16 {
    let (n, m, p) = (r.below(8), r.below(8), 8 + r.below(5));
    let d = r.below(16);
    let (rn, rm) = (n << 8, m << 4);
    let two = |op: u32| op | rn | rm;
    (match r.below(40) {
        0..=2 => two(0x6000 + r.pick(&[3, 7, 8, 9, 10, 11, 12, 13, 14, 15])),
        3..=5 => two(0x2000 + r.pick(&[7, 8, 9, 10, 11, 12, 13, 14, 15])),
        6..=9 => two(0x3000 + r.pick(&[0, 2, 3, 4, 4, 4, 5, 6, 7, 8, 10, 11, 12, 13, 14, 15])),
        10..=12 => 0x4000 | rn | r.pick(&[0, 1, 4, 5, 0x20, 0x21, 0x24, 0x25, 8, 0x18, 0x28, 9, 0x19, 0x29, 0x10, 0x10, 0x11, 0x15]),
        13 => 0x4000 | rn | r.pick(&[0x0A, 0x1A, 0x2A, 0x2A]),
        14 => r.pick(&[0x0002, 0x0012, 0x0022, 0x000A, 0x001A, 0x002A, 0x0029]) | rn,
        15 => r.pick(&[0x0008, 0x0018, 0x0019, 0x0028, 0x0009]),
        16 => two(0x0007),
        17 => 0x7000 | rn | r.below(256),
        18 => 0xE000 | rn | r.below(256),
        19 => r.pick(&[0xC700, 0xC800, 0xC900, 0xCA00, 0xCB00, 0x8800]) | r.below(256),
        // Loads, stores.
        20..=22 => 0x6000 | rn | p << 4 | r.pick(&[0, 1, 2, 2, 4, 5, 6]),
        23 | 24 => 0x2000 | p << 8 | rm | r.pick(&[0, 1, 2, 2, 4, 5, 6]),
        25 | 26 => 0x5000 | rn | p << 4 | d,
        27 => 0x1000 | p << 8 | rm | d,
        28 => r.pick(&[0x8000, 0x8100, 0x8400, 0x8500]) | p << 4 | d,
        29 => r.pick(&[0x9000, 0xD000]) | rn | r.below(24),
        30 => r.pick(&[0xC000, 0xC100, 0xC200, 0xC400, 0xC500, 0xC600]) | r.below(64),
        31 => r.pick(&[0x4F22, 0x4F26, 0x4F02, 0x4F06, 0x4F12, 0x4F16, 0x4F13, 0x4F03]),
        32 => r.pick(&[0x000F, 0x400F, 0x401B]) | p << 8 | if r.below(2) == 0 { p << 4 } else { 0x90 },
        // Branches.
        33..=35 => r.pick(&[0x8900, 0x8B00, 0x8D00, 0x8F00]) | (r.below(40).wrapping_sub(24) & 0xFF),
        36 => r.pick(&[0xA000, 0xB000]) | (r.below(60).wrapping_sub(34) & 0xFFF),
        37 => r.pick(&[0x4D0B, 0x4D2B, 0x000B]),
        38 => two(r.pick(&[0x0004, 0x0005, 0x0006, 0x000C, 0x000D, 0x000E])),
        _ if r.below(30) == 0 => r.next(),
        _ => 0x0009,
    }) as u16
}

fn program(seed: u64) -> (Sh7604, Board) {
    let mut r = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut b = Board { ram: vec![0; RAM], cart: vec![0; 0x1_0000], now: 0, waits: 0, level: 0, stopped: false, log: Vec::new() };
    for (at, byte) in b.ram.iter_mut().enumerate().skip(0x7000) {
        *byte = (at as u32).wrapping_mul(r.0 as u32 | 1) as u8 >> (at & 3);
    }
    // One in each memory, and then back to its start.
    for code in [&mut b.ram[0x1000..], &mut b.cart[0x1000..]] {
        for i in 0..LENGTH + 2 {
            let op = match i {
                LENGTH => 0xAF5E,
                i if i > LENGTH => 0x0009,
                _ => instruction(&mut r),
            };
            code[i * 2..i * 2 + 2].copy_from_slice(&op.to_be_bytes());
        }
    }
    for v in 0..256 {
        let to = r.pick(&[CODE, CART + 0x1000]) + r.below(LENGTH as u32) * 2;
        b.write(0x0600_0000 + v * 4, 4, to);
    }
    // What a return finds on the stack.
    for at in (DATA + 0x2000..DATA + 0x6000).step_by(4) {
        let to = r.pick(&[CODE, CART + 0x1000]) + r.below(LENGTH as u32) * 2;
        b.write(at, 4, to);
    }
    let mut sh = Sh7604::new(false);
    // The cache on, empty, and at times two ways of it memory.
    let ways = if r.below(6) == 0 { 0x19 } else { 0x11 };
    sh.write(&mut b, 0xFFFF_FE92, &[ways]);
    // The free timer's compare interrupt.
    sh.write(&mut b, 0xFFFF_FE10, &[0x08]);
    sh.write(&mut b, 0xFFFF_FE60, &[0x0F, 0x00]);
    for n in &mut sh.cpu.r[..8] {
        *n = if r.below(2) == 0 { r.next() } else { r.below(64) };
    }
    for n in &mut sh.cpu.r[8..13] {
        *n = match r.below(24) {
            0..=8 => DATA,
            9..=11 => DATA + 0x2000_0000,
            12 | 13 => CART + 0x8000,
            14 | 15 => CART + 0x2000_8000,
            16 => 0x2000_4000,
            17 => 0x4600_1000,
            18 => 0xC000_0000,
            19 => 0x6600_1000,
            20 => 0xFFFF_FE10,
            21 => 0xFFFF_FF00,
            22 => CODE + 0x80,
            _ => DATA + 1,
        } + r.below(16) * 4;
    }
    sh.cpu.r[13] = CODE + r.below(LENGTH as u32) * 2 + (r.below(8) == 0) as u32;
    sh.cpu.r[15] = DATA + 0x4000;
    sh.cpu.pr = CART + 0x1000 + r.below(LENGTH as u32) * 2;
    sh.cpu.gbr = r.pick(&[DATA + 0x100, 0x2000_4000]);
    sh.cpu.vbr = 0x0600_0000;
    sh.cpu.sr = 0;
    sh.cpu.pc = CODE;
    sh.cpu.next = CODE + 2;
    b.log.clear();
    b.waits = 0;
    (sh, b)
}

fn state(sh: &Sh7604) -> Vec<u8> {
    let mut w = StateWriter::new();
    sh.save_state(&mut w);
    w.into_bytes()
}

#[test]
fn random_programs_run_the_same() {
    let Ok(_) = Jit::new() else { return };
    let mut in_blocks = 0;
    let mut stepped = 0;
    for seed in 1..=1500 {
        let (mut a, mut ab) = program(seed);
        let (mut b, mut bb) = (a.clone(), ab.clone());
        let mut jit = Jit::eager().unwrap();
        let mut r = Random(seed | 1 << 40);
        let (mut at, mut bt) = (0u64, 0u64);
        for turn in 0..400 {
            let until = at + 1 + u64::from(r.below(if turn % 4 == 0 { 600 } else { 70 }));
            let before = a.cpu.pc;
            while at < until {
                ab.now = at;
                at += u64::from(a.step(&mut ab));
            }
            while bt < until {
                let from = bt;
                if jit.run(&mut b, &mut bb, &mut bt, until) == Ran::Some {
                    in_blocks += bt - from;
                } else {
                    bb.now = bt;
                    let cycles = u64::from(b.step(&mut bb));
                    stepped += cycles;
                    bt += cycles;
                }
            }
            assert_eq!((at, &a.cpu, a.fetched()), (bt, &b.cpu, b.fetched()), "program {seed}, turn {turn} from {before:08X}");
            assert!(ab.log == bb.log && state(&a) == state(&b), "program {seed}, turn {turn} from {before:08X}");
            // Exceptions nobody returns from fill the stack.
            if !(DATA + 0x3000..DATA + 0x5000).contains(&a.cpu.r[15]) {
                (a.cpu.r[15], b.cpu.r[15]) = (DATA + 0x4000, DATA + 0x4000);
            }
            if r.below(12) == 0 {
                let level = r.below(16) as u8;
                (ab.level, bb.level) = (level, level);
            }
        }
        assert!(ab.ram == bb.ram && ab.cart == bb.cart, "program {seed}'s memory");
    }
    // Most of it is to be tested, not left to the interpreter.
    assert!(in_blocks > stepped, "{in_blocks} cycles in blocks, {stepped} outside");
}
