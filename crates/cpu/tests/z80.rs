//! Runs the Z80 single-step tests (SingleStepTests/z80, MIT): one
//! instruction per test, with the CPU's state and memory before and after
//! and the bus at every T-state between.
//!
//! Test files are not redistributed with Tessera, and they run locally, not
//! in CI. `tools/fetch-megadrive-test-roms.sh` puts them under
//! `test-roms/megadrive/`; `TESSERA_MEGADRIVE_TEST_ROMS` points elsewhere.
//! With none present the test prints a notice and passes.
//!
//! `TESSERA_Z80_STEPS=name` runs only the files with `name` in theirs, and
//! `TESSERA_Z80_STEPS_SHOW=n` prints the first `n` failures of each file.
//!
//!     cargo test --release -p tessera-cpu --test z80 -- --nocapture

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;
use tessera_cpu::z80::{Bus, Cpu};

fn folder() -> PathBuf {
    std::env::var_os("TESSERA_MEGADRIVE_TEST_ROMS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-roms/megadrive"))
        .join("z80-steps/v1")
}

/// The pins at one T-state: the address, the data if the bus carries any,
/// and which of read, write, memory request and I/O request are low.
type Pins = (u16, Option<u8>, &'static str);

struct Memory {
    bytes: HashMap<u16, u8>,
    /// What each port read gives, in order.
    ports: Vec<(u16, u8)>,
    pins: Vec<Pins>,
}

impl Memory {
    /// The address pins keep what they last had while nothing is on the bus.
    fn held(&self) -> u16 {
        self.pins.last().map_or(0, |p| p.0)
    }
}

impl Bus for Memory {
    fn fetch(&mut self, addr: u16, refresh: u16) -> u8 {
        let v = self.bytes.get(&addr).copied().unwrap_or(0);
        self.pins.extend([(addr, None, "----"), (addr, None, "r-m-"), (refresh, Some(v), "----"), (refresh, None, "----")]);
        v
    }

    fn read(&mut self, addr: u16) -> u8 {
        let v = self.bytes.get(&addr).copied().unwrap_or(0);
        self.pins.extend([(addr, None, "----"), (addr, None, "r-m-"), (addr, Some(v), "----")]);
        v
    }

    fn write(&mut self, addr: u16, value: u8) {
        self.bytes.insert(addr, value);
        self.pins.extend([(addr, None, "----"), (addr, Some(value), "-wm-"), (addr, None, "----")]);
    }

    fn input(&mut self, port: u16) -> u8 {
        let v = if self.ports.first().is_some_and(|p| p.0 == port) { self.ports.remove(0).1 } else { 0xFF };
        self.pins.extend([(port, None, "----"), (port, None, "----"), (port, None, "r--i"), (port, Some(v), "----")]);
        v
    }

    fn output(&mut self, port: u16, value: u8) {
        self.pins.extend([(port, None, "----"), (port, None, "----"), (port, Some(value), "-w-i"), (port, None, "----")]);
    }

    fn idle(&mut self, t: u32) {
        let held = self.held();
        self.pins.extend((0..t).map(|_| (held, None, "----")));
    }
}

fn cpu(v: &Value) -> Cpu {
    let n = |key: &str| v[key].as_u64().unwrap_or_else(|| panic!("no {key}"));
    Cpu {
        a: n("a") as u8,
        f: n("f") as u8,
        b: n("b") as u8,
        c: n("c") as u8,
        d: n("d") as u8,
        e: n("e") as u8,
        h: n("h") as u8,
        l: n("l") as u8,
        af_: n("af_") as u16,
        bc_: n("bc_") as u16,
        de_: n("de_") as u16,
        hl_: n("hl_") as u16,
        ix: n("ix") as u16,
        iy: n("iy") as u16,
        sp: n("sp") as u16,
        pc: n("pc") as u16,
        wz: n("wz") as u16,
        i: n("i") as u8,
        r: n("r") as u8,
        iff1: n("iff1") != 0,
        iff2: n("iff2") != 0,
        im: n("im") as u8,
        halted: false,
        ei: n("ei") != 0,
        p: n("p") != 0,
        q: n("q") as u8,
    }
}

fn ram(v: &Value) -> HashMap<u16, u8> {
    v["ram"].as_array().unwrap().iter().map(|pair| (pair[0].as_u64().unwrap() as u16, pair[1].as_u64().unwrap() as u8)).collect()
}

fn kind(s: &str) -> &'static str {
    match s {
        "----" => "----",
        "r-m-" => "r-m-",
        "-wm-" => "-wm-",
        "r--i" => "r--i",
        "-w-i" => "-w-i",
        other => panic!("pins {other}"),
    }
}

/// What's wrong with how `test` ran, if anything.
fn run(test: &Value) -> Option<String> {
    let mut cpu = cpu(&test["initial"]);
    let ports = test["ports"].as_array().map(|p| p.iter().filter(|p| p[2] == "r").map(|p| (p[0].as_u64().unwrap() as u16, p[1].as_u64().unwrap() as u8)).collect());
    let mut memory = Memory { bytes: ram(&test["initial"]), ports: ports.unwrap_or_default(), pins: Vec::new() };
    let expected: Vec<Pins> =
        test["cycles"].as_array().unwrap().iter().map(|c| (c[0].as_u64().unwrap() as u16, c[1].as_u64().map(|v| v as u8), kind(c[2].as_str().unwrap()))).collect();
    cpu.step(&mut memory);
    // The tests don't say whether the processor has halted.
    cpu.halted = false;
    let want = self::cpu(&test["final"]);
    if cpu != want {
        return Some(format!("registers: {cpu:X?}\n      expected {want:X?}"));
    }
    for (addr, v) in ram(&test["final"]) {
        if memory.bytes.get(&addr).copied().unwrap_or(0) != v {
            return Some(format!("memory at {addr:04X}: {:02X?}, expected {v:02X}", memory.bytes.get(&addr)));
        }
    }
    if memory.pins != expected {
        return Some(format!("pins: {:X?}\n      expected {expected:X?}", memory.pins));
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
    let only = std::env::var("TESSERA_Z80_STEPS").unwrap_or_default();
    let show: usize = std::env::var("TESSERA_Z80_STEPS_SHOW").ok().and_then(|n| n.parse().ok()).unwrap_or(0);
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
