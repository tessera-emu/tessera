//! Runs the SH-4 single-step tests (SingleStepTests/sh4, MIT) for the
//! instructions the SH-2 has too: a NOP, the instruction, one for a delayed
//! branch's slot and another NOP, with the registers before and after and
//! what was read or written.
//!
//! The tests come from an emulator of the SH-4 (Reicast), not from a chip.
//! Four of its instructions aren't the SH-2's and are left out: RTE, TRAPA
//! and the two that load SR. So is SLEEP, which it runs over and over, where
//! the SH-2's manual has an interrupt come back to what follows. Their addresses are drawn at random, so the
//! address error is off here. `src/sh2.rs` tests what's left out.
//!
//! Test files are not redistributed with Tessera, and they run locally, not
//! in CI. `tools/fetch-sega32x-test-roms.sh` puts them under
//! `test-roms/sega32x/`; `TESSERA_SEGA32X_TEST_ROMS` points elsewhere. With
//! none present the test prints a notice and passes.
//!
//!     cargo test --release -p tessera-cpu --test sh2 -- --nocapture

use std::path::{Path, PathBuf};

use tessera_cpu::sh2::{Bus, Cpu};

const RECORD: usize = 788;
const NOT_THE_SAME: [&str; 5] = ["0000000000011011", "0000000000101011", "0100mmmm00000111", "0100mmmm00001110", "11000011iiiiiiii"];

fn folder() -> PathBuf {
    std::env::var_os("TESSERA_SEGA32X_TEST_ROMS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-roms/sega32x"))
        .join("sh4-steps")
}

/// One data access: whether it's a write, where, the value and the bytes.
type Access = (bool, u32, u32, u32);

struct Tape {
    pc: u32,
    code: [u16; 5],
    /// What a read is answered with.
    value: u32,
    seen: Vec<Access>,
}

impl Tape {
    fn read(&mut self, addr: u32, size: u32) -> u32 {
        let v = self.value & (u32::MAX >> (32 - size * 8));
        self.seen.push((false, addr, v, size));
        v
    }
}

impl Bus for Tape {
    const ALIGNED: bool = false;

    fn fetch(&mut self, addr: u32) -> u16 {
        let at = addr.wrapping_sub(self.pc) / 2;
        self.code[at.min(4) as usize]
    }
    fn read8(&mut self, addr: u32) -> u8 {
        self.read(addr, 1) as u8
    }
    fn read16(&mut self, addr: u32) -> u16 {
        self.read(addr, 2) as u16
    }
    fn read32(&mut self, addr: u32) -> u32 {
        self.read(addr, 4)
    }
    fn write8(&mut self, addr: u32, value: u8) {
        self.seen.push((true, addr, value.into(), 1));
    }
    fn write16(&mut self, addr: u32, value: u16) {
        self.seen.push((true, addr, value.into(), 2));
    }
    fn write32(&mut self, addr: u32, value: u32) {
        self.seen.push((true, addr, value, 4));
    }
}

fn word(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn state(b: &[u8]) -> Cpu {
    let v = |i: usize| word(b, 8 + i * 4);
    let mut cpu = Cpu::default();
    cpu.r = std::array::from_fn(v);
    (cpu.gbr, cpu.sr, cpu.vbr, cpu.macl, cpu.mach, cpu.pr) = (v(57), v(58), v(61), v(64), v(65), v(66));
    cpu.jump(v(56));
    cpu
}

/// What went wrong with one test, if anything did.
fn run(b: &[u8]) -> Option<String> {
    let (mut cpu, want) = (state(&b[4..]), state(&b[4 + 284..]));
    let cycles = 4 + 284 * 2 + 12;
    let mut expected = Vec::new();
    for c in 0..4 {
        let c = cycles + c * 44;
        // Bit 0 for a read, bit 1 for a write; a value has 64 bits.
        if word(b, c) & 1 != 0 {
            expected.push((false, word(b, c + 28), word(b, c + 32), word(b, c + 40)));
        }
        if word(b, c) & 2 != 0 {
            expected.push((true, word(b, c + 12), word(b, c + 16), word(b, c + 24)));
        }
    }
    let code = std::array::from_fn(|i| word(b, RECORD - 20 + i * 4) as u16);
    let value = expected.iter().find(|a| !a.0).map_or(0, |a| a.2);
    let mut tape = Tape { pc: cpu.pc, code, value, seen: Vec::new() };
    for _ in 0..4 {
        cpu.step(&mut tape);
    }
    // A branch back to itself is the fourth instruction too, and there it
    // counts as one with its slot.
    if cpu.next != cpu.pc.wrapping_add(2) {
        cpu.step(&mut tape);
    }
    let all = |c: &Cpu| (c.r, c.pc, c.sr, c.gbr, c.vbr, c.mach, c.macl, c.pr);
    let (got, want) = (all(&cpu), all(&want));
    (got != want || tape.seen != expected).then(|| format!("{code:04X?}\n   got {got:X?} {:X?}\n  want {want:X?} {expected:X?}", tape.seen))
}

#[test]
fn single_steps() {
    let dir = folder();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        eprintln!("no single-step tests in {}: nothing run", dir.display());
        return;
    };
    let mut files: Vec<PathBuf> = entries.filter_map(|e| Some(e.ok()?.path())).filter(|p| p.extension().is_some_and(|x| x == "bin")).collect();
    files.sort();
    let (mut total, mut bad) = (0, 0);
    for path in &files {
        let name = path.file_name().unwrap().to_string_lossy();
        if NOT_THE_SAME.iter().any(|n| name.starts_with(n)) {
            continue;
        }
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(bytes.len() % RECORD, 0, "{name}");
        let failed: Vec<String> = bytes.chunks(RECORD).filter_map(run).collect();
        total += bytes.len() / RECORD;
        bad += failed.len();
        if let Some(first) = failed.first() {
            println!("FAIL {name}: {}\n  {first}", failed.len());
        }
    }
    println!("{total} tests, {bad} failed");
    assert!(total > 0 && bad == 0, "{bad} of {total} single steps failed");
}
