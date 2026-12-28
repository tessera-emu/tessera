//! Runs the SPC700 single-step tests (SingleStepTests/spc700, MIT): one
//! instruction per test, with the CPU's state and memory before and after
//! and every cycle between.
//!
//! Test files are not redistributed with Tessera, and they run locally, not
//! in CI. `tools/fetch-snes-test-roms.sh` puts them under
//! `test-roms/snes/`; `TESSERA_SNES_TEST_ROMS` points elsewhere. With none
//! present the test prints a notice and passes.
//!
//! `TESSERA_SPC_STEPS=name` runs only the files with `name` in theirs, and
//! `TESSERA_SPC_STEPS_SHOW=n` prints the first `n` failures of each file.
//!
//!     cargo test --release -p tessera-cpu --test spc700 -- --nocapture

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;
use tessera_cpu::spc700::{Bus, Cpu};

fn folder() -> PathBuf {
    std::env::var_os("TESSERA_SNES_TEST_ROMS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-roms/snes"))
        .join("spc700-steps/v1")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cycle {
    /// The value is `None` where the test doesn't say what was read.
    Read(u16, Option<u8>),
    Write(u16, u8),
    Idle,
}

struct Memory {
    bytes: HashMap<u16, u8>,
    cycles: Vec<Cycle>,
}

impl Bus for Memory {
    fn read(&mut self, addr: u16) -> u8 {
        let v = self.bytes.get(&addr).copied();
        self.cycles.push(Cycle::Read(addr, v));
        v.unwrap_or(0)
    }

    fn write(&mut self, addr: u16, value: u8) {
        self.bytes.insert(addr, value);
        self.cycles.push(Cycle::Write(addr, value));
    }

    fn idle(&mut self) {
        self.cycles.push(Cycle::Idle);
    }
}

fn cpu(v: &Value) -> Cpu {
    let n = |key: &str| v[key].as_u64().unwrap_or_else(|| panic!("no {key}"));
    Cpu { a: n("a") as u8, x: n("x") as u8, y: n("y") as u8, sp: n("sp") as u8, pc: n("pc") as u16, psw: n("psw") as u8, stopped: false }
}

fn ram(v: &Value) -> HashMap<u16, u8> {
    v["ram"].as_array().unwrap().iter().map(|pair| (pair[0].as_u64().unwrap() as u16, pair[1].as_u64().unwrap() as u8)).collect()
}

/// What's wrong with how `test` ran, if anything.
fn run(test: &Value) -> Option<String> {
    let mut cpu = cpu(&test["initial"]);
    let mut memory = Memory { bytes: ram(&test["initial"]), cycles: Vec::new() };
    let expected: Vec<Cycle> = test["cycles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| match c[2].as_str().unwrap() {
            "wait" => Cycle::Idle,
            "read" => Cycle::Read(c[0].as_u64().unwrap() as u16, c[1].as_u64().map(|v| v as u8)),
            _ => Cycle::Write(c[0].as_u64().unwrap() as u16, c[1].as_u64().unwrap() as u8),
        })
        .collect();
    cpu.step(&mut memory);
    // The tests follow a stopped processor for a few cycles more.
    while cpu.stopped && memory.cycles.len() < expected.len() {
        cpu.step(&mut memory);
    }
    cpu.stopped = false;
    let want = self::cpu(&test["final"]);
    if cpu != want {
        return Some(format!("registers: {cpu:X?}\n      expected {want:X?}"));
    }
    for (addr, v) in ram(&test["final"]) {
        if memory.bytes.get(&addr).copied().unwrap_or(0) != v {
            return Some(format!("memory at {addr:04X}: {:02X?}, expected {v:02X}", memory.bytes.get(&addr)));
        }
    }
    // A read the test gives no value for is of memory the test never set.
    let same = memory.cycles.len() == expected.len()
        && memory.cycles.iter().zip(&expected).all(|(got, want)| match (got, want) {
            (Cycle::Read(a, _), Cycle::Read(b, None)) => a == b,
            _ => got == want,
        });
    if !same {
        return Some(format!("cycles: {:X?}\n      expected {expected:X?}", memory.cycles));
    }
    None
}

#[test]
fn single_steps() {
    let dir = folder();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        eprintln!("no single-step tests in {}: nothing run", dir.display());
        return;
    };
    let only = std::env::var("TESSERA_SPC_STEPS").unwrap_or_default();
    let show: usize = std::env::var("TESSERA_SPC_STEPS_SHOW").ok().and_then(|n| n.parse().ok()).unwrap_or(0);
    let mut files: Vec<PathBuf> = entries.filter_map(|e| Some(e.ok()?.path())).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.retain(|p| p.file_name().unwrap().to_string_lossy().contains(&only));
    files.sort();
    let (mut total, mut bad) = (0, 0);
    for path in &files {
        let tests: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let tests = tests.as_array().unwrap();
        let failed: Vec<String> = tests.iter().filter_map(|t| Some(format!("{}: {}", t["name"].as_str().unwrap(), run(t)?))).collect();
        total += tests.len();
        bad += failed.len();
        if !failed.is_empty() {
            println!("FAIL {}: {} of {}", path.file_name().unwrap().to_string_lossy(), failed.len(), tests.len());
            for why in failed.iter().take(show) {
                println!("  {why}");
            }
        }
    }
    println!("{} files, {total} tests, {bad} failed", files.len());
    assert_eq!(bad, 0, "{bad} of {total} single steps failed");
}
