//! The NEC signal processors some cartridges carry: the µPD7725 that
//! Nintendo sold as DSP-1 to DSP-4, and the larger µPD96050 that Seta sold
//! as ST010 and ST011.
//!
//! The chip is a small computer that runs a program of its own, which the
//! cartridge's file doesn't hold: the player supplies it. The console
//! writes numbers to the chip's data register and reads answers from it,
//! watching a status register to know when; what the numbers mean is the
//! program's business and none of this file's.
//!
//! The instructions and their flags are from bsnes's `uPD96050`, by Near
//! (GPL-3.0 or later), as is the timing: one instruction a tick of the
//! chip's own clock, caught up whenever the console looks.

use tessera_core::{StateError, StateReader, StateWriter};

/// Which chip, by the program it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Dsp1,
    Dsp1b,
    Dsp2,
    Dsp3,
    Dsp4,
    St010,
    St011,
}

impl Kind {
    /// The chip's file among the core's firmware files.
    pub fn file_name(self) -> &'static str {
        match self {
            Kind::Dsp1 => "dsp1.rom",
            Kind::Dsp1b => "dsp1b.rom",
            Kind::Dsp2 => "dsp2.rom",
            Kind::Dsp3 => "dsp3.rom",
            Kind::Dsp4 => "dsp4.rom",
            Kind::St010 => "st010.rom",
            Kind::St011 => "st011.rom",
        }
    }

    pub fn from_file_name(name: &str) -> Option<Self> {
        [Kind::Dsp1, Kind::Dsp1b, Kind::Dsp2, Kind::Dsp3, Kind::Dsp4, Kind::St010, Kind::St011].into_iter().find(|k| k.file_name() == name)
    }

    /// What a game without the file is told it needs.
    pub fn wanted(self) -> &'static str {
        match self {
            Kind::Dsp1 => "the DSP-1 chip's program (dsp1.rom or dsp1b.rom)",
            Kind::Dsp1b => "the DSP-1 chip's program (dsp1b.rom or dsp1.rom)",
            Kind::Dsp2 => "the DSP-2 chip's program (dsp2.rom)",
            Kind::Dsp3 => "the DSP-3 chip's program (dsp3.rom)",
            Kind::Dsp4 => "the DSP-4 chip's program (dsp4.rom)",
            Kind::St010 => "the ST010 chip's program (st010.rom)",
            Kind::St011 => "the ST011 chip's program (st011.rom)",
        }
    }

    /// Seta's chips are the larger processor.
    pub fn large(self) -> bool {
        matches!(self, Kind::St010 | Kind::St011)
    }

    /// The chip's crystal, in hertz.
    fn rate(self) -> i64 {
        match self {
            Kind::St010 => 11_000_000,
            Kind::St011 => 15_000_000,
            _ => 7_600_000,
        }
    }

    /// Words of program and of data in the chip's ROM.
    fn sizes(self) -> (usize, usize) {
        if self.large() { (16384, 2048) } else { (2048, 1024) }
    }

    /// The size of the chip's file: three bytes a word of program, then
    /// two a word of data.
    pub fn file_size(self) -> usize {
        let (program, data) = self.sizes();
        program * 3 + data * 2
    }
}

/// One accumulator's flags.
#[derive(Clone, Copy, Default)]
struct Flags {
    ov0: bool,
    ov1: bool,
    z: bool,
    c: bool,
    s0: bool,
    s1: bool,
}

impl Flags {
    fn bits(self) -> u8 {
        self.ov0 as u8 | (self.ov1 as u8) << 1 | (self.z as u8) << 2 | (self.c as u8) << 3 | (self.s0 as u8) << 4 | (self.s1 as u8) << 5
    }

    fn from_bits(b: u8) -> Self {
        Self { ov0: b & 1 != 0, ov1: b & 2 != 0, z: b & 4 != 0, c: b & 8 != 0, s0: b & 16 != 0, s1: b & 32 != 0 }
    }
}

// The status register's bits.
/// Request for master: set when the chip has used the data register, and
/// cleared when the console has.
const RQM: u16 = 0x8000;
/// Which half of a sixteen-bit number the console is at.
const DRS: u16 = 0x1000;
/// The data register is eight bits wide to the console.
const DRC: u16 = 0x0400;
/// What an instruction can't write: `RQM`, `DRS` and five bits that are
/// nothing.
const SR_KEPT: u16 = 0x907C;

#[derive(Clone)]
pub struct NecDsp {
    kind: Kind,
    /// Whether the chip's program has been given.
    loaded: bool,
    program: Vec<u32>,
    data: Vec<u16>,
    ram: Vec<u16>,
    /// The widths of the program counter and the two pointers.
    pc_mask: u16,
    rp_mask: u16,
    dp_mask: u16,

    stack: [u16; 16],
    pc: u16,
    rp: u16,
    dp: u16,
    sp: u8,
    si: u16,
    so: u16,
    k: i16,
    l: i16,
    m: i16,
    n: i16,
    a: u16,
    b: u16,
    tr: u16,
    trb: u16,
    dr: u16,
    sr: u16,
    flags_a: Flags,
    flags_b: Flags,

    /// How far ahead of the console the chip is: ticks of the console's
    /// clock times the chip's rate. It runs while it's behind.
    clock: i64,
    console_rate: i64,
}

impl NecDsp {
    pub fn new(kind: Kind, console_rate: u32) -> Self {
        let (program, data) = kind.sizes();
        let large = kind.large();
        Self {
            kind,
            loaded: false,
            program: vec![0; program],
            data: vec![0; data],
            ram: vec![0; if large { 2048 } else { 256 }],
            pc_mask: if large { 0x3FFF } else { 0x7FF },
            rp_mask: if large { 0x7FF } else { 0x3FF },
            dp_mask: if large { 0x7FF } else { 0xFF },
            stack: [0; 16],
            pc: 0,
            rp: 0,
            dp: 0,
            sp: 0,
            si: 0,
            so: 0,
            k: 0,
            l: 0,
            m: 0,
            n: 0,
            a: 0,
            b: 0,
            tr: 0,
            trb: 0,
            dr: 0,
            sr: 0,
            flags_a: Flags::default(),
            flags_b: Flags::default(),
            clock: 0,
            console_rate: console_rate as i64,
        }
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// Whether the chip has its program.
    pub fn loaded(&self) -> bool {
        self.loaded
    }

    /// Give the chip its program: the file for `kind`, which is this
    /// chip's or, for a DSP-1, the other revision's.
    pub fn set_program(&mut self, kind: Kind, file: &[u8]) -> Result<(), String> {
        if file.len() != self.kind.file_size() {
            return Err(format!("{} is {} bytes, and the chip's program is {}", kind.file_name(), file.len(), self.kind.file_size()));
        }
        let (program, data) = file.split_at(self.program.len() * 3);
        for (word, &[a, b, c]) in self.program.iter_mut().zip(program.as_chunks().0) {
            *word = u32::from_le_bytes([a, b, c, 0]);
        }
        for (word, &bytes) in self.data.iter_mut().zip(data.as_chunks().0) {
            *word = u16::from_le_bytes(bytes);
        }
        self.loaded = true;
        Ok(())
    }

    /// The power coming on. The memory keeps what it has: Seta's chips
    /// have theirs on the cartridge's battery.
    pub fn power(&mut self) {
        let mut fresh = Self::new(self.kind, self.console_rate as u32);
        fresh.loaded = self.loaded;
        std::mem::swap(&mut fresh.program, &mut self.program);
        std::mem::swap(&mut fresh.data, &mut self.data);
        std::mem::swap(&mut fresh.ram, &mut self.ram);
        *self = fresh;
    }

    /// The console's clock changed with its region.
    pub fn set_console_rate(&mut self, rate: u32) {
        self.console_rate = rate as i64;
    }

    /// The console's clock went on by this many ticks: catch up with it.
    pub fn run(&mut self, clocks: u64) {
        if !self.loaded {
            return;
        }
        self.clock -= clocks as i64 * self.kind.rate();
        while self.clock < 0 {
            self.exec();
            self.clock += self.console_rate;
        }
    }

    // ---- the console's side ----

    /// The status register's upper half, which is all the console sees.
    pub fn read_sr(&self) -> u8 {
        (self.status() >> 8) as u8
    }

    pub fn read_dr(&mut self) -> u8 {
        if self.sr & DRC == 0 {
            // Sixteen bits: the lower half, then the upper.
            if self.sr & DRS == 0 {
                self.sr |= DRS;
                self.dr as u8
            } else {
                self.sr &= !(RQM | DRS);
                (self.dr >> 8) as u8
            }
        } else {
            self.sr &= !RQM;
            self.dr as u8
        }
    }

    pub fn write_dr(&mut self, value: u8) {
        if self.sr & DRC == 0 {
            if self.sr & DRS == 0 {
                self.sr |= DRS;
                self.dr = self.dr & 0xFF00 | value as u16;
            } else {
                self.sr &= !(RQM | DRS);
                self.dr = (value as u16) << 8 | self.dr & 0x00FF;
            }
        } else {
            self.sr &= !RQM;
            self.dr = self.dr & 0xFF00 | value as u16;
        }
    }

    /// The chip's memory, which Seta's cartridges let the console at: a
    /// byte of it, two to a word.
    pub fn read_ram(&self, addr: u32) -> u8 {
        let word = self.ram[(addr as usize >> 1) & 2047 & (self.ram.len() - 1)];
        if addr & 1 == 0 { word as u8 } else { (word >> 8) as u8 }
    }

    pub fn write_ram(&mut self, addr: u32, value: u8) {
        let at = (addr as usize >> 1) & 2047 & (self.ram.len() - 1);
        let word = self.ram[at];
        self.ram[at] = if addr & 1 == 0 { word & 0xFF00 | value as u16 } else { word & 0x00FF | (value as u16) << 8 };
    }

    /// The memory as a save file has it.
    pub fn ram_bytes(&self) -> Vec<u8> {
        self.ram.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    pub fn set_ram_bytes(&mut self, bytes: &[u8]) -> Result<(), String> {
        if bytes.len() != self.ram.len() * 2 {
            return Err(format!("the save is {} bytes, and the chip's memory is {}", bytes.len(), self.ram.len() * 2));
        }
        for (word, &b) in self.ram.iter_mut().zip(bytes.as_chunks().0) {
            *word = u16::from_le_bytes(b);
        }
        Ok(())
    }

    // ---- the processor ----

    /// The status register as it reads: no half is under way while the
    /// register is eight bits wide.
    fn status(&self) -> u16 {
        if self.sr & DRC != 0 { self.sr & !DRS } else { self.sr }
    }

    fn exec(&mut self) {
        let opcode = self.program[self.pc as usize];
        self.pc = (self.pc + 1) & self.pc_mask;
        match opcode >> 22 {
            0 => self.op(opcode),
            1 => {
                self.op(opcode);
                self.sp = self.sp.wrapping_sub(1) & 15;
                self.pc = self.stack[self.sp as usize] & self.pc_mask;
            }
            2 => self.jump(opcode),
            _ => self.load((opcode >> 6) as u16, opcode as u8 & 15),
        }
        // The multiplier is always at work: a sign and thirty bits.
        let product = self.k as i32 * self.l as i32;
        self.m = (product >> 15) as i16;
        self.n = (product << 1) as i16;
    }

    fn op(&mut self, opcode: u32) {
        let pselect = opcode >> 20 & 3;
        let alu = opcode >> 16 & 15;
        let asl = opcode >> 15 & 1 != 0;
        let dpl = opcode >> 13 & 3;
        let dphm = (opcode >> 9 & 15) as u16;
        let rpdcr = opcode >> 8 & 1 != 0;
        let src = opcode >> 4 & 15;
        let dst = opcode as u8 & 15;

        let idb = match src {
            0 => self.trb,
            1 => self.a,
            2 => self.b,
            3 => self.tr,
            4 => self.dp,
            5 => self.rp,
            6 => self.data[self.rp as usize],
            7 => 0x8000 - self.flags_a.s1 as u16,
            8 => {
                self.sr |= RQM;
                self.dr
            }
            9 => self.dr,
            10 => self.status(),
            11 | 12 => self.si,
            13 => self.k as u16,
            14 => self.l as u16,
            _ => self.ram[self.dp as usize],
        };

        if alu != 0 {
            let mut p = match pselect {
                0 => self.ram[self.dp as usize],
                1 => idb,
                2 => self.m as u16,
                _ => self.n as u16,
            };
            // Each accumulator carries in from the other.
            let (q, mut flag, c) = if asl { (self.b, self.flags_b, self.flags_a.c as u16) } else { (self.a, self.flags_a, self.flags_b.c as u16) };
            let r = match alu {
                1 => q | p,
                2 => q & p,
                3 => q ^ p,
                4 => q.wrapping_sub(p),
                5 => q.wrapping_add(p),
                6 => q.wrapping_sub(p).wrapping_sub(c),
                7 => q.wrapping_add(p).wrapping_add(c),
                8 => {
                    p = 1;
                    q.wrapping_sub(1)
                }
                9 => {
                    p = 1;
                    q.wrapping_add(1)
                }
                10 => !q,
                11 => q >> 1 | q & 0x8000,
                12 => q << 1 | c,
                13 => q << 2 | 3,
                14 => q << 4 | 15,
                _ => q.rotate_left(8),
            };
            flag.z = r == 0;
            flag.s0 = r & 0x8000 != 0;
            if !flag.ov1 {
                flag.s1 = flag.s0;
            }
            match alu {
                4..=9 => {
                    if alu & 1 != 0 {
                        flag.ov0 = (q ^ r) & !(q ^ p) & 0x8000 != 0;
                        flag.c = r < q;
                    } else {
                        flag.ov0 = (q ^ r) & (q ^ p) & 0x8000 != 0;
                        flag.c = r > q;
                    }
                    flag.ov1 = if flag.ov0 && flag.ov1 { flag.s0 == flag.s1 } else { flag.ov0 || flag.ov1 };
                }
                11 => {
                    (flag.ov0, flag.ov1) = (false, false);
                    flag.c = q & 1 != 0;
                }
                12 => {
                    (flag.ov0, flag.ov1) = (false, false);
                    flag.c = q >> 15 != 0;
                }
                _ => {
                    (flag.ov0, flag.ov1) = (false, false);
                    flag.c = false;
                }
            }
            if asl {
                (self.b, self.flags_b) = (r, flag);
            } else {
                (self.a, self.flags_a) = (r, flag);
            }
        }

        self.load(idb, dst);

        // The pointers step, unless the instruction loaded them.
        if dst != 4 {
            match dpl {
                1 => self.dp = (self.dp & 0xF0) + (self.dp.wrapping_add(1) & 0x0F),
                2 => self.dp = (self.dp & 0xF0) + (self.dp.wrapping_sub(1) & 0x0F),
                3 => self.dp &= 0xF0,
                _ => {}
            }
            self.dp = (self.dp ^ dphm << 4) & self.dp_mask;
        }
        if dst != 5 && rpdcr {
            self.rp = self.rp.wrapping_sub(1) & self.rp_mask;
        }
    }

    fn jump(&mut self, opcode: u32) {
        let brch = opcode >> 13 & 0x1FF;
        let na = (opcode >> 2 & 0x7FF) as u16;
        let bank = (opcode & 3) as u16;
        let jp = self.pc & 0x2000 | bank << 11 | na;
        let (fa, fb) = (self.flags_a, self.flags_b);
        let taken = match brch {
            0x000 => {
                self.pc = self.so & self.pc_mask;
                return;
            }
            0x080 => !fa.c,
            0x082 => fa.c,
            0x084 => !fb.c,
            0x086 => fb.c,
            0x088 => !fa.z,
            0x08A => fa.z,
            0x08C => !fb.z,
            0x08E => fb.z,
            0x090 => !fa.ov0,
            0x092 => fa.ov0,
            0x094 => !fb.ov0,
            0x096 => fb.ov0,
            0x098 => !fa.ov1,
            0x09A => fa.ov1,
            0x09C => !fb.ov1,
            0x09E => fb.ov1,
            0x0A0 => !fa.s0,
            0x0A2 => fa.s0,
            0x0A4 => !fb.s0,
            0x0A6 => fb.s0,
            0x0A8 => !fa.s1,
            0x0AA => fa.s1,
            0x0AC => !fb.s1,
            0x0AE => fb.s1,
            0x0B0 => self.dp & 0x0F == 0x00,
            0x0B1 => self.dp & 0x0F != 0x00,
            0x0B2 => self.dp & 0x0F == 0x0F,
            0x0B3 => self.dp & 0x0F != 0x0F,
            // The serial port is wired to nothing: it never acknowledges.
            0x0B4 | 0x0B8 => true,
            0x0B6 | 0x0BA => false,
            0x0BC => self.sr & RQM == 0,
            0x0BE => self.sr & RQM != 0,
            0x100 => {
                self.pc = jp & !0x2000 & self.pc_mask;
                return;
            }
            0x101 => {
                self.pc = (jp | 0x2000) & self.pc_mask;
                return;
            }
            0x140 | 0x141 => {
                self.stack[self.sp as usize] = self.pc;
                self.sp = (self.sp + 1) & 15;
                self.pc = if brch == 0x140 { jp & !0x2000 } else { jp | 0x2000 } & self.pc_mask;
                return;
            }
            _ => false,
        };
        if taken {
            self.pc = jp & self.pc_mask;
        }
    }

    fn load(&mut self, id: u16, dst: u8) {
        match dst {
            1 => self.a = id,
            2 => self.b = id,
            3 => self.tr = id,
            4 => self.dp = id & self.dp_mask,
            5 => self.rp = id & self.rp_mask,
            6 => {
                self.dr = id;
                self.sr |= RQM;
            }
            7 => self.sr = self.status() & SR_KEPT | id & !SR_KEPT,
            8 | 9 => self.so = id,
            10 => self.k = id as i16,
            11 => {
                self.k = id as i16;
                self.l = self.data[self.rp as usize] as i16;
            }
            12 => {
                self.l = id as i16;
                self.k = self.ram[(self.dp | 0x40) as usize] as i16;
            }
            13 => self.l = id as i16,
            14 => self.trb = id,
            15 => self.ram[self.dp as usize] = id,
            _ => {}
        }
    }

    // ---- save states ----

    pub fn save_state(&self, w: &mut StateWriter) {
        for &word in &self.ram {
            w.u16(word);
        }
        for &word in &self.stack {
            w.u16(word);
        }
        for word in [self.pc, self.rp, self.dp, self.si, self.so, self.a, self.b, self.tr, self.trb, self.dr, self.sr] {
            w.u16(word);
        }
        for word in [self.k, self.l, self.m, self.n] {
            w.u16(word as u16);
        }
        w.u8(self.sp);
        w.u8(self.flags_a.bits());
        w.u8(self.flags_b.bits());
        w.u64(self.clock as u64);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        for word in &mut self.ram {
            *word = r.u16()?;
        }
        for word in &mut self.stack {
            *word = r.u16()?;
        }
        self.pc = r.u16()? & self.pc_mask;
        self.rp = r.u16()? & self.rp_mask;
        self.dp = r.u16()? & self.dp_mask;
        self.si = r.u16()?;
        self.so = r.u16()?;
        self.a = r.u16()?;
        self.b = r.u16()?;
        self.tr = r.u16()?;
        self.trb = r.u16()?;
        self.dr = r.u16()?;
        self.sr = r.u16()?;
        self.k = r.u16()? as i16;
        self.l = r.u16()? as i16;
        self.m = r.u16()? as i16;
        self.n = r.u16()? as i16;
        self.sp = r.u8()? & 15;
        self.flags_a = Flags::from_bits(r.u8()?);
        self.flags_b = Flags::from_bits(r.u8()?);
        // Never more than a few of the console's cycles either way.
        let limit = 4096 * self.kind.rate();
        self.clock = (r.u64()? as i64).clamp(-limit, limit);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONSOLE: u32 = 21_477_272;

    /// Load a number into a register.
    fn ld(value: u16, dst: u32) -> u32 {
        3 << 22 | (value as u32) << 6 | dst
    }

    /// An operation: where the ALU's second number comes from, what it
    /// does and to which accumulator, then a move from `src` to `dst`.
    fn op(pselect: u32, alu: u32, asl: u32, src: u32, dst: u32) -> u32 {
        pselect << 20 | alu << 16 | asl << 15 | src << 4 | dst
    }

    fn jp(brch: u32, to: u32) -> u32 {
        2 << 22 | brch << 13 | to << 2
    }

    /// A DSP-1 with this program and this at the start of its data.
    fn chip(program: &[u32], data: &[u16]) -> NecDsp {
        let mut file = vec![0u8; Kind::Dsp1.file_size()];
        for (i, word) in program.iter().enumerate() {
            file[i * 3..i * 3 + 3].copy_from_slice(&word.to_le_bytes()[..3]);
        }
        for (i, word) in data.iter().enumerate() {
            file[0x1800 + i * 2..0x1800 + i * 2 + 2].copy_from_slice(&word.to_le_bytes());
        }
        let mut dsp = NecDsp::new(Kind::Dsp1, CONSOLE);
        dsp.set_program(Kind::Dsp1, &file).unwrap();
        dsp
    }

    fn steps(dsp: &mut NecDsp, n: usize) {
        for _ in 0..n {
            dsp.exec();
        }
    }

    #[test]
    fn the_console_takes_a_number_in_two_halves() {
        // The chip offers $1234 and waits until the console has it.
        let mut dsp = chip(&[ld(0x1234, 6), jp(0x0BE, 1), ld(0xAA, 1), jp(0x100, 3)], &[]);
        steps(&mut dsp, 5);
        assert_eq!((dsp.pc, dsp.read_sr() & 0x80), (1, 0x80));
        assert_eq!(dsp.read_dr(), 0x34);
        // Half taken: still asking, and the status says which half is next.
        assert_eq!(dsp.read_sr() & 0x90, 0x90);
        assert_eq!(dsp.read_dr(), 0x12);
        assert_eq!(dsp.read_sr() & 0x90, 0x00);
        steps(&mut dsp, 3);
        assert_eq!(dsp.a, 0xAA);
        // And gives one the same way.
        dsp.write_dr(0x78);
        dsp.write_dr(0x56);
        assert_eq!(dsp.dr, 0x5678);
    }

    #[test]
    fn a_narrow_data_register_takes_one_byte() {
        let mut dsp = chip(&[ld(DRC, 7), ld(0x1234, 6), jp(0x0BE, 2)], &[]);
        steps(&mut dsp, 4);
        assert_eq!(dsp.read_sr() & 0x80, 0x80);
        assert_eq!(dsp.read_dr(), 0x34);
        assert_eq!(dsp.read_sr() & 0x90, 0x00);
        dsp.sr |= RQM;
        dsp.write_dr(0x99);
        assert_eq!((dsp.dr, dsp.read_sr() & 0x80), (0x1299, 0x00));
    }

    #[test]
    fn the_multiplier_follows_k_and_l() {
        let mut dsp = chip(&[ld(0x4000, 10), ld(0x2000, 13), ld(0xFFFE, 10), ld(3, 13)], &[]);
        steps(&mut dsp, 2);
        // A half times a quarter, in fifteen bits after the point.
        assert_eq!((dsp.m, dsp.n), (0x1000, 0));
        steps(&mut dsp, 2);
        assert_eq!((dsp.m, dsp.n), (-1, -12));
    }

    #[test]
    fn an_overflow_is_remembered_with_the_sign_it_should_have_had() {
        // $7FFF + 1 overflows; the sign register then gives the largest
        // number, which is what the sum should be held to.
        let mut dsp = chip(&[ld(0x7FFF, 1), ld(1, 2), op(1, 5, 0, 2, 0), op(0, 0, 0, 7, 3)], &[]);
        steps(&mut dsp, 4);
        assert_eq!(dsp.a, 0x8000);
        let f = dsp.flags_a;
        assert_eq!((f.ov0, f.ov1, f.s0, f.s1, f.c, f.z), (true, true, true, true, false, false));
        assert_eq!(dsp.tr, 0x7FFF);
        // The other accumulator's flags are its own.
        assert_eq!(dsp.flags_b.bits(), 0);
    }

    #[test]
    fn a_subtraction_borrows_and_the_other_accumulator_carries_it_in() {
        // A = 1 - 2 borrows; B = 5 - 0 - borrow.
        let mut dsp = chip(&[ld(1, 1), ld(2, 2), op(1, 4, 0, 2, 0), ld(5, 2), ld(0, 3), op(1, 6, 1, 3, 0)], &[]);
        steps(&mut dsp, 6);
        assert_eq!((dsp.a, dsp.flags_a.c), (0xFFFF, true));
        assert_eq!((dsp.b, dsp.flags_b.c), (4, false));
    }

    #[test]
    fn the_pointers_step_as_the_instruction_says() {
        let store = |dpl: u32, dphm: u32| dpl << 13 | dphm << 9 | op(0, 0, 0, 1, 15);
        let mut dsp = chip(&[ld(7, 1), ld(0x1F, 4), store(1, 0), store(3, 2), ld(5, 5), 1 << 8 | op(0, 0, 0, 6, 2)], &[0, 0, 0, 0, 0, 0xBEEF]);
        steps(&mut dsp, 3);
        // The low four bits go round by themselves.
        assert_eq!((dsp.ram[0x1F], dsp.dp), (7, 0x10));
        steps(&mut dsp, 1);
        assert_eq!((dsp.ram[0x10], dsp.dp), (7, 0x30));
        steps(&mut dsp, 2);
        assert_eq!((dsp.b, dsp.rp), (0xBEEF, 4));
    }

    #[test]
    fn a_call_comes_back() {
        let mut dsp = chip(&[jp(0x140, 3), ld(1, 1), jp(0x100, 2), 1 << 22 | op(0, 0, 0, 0, 0)], &[]);
        steps(&mut dsp, 2);
        assert_eq!((dsp.pc, dsp.sp), (1, 0));
        steps(&mut dsp, 1);
        assert_eq!(dsp.a, 1);
    }

    #[test]
    fn it_runs_at_its_own_crystals_rate() {
        // A second of the console's clock is 7,600,000 instructions,
        // however the second is cut up.
        let (mut whole, mut pieces) = (chip(&[], &[]), chip(&[], &[]));
        whole.run(CONSOLE as u64);
        for _ in 0..CONSOLE / 8 {
            pieces.run(8);
        }
        assert_eq!(whole.pc, (7_600_000 % 2048) as u16);
        assert_eq!(pieces.pc, whole.pc);
        // Without its program it stands still.
        let mut none = NecDsp::new(Kind::Dsp1, CONSOLE);
        none.run(1000);
        assert_eq!(none.pc, 0);
    }

    #[test]
    fn a_state_saved_part_way_goes_on_the_same() {
        let program = [ld(0x4000, 10), ld(0x15, 4), ld(0x0123, 13), op(2, 5, 0, 0, 0), 1 << 13 | op(0, 0, 0, 1, 15), jp(0x100, 2)];
        let mut dsp = chip(&program, &[]);
        dsp.run(1000);
        let mut w = StateWriter::new();
        dsp.save_state(&mut w);
        let saved = w.into_bytes();
        let mut other = chip(&program, &[]);
        other.load_state(&mut StateReader::new(&saved)).unwrap();
        dsp.run(5000);
        other.run(5000);
        assert_eq!((other.a, other.pc, other.dp, other.ram_bytes()), (dsp.a, dsp.pc, dsp.dp, dsp.ram_bytes()));
        assert_ne!(dsp.a, 0);
    }

    #[test]
    fn the_setas_memory_is_the_save() {
        let mut dsp = NecDsp::new(Kind::St010, CONSOLE);
        dsp.write_ram(0x021, 0x80);
        dsp.write_ram(0x1FFE, 0x12);
        assert_eq!((dsp.read_ram(0x021), dsp.ram[0x10], dsp.ram[0x7FF]), (0x80, 0x8000, 0x0012));
        let save = dsp.ram_bytes();
        assert_eq!(save.len(), 0x1000);
        let mut other = NecDsp::new(Kind::St010, CONSOLE);
        other.set_ram_bytes(&save).unwrap();
        assert_eq!(other.read_ram(0x021), 0x80);
        assert!(other.set_ram_bytes(&save[..0x800]).is_err());
        // The power going off and on leaves it.
        other.power();
        assert_eq!(other.read_ram(0x021), 0x80);
    }
}
