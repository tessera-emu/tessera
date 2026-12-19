//! Runs the R3000A single-step tests (SingleStepTests/r3000, MIT): 55 files
//! of 1,000 tests each, one instruction per test, with the CPU's state
//! before and after and every bus access between. They were generated from
//! ares' interpreter, so they're a floor, not proof (docs/systems/psx).
//!
//! Test files are not redistributed with Tessera, and they run locally, not
//! in CI. `tools/fetch-psx-test-roms.sh` puts them under `test-roms/psx/`;
//! `TESSERA_PSX_TEST_ROMS` points elsewhere. With none present the test
//! prints a notice and passes.
//!
//! Memory is what each test's accesses say it holds. Stores are compared by
//! the bytes they leave, not by how they're split: ares stores `SWL` and
//! `SWR` a byte or halfword at a time, and loads `LWL` and `LWR` the same
//! way, where the CPU reads the whole word.
//!
//!     cargo test --release -p tessera-cpu --test r3000 -- --nocapture

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use tessera_cpu::mips::{Cpu, Delay, MipsBus};

fn folder() -> PathBuf {
    std::env::var_os("TESSERA_PSX_TEST_ROMS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-roms/psx"))
        .join("r3000/v1")
}

/// The CPU's state as a test gives it.
#[derive(Debug, Clone, PartialEq)]
struct State {
    regs: [u32; 32],
    hi: u32,
    lo: u32,
    epc: u32,
    tar: u32,
    cause: u32,
    pc: u32,
    delay: Delay,
    /// A load in flight: register (0 for none) and value.
    load: (u8, u32),
}

struct Access {
    kind: u32,
    size: u32,
    addr: u32,
    value: u32,
}

struct Test {
    name: String,
    initial: State,
    expected: State,
    accesses: Vec<Access>,
}

/// Reads the `.json.bin` format, as the repository's `transcode_json.py`
/// documents it.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> &[u8] {
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        a
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn u64(&mut self) -> u64 {
        u64::from_le_bytes(self.take(8).try_into().unwrap())
    }
    fn state(&mut self) -> State {
        let mut regs = [0; 32];
        for r in &mut regs {
            *r = self.u32();
        }
        let (hi, lo, epc, tar, cause, pc) = (self.u32(), self.u32(), self.u32(), self.u32(), self.u32(), self.u32());
        let target = self.u32();
        let slot = self.u32() != 0;
        let take = self.u32() != 0;
        let load_reg = self.u32() as i32;
        let load_value = self.u32();
        let load = if load_reg > 0 { (load_reg as u8, load_value) } else { (0, 0) };
        State { regs, hi, lo, epc, tar, cause, pc, delay: Delay { slot, take, target }, load }
    }
    fn test(&mut self) -> Test {
        let name = self.take(51);
        let name = String::from_utf8_lossy(&name[1..1 + name[0] as usize]).into_owned();
        let _opcode = self.u32();
        let _opcode_addr = self.u32();
        let initial = self.state();
        let expected = self.state();
        let n = self.u32();
        let accesses = (0..n)
            .map(|_| {
                let value = self.u64() as u32;
                let kind = self.u32();
                let addr = self.u64() as u32;
                let size = self.u32();
                Access { kind, size, addr, value }
            })
            .collect();
        Test { name, initial, expected, accesses }
    }
}

fn read_tests(path: &Path) -> Vec<Test> {
    let data = std::fs::read(path).unwrap();
    let mut r = Reader(&data);
    let n = r.u32();
    (0..n).map(|_| r.test()).collect()
}

const READ: u32 = 1;
const WRITE: u32 = 2;
const FETCH: u32 = 4;

/// Memory as a test's accesses say it is, and what's stored to it.
struct TestBus {
    memory: BTreeMap<u32, u8>,
    stored: BTreeMap<u32, u8>,
    lines: u8,
}

impl TestBus {
    fn byte(&self, addr: u32) -> u8 {
        *self.memory.get(&addr).unwrap_or(&0)
    }
}

impl MipsBus for TestBus {
    fn load8(&mut self, addr: u32) -> u8 {
        self.byte(addr)
    }
    fn load16(&mut self, addr: u32) -> u16 {
        u16::from_le_bytes([self.byte(addr), self.byte(addr.wrapping_add(1))])
    }
    fn load32(&mut self, addr: u32) -> u32 {
        u32::from_le_bytes([0, 1, 2, 3].map(|i| self.byte(addr.wrapping_add(i))))
    }
    fn store8(&mut self, addr: u32, value: u8) {
        self.stored.insert(addr, value);
    }
    fn store16(&mut self, addr: u32, value: u16) {
        for (i, b) in value.to_le_bytes().into_iter().enumerate() {
            self.stored.insert(addr.wrapping_add(i as u32), b);
        }
    }
    fn store32(&mut self, addr: u32, value: u32) {
        for (i, b) in value.to_le_bytes().into_iter().enumerate() {
            self.stored.insert(addr.wrapping_add(i as u32), b);
        }
    }
    fn interrupts(&mut self) -> u8 {
        self.lines
    }
}

/// Run one test: `None` if it passes, else what differs.
fn run(t: &Test) -> Option<String> {
    let mut memory = BTreeMap::new();
    let mut expected_stores = BTreeMap::new();
    for a in &t.accesses {
        for i in 0..a.size {
            let byte = (a.value >> (8 * i)) as u8;
            match a.kind {
                READ | FETCH => {
                    memory.insert(a.addr.wrapping_add(i), byte);
                }
                WRITE => {
                    expected_stores.insert(a.addr.wrapping_add(i), byte);
                }
                _ => {}
            }
        }
    }
    let i = &t.initial;
    let mut cpu = Cpu { regs: i.regs, hi: i.hi, lo: i.lo, pc: i.pc, delay: i.delay, load: i.load, ..Cpu::default() };
    (cpu.cop0.epc, cpu.cop0.tar, cpu.cop0.cause) = (i.epc, i.tar, i.cause);
    // The tests' cause bits for pending interrupts stay as they are; with
    // the status register at 0, none is taken.
    let mut bus = TestBus { memory, stored: BTreeMap::new(), lines: (i.cause >> 10 & 0x3F) as u8 };
    cpu.step(&mut bus);

    let got = State {
        regs: cpu.regs,
        hi: cpu.hi,
        lo: cpu.lo,
        epc: cpu.cop0.epc,
        tar: cpu.cop0.tar,
        cause: cpu.cop0.cause,
        pc: cpu.pc,
        delay: cpu.delay,
        load: cpu.load,
    };
    let mut wrong = Vec::new();
    let e = &t.expected;
    for r in 0..32 {
        if got.regs[r] != e.regs[r] {
            wrong.push(format!("r{r} {:08x}, not {:08x}", got.regs[r], e.regs[r]));
        }
    }
    let pairs = [
        ("hi", got.hi, e.hi),
        ("lo", got.lo, e.lo),
        ("pc", got.pc, e.pc),
        ("epc", got.epc, e.epc),
        ("tar", got.tar, e.tar),
        ("cause", got.cause, e.cause),
    ];
    for (name, g, x) in pairs {
        if g != x {
            wrong.push(format!("{name} {g:08x}, not {x:08x}"));
        }
    }
    if got.delay != e.delay {
        wrong.push(format!("delay {:?}, not {:?}", got.delay, e.delay));
    }
    if got.load != e.load {
        wrong.push(format!("load {:?}, not {:?}", got.load, e.load));
    }
    if bus.stored != expected_stores {
        wrong.push(format!("stored {:x?}, not {:x?}", bus.stored, expected_stores));
    }
    (!wrong.is_empty()).then(|| format!("{}: {}", t.name, wrong.join("; ")))
}

#[test]
fn single_step_tests() {
    let dir = folder();
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().ends_with(".json.bin"))
        .collect();
    if files.is_empty() {
        eprintln!("no R3000 tests in {}: tools/fetch-psx-test-roms.sh gets them", dir.display());
        return;
    }
    files.sort();
    let (mut passed, mut total, mut failures) = (0, 0, Vec::new());
    for f in &files {
        let tests = read_tests(f);
        let failed: Vec<String> = tests.iter().filter_map(run).collect();
        let name = f.file_name().unwrap().to_string_lossy().replace(".json.bin", "");
        if !failed.is_empty() {
            eprintln!("{name}: {} of {} failed; first: {}", failed.len(), tests.len(), failed[0]);
            failures.push(name);
        }
        total += tests.len();
        passed += tests.len() - failed.len();
    }
    eprintln!("R3000: {passed} of {total} tests passed, in {} files", files.len());
    assert!(failures.is_empty(), "failed: {}", failures.join(", "));
}
