//! The CPU against test ROMs that need no picture to tell their result:
//! jsmolka's `arm.gba` and `thumb.gba`, and the FuzzARM ROMs.
//!
//! The ROMs aren't in the repository: `tools/fetch-gba-test-roms.sh`
//! downloads them into `test-roms/gba`, which is where this looks unless
//! `TESSERA_GBA_TEST_ROMS` points elsewhere. With no ROMs present the test
//! prints a notice and passes.
//!
//! The machine here is the CPU and plain memory, with just enough of the
//! display's status register for the ROMs' waits to end. The real machine
//! runs the same ROMs once it exists.
//!
//!     cargo test --release -p tessera-gba --test cpu_roms -- --nocapture

use std::path::{Path, PathBuf};

use tessera_cpu::arm7tdmi::{Access, ArmBus, Cpu, MODE_IRQ, MODE_SVC, MODE_SYS};

fn roms_dir() -> PathBuf {
    std::env::var_os("TESSERA_GBA_TEST_ROMS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-roms/gba"))
}

struct Machine {
    rom: Vec<u8>,
    ewram: Vec<u8>,
    iwram: Vec<u8>,
    io: Vec<u8>,
    palette: Vec<u8>,
    vram: Vec<u8>,
    oam: Vec<u8>,
    /// Bus cycles so far: a line of the picture is 1,232 of them.
    cycles: u64,
}

impl Machine {
    fn new(rom: Vec<u8>) -> Self {
        Self {
            rom,
            ewram: vec![0; 0x40000],
            iwram: vec![0; 0x8000],
            io: vec![0; 0x400],
            palette: vec![0; 0x400],
            vram: vec![0; 0x20000],
            oam: vec![0; 0x400],
            cycles: 0,
        }
    }

    fn line(&self) -> u8 {
        (self.cycles / 1232 % 228) as u8
    }

    fn read(&mut self, addr: u32) -> u8 {
        self.cycles += 1;
        let a = addr as usize;
        match addr >> 24 {
            0x02 => self.ewram[a & 0x3FFFF],
            0x03 => self.iwram[a & 0x7FFF],
            0x04 => match a & 0xFF_FFFF {
                // DISPSTAT's vertical blank flag, and VCOUNT.
                0x004 => (self.line() >= 160) as u8,
                0x006 => self.line(),
                // No keys held.
                0x130 => 0xFF,
                0x131 => 0x03,
                i if i < 0x400 => self.io[i],
                _ => 0,
            },
            0x05 => self.palette[a & 0x3FF],
            0x06 => self.vram[a & 0x1FFFF],
            0x07 => self.oam[a & 0x3FF],
            0x08..=0x0D => self.rom.get(a & 0x1FF_FFFF).copied().unwrap_or(0),
            _ => 0,
        }
    }

    fn write(&mut self, addr: u32, v: u8) {
        self.cycles += 1;
        let a = addr as usize;
        match addr >> 24 {
            0x02 => self.ewram[a & 0x3FFFF] = v,
            0x03 => self.iwram[a & 0x7FFF] = v,
            0x04 if a & 0xFF_FFFF < 0x400 => self.io[a & 0x3FF] = v,
            0x05 => self.palette[a & 0x3FF] = v,
            0x06 => self.vram[a & 0x1FFFF] = v,
            0x07 => self.oam[a & 0x3FF] = v,
            _ => {}
        }
    }
}

impl ArmBus for Machine {
    fn read8(&mut self, addr: u32, _: Access) -> u8 {
        self.read(addr)
    }
    fn read16(&mut self, addr: u32, _: Access) -> u16 {
        let a = addr & !1;
        u16::from_le_bytes([self.read(a), self.read(a + 1)])
    }
    fn read32(&mut self, addr: u32, _: Access) -> u32 {
        let a = addr & !3;
        u32::from_le_bytes([self.read(a), self.read(a + 1), self.read(a + 2), self.read(a + 3)])
    }
    fn write8(&mut self, addr: u32, v: u8, _: Access) {
        self.write(addr, v);
    }
    fn write16(&mut self, addr: u32, v: u16, _: Access) {
        let a = addr & !1;
        for (i, b) in v.to_le_bytes().into_iter().enumerate() {
            self.write(a + i as u32, b);
        }
    }
    fn write32(&mut self, addr: u32, v: u32, _: Access) {
        let a = addr & !3;
        for (i, b) in v.to_le_bytes().into_iter().enumerate() {
            self.write(a + i as u32, b);
        }
    }
    fn idle(&mut self) {
        self.cycles += 1;
    }
}

/// Run a ROM as the BIOS would hand over to it, until it sits in a branch
/// to itself. `watch` is an address to look out for on the way.
fn run(rom: Vec<u8>, watch: Option<u32>, limit: u64) -> Result<(Cpu, Machine, bool), String> {
    let mut machine = Machine::new(rom);
    let mut cpu = Cpu::new();
    cpu.set_cpsr(MODE_SVC);
    cpu.r[13] = 0x0300_7FE0;
    cpu.set_cpsr(MODE_IRQ);
    cpu.r[13] = 0x0300_7FA0;
    cpu.set_cpsr(MODE_SYS);
    cpu.r[13] = 0x0300_7F00;
    cpu.jump(&mut machine, 0x0800_0000);
    for _ in 0..limit {
        let pc = cpu.pc();
        if watch == Some(pc) {
            return Ok((cpu, machine, true));
        }
        cpu.step(&mut machine);
        if cpu.pc() == pc {
            return Ok((cpu, machine, false));
        }
        if cpu.pc() < 0x0200_0000 {
            return Err(format!("left for {:#010X} from {pc:#010X}", cpu.pc()));
        }
    }
    Err(format!("still running after {limit} instructions, at {:#010X}", cpu.pc()))
}

/// jsmolka's tests leave the number of the first failed test in R12.
fn jsmolka(path: &Path) -> Result<(), String> {
    let rom = std::fs::read(path).map_err(|e| e.to_string())?;
    let (cpu, ..) = run(rom, None, 50_000_000)?;
    match cpu.r[12] {
        0 => Ok(()),
        n => Err(format!("test {n} failed")),
    }
}

/// FuzzARM goes through `_test_error` for a wrong result, and leaves what
/// went wrong at the start of the 256 KiB of work RAM.
fn fuzzarm(path: &Path) -> Result<(), String> {
    let rom = std::fs::read(path).map_err(|e| e.to_string())?;
    // `_test_error` starts by pushing LR, then R7, each as a store.
    let start = [0xE52D_E004u32, 0xE52D_7004].map(u32::to_le_bytes).concat();
    let at = rom.windows(8).step_by(4).position(|w| w == start).ok_or("no _test_error in this ROM")?;
    let (cpu, machine, failed) = run(rom, Some(0x0800_0000 + at as u32 * 4), 200_000_000)?;
    if !failed {
        return Ok(());
    }
    let words: Vec<String> =
        machine.ewram[..64].as_chunks::<4>().0.iter().map(|w| format!("{:08X}", u32::from_le_bytes(*w))).collect();
    Err(format!("a test failed: r0-r12 {:08X?} cpsr {:08X} | {}", &cpu.r[..13], cpu.cpsr, words.join(" ")))
}

#[test]
fn cpu_test_roms() {
    let dir = roms_dir();
    type Check = fn(&Path) -> Result<(), String>;
    let roms: [(&str, Check); 7] = [
        ("gba-tests/arm/arm.gba", jsmolka),
        ("gba-tests/thumb/thumb.gba", jsmolka),
        ("fuzzarm/ARM_DataProcessing.gba", fuzzarm),
        ("fuzzarm/THUMB_DataProcessing.gba", fuzzarm),
        ("fuzzarm/ARM_Any.gba", fuzzarm),
        ("fuzzarm/THUMB_Any.gba", fuzzarm),
        ("fuzzarm/FuzzARM.gba", fuzzarm),
    ];
    let mut failures = Vec::new();
    let mut ran = 0;
    for (name, check) in roms {
        let path = dir.join(name);
        if !path.exists() {
            continue;
        }
        ran += 1;
        match check(&path) {
            Ok(()) => println!("PASS {name}"),
            Err(why) => {
                println!("FAIL {name}: {why}");
                failures.push(name);
            }
        }
    }
    if ran == 0 {
        println!("no GBA test ROMs in {}: run tools/fetch-gba-test-roms.sh", dir.display());
    }
    assert!(failures.is_empty(), "{} of {ran} failed: {failures:?}", failures.len());
}
