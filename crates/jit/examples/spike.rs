//! Times the JIT spike: how long a block takes to compile, how big it is,
//! and how fast it runs next to the interpreter. (Cranelift was timed here
//! too until decision 2; its numbers are in docs/systems/psx/plan.md.)
//!
//!   cargo run --release -p tessera-jit --example spike
//!
//! On Android, build with cargo-ndk, push the binary to /data/local/tmp
//! and run it there over adb.

use std::hint::black_box;
use std::time::{Duration, Instant};
use tessera_cpu::mips::{Cpu, MipsBus};
use tessera_jit::exec::ExecMemory;
use tessera_jit::spike::{self, Block, asm};

const PC: u32 = 0x8001_0000;
const BLOCKS: usize = 2000;
const RUNS: usize = 2000;

struct Code(Vec<u32>);

impl MipsBus for Code {
    fn load8(&mut self, _: u32) -> u8 {
        0
    }
    fn load16(&mut self, _: u32) -> u16 {
        0
    }
    fn load32(&mut self, addr: u32) -> u32 {
        self.0[(addr.wrapping_sub(PC) / 4) as usize]
    }
    fn store8(&mut self, _: u32, _: u8) {}
    fn store16(&mut self, _: u32, _: u16) {}
    fn store32(&mut self, _: u32, _: u32) {}
}

struct Result {
    name: &'static str,
    compile: Duration,
    bytes: usize,
    run: Duration,
}

fn main() {
    // Blocks of 4 to 31 instructions, about the PS1's usual run between
    // branches.
    let words: Vec<Vec<u32>> = (0..BLOCKS).map(|i| spike::random_words(i as u64 + 1, 4 + i % 28)).collect();
    let sources: Vec<_> = words.iter().map(|w| spike::source(w, PC)).collect();
    let guest: usize = words.iter().map(Vec::len).sum();
    let mut regs = [0x1234_5678u32; 32];
    regs[0] = 0;

    let mut results = Vec::new();
    let mut mem = ExecMemory::new(64 << 20).unwrap();

    let start = Instant::now();
    let blocks: Vec<Block> = sources.iter().map(|s| asm::compile(s, &mut mem).unwrap()).collect();
    let compile = start.elapsed();
    results.push(Result { name: "dynasm-rs", compile, bytes: mem.used(), run: time(&mem, &blocks, regs) });


    let interpreter = interpret(&words, regs);

    println!(
        "{} on {} {}: {BLOCKS} blocks, {guest} guest instructions (average {:.1} a block)",
        env!("CARGO_PKG_NAME"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        guest as f64 / BLOCKS as f64
    );
    println!("{:<14} {:>14} {:>14} {:>14} {:>14}", "", "compile/block", "host bytes/op", "run ns/op", "vs interpreter");
    let per_op = |d: Duration| d.as_nanos() as f64 / (guest * RUNS) as f64;
    for r in &results {
        println!(
            "{:<14} {:>11.1} µs {:>14.1} {:>14.2} {:>13.1}×",
            r.name,
            r.compile.as_secs_f64() * 1e6 / BLOCKS as f64,
            r.bytes as f64 / guest as f64,
            per_op(r.run),
            per_op(interpreter) / per_op(r.run)
        );
    }
    println!("{:<14} {:>14} {:>14} {:>14.2}", "interpreter", "", "", per_op(interpreter));
}

/// Every block run RUNS times.
fn time(mem: &ExecMemory, blocks: &[Block], start: [u32; 32]) -> Duration {
    let mut regs = start;
    let t = Instant::now();
    for _ in 0..RUNS {
        for b in blocks {
            black_box(unsafe { b.run(mem, &mut regs) });
        }
    }
    black_box(regs);
    t.elapsed()
}

/// The same instructions through the interpreter.
fn interpret(words: &[Vec<u32>], start: [u32; 32]) -> Duration {
    let mut cpu = Cpu::new();
    cpu.regs = start;
    let buses: Vec<Code> = words.iter().map(|w| Code(w.clone())).collect();
    let mut buses = buses;
    let t = Instant::now();
    for _ in 0..RUNS {
        for bus in &mut buses {
            cpu.pc = PC;
            for _ in 0..bus.0.len() {
                cpu.step(bus);
            }
        }
    }
    black_box(cpu.regs);
    t.elapsed()
}
