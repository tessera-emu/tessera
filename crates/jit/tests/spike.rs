//! The JIT spike's checks: compiled blocks against the interpreter on
//! random blocks, and a block patched while in executable memory. Run by
//! CI on every host it tests (x86-64 and ARM64 Linux, Windows, macOS on ARM64),
//! and on Android with cargo-ndk.

use tessera_cpu::mips::{Cpu, MipsBus};
use tessera_jit::exec::ExecMemory;
use tessera_jit::spike::{self, Block, asm};

const PC: u32 = 0x8001_0000;

/// Code only: a block runs from PC with no loads or stores.
struct Code(Vec<u32>);

impl MipsBus for Code {
    fn load8(&mut self, _: u32) -> u8 {
        0
    }
    fn load16(&mut self, _: u32) -> u16 {
        0
    }
    fn load32(&mut self, addr: u32) -> u32 {
        self.0.get((addr.wrapping_sub(PC) / 4) as usize).copied().unwrap_or(0)
    }
    fn store8(&mut self, _: u32, _: u8) {}
    fn store16(&mut self, _: u32, _: u16) {}
    fn store32(&mut self, _: u32, _: u32) {}
}

fn random_regs(seed: u32) -> [u32; 32] {
    let mut regs = std::array::from_fn(|i| (i as u32 + seed).wrapping_mul(0x9E37_79B9).rotate_left(i as u32));
    regs[0] = 0;
    // Some small values, so shifts by register and comparisons vary.
    regs[3] = seed % 40;
    regs[7] = (seed % 3).wrapping_sub(1);
    regs
}

/// The interpreter's registers after the block.
fn interpret(words: &[u32], regs: [u32; 32]) -> ([u32; 32], u32) {
    let mut cpu = Cpu::new();
    cpu.regs = regs;
    cpu.pc = PC;
    let mut bus = Code(words.to_vec());
    for _ in words {
        cpu.step(&mut bus);
    }
    (cpu.regs, cpu.pc)
}

fn check(mem: &ExecMemory, block: &Block, words: &[u32], seed: u32) {
    let start = random_regs(seed);
    let (want, want_pc) = interpret(words, start);
    let mut regs = start;
    let pc = unsafe { block.run(mem, &mut regs) };
    assert_eq!((regs, pc), (want, want_pc), "block {seed}: {words:08x?}");
}

#[test]
fn blocks_match_the_interpreter() {
    let mut mem = ExecMemory::new(4 << 20).unwrap();
    for seed in 1..200u32 {
        let words = spike::random_words(seed as u64, 1 + seed as usize % 40);
        let block = asm::compile(&spike::source(&words, PC), &mut mem).unwrap();
        for run in 0..4 {
            check(&mem, &block, &words, seed * 7 + run);
        }
    }
}

#[test]
fn a_block_patched_in_place_jumps_to_the_next() {
    let mut mem = ExecMemory::new(64 << 10).unwrap();
    let first = spike::random_words(11, 12);
    let second = spike::random_words(12, 9);
    let a = asm::compile(&spike::source(&first, PC), &mut mem).unwrap();
    let b = asm::compile(&spike::source(&second, PC + 4 * 12), &mut mem).unwrap();

    let start = random_regs(5);
    let mut regs = start;
    assert_eq!(unsafe { a.run(&mem, &mut regs) }, PC + 4 * 12, "before linking");

    // Linked, running the first block runs both.
    asm::link(&mut mem, &a, &b);
    let both: Vec<u32> = first.iter().chain(&second).copied().collect();
    let (want, want_pc) = interpret(&both, start);
    let mut regs = start;
    let pc = unsafe { a.run(&mem, &mut regs) };
    assert_eq!((regs, pc), (want, want_pc));
}

#[test]
fn memory_runs_out_cleanly() {
    let mut mem = ExecMemory::new(1).unwrap();
    let page = mem.capacity();
    assert!(mem.push(&vec![0; page]).is_some());
    assert!(mem.push(&[0]).is_none());
    mem.clear();
    assert_eq!(mem.used(), 0);
}
