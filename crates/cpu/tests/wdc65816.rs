//! Runs the 65816 single-step tests (SingleStepTests/65816, MIT): one
//! instruction per test, with the CPU's state and memory before and after
//! and every bus cycle between.
//!
//! Test files are not redistributed with Tessera, and they run locally, not
//! in CI. `tools/fetch-snes-test-roms.sh --cpu-steps` puts them under
//! `test-roms/snes/`; `TESSERA_SNES_TEST_ROMS` points elsewhere. With none
//! present the test prints a notice and passes.
//!
//! Every cycle the CPU makes is checked against the test's: a read or a
//! write by its address and value, and a cycle with no access by its
//! place among them.
//!
//! `TESSERA_816_STEPS=name` runs only the files with `name` in theirs, and
//! `TESSERA_816_STEPS_SHOW=n` prints the first `n` failures of each file.
//!
//!     cargo test --release -p tessera-cpu --test wdc65816 -- --nocapture

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;
use tessera_cpu::wdc65816::{Bus, Cpu};

fn folder() -> PathBuf {
    std::env::var_os("TESSERA_SNES_TEST_ROMS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-roms/snes"))
        .join("65816-steps/v1")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cycle {
    Read(u32, u8),
    Write(u32, u8),
    Idle,
}

#[derive(Default)]
struct Memory {
    bytes: HashMap<u32, u8>,
    cycles: Vec<Cycle>,
}

impl Bus for Memory {
    fn read(&mut self, addr: u32) -> u8 {
        let v = self.bytes.get(&addr).copied().unwrap_or(0);
        self.cycles.push(Cycle::Read(addr, v));
        v
    }

    fn write(&mut self, addr: u32, value: u8) {
        self.bytes.insert(addr, value);
        self.cycles.push(Cycle::Write(addr, value));
    }

    fn idle(&mut self) {
        self.cycles.push(Cycle::Idle);
    }
}

fn number(v: &Value, key: &str) -> u64 {
    v[key].as_u64().unwrap_or_else(|| panic!("no {key}"))
}

fn cpu(v: &Value) -> Cpu {
    let mut cpu = Cpu::new();
    cpu.pc = number(v, "pc") as u16;
    cpu.s = number(v, "s") as u16;
    cpu.p = number(v, "p") as u8;
    cpu.a = number(v, "a") as u16;
    cpu.x = number(v, "x") as u16;
    cpu.y = number(v, "y") as u16;
    cpu.dbr = number(v, "dbr") as u8;
    cpu.d = number(v, "d") as u16;
    cpu.pbr = number(v, "pbr") as u8;
    cpu.e = number(v, "e") != 0;
    // The tests start emulation mode with a stack anywhere; the chip
    // can't be in that state, and they end with it in page one.
    if cpu.e {
        cpu.s = 0x0100 | cpu.s & 0xFF;
    }
    cpu
}

fn ram(v: &Value) -> HashMap<u32, u8> {
    v["ram"].as_array().unwrap().iter().map(|pair| (pair[0].as_u64().unwrap() as u32, pair[1].as_u64().unwrap() as u8)).collect()
}

/// What became of a test.
enum Outcome {
    Passed,
    /// A case where the tests and the console differ.
    SetAside,
    Failed(String),
}

fn run(test: &Value) -> Outcome {
    match check(test) {
        None => Outcome::Passed,
        Some(_) if console_differs(test) => Outcome::SetAside,
        Some(why) => Outcome::Failed(why),
    }
}

/// `(dp,X)` in emulation mode, with the pointer's first byte the last of
/// a page and the direct page not starting on one: the console reads the
/// second byte from the start of the same page (gilyon's cputest checks
/// this on hardware), and the tests have it from the next page.
fn console_differs(test: &Value) -> bool {
    let cpu = cpu(&test["initial"]);
    let memory = ram(&test["initial"]);
    let at = (cpu.pbr as u32) << 16 | cpu.pc as u32;
    let byte = |at: u32| memory.get(&at).copied().unwrap_or(0);
    let pointer = cpu.d.wrapping_add(byte(at & 0xFF_0000 | (at as u16).wrapping_add(1) as u32) as u16).wrapping_add(cpu.x);
    cpu.e && byte(at) & 0x1F == 0x01 && cpu.d & 0xFF != 0 && pointer & 0xFF == 0xFF
}

/// What's wrong with how `test` ran, if anything.
fn check(test: &Value) -> Option<String> {
    let mut cpu = cpu(&test["initial"]);
    let mut memory = Memory { bytes: ram(&test["initial"]), cycles: Vec::new() };
    let (from, opcode) = (cpu.pc, memory.bytes.get(&((cpu.pbr as u32) << 16 | cpu.pc as u32)).copied().unwrap_or(0));
    cpu.step(&mut memory);
    // A block move is the instruction again for each byte: the tests have
    // the whole move.
    while matches!(opcode, 0x44 | 0x54) && cpu.pc == from {
        cpu.step(&mut memory);
    }
    // The tests give a wait or a stop one more cycle of doing nothing.
    if matches!(opcode, 0xCB | 0xDB) {
        cpu.step(&mut memory);
    }
    let want = cpu_of(&test["final"]);
    let got = (cpu.pc, cpu.s, cpu.p, cpu.a, cpu.x, cpu.y, cpu.dbr, cpu.d, cpu.pbr, cpu.e);
    if got != want {
        return Some(format!("registers (pc s p a x y dbr d pbr e): {got:X?}, expected {want:X?}"));
    }
    for (addr, v) in ram(&test["final"]) {
        if memory.bytes.get(&addr).copied().unwrap_or(0) != v {
            return Some(format!("memory at {addr:06X}: {:02X?}, expected {v:02X}", memory.bytes.get(&addr)));
        }
    }
    let expected: Vec<Cycle> = test["cycles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let pins = c[2].as_str().unwrap().as_bytes();
            // No address is valid: the processor is working inside itself.
            if pins[0] == b'-' && pins[1] == b'-' && pins[2] == b'-' {
                return Cycle::Idle;
            }
            let (addr, v) = (c[0].as_u64().unwrap() as u32, c[1].as_u64().unwrap_or(0) as u8);
            if pins[3] == b'r' { Cycle::Read(addr, v) } else { Cycle::Write(addr, v) }
        })
        .collect();
    if memory.cycles != expected {
        return Some(format!("cycles: {:X?}\n      expected {expected:X?}", memory.cycles));
    }
    None
}

fn cpu_of(v: &Value) -> (u16, u16, u8, u16, u16, u16, u8, u16, u8, bool) {
    let c = cpu(v);
    (c.pc, c.s, c.p, c.a, c.x, c.y, c.dbr, c.d, c.pbr, c.e)
}

#[test]
fn single_steps() {
    let dir = folder();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        eprintln!("no single-step tests in {}: nothing run", dir.display());
        return;
    };
    let only = std::env::var("TESSERA_816_STEPS").unwrap_or_default();
    let show: usize = std::env::var("TESSERA_816_STEPS_SHOW").ok().and_then(|n| n.parse().ok()).unwrap_or(0);
    let mut files: Vec<PathBuf> = entries.filter_map(|e| Some(e.ok()?.path())).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.retain(|p| p.file_name().unwrap().to_string_lossy().contains(&only));
    files.sort();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(path) = files.get(i) else { break };
                    let tests: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
                    let tests = tests.as_array().unwrap();
                    let (mut failed, mut aside) = (Vec::new(), 0);
                    for test in tests {
                        match run(test) {
                            Outcome::Passed => {}
                            Outcome::SetAside => aside += 1,
                            Outcome::Failed(why) => failed.push(format!("{}: {why}", test["name"].as_str().unwrap())),
                        }
                    }
                    results.lock().unwrap().push((path.file_name().unwrap().to_string_lossy().to_string(), tests.len(), failed, aside));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort();
    let (mut total, mut bad, mut set_aside) = (0, 0, 0);
    for (name, count, failed, aside) in &results {
        total += count;
        bad += failed.len();
        set_aside += aside;
        if !failed.is_empty() {
            println!("FAIL {name}: {} of {count}", failed.len());
            for why in failed.iter().take(show) {
                println!("  {why}");
            }
        }
    }
    println!("{} files, {total} tests, {bad} failed, {set_aside} set aside where the console differs", results.len());
    assert_eq!(bad, 0, "{bad} of {total} single steps failed");
}
