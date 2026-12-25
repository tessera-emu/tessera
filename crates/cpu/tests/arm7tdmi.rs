//! Runs the ARM7TDMI single-step tests (SingleStepTests/ARM7TDMI, MIT): one
//! instruction per test, with the CPU's state before and after and every
//! bus access between. They were generated from NanoBoyAdvance, so they're
//! a floor, not proof (docs/systems/gba).
//!
//! Test files are not redistributed with Tessera, and they run locally, not
//! in CI. `tools/fetch-gba-test-roms.sh --cpu-steps` puts them under
//! `test-roms/gba/`; `TESSERA_GBA_TEST_ROMS` points elsewhere. With none
//! present the test prints a notice and passes.
//!
//! Memory is what each test's accesses say it holds: every bus cycle the
//! CPU makes is checked against the next access of the test, by kind, size,
//! address, what a write carries, and whether it's sequential.
//!
//! `TESSERA_ARM_STEPS=name` runs only the files with `name` in theirs, and
//! `TESSERA_ARM_STEPS_SHOW=n` prints the first `n` failures of each file.
//!
//!     cargo test --release -p tessera-cpu --test arm7tdmi -- --nocapture

use std::path::{Path, PathBuf};

use tessera_cpu::arm7tdmi::{Access, ArmBus, Cpu, MODE_USR};

fn folder() -> PathBuf {
    std::env::var_os("TESSERA_GBA_TEST_ROMS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-roms/gba"))
        .join("arm7tdmi-steps/v1")
}

/// The CPU's state as a test gives it: R0 to R15, FIQ's R8 to R14, then
/// R13 and R14 of supervisor, abort, IRQ and undefined, CPSR, the saved
/// status registers in that order of modes, and the pipeline.
#[derive(Clone, Debug)]
struct State {
    r: [u32; 16],
    fiq: [u32; 7],
    /// Supervisor, abort, IRQ, undefined.
    banks: [[u32; 2]; 4],
    cpsr: u32,
    spsr: [u32; 5],
    pipeline: [u32; 2],
    /// The kind of the next fetch. Bit 0: sequential.
    access: u32,
}

struct Step {
    /// 0 an instruction fetch, 1 a read, 2 a write.
    kind: u32,
    size: u32,
    addr: u32,
    data: u32,
    /// Bit 0: sequential. Bit 1: code.
    access: u32,
}

struct Test {
    initial: State,
    expected: State,
    steps: Vec<Step>,
    opcode: u32,
    base: u32,
}

struct Reader<'a> {
    buf: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn u32(&mut self) -> u32 {
        let v = u32::from_le_bytes(self.buf[self.at..self.at + 4].try_into().unwrap());
        self.at += 4;
        v
    }

    fn array<const N: usize>(&mut self) -> [u32; N] {
        std::array::from_fn(|_| self.u32())
    }

    fn state(&mut self) -> State {
        // The block's size and a marker, then 40 words.
        let end = self.at + self.u32() as usize;
        self.u32();
        let state = State {
            r: self.array(),
            fiq: self.array(),
            banks: std::array::from_fn(|_| self.array()),
            cpsr: self.u32(),
            spsr: self.array(),
            pipeline: self.array(),
            access: self.u32(),
        };
        self.at = end;
        state
    }
}

/// Reads the `.json.bin` format, as the repository's `transcode_json.py`
/// documents it.
fn read_tests(path: &Path) -> Vec<Test> {
    let buf = std::fs::read(path).unwrap();
    let mut r = Reader { buf: &buf, at: 0 };
    assert_eq!(r.u32(), 0xD33D_BAE0, "{} isn't a test file", path.display());
    let count = r.u32();
    (0..count)
        .map(|_| {
            let end = r.at + r.u32() as usize;
            let initial = r.state();
            let expected = r.state();
            let steps_end = r.at + r.u32() as usize;
            r.u32();
            let steps = (0..r.u32())
                .map(|_| {
                    let [kind, size, addr, data, _cycle, access] = r.array();
                    Step { kind, size, addr, data, access }
                })
                .collect();
            r.at = steps_end;
            // A size and a marker, then the instruction and where it is.
            r.at += 8;
            let (opcode, base) = (r.u32(), r.u32());
            r.at = end;
            Test { initial, expected, steps, opcode, base }
        })
        .collect()
}

/// Memory as a test's accesses give it.
struct Bus<'a> {
    test: &'a Test,
    next: usize,
    /// The first access that wasn't the one the test has next.
    wrong: Option<String>,
}

impl Bus<'_> {
    fn access(&mut self, kind: u32, size: u32, addr: u32, data: Option<u32>, access: Access) -> u32 {
        let i = self.next;
        self.next += 1;
        let Some(step) = self.test.steps.get(i) else {
            self.wrong.get_or_insert_with(|| format!("access {i} is one too many: kind {kind} size {size} at {addr:#010X}"));
            return if addr == self.test.base { self.test.opcode } else { addr };
        };
        let kind = if access.code { 0 } else { kind };
        let flags = access.seq as u32 | (access.code as u32) << 1;
        let same = step.kind == kind
            && step.size == size
            && step.addr == addr
            && data.is_none_or(|d| d == step.data)
            && step.access & 3 == flags;
        if !same {
            self.wrong.get_or_insert_with(|| {
                format!(
                    "access {i}: kind {kind} size {size} at {addr:#010X} data {data:08X?} flags {flags}, expected kind {} size {} at {:#010X} data {:08X} flags {}",
                    step.kind,
                    step.size,
                    step.addr,
                    step.data,
                    step.access & 3
                )
            });
        }
        step.data
    }
}

impl ArmBus for Bus<'_> {
    fn read8(&mut self, addr: u32, a: Access) -> u8 {
        self.access(1, 1, addr, None, a) as u8
    }
    fn read16(&mut self, addr: u32, a: Access) -> u16 {
        self.access(1, 2, addr, None, a) as u16
    }
    fn read32(&mut self, addr: u32, a: Access) -> u32 {
        self.access(1, 4, addr, None, a)
    }
    fn write8(&mut self, addr: u32, v: u8, a: Access) {
        self.access(2, 1, addr, Some(v as u32), a);
    }
    fn write16(&mut self, addr: u32, v: u16, a: Access) {
        self.access(2, 2, addr, Some(v as u32), a);
    }
    fn write32(&mut self, addr: u32, v: u32, a: Access) {
        self.access(2, 4, addr, Some(v), a);
    }
    fn idle(&mut self) {}
}

/// A CPU in the state a test gives. The test's R0 to R15 are what user mode
/// sees; every other mode's own registers are in its bank, the mode the
/// CPU is in included. So: fill a CPU in user mode, then change mode.
fn load(s: &State) -> Cpu {
    let mut cpu = Cpu::new();
    cpu.cpsr = MODE_USR;
    cpu.r = s.r;
    cpu.spsr = [0, s.spsr[0], s.spsr[1], s.spsr[2], s.spsr[3], s.spsr[4]];
    cpu.banked = [[0; 2], [s.fiq[5], s.fiq[6]], s.banks[0], s.banks[1], s.banks[2], s.banks[3]];
    cpu.fiq_high.copy_from_slice(&s.fiq[..5]);
    cpu.set_cpsr(s.cpsr);
    cpu.pipeline = s.pipeline;
    cpu.fetch_seq = s.access & 1 != 0;
    cpu
}

/// What differs from the state the test expects, seen as the test has it:
/// from user mode.
fn differences(cpu: &Cpu, want: &State) -> Vec<String> {
    let mut out = Vec::new();
    let mut check = |name: String, got: u32, want: u32| {
        if got != want {
            out.push(format!("{name} {got:08X}, expected {want:08X}"));
        }
    };
    check("CPSR".into(), cpu.cpsr, want.cpsr);
    let mut user = cpu.clone();
    user.set_cpsr(cpu.cpsr & !0x1F | MODE_USR);
    for i in 0..16 {
        check(format!("R{i}"), user.r[i], want.r[i]);
    }
    for (i, name) in ["fiq", "svc", "abt", "irq", "und"].into_iter().enumerate() {
        check(format!("SPSR_{name}"), user.spsr[i + 1], want.spsr[i]);
        let expected = if i == 0 { [want.fiq[5], want.fiq[6]] } else { want.banks[i - 1] };
        check(format!("R13_{name}"), user.banked[i + 1][0], expected[0]);
        check(format!("R14_{name}"), user.banked[i + 1][1], expected[1]);
    }
    for i in 0..5 {
        check(format!("R{}_fiq", i + 8), user.fiq_high[i], want.fiq[i]);
    }
    check("pipeline 0".into(), cpu.pipeline[0], want.pipeline[0]);
    check("pipeline 1".into(), cpu.pipeline[1], want.pipeline[1]);
    check("next fetch sequential".into(), cpu.fetch_seq as u32, want.access & 1);
    out
}

fn run(t: &Test) -> Option<String> {
    let mut cpu = load(&t.initial);
    let mut bus = Bus { test: t, next: 0, wrong: None };
    cpu.step(&mut bus);
    let mut why = differences(&cpu, &t.expected);
    if let Some(w) = bus.wrong {
        why.insert(0, w);
    } else if bus.next != t.steps.len() {
        why.insert(0, format!("{} accesses, expected {}", bus.next, t.steps.len()));
    }
    (!why.is_empty()).then(|| {
        let dump = if std::env::var_os("TESSERA_ARM_STEPS_DUMP").is_some() { format!("\n      from {:08X?}\n      to   {:08X?}", t.initial, t.expected) } else { String::new() };
        format!("{:08X} with CPSR {:08X}: {}{dump}", t.opcode, t.initial.cpsr, why.join("; "))
    })
}

#[test]
fn single_step_tests() {
    let dir = folder();
    let only = std::env::var("TESSERA_ARM_STEPS").unwrap_or_default();
    let show: usize = std::env::var("TESSERA_ARM_STEPS_SHOW").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().ends_with(".json.bin")).collect())
        .unwrap_or_default();
    files.retain(|p| p.to_string_lossy().contains(&only));
    files.sort();
    if files.is_empty() {
        println!("no single-step tests in {}: run tools/fetch-gba-test-roms.sh --cpu-steps", dir.display());
        return;
    }
    let (mut total, mut failed_files) = (0, Vec::new());
    for path in &files {
        let name = path.file_name().unwrap().to_string_lossy().replace(".json.bin", "");
        let tests = read_tests(path);
        let failures: Vec<String> = tests.iter().filter_map(run).collect();
        total += tests.len();
        println!("{} {name}: {} of {}", if failures.is_empty() { "PASS" } else { "FAIL" }, tests.len() - failures.len(), tests.len());
        for f in failures.iter().take(show) {
            println!("    {f}");
        }
        if !failures.is_empty() {
            failed_files.push(name);
        }
    }
    println!("{total} tests in {} files", files.len());
    assert!(failed_files.is_empty(), "{} files have failures: {failed_files:?}", failed_files.len());
}
