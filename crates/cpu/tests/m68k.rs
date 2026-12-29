//! Runs the 68000 single-step tests (SingleStepTests/m68000, MIT): one
//! instruction per test, with the CPU's state and memory before and after
//! and every bus cycle between.
//!
//! Test files are not redistributed with Tessera, and they run locally, not
//! in CI. `tools/fetch-megadrive-test-roms.sh` puts them under
//! `test-roms/megadrive/`; `TESSERA_MEGADRIVE_TEST_ROMS` points elsewhere.
//! With none present the test prints a notice and passes.
//!
//! `TESSERA_M68K_STEPS=name` runs only the files with `name` in theirs, and
//! `TESSERA_M68K_STEPS_SHOW=n` prints the first `n` failures of each file.
//!
//!     cargo test --release -p tessera-cpu --test m68k -- --nocapture
//!
//! Every register, both words of the prefetch queue, every byte of memory
//! the test names, every bus cycle (kind, length, function code, address,
//! size and value) and the total length are compared. The tests list a run
//! of idle cycles as one entry, except that they start a new entry where an
//! address error begins and where RESET pulls its line. That split says
//! nothing about timing, so idle entries next to each other are added up on
//! both sides before the lists are compared.
//!
//! The tests were made with another emulator, and some are wrong: `KNOWN`
//! lists the kinds, with the evidence. All but three such cases are still
//! run, against what the test expects with only the wrong part put right,
//! and they are counted apart from the rest, kind by kind.
//!
//! `opcode_map` checks the decoding against the same project's list of what
//! each of the 65,536 opcodes is.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;
use tessera_cpu::m68k::{Bus, Cpu};

fn folder() -> PathBuf {
    std::env::var_os("TESSERA_MEGADRIVE_TEST_ROMS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-roms/megadrive"))
        .join("m68000-steps/68000/v1")
}

/// One entry of a test's list of what the bus did.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cycle {
    Idle(u32),
    /// `r`, `w` or `t`; how long; the function code; the address; whether
    /// it's a word; the value.
    Access(char, u32, u8, u32, bool, u16),
}

impl std::fmt::Debug for Cycle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Cycle::Idle(n) => write!(f, "n{n}"),
            Cycle::Access(kind, len, fc, addr, word, v) => write!(f, "{kind}{}{}[{fc}]{addr:06X}={v:X}", if word { 'w' } else { 'b' }, if len == 4 { String::new() } else { format!("({len})") }),
        }
    }
}

struct Memory {
    bytes: HashMap<u32, u8>,
    cycles: Vec<Cycle>,
}

impl Memory {
    fn byte(&self, addr: u32) -> u8 {
        self.bytes.get(&addr).copied().unwrap_or(0)
    }
}

impl Bus for Memory {
    fn read_word(&mut self, addr: u32, fc: u8) -> u16 {
        let v = u16::from(self.byte(addr)) << 8 | u16::from(self.byte(addr | 1));
        self.cycles.push(Cycle::Access('r', 4, fc, addr, true, v));
        v
    }

    fn read_byte(&mut self, addr: u32, fc: u8) -> u8 {
        let v = self.byte(addr);
        self.cycles.push(Cycle::Access('r', 4, fc, addr, false, v.into()));
        v
    }

    fn write_word(&mut self, addr: u32, fc: u8, value: u16) {
        self.bytes.insert(addr, (value >> 8) as u8);
        self.bytes.insert(addr | 1, value as u8);
        self.cycles.push(Cycle::Access('w', 4, fc, addr, true, value));
    }

    fn write_byte(&mut self, addr: u32, fc: u8, value: u8) {
        self.bytes.insert(addr, value);
        self.cycles.push(Cycle::Access('w', 4, fc, addr, false, value.into()));
    }

    fn test_and_set(&mut self, addr: u32, fc: u8) -> u8 {
        let v = self.byte(addr);
        self.bytes.insert(addr, v | 0x80);
        self.cycles.push(Cycle::Access('t', 10, fc, addr, false, (v | 0x80).into()));
        v
    }

    fn idle(&mut self, cycles: u32) {
        self.cycles.push(Cycle::Idle(cycles));
    }
}

/// The list with each run of idle entries made one.
fn merged(cycles: &[Cycle]) -> Vec<Cycle> {
    let mut out: Vec<Cycle> = Vec::with_capacity(cycles.len());
    for &c in cycles {
        match (out.last_mut(), c) {
            (Some(Cycle::Idle(a)), Cycle::Idle(b)) => *a += b,
            _ => out.push(c),
        }
    }
    out
}

/// What a test says of the processor, before or after.
#[derive(Clone, PartialEq, Eq)]
struct State {
    d: [u32; 8],
    a: [u32; 7],
    usp: u32,
    ssp: u32,
    sr: u16,
    pc: u32,
    prefetch: [u16; 2],
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "d {:X?} a {:X?} usp {:X} ssp {:X} sr {:04X} pc {:X} prefetch {:04X?}", self.d, self.a, self.usp, self.ssp, self.sr, self.pc, self.prefetch)
    }
}

fn state(v: &Value) -> State {
    let n = |key: &str| v[key].as_u64().unwrap_or_else(|| panic!("no {key}")) as u32;
    State {
        d: std::array::from_fn(|i| n(&format!("d{i}"))),
        a: std::array::from_fn(|i| n(&format!("a{i}"))),
        usp: n("usp"),
        ssp: n("ssp"),
        sr: n("sr") as u16,
        pc: n("pc"),
        prefetch: [v["prefetch"][0].as_u64().unwrap() as u16, v["prefetch"][1].as_u64().unwrap() as u16],
    }
}

fn cpu(s: &State) -> Cpu {
    let mut cpu = Cpu::default();
    (cpu.d, cpu.sr, cpu.pc, cpu.prefetch) = (s.d, s.sr, s.pc, s.prefetch);
    cpu.a[..7].copy_from_slice(&s.a);
    let supervisor = s.sr & 0x2000 != 0;
    cpu.a[7] = if supervisor { s.ssp } else { s.usp };
    cpu.other_sp = if supervisor { s.usp } else { s.ssp };
    cpu
}

fn seen(cpu: &Cpu) -> State {
    State { d: cpu.d, a: std::array::from_fn(|i| cpu.a[i]), usp: cpu.usp(), ssp: cpu.ssp(), sr: cpu.sr, pc: cpu.pc, prefetch: cpu.prefetch }
}

fn ram(v: &Value) -> HashMap<u32, u8> {
    v["ram"].as_array().unwrap().iter().map(|pair| (pair[0].as_u64().unwrap() as u32, pair[1].as_u64().unwrap() as u8)).collect()
}

fn cycles(v: &Value) -> Vec<Cycle> {
    let one = |t: &Value| {
        let n = |i: usize| t[i].as_u64().unwrap();
        match t[0].as_str().unwrap() {
            "n" => Cycle::Idle(n(1) as u32),
            kind => Cycle::Access(kind.chars().next().unwrap(), n(1) as u32, n(2) as u8, n(3) as u32, t[4] == ".w", n(5) as u16),
        }
    };
    v.as_array().unwrap().iter().map(one).collect()
}

/// A case as a rule sees it: its name, the state it starts from and the
/// memory it starts with.
struct Case<'a> {
    name: &'a str,
    before: &'a State,
    ram: &'a HashMap<u32, u8>,
}

impl Case<'_> {
    /// The opcode, which a name starts with.
    fn op(&self) -> u16 {
        self.name.get(..4).and_then(|hex| u16::from_str_radix(hex, 16).ok()).unwrap_or_else(|| panic!("no opcode in {}", self.name))
    }

    /// The word a DIVU or DIVS divides by, unless reading it is an address
    /// error.
    fn divisor(&self) -> Option<u16> {
        let (op, s) = (self.op(), self.before);
        let reg = usize::from(op & 7);
        let a = |r: usize| match r {
            7 if s.sr & 0x2000 != 0 => s.ssp,
            7 => s.usp,
            _ => s.a[r],
        };
        let byte = |addr: u32| u16::from(self.ram.get(&(addr & 0xFF_FFFF)).copied().unwrap_or(0));
        let word = |addr: u32| (addr & 1 == 0).then(|| byte(addr) << 8 | byte(addr.wrapping_add(1)));
        let ext = s.prefetch[1];
        let offset = ext as i16 as u32;
        let indexed = |base: u32| {
            let r = usize::from(ext >> 12 & 7);
            let index = if ext & 0x8000 != 0 { a(r) } else { s.d[r] };
            let index = if ext & 0x0800 != 0 { index } else { index as i16 as u32 };
            base.wrapping_add(index).wrapping_add(ext as i8 as u32)
        };
        match (op >> 3 & 7, reg) {
            (0, _) => Some(s.d[reg] as u16),
            (2 | 3, _) => word(a(reg)),
            (4, _) => word(a(reg).wrapping_sub(2)),
            (5, _) => word(a(reg).wrapping_add(offset)),
            (6, _) => word(indexed(a(reg))),
            (7, 0) => word(offset),
            (7, 1) => word(u32::from(ext) << 16 | u32::from(word(s.pc + 4)?)),
            (7, 2) => word((s.pc + 2).wrapping_add(offset)),
            (7, 3) => word(indexed(s.pc + 2)),
            (7, 4) => Some(ext),
            _ => panic!("{} divides by what?", self.name),
        }
    }

    /// The two numbers of a DIVU (`signed` false) or a DIVS that gets as
    /// far as dividing: no address error, and not by zero.
    fn division(&self, signed: bool) -> Option<(u32, u16)> {
        let op = self.op();
        if op & 0xF1C0 != if signed { 0x81C0 } else { 0x80C0 } {
            return None;
        }
        let divisor = self.divisor().filter(|&d| d != 0)?;
        Some((self.before.d[usize::from(op >> 9 & 7)], divisor))
    }

    /// The absolute values of what a DIVS divides.
    fn magnitudes(&self) -> Option<(u32, u32)> {
        let (dividend, divisor) = self.division(true)?;
        Some(((dividend as i32).unsigned_abs(), (divisor as i16).unsigned_abs().into()))
    }
}

/// What to do with a case the tests have wrong.
#[derive(Clone, Copy)]
enum Fix {
    /// Nothing it expects can be trusted: not run.
    Skip,
    /// Run, and everything must match what the test expects but for this:
    /// these bits of the status register set and these clear, and the last
    /// run of idle cycles, and so the length, this much longer.
    Expect { set: u16, clear: u16, wait: u32 },
}

/// Says what to do with a case if it is one of a kind the tests have wrong.
type Rule = fn(&Case) -> Option<Fix>;

/// The status register after a division that overflows: N set and Z clear,
/// where the tests leave both as they were. V set and C clear they have.
const OVERFLOWED: Fix = Fix::Expect { set: 0x08, clear: 0x04, wait: 0 };

/// The kinds of case the tests themselves have wrong: a name for each, to
/// count them by, and its rule.
const KNOWN: &[(&str, Rule)] = &[
    // Two cases of ASL.b #2,D2 expect all 32 bits of D2 to change (CDFB7FBE
    // to 2E5E4304, and 417C7E7D to 6461D390). A byte shift leaves the upper
    // 24 alone, as the file's other 8,063 cases have it.
    ("ASL.b changing the whole register (not run)", |case| matches!(case.name, "e502 [ASL.b Q, D2] 1583" | "e502 [ASL.b Q, D2] 1761").then_some(Fix::Skip)),
    // ASR of a negative number by a register's count greater than the
    // operand's size: the tests clear C and X. The chip shifts one place at
    // a time and each bit that falls out is a copy of the sign, so both
    // are set, as the same tests have it for a count equal to the size (the
    // result is all ones either way).
    ("ASR of a negative by more than its size: C and X", asr_past_the_size),
    // The suite's one division by zero, DIVU (d16,A7),D0, stacks the
    // address of the DIVU itself (0xC00). The manual has zero divide stack
    // the next instruction's (0xC04), as CHK, TRAP and TRAPV do in these
    // same tests, and as BlastEm does (m68k.cpu, divu: the trap pushes a PC
    // that is past the extension word and no further). Returning to the
    // DIVU would only trap again.
    ("division by zero stacking its own address (not run)", |case| (case.name == "80ef [DIVU (d16, A7), D0] 5745").then_some(Fix::Skip)),
    // ADDQ.l and SUBQ.l to an address register: the tests have 6 cycles,
    // 2 idle after the fetch. Motorola's manual has 8 for the long as for
    // the word (which the tests agree is 8), and BlastEm does too (m68k.cpu,
    // addq and subq: 4 cycles more for an address register whatever the
    // size). Expected here: the idle run and the length 2 longer.
    ("ADDQ.l and SUBQ.l to An: 8 cycles", |case| (case.op() & 0xF0F8 == 0x5088).then_some(Fix::Expect { set: 0, clear: 0, wait: 2 })),
    // A DIVU or DIVS that overflows: the tests set V, clear C and leave N
    // and Z. The manual calls N and Z undefined; the chip sets N and clears
    // Z, as BlastEm has it (m68k_util.c, divu() and divs()). For DIVU, and
    // for a DIVS whose dividend's upper half is as big as the divisor (both
    // without their signs), the timing is as the tests have it.
    ("DIVU overflow: N and Z", |case| case.division(false).filter(|&(dividend, divisor)| dividend >> 16 >= divisor.into()).map(|_| OVERFLOWED)),
    ("DIVS overflow caught early: N and Z", |case| case.magnitudes().filter(|&(dividend, divisor)| dividend >> 16 >= divisor).map(|_| OVERFLOWED)),
    // Any other DIVS overflow is one the chip cannot see until it has
    // divided and put the sign back, so it takes as long as a division
    // that fits: Jorge Cwik's measurements, and BlastEm's divs(). The
    // tests end these 12 idle cycles in (14 for a negative dividend), like
    // the early kind. The length expected here is worked out apart from
    // the core, which counts bits of the quotient: `divs_wait` goes through
    // the chip's steps as BlastEm's divs() does. N and Z as above.
    ("DIVS overflow caught late: N and Z, and the full length", divs_late_overflow),
];

/// ASR, by a count in a register that is more than the operand has bits, of
/// a negative operand.
fn asr_past_the_size(case: &Case) -> Option<Fix> {
    let op = case.op();
    if op & 0xF138 != 0xE020 || op & 0xC0 == 0xC0 {
        return None;
    }
    let bits = 8u32 << (op >> 6 & 3);
    let count = case.before.d[usize::from(op >> 9 & 7)] & 63;
    (count > bits && case.before.d[usize::from(op & 7)] >> (bits - 1) & 1 != 0).then_some(Fix::Expect { set: 0x11, clear: 0, wait: 0 })
}

/// A DIVS whose quotient fits in 16 bits without its sign and not with it.
fn divs_late_overflow(case: &Case) -> Option<Fix> {
    let (dividend, divisor) = case.division(true)?;
    let (negative, minus) = ((dividend as i32) < 0, (divisor as i16) < 0);
    let (dividend, divisor) = case.magnitudes()?;
    let quotient = dividend / divisor;
    if dividend >> 16 >= divisor || quotient < 0x8000 || (quotient == 0x8000 && negative != minus) {
        return None;
    }
    let early = if negative { 14 } else { 12 };
    Some(Fix::Expect { set: 0x08, clear: 0x04, wait: divs_wait(dividend, divisor, negative, minus) - early })
}

/// The idle cycles of a DIVS that isn't caught early, from the absolute
/// values and the signs of dividend and divisor. After BlastEm's divs()
/// (Michael Pavone, GPL-3.0-or-later), which follows the chip's microcode:
/// 15 steps of shift and compare, longer when nothing is subtracted, and
/// then what each pair of signs costs to put back.
fn divs_wait(mut dividend: u32, divisor: u32, negative: bool, minus: bool) -> u32 {
    let divisor = divisor << 16;
    let mut cycles = if negative { 10 } else { 8 };
    for _ in 0..15 {
        dividend <<= 1;
        if dividend >= divisor {
            dividend -= divisor;
            cycles += 6;
        } else {
            cycles += 8;
        }
    }
    cycles + 4 + if minus { 16 } else if negative { 18 } else { 14 }
}

/// Which kind of known-wrong case this is, and what to do about it.
fn known(case: &Case) -> Option<(usize, Fix)> {
    KNOWN.iter().enumerate().find_map(|(i, (_, rule))| Some((i, rule(case)?)))
}

/// What's wrong with how `test` ran, if anything. `fix` is what to expect
/// that the test doesn't.
fn run(test: &Value, before: &State, fix: Option<Fix>) -> Option<String> {
    let (set, clear, wait) = match fix {
        Some(Fix::Expect { set, clear, wait }) => (set, clear, wait),
        _ => (0, 0, 0),
    };
    let mut cpu = cpu(before);
    let mut memory = Memory { bytes: ram(&test["initial"]), cycles: Vec::new() };
    cpu.step(&mut memory);
    let got = seen(&cpu);
    let mut want = state(&test["final"]);
    want.sr = (want.sr | set) & !clear;
    let mut expected = merged(&cycles(&test["transactions"]));
    if wait != 0 {
        let Some(Cycle::Idle(n)) = expected.iter_mut().rev().find(|c| matches!(c, Cycle::Idle(_))) else { panic!("no idle run to make longer") };
        *n += wait;
    }
    let trail = || format!("\n      before   {before:?}\n      bus      {:?}\n      expected {expected:?}", memory.cycles);
    if got != want {
        return Some(format!("registers\n      after    {got:?}\n      expected {want:?}{}", trail()));
    }
    let mut after: Vec<(u32, u8)> = ram(&test["final"]).into_iter().collect();
    after.sort();
    for (addr, v) in after {
        if memory.byte(addr) != v {
            return Some(format!("memory at {addr:06X}: {:02X}, expected {v:02X}{}", memory.byte(addr), trail()));
        }
    }
    if merged(&memory.cycles) != expected {
        return Some(format!("bus{}", trail()));
    }
    let length: u32 = memory
        .cycles
        .iter()
        .map(|c| match *c {
            Cycle::Idle(n) | Cycle::Access(_, n, ..) => n,
        })
        .sum();
    let full = test["length"].as_u64().unwrap() + u64::from(wait);
    if u64::from(length) != full {
        return Some(format!("{length} cycles, expected {full}{}", trail()));
    }
    None
}

/// One file's tests: how many, how many set aside by each rule of `KNOWN`,
/// and what failed.
fn file(path: &Path) -> (usize, Vec<usize>, Vec<String>) {
    let mut text = Vec::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap()).read_to_end(&mut text).unwrap();
    let tests: Value = serde_json::from_slice(&text).unwrap();
    let tests = tests.as_array().unwrap();
    let mut aside = vec![0; KNOWN.len()];
    let mut failed = Vec::new();
    for t in tests {
        let name = t["name"].as_str().unwrap();
        let before = state(&t["initial"]);
        let fix = known(&Case { name, before: &before, ram: &ram(&t["initial"]) });
        if let Some((rule, _)) = fix {
            aside[rule] += 1;
        }
        let fix = fix.map(|(_, fix)| fix);
        if matches!(fix, Some(Fix::Skip)) {
            continue;
        }
        if let Some(why) = run(t, &before, fix) {
            failed.push(format!("{name}: {why}"));
        }
    }
    (tests.len(), aside, failed)
}

#[test]
fn single_steps() {
    let dir = folder();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        eprintln!("no single-step tests in {}: nothing run", dir.display());
        return;
    };
    let only = std::env::var("TESSERA_M68K_STEPS").unwrap_or_default();
    let show: usize = std::env::var("TESSERA_M68K_STEPS_SHOW").ok().and_then(|n| n.parse().ok()).unwrap_or(0);
    let mut files: Vec<PathBuf> = entries.filter_map(|e| Some(e.ok()?.path())).filter(|p| p.to_string_lossy().ends_with(".json.gz")).collect();
    files.retain(|p| p.file_name().unwrap().to_string_lossy().contains(&only));
    files.sort();
    // The files are a gigabyte of JSON between them: a few at a time.
    let next = AtomicUsize::new(0);
    let results = Mutex::new(vec![None; files.len()]);
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(1, |n| n.get().min(8)) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = files.get(i) else { break };
                    let result = file(path);
                    results.lock().unwrap()[i] = Some(result);
                }
            });
        }
    });
    let (mut total, mut aside, mut bad) = (0, vec![0; KNOWN.len()], 0);
    for (path, result) in files.iter().zip(results.into_inner().unwrap()) {
        let (tests, known, failed) = result.unwrap();
        total += tests;
        aside.iter_mut().zip(known).for_each(|(sum, n)| *sum += n);
        bad += failed.len();
        if !failed.is_empty() {
            println!("FAIL {}: {} of {}", path.file_name().unwrap().to_string_lossy(), failed.len(), tests);
            for why in failed.iter().take(show) {
                println!("  {why}");
            }
        }
    }
    for ((kind, _), n) in KNOWN.iter().zip(&aside) {
        println!("{n:>7} set aside: {kind}");
    }
    println!("{} files, {total} tests, {bad} failed, {} set aside as wrong in the tests", files.len(), aside.iter().sum::<usize>());
    assert_eq!(bad, 0, "{bad} of {total} single steps failed");
}

/// The tests' list of what each of the 65,536 opcodes is: the core must
/// take the illegal-instruction exception (or line A's or line F's) for
/// exactly those the list has as no instruction.
#[test]
fn opcode_map() {
    let path = folder().join("../../map/68000.official.json");
    let Ok(text) = std::fs::read(&path) else {
        eprintln!("no opcode map at {}: nothing run", path.display());
        return;
    };
    let map: Value = serde_json::from_slice(&text).unwrap();
    let mut bad = 0;
    for op in 0..=0xFFFFu16 {
        let listed = map[format!("{op:04x}")].as_str().unwrap();
        let mut cpu = Cpu::default();
        (cpu.sr, cpu.pc, cpu.prefetch) = (0x2700, 0x1000, [op, 0]);
        cpu.a = std::array::from_fn(|i| 0x4000 + 0x100 * i as u32);
        let mut memory = Memory { bytes: HashMap::new(), cycles: Vec::new() };
        cpu.step(&mut memory);
        let vector = match op >> 12 {
            0xA => 0x28,
            0xF => 0x2C,
            _ => 0x10,
        };
        let refused = memory.cycles.iter().any(|c| matches!(*c, Cycle::Access('r', _, 5, addr, ..) if addr == vector));
        if refused != (listed == "None") {
            bad += 1;
            if bad <= 20 {
                println!("{op:04X} is {listed} in the list: {}", if refused { "refused" } else { "run" });
            }
        }
    }
    assert_eq!(bad, 0, "{bad} opcodes decoded differently from the list");
}
