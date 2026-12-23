//! The console: the CPU and everything on its bus.

use crate::bus::Bus;
use crate::state::Field;
use tessera_core::{StateError, StateReader, StateWriter};
use tessera_cpu::mips::{Cpu, MipsBus, sr};
use tessera_jit::mips::Jit;

/// Where the BIOS hands over to its shell, which shows the logo and the
/// memory card screen (and where emulators load `.exe` files).
pub const SHELL_ENTRY: u32 = 0x8003_0000;

pub struct Psx {
    pub cpu: Cpu,
    pub bus: Bus,
    /// What programs printed through the BIOS (its `putchar`, A(3Ch) and
    /// B(3Dh)): test programs report this way.
    pub tty: String,
    /// The recompiler, when it's on ([`Psx::use_recompiler`]): it runs the
    /// CPU in blocks, with the interpreter's results to the cycle.
    pub jit: Option<Jit<Bus>>,
}

/// Where programs call the BIOS: blocks stop there, so [`Psx`] sees what
/// they print.
const BIOS_CALLS: [u32; 2] = [0xA0, 0xB0];

/// A `PS-X EXE`'s header: where it goes and how it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExeHeader {
    pub pc: u32,
    pub gp: u32,
    pub dest: u32,
    pub size: u32,
    /// The stack's top (base + offset), or 0 to keep the BIOS's.
    pub sp: u32,
}

impl ExeHeader {
    pub fn parse(exe: &[u8]) -> Result<Self, String> {
        if exe.len() < 0x800 || &exe[..8] != b"PS-X EXE" {
            return Err("not a PS-X EXE".into());
        }
        let word = |at: usize| u32::from_le_bytes(exe[at..at + 4].try_into().unwrap());
        let (sp_base, sp_offset) = (word(0x30), word(0x34));
        let header = Self {
            pc: word(0x10),
            gp: word(0x14),
            dest: word(0x18),
            size: word(0x1C),
            sp: if sp_base == 0 { 0 } else { sp_base.wrapping_add(sp_offset) },
        };
        if exe.len() < 0x800 + header.size as usize {
            return Err(format!("the header says {} bytes of code; the file has {}", header.size, exe.len() - 0x800));
        }
        Ok(header)
    }
}

impl Psx {
    /// A console with this BIOS, at reset.
    pub fn new(bios: &[u8]) -> Result<Self, String> {
        Ok(Self { cpu: Cpu::new(), bus: Bus::new(bios)?, tty: String::new(), jit: None })
    }

    /// PGXP on or off ([`Bus::set_pgxp`]). The recompiler's blocks are
    /// compiled again, its word loads and stores left to the bus with it.
    pub fn set_pgxp(&mut self, on: bool) {
        self.bus.set_pgxp(on);
        if let Some(jit) = &mut self.jit {
            jit.clear();
        }
    }

    /// Run the CPU on the recompiler, or not. Fails where there's none for
    /// this processor yet.
    pub fn use_recompiler(&mut self, on: bool) -> Result<(), String> {
        self.jit = if on { Some(Jit::new(&BIOS_CALLS)?) } else { None };
        Ok(())
    }

    /// Start the BIOS and, where it hands over to its shell, run a
    /// `PS-X EXE` instead, as emulators load test programs and homebrew.
    pub fn boot_exe(&mut self, exe: &[u8]) -> Result<(), String> {
        let header = ExeHeader::parse(exe)?;
        self.run_to(SHELL_ENTRY, 50_000_000).ok_or("the BIOS didn't reach its shell")?;
        let dest = (header.dest & 0x1F_FFFF) as usize;
        let code = &exe[0x800..0x800 + header.size as usize];
        let end = dest + code.len();
        if end > self.bus.ram.len() {
            return Err("the program doesn't fit in RAM".into());
        }
        self.bus.ram[dest..end].copy_from_slice(code);
        self.cpu.pc = header.pc;
        self.cpu.delay = Default::default();
        self.cpu.regs[28] = header.gp;
        if header.sp != 0 {
            self.cpu.regs[29] = header.sp;
            self.cpu.regs[30] = header.sp;
        }
        Ok(())
    }

    /// One instruction, and the time it took passes for the rest of the
    /// machine.
    pub fn step(&mut self) {
        if let Some(jit) = &mut self.jit {
            jit.ran_outside();
        }
        self.catch_printing();
        let before = self.cpu.cycles;
        self.cpu.step(&mut self.bus);
        self.bus.tick((self.cpu.cycles - before) as u32);
    }

    /// A character printed through the BIOS, as the CPU arrives to print it.
    fn catch_printing(&mut self) {
        let pc = self.cpu.pc & 0x1FFF_FFFF;
        if pc != 0xA0 && pc != 0xB0 {
            return;
        }
        // An interrupt taken here comes back here: the call counts when it
        // runs.
        let (sr, lines) = (self.cpu.cop0.sr, (self.bus.interrupts() as u32 & 0x3F) << 10);
        if sr & sr::IEC != 0 && sr & ((self.cpu.cop0.cause & !0xFC00) | lines) & 0xFF00 != 0 {
            return;
        }
        let call = self.cpu.regs[9];
        if (pc == 0xA0 && call == 0x3C) || (pc == 0xB0 && call == 0x3D) {
            self.tty.push(self.cpu.regs[4] as u8 as char);
        }
    }

    /// Run to the next vblank, where the TV's picture is taken: a frame,
    /// NTSC or PAL as the GPU is set. Running a frame's length from wherever
    /// the last one stopped drifted from vblank, and a game that draws as
    /// soon as it comes had sometimes begun the next picture (in 480i the
    /// newer field, half cleared, showed as lines).
    pub fn run_frame(&mut self) {
        let start = self.bus.vblanks;
        while self.bus.vblanks == start {
            let left = self.bus.to_vblank().max(1);
            self.run_until(self.cpu.cycles + left as u64);
            self.bus.catch_up();
        }
    }

    /// Run until the CPU's clock reaches `end`, on the recompiler if it's
    /// on: to the end of the instruction that reaches it.
    pub fn run_until(&mut self, end: u64) {
        while self.cpu.cycles < end {
            self.catch_printing();
            match &mut self.jit {
                Some(jit) => jit.step(&mut self.cpu, &mut self.bus, end),
                None => {
                    let before = self.cpu.cycles;
                    self.cpu.step(&mut self.bus);
                    self.bus.tick((self.cpu.cycles - before) as u32);
                }
            }
        }
    }

    /// Run until the PC is `pc`, at most `limit` instructions; how many it
    /// took, or `None`.
    pub fn run_to(&mut self, pc: u32, limit: u64) -> Option<u64> {
        for n in 0..limit {
            if self.cpu.pc == pc {
                return Some(n);
            }
            self.step();
        }
        None
    }
}

/// The big memories first, each always the same size: main RAM, VRAM, sound
/// RAM and the memory cards (the `Bus`, `Gpu`, `Spu` and `Sio` lists leave
/// them out). Then the rest, which holds queues whose length changes from
/// frame to frame: were the memories after them, they'd move with every
/// change, and rewind, which compares two states byte by byte, would find
/// them all different (`tessera_session::rewind`).
impl Field for Psx {
    fn put(&self, w: &mut StateWriter) {
        let b = &self.bus;
        b.ram.put(w);
        b.gpu.vram.put(w);
        b.spu.ram.put(w);
        b.sio.cards.put(w);
        self.cpu.put(w);
        b.put(w);
    }

    fn take(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        if let Some(jit) = &mut self.jit {
            jit.ran_outside();
        }
        let b = &mut self.bus;
        b.ram.take(r)?;
        b.gpu.vram.take(r)?;
        b.spu.ram.take(r)?;
        b.sio.cards.take(r)?;
        self.cpu.take(r)?;
        b.take(r)
    }
}
