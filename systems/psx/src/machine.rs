//! The console: the CPU and everything on its bus.

use crate::bus::Bus;
use crate::state::Field;
use tessera_core::{StateError, StateReader, StateWriter};
use tessera_cpu::mips::Cpu;

/// Where the BIOS hands over to its shell, which shows the logo and the
/// memory card screen (and where emulators load `.exe` files).
pub const SHELL_ENTRY: u32 = 0x8003_0000;

pub struct Psx {
    pub cpu: Cpu,
    pub bus: Bus,
    /// What programs printed through the BIOS (its `putchar`, A(3Ch) and
    /// B(3Dh)): test programs report this way.
    pub tty: String,
}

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
        Ok(Self { cpu: Cpu::new(), bus: Bus::new(bios)?, tty: String::new() })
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
        let pc = self.cpu.pc & 0x1FFF_FFFF;
        let call = self.cpu.regs[9];
        if (pc == 0xA0 && call == 0x3C) || (pc == 0xB0 && call == 0x3D) {
            self.tty.push(self.cpu.regs[4] as u8 as char);
        }
        let before = self.cpu.cycles;
        self.cpu.step(&mut self.bus);
        self.bus.tick((self.cpu.cycles - before) as u32);
    }

    /// Run for a frame's worth of cycles, NTSC or PAL as the GPU is set.
    pub fn run_frame(&mut self) {
        let end = self.cpu.cycles + self.bus.frame_length() as u64;
        while self.cpu.cycles < end {
            self.step();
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
        let b = &mut self.bus;
        b.ram.take(r)?;
        b.gpu.vram.take(r)?;
        b.spu.ram.take(r)?;
        b.sio.cards.take(r)?;
        self.cpu.take(r)?;
        b.take(r)
    }
}
