//! Runs the HuC6280 single-step tests (SingleStepTests/huc6280, MIT): each
//! opcode 2,500 times, with the registers and memory before and after and
//! what the bus did in every cycle.
//!
//! They come from an emulator (Mesen), not from a chip, and take the bus for
//! 2 MB of RAM. A block move's go only as far as its first 500 cycles, but
//! give its length.
//!
//! Test files are not redistributed with Tessera, and they run locally, not
//! in CI. `tools/fetch-pcengine-test-roms.sh` puts them under
//! `test-roms/pcengine/`; `TESSERA_PCENGINE_TEST_ROMS` points elsewhere. With
//! none present the test prints a notice and passes.
//!
//!     cargo test --release -p tessera-cpu --test huc6280 -- --nocapture

use std::path::{Path, PathBuf};

use tessera_cpu::huc6280::{Bus, Cpu, FLAG_Z};

/// What a cycle did: nothing, or a read or write (true) of a byte.
type Cycle = Option<(bool, u32, u8)>;

/// Flat memory, and the first 500 cycles.
struct Tape {
    ram: Vec<u8>,
    written: Vec<u32>,
    cycles: Vec<Cycle>,
    count: u32,
}

impl Tape {
    fn note(&mut self, c: Cycle) {
        if self.count <= 500 {
            *self.cycles.last_mut().unwrap() = c;
        }
    }
}

impl Bus for Tape {
    const REGISTERS: bool = false;

    fn cycle(&mut self) {
        self.count += 1;
        if self.count <= 500 {
            self.cycles.push(None);
        }
    }
    fn read(&mut self, addr: u32) -> u8 {
        let v = self.ram[addr as usize];
        self.note(Some((false, addr, v)));
        v
    }
    fn write(&mut self, addr: u32, v: u8) {
        self.ram[addr as usize] = v;
        self.written.push(addr);
        self.note(Some((true, addr, v)));
    }
    fn interrupts(&self) -> u8 {
        0
    }
    fn set_speed(&mut self, _fast: bool) {}
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn bytes<const N: usize>(&mut self) -> [u8; N] {
        let (now, rest) = self.0.split_first_chunk().expect("the file ends early");
        self.0 = rest;
        *now
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.bytes())
    }

    fn state(&mut self, cpu: &mut Cpu) -> Vec<(u32, u8)> {
        self.u32();
        [cpu.a, cpu.x, cpu.y, cpu.s, cpu.p] = self.bytes();
        cpu.pc = u16::from_le_bytes(self.bytes());
        cpu.mpr = self.bytes();
        let ram = (0..self.u32()).map(|_| (self.u32(), self.bytes::<1>()[0]));
        ram.collect()
    }

    /// Run the next test, and say what went wrong with it if anything did.
    fn run(&mut self, cpu: &mut Cpu, tape: &mut Tape) -> Option<String> {
        self.u32();
        self.bytes::<50>();
        let op = self.u32();
        let ram = self.state(cpu);
        let mut want = Cpu::new();
        let want_ram = self.state(&mut want);
        let want_count = self.u32();
        let want_cycles: Vec<Cycle> = (0..self.u32())
            .map(|_| {
                let c = self.u32();
                (c & 3 != 0).then_some((c & 2 != 0, c >> 3 & 0x1F_FFFF, (c >> 24) as u8))
            })
            .collect();

        for &(at, v) in &ram {
            tape.ram[at as usize] = v;
        }
        (tape.count, tape.cycles) = (0, Vec::new());
        cpu.step(tape);
        if matches!(op, 0x03 | 0x13 | 0x23) {
            // The write to the picture chip isn't in the tests.
            assert!(matches!(
                tape.cycles[3],
                Some((true, 0x1F_E000..=0x1F_E003, _))
            ));
            tape.cycles[3] = None;
        }
        if matches!(op, 0x04 | 0x0C | 0x14 | 0x1C) {
            // TSB and TRB: Z is a 65C02's in the tests, and not in the
            // emulators that were put right since.
            want.p = want.p & !FLAG_Z | cpu.p & FLAG_Z;
        }
        let all = |c: &Cpu| (c.a, c.x, c.y, c.s, c.p, c.pc, c.mpr);
        // What a long block move does past what was written down can write
        // over what was.
        let long = want_count > 500;
        let bad_ram = !long && want_ram.iter().any(|&(at, v)| tape.ram[at as usize] != v);
        let wrong = if long {
            cpu.pc != want.pc || cpu.s != want.s || cpu.p != want.p
        } else {
            all(cpu) != all(&want) || bad_ram
        } || tape.count != want_count
            || tape.cycles != want_cycles;
        let said = wrong.then(|| {
            format!(
                "{op:02X}\n   got {:X?} {} {:X?}\n  want {:X?} {want_count} {:X?}\n   ram {bad_ram}",
                all(cpu),
                tape.count,
                &tape.cycles[..tape.cycles.len().min(24)],
                all(&want),
                &want_cycles[..want_cycles.len().min(24)],
            )
        });
        for at in ram.iter().map(|r| r.0).chain(tape.written.drain(..)) {
            tape.ram[at as usize] = 0;
        }
        said
    }
}

fn folder() -> PathBuf {
    std::env::var_os("TESSERA_PCENGINE_TEST_ROMS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-roms/pcengine"))
        .join("steps")
}

#[test]
fn single_steps() {
    let dir = folder();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        eprintln!("no single-step tests in {}: nothing run", dir.display());
        return;
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "bin"))
        .collect();
    files.sort();
    let mut tape = Tape {
        ram: vec![0; 0x20_0000],
        written: Vec::new(),
        cycles: Vec::new(),
        count: 0,
    };
    let (mut total, mut bad) = (0, 0);
    for path in &files {
        let name = path.file_name().unwrap().to_string_lossy();
        let bytes = std::fs::read(path).unwrap();
        let mut r = Reader(&bytes);
        let count = r.u32();
        // One processor for them all: TMA of no register gives what the test
        // before left.
        let mut cpu = Cpu::new();
        let failed: Vec<String> = (0..count)
            .filter_map(|_| r.run(&mut cpu, &mut tape))
            .collect();
        assert!(r.0.is_empty(), "{name}");
        total += count;
        bad += failed.len();
        if let Some(first) = failed.first() {
            println!("FAIL {name}: {}\n  {first}", failed.len());
        }
    }
    println!("{total} tests, {bad} failed");
    assert!(
        total > 0 && bad == 0,
        "{bad} of {total} single steps failed"
    );
}
