//! The Motorola 68000: the Genesis's main processor, and the one in the
//! Sega CD and the Neo Geo.
//!
//! Every instruction is here, with the exceptions an instruction can cause:
//! the address error and its long frame, the illegal and the privileged
//! ones, CHK, division by zero, TRAP, TRAPV and trace. The two words the
//! chip reads ahead are kept as it keeps them, so each bus cycle goes
//! through [`Bus`] in the chip's order, with the idle cycles between, and
//! a system can keep the rest of the machine in step by the clock cycle.
//! A bus error is not here: no system that uses this pulls that pin.
//!
//! Checked against SingleStepTests' 68000 set, every register, every bus
//! cycle and every case's length (`crates/cpu/tests/m68k.rs`), and against
//! its list of which opcodes are instructions. The tests come from another
//! emulator, not from the chip, and those they have wrong are listed in
//! that file, each kind with its evidence.
//!
//! In three things the core follows Motorola's manual and BlastEm against
//! the tests. ADDQ and SUBQ of a long to an address register take 8 cycles,
//! as of a word; the tests have 6. A DIVS whose quotient does not fit is
//! only caught early, 16 or 18 cycles in, when the dividend's upper half is
//! as big as the divisor, and otherwise runs its full length, as Jorge Cwik
//! measured; the tests always have it early. And a division that overflows
//! sets N and V and clears Z and C; the tests leave N and Z alone. The
//! runner still runs every such case, against what the tests expect with
//! only that put right. CHK's flags, which the manual leaves undefined,
//! follow the tests.
//!
//! What the tests settle that the manuals leave loose, or tell differently:
//!
//! - An address error's frame holds the address of the first of the two
//!   words read ahead, as it stood when the access was tried: the
//!   instruction's own address plus two for each word fetched by then. Its
//!   status word is the opcode with the low five bits replaced: read or
//!   write, the function code, and bit 3 set when it was the program
//!   counter that was odd. It is pushed in this order: PC low, SR, PC
//!   high, opcode, address low, status word, address high.
//! - What an instruction did before the address error stays done. (An)+
//!   has already moved when its read fails, but not when a MOVE's write to
//!   it does; -(An) has moved either way. MOVE has set its flags before
//!   its write fails. MOVE writes a long through -(An) low word first, the
//!   register going down two at a time, and ADDX and SUBX read theirs that
//!   way. MOVEM to -(An) leaves the register alone until it is done, and
//!   MOVEM from an odd (An)+ leaves it two up.
//! - An operand read relative to the PC goes out as data, not program.
//! - RTE and RTR read the PC's high word, then the status word below it,
//!   then the PC's low word.
//! - CHK looks for a value above the bound first (and traps 2 cycles
//!   sooner for it), then for a negative one. It clears Z, V and C; N is
//!   the value's sign when it traps and is left alone when it doesn't.
//! - DBcc, when the count runs out, still reads the word at the branch's
//!   target before it reads on.

use tessera_core::{StateError, StateReader, StateWriter};

/// What the processor is wired to. Each call but `idle` is one bus cycle,
/// and the system counts the clock cycles: four for a read or a write.
/// Addresses are the 24 bits the chip has pins for, and a word's is even.
pub trait Bus {
    /// Read a word: 4 cycles. `fc` is the function code (FC2..FC0).
    fn read_word(&mut self, addr: u32, fc: u8) -> u16;
    /// Read a byte: 4 cycles.
    fn read_byte(&mut self, addr: u32, fc: u8) -> u8;
    /// Write a word: 4 cycles.
    fn write_word(&mut self, addr: u32, fc: u8, value: u16);
    /// Write a byte: 4 cycles.
    fn write_byte(&mut self, addr: u32, fc: u8, value: u8);
    /// TAS's read and write in one bus cycle of 10 clock cycles: returns
    /// what was read, and writes it with bit 7 set.
    fn test_and_set(&mut self, addr: u32, fc: u8) -> u8;
    /// So many clock cycles with nothing on the bus.
    fn idle(&mut self, cycles: u32);
    /// RESET's line. It is held 124 cycles, which `idle` counts.
    fn reset_devices(&mut self) {}
    /// An interrupt of `level` is acknowledged, in a bus cycle of 4 clock
    /// cycles: `None` for an autovector, or the vector number.
    fn acknowledge(&mut self, _level: u8) -> Option<u8> {
        None
    }
}

pub const C: u16 = 0x0001;
pub const V: u16 = 0x0002;
pub const Z: u16 = 0x0004;
pub const N: u16 = 0x0008;
pub const X: u16 = 0x0010;
/// The interrupt mask's three bits.
pub const MASK: u16 = 0x0700;
/// Supervisor mode.
pub const S: u16 = 0x2000;
/// Trace: an exception after every instruction.
pub const T: u16 = 0x8000;
/// The bits of the status register that exist.
const SR_BITS: u16 = 0xA71F;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cpu {
    pub d: [u32; 8],
    /// `a[7]` is the stack pointer of the mode the processor is in.
    pub a: [u32; 8],
    /// The other mode's stack pointer: the user's while in supervisor mode.
    pub other_sp: u32,
    pub sr: u16,
    /// Where the instruction whose opcode is first in `prefetch` is.
    pub pc: u32,
    /// The two words read ahead: the next opcode and the word after it.
    pub prefetch: [u16; 2],
    /// STOP has run, and no interrupt has come since.
    pub stopped: bool,
    /// An address error inside an address error's own exception: the chip
    /// does nothing more until it is reset.
    pub halted: bool,
    /// What the last address error was at, for its exception's frame.
    fault: Fault,
}

/// An access that an address error stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Fault {
    addr: u32,
    /// The function code, bit 4 for a read, and bit 3 for a fetch.
    access: u8,
    /// The program counter and the status register as they were then.
    pc: u32,
    sr: u16,
}

/// Why an instruction did not finish.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Abort {
    /// A word at an odd address. `Cpu::fault` has the details.
    AddressError,
    /// The instruction was illegal or privileged, and its exception has
    /// been taken in its place.
    Refused,
}

type R<T> = Result<T, Abort>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Size {
    Byte = 1,
    Word = 2,
    Long = 4,
}
use Size::{Byte, Long, Word};

impl Size {
    /// From the two bits most instructions keep it in.
    #[inline]
    fn of(bits: u16) -> Size {
        match bits & 3 {
            0 => Byte,
            1 => Word,
            _ => Long,
        }
    }

    #[inline]
    fn bits(self) -> u32 {
        self as u32 * 8
    }

    #[inline]
    fn mask(self) -> u32 {
        match self {
            Byte => 0xFF,
            Word => 0xFFFF,
            Long => 0xFFFF_FFFF,
        }
    }

    #[inline]
    fn msb(self) -> u32 {
        match self {
            Byte => 0x80,
            Word => 0x8000,
            Long => 0x8000_0000,
        }
    }
}

/// The two-operand operations, numbered as the immediate instructions do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Alu {
    Or,
    And,
    Sub,
    Add,
    Eor,
    Cmp,
}

// Addressing modes, one bit each, for saying which an instruction takes.
const DN: u16 = 1 << 0;
const AN: u16 = 1 << 1;
const IND: u16 = 1 << 2;
const INC: u16 = 1 << 3;
const DEC: u16 = 1 << 4;
const D16: u16 = 1 << 5;
const IDX: u16 = 1 << 6;
const ABSW: u16 = 1 << 7;
const ABSL: u16 = 1 << 8;
const PCD: u16 = 1 << 9;
const PCI: u16 = 1 << 10;
const IMM: u16 = 1 << 11;
const ALL: u16 = 0xFFF;
const DATA: u16 = ALL & !AN;
const MEM_ALT: u16 = IND | INC | DEC | D16 | IDX | ABSW | ABSL;
const DATA_ALT: u16 = DN | MEM_ALT;
const CONTROL: u16 = IND | D16 | IDX | ABSW | ABSL | PCD | PCI;

/// Whether the mode is one of those in `allowed`.
#[inline]
fn takes(allowed: u16, mode: usize, reg: usize) -> bool {
    let bit = if mode < 7 { 1u32 << mode } else { 1u32 << (7 + reg) };
    bit & u32::from(allowed) != 0
}

impl Cpu {
    /// The user stack pointer.
    pub fn usp(&self) -> u32 {
        if self.sr & S != 0 { self.other_sp } else { self.a[7] }
    }

    /// The supervisor stack pointer.
    pub fn ssp(&self) -> u32 {
        if self.sr & S != 0 { self.a[7] } else { self.other_sp }
    }

    /// What the reset line does: the stack pointer and the program counter
    /// come from the first two vectors, read as program, and interrupts
    /// are masked.
    pub fn reset<B: Bus>(&mut self, bus: &mut B) {
        self.set_sr((self.sr | S | MASK) & !T);
        self.stopped = false;
        self.halted = false;
        let start = |cpu: &mut Self, bus: &mut B| -> R<()> {
            let hi = cpu.fetch_at(bus, 0)?;
            cpu.a[7] = u32::from(hi) << 16 | u32::from(cpu.fetch_at(bus, 2)?);
            let hi = cpu.fetch_at(bus, 4)?;
            let pc = u32::from(hi) << 16 | u32::from(cpu.fetch_at(bus, 6)?);
            cpu.jump(bus, pc)
        };
        if start(self, bus).is_err() {
            let op = self.prefetch[0];
            self.address_error(bus, op);
        }
    }

    /// Runs one instruction, or takes the exception it causes. Stopped or
    /// halted, it lets 4 cycles pass.
    pub fn step<B: Bus>(&mut self, bus: &mut B) {
        if self.stopped || self.halted {
            bus.idle(4);
            return;
        }
        let op = self.prefetch[0];
        let trace = self.sr & T != 0;
        match self.execute(bus, op) {
            Ok(()) => {
                if trace && self.exception(bus, 9, self.pc, 4).is_err() {
                    self.address_error(bus, op);
                }
            }
            Err(Abort::Refused) => {}
            Err(Abort::AddressError) => self.address_error(bus, op),
        }
    }

    /// Takes an interrupt of `level` if the mask lets it through, in 44
    /// cycles, and says whether it did. Level 7 always gets through, so
    /// offer it once for each time the line goes to 7, not while it stays.
    /// Ask between instructions.
    pub fn interrupt<B: Bus>(&mut self, bus: &mut B, level: u8) -> bool {
        let level = level & 7;
        if self.halted || level == 0 || (level < 7 && u16::from(level) <= (self.sr & MASK) >> 8) {
            return false;
        }
        self.stopped = false;
        let op = self.prefetch[0];
        let taken = |cpu: &mut Self, bus: &mut B| -> R<()> {
            let (sr, pc) = (cpu.sr, cpu.pc);
            cpu.set_sr((sr | S) & !(T | MASK) | u16::from(level) << 8);
            let sp = cpu.a[7];
            bus.idle(6);
            cpu.write16(bus, sp.wrapping_sub(2), pc as u16)?;
            let vector = bus.acknowledge(level).map_or(24 + u32::from(level), u32::from);
            bus.idle(4);
            cpu.write16(bus, sp.wrapping_sub(6), sr)?;
            cpu.write16(bus, sp.wrapping_sub(4), (pc >> 16) as u16)?;
            cpu.a[7] = sp.wrapping_sub(6);
            cpu.vector(bus, vector)
        };
        if taken(self, bus).is_err() {
            self.address_error(bus, op);
        }
        true
    }

    // ---- The status register ----

    /// Writes the status register, changing stack pointers with the mode.
    #[inline]
    fn set_sr(&mut self, value: u16) {
        let value = value & SR_BITS;
        if (value ^ self.sr) & S != 0 {
            std::mem::swap(&mut self.a[7], &mut self.other_sp);
        }
        self.sr = value;
    }

    #[inline]
    fn set_ccr(&mut self, value: u16) {
        self.sr = self.sr & 0xFF00 | value & 0x1F;
    }

    #[inline]
    fn x(&self) -> u32 {
        u32::from(self.sr >> 4 & 1)
    }

    /// N and Z from a result; V and C cleared; X kept.
    #[inline]
    fn set_nz(&mut self, v: u32, size: Size) {
        let mut f = self.sr & !0xF;
        if v & size.mask() == 0 {
            f |= Z;
        }
        if v & size.msb() != 0 {
            f |= N;
        }
        self.sr = f;
    }

    /// `d + s + x` and its flags. With `sticky`, Z is only ever cleared, as
    /// ADDX and its like do.
    #[inline]
    fn add(&mut self, s: u32, d: u32, x: u32, size: Size, sticky: bool) -> u32 {
        let (m, msb) = (size.mask(), size.msb());
        let (s, d) = (s & m, d & m);
        let wide = u64::from(s) + u64::from(d) + u64::from(x);
        let r = wide as u32 & m;
        let mut f = self.sr & !0x1F;
        if wide > u64::from(m) {
            f |= C | X;
        }
        if (s ^ r) & (d ^ r) & msb != 0 {
            f |= V;
        }
        if r & msb != 0 {
            f |= N;
        }
        if r == 0 {
            f |= if sticky { self.sr & Z } else { Z };
        }
        self.sr = f;
        r
    }

    /// `d - s - x` and its flags.
    #[inline]
    fn sub(&mut self, s: u32, d: u32, x: u32, size: Size, sticky: bool) -> u32 {
        let (m, msb) = (size.mask(), size.msb());
        let (s, d) = (s & m, d & m);
        let r = d.wrapping_sub(s).wrapping_sub(x) & m;
        let mut f = self.sr & !0x1F;
        if u64::from(d) < u64::from(s) + u64::from(x) {
            f |= C | X;
        }
        if (s ^ d) & (r ^ d) & msb != 0 {
            f |= V;
        }
        if r & msb != 0 {
            f |= N;
        }
        if r == 0 {
            f |= if sticky { self.sr & Z } else { Z };
        }
        self.sr = f;
        r
    }

    #[inline]
    fn alu(&mut self, kind: Alu, s: u32, d: u32, size: Size) -> u32 {
        match kind {
            Alu::Or => {
                let r = (s | d) & size.mask();
                self.set_nz(r, size);
                r
            }
            Alu::And => {
                let r = s & d & size.mask();
                self.set_nz(r, size);
                r
            }
            Alu::Eor => {
                let r = (s ^ d) & size.mask();
                self.set_nz(r, size);
                r
            }
            Alu::Add => self.add(s, d, 0, size, false),
            Alu::Sub => self.sub(s, d, 0, size, false),
            Alu::Cmp => {
                let x = self.sr & X;
                let r = self.sub(s, d, 0, size, false);
                self.sr = self.sr & !X | x;
                r
            }
        }
    }

    #[inline]
    fn condition(&self, cc: u16) -> bool {
        let f = self.sr;
        let (c, v, z, n) = (f & C != 0, f & V != 0, f & Z != 0, f & N != 0);
        match cc & 0xF {
            0x0 => true,
            0x1 => false,
            0x2 => !c && !z,
            0x3 => c || z,
            0x4 => !c,
            0x5 => c,
            0x6 => !z,
            0x7 => z,
            0x8 => !v,
            0x9 => v,
            0xA => !n,
            0xB => n,
            0xC => n == v,
            0xD => n != v,
            0xE => !z && n == v,
            _ => z || n != v,
        }
    }

    #[inline]
    fn set_d(&mut self, r: usize, v: u32, size: Size) {
        let m = size.mask();
        self.d[r] = self.d[r] & !m | v & m;
    }

    // ---- The bus ----

    #[inline]
    fn fc(&self, program: bool) -> u8 {
        (if self.sr & S != 0 { 4 } else { 0 }) | if program { 2 } else { 1 }
    }

    /// Notes an address error for the exception to report.
    #[cold]
    fn odd(&mut self, addr: u32, access: u8) -> Abort {
        self.fault = Fault { addr, access, pc: self.pc, sr: self.sr };
        Abort::AddressError
    }

    /// Reads a word of the program.
    #[inline]
    fn fetch_at<B: Bus>(&mut self, bus: &mut B, addr: u32) -> R<u16> {
        let fc = self.fc(true);
        if addr & 1 != 0 {
            return Err(self.odd(addr, fc | 0x18));
        }
        Ok(bus.read_word(addr & 0xFF_FFFF, fc))
    }

    #[inline]
    fn read16<B: Bus>(&mut self, bus: &mut B, addr: u32) -> R<u16> {
        let fc = self.fc(false);
        if addr & 1 != 0 {
            return Err(self.odd(addr, fc | 0x10));
        }
        Ok(bus.read_word(addr & 0xFF_FFFF, fc))
    }

    #[inline]
    fn read8<B: Bus>(&mut self, bus: &mut B, addr: u32) -> u8 {
        bus.read_byte(addr & 0xFF_FFFF, self.fc(false))
    }

    #[inline]
    fn write16<B: Bus>(&mut self, bus: &mut B, addr: u32, value: u16) -> R<()> {
        let fc = self.fc(false);
        if addr & 1 != 0 {
            return Err(self.odd(addr, fc));
        }
        bus.write_word(addr & 0xFF_FFFF, fc, value);
        Ok(())
    }

    #[inline]
    fn write8<B: Bus>(&mut self, bus: &mut B, addr: u32, value: u8) {
        bus.write_byte(addr & 0xFF_FFFF, self.fc(false), value);
    }

    /// Reads an operand; a long's high word first.
    #[inline]
    fn read<B: Bus>(&mut self, bus: &mut B, addr: u32, size: Size) -> R<u32> {
        Ok(match size {
            Byte => self.read8(bus, addr).into(),
            Word => self.read16(bus, addr)?.into(),
            Long => {
                let hi = self.read16(bus, addr)?;
                let lo = self.read16(bus, addr.wrapping_add(2))?;
                u32::from(hi) << 16 | u32::from(lo)
            }
        })
    }

    /// Writes an operand; a long's high word first.
    #[inline]
    fn write<B: Bus>(&mut self, bus: &mut B, addr: u32, size: Size, v: u32) -> R<()> {
        match size {
            Byte => self.write8(bus, addr, v as u8),
            Word => self.write16(bus, addr, v as u16)?,
            Long => {
                self.write16(bus, addr, (v >> 16) as u16)?;
                self.write16(bus, addr.wrapping_add(2), v as u16)?;
            }
        }
        Ok(())
    }

    /// Writes an operand; a long's low word first.
    #[inline]
    fn write_low_first<B: Bus>(&mut self, bus: &mut B, addr: u32, size: Size, v: u32) -> R<()> {
        if size == Long {
            self.write16(bus, addr.wrapping_add(2), v as u16)?;
            self.write16(bus, addr, (v >> 16) as u16)
        } else {
            self.write(bus, addr, size, v)
        }
    }

    /// Reads the next word of the program into the queue.
    #[inline]
    fn fetch<B: Bus>(&mut self, bus: &mut B) -> R<()> {
        let word = self.fetch_at(bus, self.pc.wrapping_add(4))?;
        self.prefetch = [self.prefetch[1], word];
        self.pc = self.pc.wrapping_add(2);
        Ok(())
    }

    /// Fills the queue from somewhere else.
    #[inline]
    fn jump<B: Bus>(&mut self, bus: &mut B, target: u32) -> R<()> {
        self.pc = target.wrapping_sub(4);
        self.fetch(bus)?;
        self.fetch(bus)
    }

    /// Pushes a long, high word first.
    #[inline]
    fn push32<B: Bus>(&mut self, bus: &mut B, v: u32) -> R<()> {
        let sp = self.a[7].wrapping_sub(4);
        self.write(bus, sp, Long, v)?;
        self.a[7] = sp;
        Ok(())
    }

    // ---- Operands ----

    /// How far (An)+ and -(An) move: the stack pointer stays even.
    #[inline]
    fn stride(reg: usize, size: Size) -> u32 {
        if reg == 7 && size == Byte { 2 } else { size as u32 }
    }

    /// The address a brief extension word (the queue's second) gives.
    #[inline]
    fn indexed(&self, base: u32) -> u32 {
        let ext = self.prefetch[1];
        let r = usize::from(ext >> 12 & 7);
        let index = if ext & 0x8000 != 0 { self.a[r] } else { self.d[r] };
        let index = if ext & 0x0800 != 0 { index } else { index as i16 as u32 };
        base.wrapping_add(index).wrapping_add(ext as i8 as u32)
    }

    /// A word of the instruction, sign-extended.
    #[inline]
    fn extension(&self) -> u32 {
        self.prefetch[1] as i16 as u32
    }

    /// Where a memory operand is, with the fetches and the waits that
    /// working it out takes.
    #[inline]
    fn address<B: Bus>(&mut self, bus: &mut B, mode: usize, reg: usize, size: Size) -> R<u32> {
        Ok(match mode {
            2 => self.a[reg],
            3 => {
                let addr = self.a[reg];
                self.a[reg] = addr.wrapping_add(Self::stride(reg, size));
                addr
            }
            4 => {
                bus.idle(2);
                self.a[reg] = self.a[reg].wrapping_sub(Self::stride(reg, size));
                self.a[reg]
            }
            5 => {
                let addr = self.a[reg].wrapping_add(self.extension());
                self.fetch(bus)?;
                addr
            }
            6 => {
                bus.idle(2);
                let addr = self.indexed(self.a[reg]);
                self.fetch(bus)?;
                addr
            }
            _ => match reg {
                0 => {
                    let addr = self.extension();
                    self.fetch(bus)?;
                    addr
                }
                1 => {
                    let hi = self.prefetch[1];
                    self.fetch(bus)?;
                    let lo = self.prefetch[1];
                    self.fetch(bus)?;
                    u32::from(hi) << 16 | u32::from(lo)
                }
                2 => {
                    let addr = self.pc.wrapping_add(2).wrapping_add(self.extension());
                    self.fetch(bus)?;
                    addr
                }
                _ => {
                    bus.idle(2);
                    let addr = self.indexed(self.pc.wrapping_add(2));
                    self.fetch(bus)?;
                    addr
                }
            },
        })
    }

    /// An immediate operand, from the queue.
    #[inline]
    fn immediate<B: Bus>(&mut self, bus: &mut B, size: Size) -> R<u32> {
        let first = self.prefetch[1];
        self.fetch(bus)?;
        Ok(match size {
            Byte => u32::from(first & 0xFF),
            Word => u32::from(first),
            Long => {
                let lo = self.prefetch[1];
                self.fetch(bus)?;
                u32::from(first) << 16 | u32::from(lo)
            }
        })
    }

    /// Reads an operand of any mode.
    #[inline]
    fn operand<B: Bus>(&mut self, bus: &mut B, mode: usize, reg: usize, size: Size) -> R<u32> {
        match mode {
            0 => Ok(self.d[reg] & size.mask()),
            1 => Ok(self.a[reg] & size.mask()),
            7 if reg == 4 => self.immediate(bus, size),
            _ => {
                let addr = self.address(bus, mode, reg, size)?;
                self.read(bus, addr, size)
            }
        }
    }

    // ---- Exceptions ----

    /// Pushes the short frame and goes through `vector`, after `wait` idle
    /// cycles. `pc` is where to come back to.
    fn exception<B: Bus>(&mut self, bus: &mut B, vector: u32, pc: u32, wait: u32) -> R<()> {
        let sr = self.sr;
        self.set_sr((sr | S) & !T);
        if wait != 0 {
            bus.idle(wait);
        }
        let sp = self.a[7];
        self.write16(bus, sp.wrapping_sub(2), pc as u16)?;
        self.write16(bus, sp.wrapping_sub(6), sr)?;
        self.write16(bus, sp.wrapping_sub(4), (pc >> 16) as u16)?;
        self.a[7] = sp.wrapping_sub(6);
        self.vector(bus, vector)
    }

    /// Reads a vector and fills the queue from where it points.
    fn vector<B: Bus>(&mut self, bus: &mut B, vector: u32) -> R<()> {
        let target = self.read(bus, vector * 4, Long)?;
        self.pc = target.wrapping_sub(4);
        self.fetch(bus)?;
        bus.idle(2);
        self.fetch(bus)
    }

    /// An opcode that is no instruction, or one of the two lines of
    /// opcodes kept for emulating in software.
    #[cold]
    fn illegal<B: Bus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        let vector = match op >> 12 {
            0xA => 10,
            0xF => 11,
            _ => 4,
        };
        self.exception(bus, vector, self.pc, 4)?;
        Err(Abort::Refused)
    }

    /// A supervisor's instruction in user mode.
    #[cold]
    fn privilege<B: Bus>(&mut self, bus: &mut B) -> R<()> {
        self.exception(bus, 8, self.pc, 4)?;
        Err(Abort::Refused)
    }

    /// The long frame of an address error. A second address error while
    /// pushing it halts the processor.
    #[cold]
    fn address_error<B: Bus>(&mut self, bus: &mut B, op: u16) {
        let Fault { addr, access, pc, sr } = self.fault;
        self.set_sr((self.sr | S) & !T);
        bus.idle(4);
        let sp = self.a[7];
        let status = op & !0x1F | u16::from(access);
        let frame = |cpu: &mut Self, bus: &mut B| -> R<()> {
            cpu.write16(bus, sp.wrapping_sub(2), pc as u16)?;
            cpu.write16(bus, sp.wrapping_sub(6), sr)?;
            cpu.write16(bus, sp.wrapping_sub(4), (pc >> 16) as u16)?;
            cpu.write16(bus, sp.wrapping_sub(8), op)?;
            cpu.write16(bus, sp.wrapping_sub(10), addr as u16)?;
            cpu.write16(bus, sp.wrapping_sub(14), status)?;
            cpu.write16(bus, sp.wrapping_sub(12), (addr >> 16) as u16)?;
            cpu.a[7] = sp.wrapping_sub(14);
            cpu.vector(bus, 3)
        };
        if frame(self, bus).is_err() {
            self.halted = true;
        }
    }

    // ---- Instructions ----

    fn execute<B: Bus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        match op >> 12 {
            0x0 => self.line_0(bus, op),
            0x1 => self.mov(bus, op, Byte),
            0x2 => self.mov(bus, op, Long),
            0x3 => self.mov(bus, op, Word),
            0x4 => self.line_4(bus, op),
            0x5 => self.line_5(bus, op),
            0x6 => self.branch(bus, op),
            0x7 => {
                if op & 0x0100 != 0 {
                    return self.illegal(bus, op);
                }
                let v = op as i8 as u32;
                self.d[usize::from(op >> 9 & 7)] = v;
                self.set_nz(v, Long);
                self.fetch(bus)
            }
            0x8 => match op >> 6 & 7 {
                3 => self.divu(bus, op),
                7 => self.divs(bus, op),
                4 if op & 0x30 == 0 => self.bcd(bus, op, false),
                _ => self.binary(bus, op, Alu::Or),
            },
            0x9 => self.add_sub(bus, op, Alu::Sub),
            0xB => match op >> 6 & 7 {
                3 | 7 => self.address_arithmetic(bus, op, Alu::Cmp),
                4..=6 if op & 0x38 == 0x08 => self.cmpm(bus, op),
                4..=6 => self.binary(bus, op, Alu::Eor),
                _ => self.binary(bus, op, Alu::Cmp),
            },
            0xC => match op >> 6 & 7 {
                3 => self.mul(bus, op, false),
                7 => self.mul(bus, op, true),
                4 if op & 0x30 == 0 => self.bcd(bus, op, true),
                5 if op & 0x30 == 0 => self.exg(bus, op),
                6 if op & 0x38 == 0x08 => self.exg(bus, op),
                _ => self.binary(bus, op, Alu::And),
            },
            0xD => self.add_sub(bus, op, Alu::Add),
            0xE => self.shifts(bus, op),
            _ => self.illegal(bus, op),
        }
    }

    /// The bit instructions, MOVEP and the immediate ones.
    fn line_0<B: Bus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        let (mode, reg, rx) = (usize::from(op >> 3 & 7), usize::from(op & 7), usize::from(op >> 9 & 7));
        if op & 0x0100 != 0 {
            if mode == 1 {
                return self.movep(bus, op);
            }
            let bit = self.d[rx];
            return self.bit(bus, op, bit, false);
        }
        let kind = match rx {
            0 => Alu::Or,
            1 => Alu::And,
            2 => Alu::Sub,
            3 => Alu::Add,
            4 => {
                let bit = u32::from(self.prefetch[1]);
                if !takes(if op & 0xC0 == 0 { DATA & !IMM } else { DATA_ALT }, mode, reg) {
                    return self.illegal(bus, op);
                }
                self.fetch(bus)?;
                return self.bit(bus, op, bit, true);
            }
            5 => Alu::Eor,
            6 => Alu::Cmp,
            _ => return self.illegal(bus, op),
        };
        if op & 0xC0 == 0xC0 {
            return self.illegal(bus, op);
        }
        let size = Size::of(op >> 6);
        if op & 0x3F == 0x3C && matches!(kind, Alu::Or | Alu::And | Alu::Eor) {
            // To the condition codes, or to the whole status register.
            if size == Long {
                return self.illegal(bus, op);
            }
            if size == Word && self.sr & S == 0 {
                return self.privilege(bus);
            }
            let s = self.prefetch[1] & if size == Byte { 0x1F } else { 0xFFFF };
            let d = self.sr & if size == Byte { 0x1F } else { 0xFFFF };
            let r = match kind {
                Alu::Or => d | s,
                Alu::And => d & s,
                _ => d ^ s,
            };
            self.fetch(bus)?;
            bus.idle(8);
            self.set_sr(self.sr & if size == Byte { 0xFF00 } else { 0 } | r);
            return self.refill(bus);
        }
        if !takes(DATA_ALT, mode, reg) {
            return self.illegal(bus, op);
        }
        let s = self.immediate(bus, size)?;
        if mode == 0 {
            let r = self.alu(kind, s, self.d[reg], size);
            if kind != Alu::Cmp {
                self.set_d(reg, r, size);
            }
            self.fetch(bus)?;
            if size == Long {
                bus.idle(if kind == Alu::Cmp { 2 } else { 4 });
            }
            return Ok(());
        }
        let addr = self.address(bus, mode, reg, size)?;
        let d = self.read(bus, addr, size)?;
        let r = self.alu(kind, s, d, size);
        self.fetch(bus)?;
        if kind != Alu::Cmp {
            self.write_low_first(bus, addr, size, r)?;
        }
        Ok(())
    }

    /// Reads the queue's second word again and then the one after: what
    /// follows a write to the status register, which may have changed the
    /// space the program is read from.
    fn refill<B: Bus>(&mut self, bus: &mut B) -> R<()> {
        self.prefetch[1] = self.fetch_at(bus, self.pc.wrapping_add(2))?;
        self.fetch(bus)
    }

    /// BTST, BCHG, BCLR and BSET. `fixed` says the bit's number came from
    /// the instruction.
    fn bit<B: Bus>(&mut self, bus: &mut B, op: u16, bit: u32, fixed: bool) -> R<()> {
        let (mode, reg) = (usize::from(op >> 3 & 7), usize::from(op & 7));
        let kind = op >> 6 & 3;
        if !fixed && !takes(if kind == 0 { DATA } else { DATA_ALT }, mode, reg) {
            return self.illegal(bus, op);
        }
        let change = |v: u32, mask: u32| match kind {
            1 => v ^ mask,
            2 => v & !mask,
            _ => v | mask,
        };
        if mode == 0 {
            let mask = 1 << (bit & 31);
            let v = self.d[reg];
            self.sr = self.sr & !Z | if v & mask == 0 { Z } else { 0 };
            self.fetch(bus)?;
            let high = if mask > 0xFFFF { 2 } else { 0 };
            match kind {
                0 => bus.idle(2),
                2 => {
                    self.d[reg] = change(v, mask);
                    bus.idle(4 + high);
                }
                _ => {
                    self.d[reg] = change(v, mask);
                    bus.idle(2 + high);
                }
            }
            return Ok(());
        }
        let mask = 1 << (bit & 7);
        if kind == 0 {
            let v = self.operand(bus, mode, reg, Byte)?;
            self.sr = self.sr & !Z | if v & mask == 0 { Z } else { 0 };
            self.fetch(bus)?;
            if mode == 7 && reg == 4 {
                bus.idle(2);
            }
            return Ok(());
        }
        let addr = self.address(bus, mode, reg, Byte)?;
        let v = u32::from(self.read8(bus, addr));
        self.sr = self.sr & !Z | if v & mask == 0 { Z } else { 0 };
        self.fetch(bus)?;
        self.write8(bus, addr, change(v, mask) as u8);
        Ok(())
    }

    /// MOVEP: a register to or from every other byte of memory.
    fn movep<B: Bus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        let (reg, rx) = (usize::from(op & 7), usize::from(op >> 9 & 7));
        let mut addr = self.a[reg].wrapping_add(self.extension());
        self.fetch(bus)?;
        let count = if op & 0x40 != 0 { 4 } else { 2 };
        if op & 0x80 != 0 {
            let v = self.d[rx];
            for i in (0..count).rev() {
                self.write8(bus, addr, (v >> (i * 8)) as u8);
                addr = addr.wrapping_add(2);
            }
        } else {
            let mut v = 0;
            for _ in 0..count {
                v = v << 8 | u32::from(self.read8(bus, addr));
                addr = addr.wrapping_add(2);
            }
            self.set_d(rx, v, if count == 4 { Long } else { Word });
        }
        self.fetch(bus)
    }

    /// MOVE and MOVEA.
    fn mov<B: Bus>(&mut self, bus: &mut B, op: u16, size: Size) -> R<()> {
        let (mode, reg) = (usize::from(op >> 3 & 7), usize::from(op & 7));
        let (to_mode, to) = (usize::from(op >> 6 & 7), usize::from(op >> 9 & 7));
        if !takes(if size == Byte { DATA } else { ALL }, mode, reg) || !takes(if size == Byte { DATA_ALT } else { DATA_ALT | AN }, to_mode, to) {
            return self.illegal(bus, op);
        }
        let v = self.operand(bus, mode, reg, size)?;
        if to_mode == 1 {
            self.a[to] = if size == Word { v as i16 as u32 } else { v };
            return self.fetch(bus);
        }
        self.set_nz(v, size);
        match to_mode {
            0 => {
                self.set_d(to, v, size);
                self.fetch(bus)
            }
            2 => {
                self.write(bus, self.a[to], size, v)?;
                self.fetch(bus)
            }
            3 => {
                let addr = self.a[to];
                self.write(bus, addr, size, v)?;
                self.a[to] = addr.wrapping_add(Self::stride(to, size));
                self.fetch(bus)
            }
            4 => {
                self.fetch(bus)?;
                if size == Long {
                    // The low word goes first, and the register follows it down.
                    self.a[to] = self.a[to].wrapping_sub(2);
                    self.write16(bus, self.a[to], v as u16)?;
                    self.a[to] = self.a[to].wrapping_sub(2);
                    return self.write16(bus, self.a[to], (v >> 16) as u16);
                }
                let addr = self.a[to].wrapping_sub(Self::stride(to, size));
                self.a[to] = addr;
                self.write(bus, addr, size, v)
            }
            5 => {
                let addr = self.a[to].wrapping_add(self.extension());
                self.fetch(bus)?;
                self.write(bus, addr, size, v)?;
                self.fetch(bus)
            }
            6 => {
                bus.idle(2);
                let addr = self.indexed(self.a[to]);
                self.fetch(bus)?;
                self.write(bus, addr, size, v)?;
                self.fetch(bus)
            }
            _ if to == 0 => {
                let addr = self.extension();
                self.fetch(bus)?;
                self.write(bus, addr, size, v)?;
                self.fetch(bus)
            }
            _ => {
                let hi = self.prefetch[1];
                self.fetch(bus)?;
                let addr = u32::from(hi) << 16 | u32::from(self.prefetch[1]);
                if mode < 2 || (mode == 7 && reg == 4) {
                    self.fetch(bus)?;
                    self.write(bus, addr, size, v)?;
                } else {
                    // After reading memory, the write comes a fetch early.
                    self.write(bus, addr, size, v)?;
                    self.fetch(bus)?;
                }
                self.fetch(bus)
            }
        }
    }

    fn line_4<B: Bus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        let (mode, reg, rx) = (usize::from(op >> 3 & 7), usize::from(op & 7), usize::from(op >> 9 & 7));
        let size_bits = op >> 6 & 3;
        if op & 0x0100 != 0 {
            return match op >> 6 & 3 {
                2 => self.chk(bus, op),
                3 => self.lea(bus, op),
                _ => self.illegal(bus, op),
            };
        }
        match rx {
            // NEGX, CLR, NEG and NOT, and the moves of the status register
            // that share their rows.
            0..=3 => {
                if size_bits == 3 {
                    return match rx {
                        0 => self.move_from_sr(bus, op),
                        2 => self.move_to_sr(bus, op, false),
                        3 => self.move_to_sr(bus, op, true),
                        _ => self.illegal(bus, op),
                    };
                }
                if !takes(DATA_ALT, mode, reg) {
                    return self.illegal(bus, op);
                }
                let size = Size::of(size_bits);
                let (addr, d) = if mode == 0 {
                    (0, self.d[reg])
                } else {
                    let addr = self.address(bus, mode, reg, size)?;
                    (addr, self.read(bus, addr, size)?)
                };
                let r = match rx {
                    0 => self.sub(d, 0, self.x(), size, true),
                    1 => {
                        self.set_nz(0, size);
                        0
                    }
                    2 => self.sub(d, 0, 0, size, false),
                    _ => {
                        self.set_nz(!d, size);
                        !d
                    }
                };
                self.fetch(bus)?;
                if mode == 0 {
                    self.set_d(reg, r, size);
                    if size == Long {
                        bus.idle(2);
                    }
                    Ok(())
                } else {
                    self.write_low_first(bus, addr, size, r)
                }
            }
            4 => match size_bits {
                0 => {
                    // NBCD
                    if !takes(DATA_ALT, mode, reg) {
                        return self.illegal(bus, op);
                    }
                    if mode == 0 {
                        let r = self.sbcd(self.d[reg] as u8, 0);
                        self.set_d(reg, r.into(), Byte);
                        self.fetch(bus)?;
                        bus.idle(2);
                        return Ok(());
                    }
                    let addr = self.address(bus, mode, reg, Byte)?;
                    let d = self.read8(bus, addr);
                    let r = self.sbcd(d, 0);
                    self.fetch(bus)?;
                    self.write8(bus, addr, r);
                    Ok(())
                }
                1 if mode == 0 => {
                    // SWAP
                    let v = self.d[reg].rotate_left(16);
                    self.d[reg] = v;
                    self.set_nz(v, Long);
                    self.fetch(bus)
                }
                1 => self.pea(bus, op),
                _ if mode == 0 => {
                    // EXT
                    if size_bits == 2 {
                        let v = self.d[reg] as i8 as u32;
                        self.set_d(reg, v, Word);
                        self.set_nz(v, Word);
                    } else {
                        let v = self.d[reg] as i16 as u32;
                        self.d[reg] = v;
                        self.set_nz(v, Long);
                    }
                    self.fetch(bus)
                }
                _ => self.movem_to_memory(bus, op),
            },
            5 => {
                if size_bits == 3 {
                    // TAS
                    if !takes(DATA_ALT, mode, reg) {
                        return self.illegal(bus, op);
                    }
                    if mode == 0 {
                        let v = self.d[reg];
                        self.set_nz(v, Byte);
                        self.d[reg] = v | 0x80;
                        return self.fetch(bus);
                    }
                    let addr = self.address(bus, mode, reg, Byte)?;
                    let v = bus.test_and_set(addr & 0xFF_FFFF, self.fc(false));
                    self.set_nz(v.into(), Byte);
                    return self.fetch(bus);
                }
                // TST
                if !takes(DATA_ALT, mode, reg) {
                    return self.illegal(bus, op);
                }
                let size = Size::of(size_bits);
                let v = self.operand(bus, mode, reg, size)?;
                self.set_nz(v, size);
                self.fetch(bus)
            }
            6 if size_bits >= 2 => self.movem_to_registers(bus, op),
            7 => match size_bits {
                1 => match mode {
                    0 | 1 => {
                        // TRAP
                        self.exception(bus, 32 + u32::from(op & 0xF), self.pc.wrapping_add(2), 4)
                    }
                    2 => {
                        // LINK
                        let offset = self.extension();
                        self.fetch(bus)?;
                        let sp = self.a[7].wrapping_sub(4);
                        let v = if reg == 7 { sp } else { self.a[reg] };
                        self.write(bus, sp, Long, v)?;
                        self.a[reg] = sp;
                        self.a[7] = sp.wrapping_add(offset);
                        self.fetch(bus)
                    }
                    3 => {
                        // UNLK
                        let sp = self.a[reg];
                        self.a[7] = sp;
                        let v = self.read(bus, sp, Long)?;
                        self.a[7] = sp.wrapping_add(4);
                        self.a[reg] = v;
                        self.fetch(bus)
                    }
                    4 | 5 => {
                        // MOVE to and from USP
                        if self.sr & S == 0 {
                            return self.privilege(bus);
                        }
                        if mode == 4 {
                            self.other_sp = self.a[reg];
                        } else {
                            self.a[reg] = self.other_sp;
                        }
                        self.fetch(bus)
                    }
                    6 => self.line_4e7(bus, op),
                    _ => self.illegal(bus, op),
                },
                2 | 3 => self.jump_to(bus, op),
                _ => self.illegal(bus, op),
            },
            _ => self.illegal(bus, op),
        }
    }

    /// RESET, NOP, STOP, RTE, RTS, TRAPV and RTR.
    fn line_4e7<B: Bus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        match op & 7 {
            0 => {
                if self.sr & S == 0 {
                    return self.privilege(bus);
                }
                bus.idle(4);
                bus.reset_devices();
                bus.idle(124);
                self.fetch(bus)
            }
            1 => self.fetch(bus),
            2 => {
                if self.sr & S == 0 {
                    return self.privilege(bus);
                }
                self.set_sr(self.prefetch[1]);
                self.pc = self.pc.wrapping_add(4);
                self.stopped = true;
                bus.idle(4);
                Ok(())
            }
            3 => {
                if self.sr & S == 0 {
                    return self.privilege(bus);
                }
                let sp = self.a[7];
                let hi = self.read16(bus, sp.wrapping_add(2))?;
                let sr = self.read16(bus, sp)?;
                let lo = self.read16(bus, sp.wrapping_add(4))?;
                self.a[7] = sp.wrapping_add(6);
                self.set_sr(sr);
                self.jump(bus, u32::from(hi) << 16 | u32::from(lo))
            }
            5 => {
                let sp = self.a[7];
                let pc = self.read(bus, sp, Long)?;
                self.a[7] = sp.wrapping_add(4);
                self.jump(bus, pc)
            }
            6 => {
                self.fetch(bus)?;
                if self.sr & V != 0 {
                    return self.exception(bus, 7, self.pc, 0);
                }
                Ok(())
            }
            7 => {
                let sp = self.a[7];
                let hi = self.read16(bus, sp.wrapping_add(2))?;
                let ccr = self.read16(bus, sp)?;
                let lo = self.read16(bus, sp.wrapping_add(4))?;
                self.a[7] = sp.wrapping_add(6);
                self.set_ccr(ccr);
                self.jump(bus, u32::from(hi) << 16 | u32::from(lo))
            }
            _ => self.illegal(bus, op),
        }
    }

    fn move_from_sr<B: Bus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        let (mode, reg) = (usize::from(op >> 3 & 7), usize::from(op & 7));
        if !takes(DATA_ALT, mode, reg) {
            return self.illegal(bus, op);
        }
        if mode == 0 {
            self.set_d(reg, self.sr.into(), Word);
            self.fetch(bus)?;
            bus.idle(2);
            return Ok(());
        }
        let addr = self.address(bus, mode, reg, Word)?;
        self.read16(bus, addr)?;
        self.fetch(bus)?;
        self.write16(bus, addr, self.sr)
    }

    /// MOVE to SR, or to its low byte alone.
    fn move_to_sr<B: Bus>(&mut self, bus: &mut B, op: u16, whole: bool) -> R<()> {
        let (mode, reg) = (usize::from(op >> 3 & 7), usize::from(op & 7));
        if !takes(DATA, mode, reg) {
            return self.illegal(bus, op);
        }
        if whole && self.sr & S == 0 {
            return self.privilege(bus);
        }
        let v = self.operand(bus, mode, reg, Word)? as u16;
        bus.idle(4);
        if whole {
            self.set_sr(v);
        } else {
            self.set_ccr(v);
        }
        self.refill(bus)
    }

    fn chk<B: Bus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        let (mode, reg, rx) = (usize::from(op >> 3 & 7), usize::from(op & 7), usize::from(op >> 9 & 7));
        if !takes(DATA, mode, reg) {
            return self.illegal(bus, op);
        }
        let bound = self.operand(bus, mode, reg, Word)? as i16;
        let v = self.d[rx] as i16;
        self.fetch(bus)?;
        // Above the bound is found first, and sooner. N is the register's
        // sign when it traps and is left alone when it doesn't.
        self.sr &= !(Z | V | C);
        if v > bound {
            self.sr = self.sr & !N | if v < 0 { N } else { 0 };
            return self.exception(bus, 6, self.pc, 4);
        }
        if v < 0 {
            self.sr |= N;
            return self.exception(bus, 6, self.pc, 6);
        }
        bus.idle(6);
        Ok(())
    }

    fn lea<B: Bus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        let (mode, reg, rx) = (usize::from(op >> 3 & 7), usize::from(op & 7), usize::from(op >> 9 & 7));
        if !takes(CONTROL, mode, reg) {
            return self.illegal(bus, op);
        }
        let addr = self.address(bus, mode, reg, Long)?;
        if mode == 6 || (mode == 7 && reg == 3) {
            bus.idle(2);
        }
        self.a[rx] = addr;
        self.fetch(bus)
    }

    fn pea<B: Bus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        let (mode, reg) = (usize::from(op >> 3 & 7), usize::from(op & 7));
        if !takes(CONTROL, mode, reg) {
            return self.illegal(bus, op);
        }
        let addr = self.address(bus, mode, reg, Long)?;
        if mode == 7 && reg < 2 {
            // The absolute modes push before the last fetch.
            self.push32(bus, addr)?;
            return self.fetch(bus);
        }
        if mode == 6 || (mode == 7 && reg == 3) {
            bus.idle(2);
        }
        self.fetch(bus)?;
        self.push32(bus, addr)
    }

    /// JMP and JSR.
    fn jump_to<B: Bus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        let (mode, reg) = (usize::from(op >> 3 & 7), usize::from(op & 7));
        if !takes(CONTROL, mode, reg) {
            return self.illegal(bus, op);
        }
        let base = if mode == 7 { self.pc.wrapping_add(2) } else { self.a[reg] };
        let (target, after) = match (mode, reg) {
            (2, _) => (base, 2),
            (5, _) | (7, 2) => {
                bus.idle(2);
                (base.wrapping_add(self.extension()), 4)
            }
            (6, _) | (7, 3) => {
                bus.idle(6);
                (self.indexed(base), 4)
            }
            (7, 0) => {
                bus.idle(2);
                (self.extension(), 4)
            }
            _ => {
                let hi = self.prefetch[1];
                self.fetch(bus)?;
                (u32::from(hi) << 16 | u32::from(self.prefetch[1]), 4)
            }
        };
        let after = self.pc.wrapping_add(after);
        if op & 0x40 != 0 {
            return self.jump(bus, target);
        }
        self.pc = target.wrapping_sub(4);
        self.fetch(bus)?;
        self.push32(bus, after)?;
        self.fetch(bus)
    }

    /// The bits set in a MOVEM's list, lowest first.
    #[inline]
    fn listed(mask: u16) -> impl Iterator<Item = usize> {
        (0..16).filter(move |i| mask >> i & 1 != 0)
    }

    #[inline]
    fn register(&self, i: usize) -> u32 {
        if i < 8 { self.d[i] } else { self.a[i - 8] }
    }

    fn movem_to_memory<B: Bus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        let (mode, reg) = (usize::from(op >> 3 & 7), usize::from(op & 7));
        if !takes(CONTROL & !(PCD | PCI) | DEC, mode, reg) {
            return self.illegal(bus, op);
        }
        let size = if op & 0x40 != 0 { Long } else { Word };
        let mask = self.prefetch[1];
        self.fetch(bus)?;
        if mode == 4 {
            // The list is backwards, and so is the writing.
            let mut addr = self.a[reg];
            for i in Self::listed(mask) {
                let v = self.register(15 - i);
                addr = addr.wrapping_sub(2);
                self.write16(bus, addr, v as u16)?;
                if size == Long {
                    addr = addr.wrapping_sub(2);
                    self.write16(bus, addr, (v >> 16) as u16)?;
                }
            }
            self.a[reg] = addr;
        } else {
            let mut addr = self.address(bus, mode, reg, size)?;
            for i in Self::listed(mask) {
                self.write(bus, addr, size, self.register(i))?;
                addr = addr.wrapping_add(size as u32);
            }
        }
        self.fetch(bus)
    }

    fn movem_to_registers<B: Bus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        let (mode, reg) = (usize::from(op >> 3 & 7), usize::from(op & 7));
        if !takes(CONTROL | INC, mode, reg) {
            return self.illegal(bus, op);
        }
        let size = if op & 0x40 != 0 { Long } else { Word };
        let mask = self.prefetch[1];
        self.fetch(bus)?;
        let mut addr = if mode == 3 { self.a[reg] } else { self.address(bus, mode, reg, size)? };
        if mode == 3 && addr & 1 != 0 {
            // The address error to come finds the register a word on.
            self.a[reg] = addr.wrapping_add(2);
        }
                for i in Self::listed(mask) {
            let v = self.read(bus, addr, size)?;
            let v = if size == Word { v as i16 as u32 } else { v };
            if i < 8 {
                self.d[i] = v;
            } else {
                self.a[i - 8] = v;
            }
            addr = addr.wrapping_add(size as u32);
        }
        // One more word is read than the list asks for, and dropped.
        self.read16(bus, addr)?;
        if mode == 3 {
            self.a[reg] = addr;
        }
        self.fetch(bus)
    }

    /// ADDQ, SUBQ, Scc and DBcc.
    fn line_5<B: Bus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        let (mode, reg) = (usize::from(op >> 3 & 7), usize::from(op & 7));
        if op & 0xC0 == 0xC0 {
            let met = self.condition(op >> 8);
            if mode == 1 {
                // DBcc
                if met {
                    bus.idle(4);
                    self.fetch(bus)?;
                    return self.fetch(bus);
                }
                let target = self.pc.wrapping_add(2).wrapping_add(self.extension());
                let count = (self.d[reg] as u16).wrapping_sub(1);
                self.set_d(reg, count.into(), Word);
                bus.idle(2);
                if count != 0xFFFF {
                    return self.jump(bus, target);
                }
                self.fetch_at(bus, target)?;
                self.fetch(bus)?;
                return self.fetch(bus);
            }
            if !takes(DATA_ALT, mode, reg) {
                return self.illegal(bus, op);
            }
            let v = if met { 0xFF } else { 0 };
            if mode == 0 {
                self.set_d(reg, v, Byte);
                self.fetch(bus)?;
                if met {
                    bus.idle(2);
                }
                return Ok(());
            }
            let addr = self.address(bus, mode, reg, Byte)?;
            self.read8(bus, addr);
            self.fetch(bus)?;
            self.write8(bus, addr, v as u8);
            return Ok(());
        }
        let size = Size::of(op >> 6);
        if !takes(if size == Byte { DATA_ALT } else { DATA_ALT | AN }, mode, reg) {
            return self.illegal(bus, op);
        }
        let s = match op >> 9 & 7 {
            0 => 8,
            n => u32::from(n),
        };
        let kind = if op & 0x0100 != 0 { Alu::Sub } else { Alu::Add };
        match mode {
            0 => {
                let r = self.alu(kind, s, self.d[reg], size);
                self.set_d(reg, r, size);
                self.fetch(bus)?;
                if size == Long {
                    bus.idle(4);
                }
                Ok(())
            }
            1 => {
                let d = self.a[reg];
                self.a[reg] = if kind == Alu::Add { d.wrapping_add(s) } else { d.wrapping_sub(s) };
                self.fetch(bus)?;
                bus.idle(4);
                Ok(())
            }
            _ => {
                let addr = self.address(bus, mode, reg, size)?;
                let d = self.read(bus, addr, size)?;
                let r = self.alu(kind, s, d, size);
                self.fetch(bus)?;
                self.write_low_first(bus, addr, size, r)
            }
        }
    }

    /// Bcc, BRA and BSR.
    fn branch<B: Bus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        let cc = op >> 8 & 0xF;
        let short = op as i8;
        let offset = if short == 0 { self.extension() } else { short as u32 };
        let target = self.pc.wrapping_add(2).wrapping_add(offset);
        if cc == 1 {
            bus.idle(2);
            self.push32(bus, self.pc.wrapping_add(if short == 0 { 4 } else { 2 }))?;
            return self.jump(bus, target);
        }
        if self.condition(cc) {
            bus.idle(2);
            return self.jump(bus, target);
        }
        bus.idle(4);
        self.fetch(bus)?;
        if short == 0 {
            self.fetch(bus)?;
        }
        Ok(())
    }

    /// OR, AND, EOR and CMP between a data register and anything.
    fn binary<B: Bus>(&mut self, bus: &mut B, op: u16, kind: Alu) -> R<()> {
        let (mode, reg, rx) = (usize::from(op >> 3 & 7), usize::from(op & 7), usize::from(op >> 9 & 7));
        if op & 0xC0 == 0xC0 {
            return self.illegal(bus, op);
        }
        let size = Size::of(op >> 6);
        if op & 0x0100 == 0 {
            let allowed = if size != Byte && matches!(kind, Alu::Add | Alu::Sub | Alu::Cmp) { ALL } else { DATA };
            if !takes(allowed, mode, reg) {
                return self.illegal(bus, op);
            }
            let s = self.operand(bus, mode, reg, size)?;
            let r = self.alu(kind, s, self.d[rx], size);
            if kind != Alu::Cmp {
                self.set_d(rx, r, size);
            }
            self.fetch(bus)?;
            if size == Long {
                bus.idle(if kind != Alu::Cmp && (mode < 2 || (mode == 7 && reg == 4)) { 4 } else { 2 });
            }
            return Ok(());
        }
        if mode == 0 && kind == Alu::Eor {
            let r = self.alu(kind, self.d[rx], self.d[reg], size);
            self.set_d(reg, r, size);
            self.fetch(bus)?;
            if size == Long {
                bus.idle(4);
            }
            return Ok(());
        }
        if !takes(MEM_ALT, mode, reg) {
            return self.illegal(bus, op);
        }
        let addr = self.address(bus, mode, reg, size)?;
        let d = self.read(bus, addr, size)?;
        let r = self.alu(kind, self.d[rx], d, size);
        self.fetch(bus)?;
        self.write_low_first(bus, addr, size, r)
    }

    /// The ADD and SUB lines: those two, ADDA and SUBA, ADDX and SUBX.
    fn add_sub<B: Bus>(&mut self, bus: &mut B, op: u16, kind: Alu) -> R<()> {
        match op >> 6 & 7 {
            3 | 7 => self.address_arithmetic(bus, op, kind),
            4..=6 if op & 0x30 == 0 => self.extended(bus, op, kind),
            _ => self.binary(bus, op, kind),
        }
    }

    /// ADDA, SUBA and CMPA: the whole address register, with no flags but
    /// CMPA's.
    fn address_arithmetic<B: Bus>(&mut self, bus: &mut B, op: u16, kind: Alu) -> R<()> {
        let (mode, reg, rx) = (usize::from(op >> 3 & 7), usize::from(op & 7), usize::from(op >> 9 & 7));
        if !takes(ALL, mode, reg) {
            return self.illegal(bus, op);
        }
        let size = if op & 0x0100 != 0 { Long } else { Word };
        let s = self.operand(bus, mode, reg, size)?;
        let s = if size == Word { s as i16 as u32 } else { s };
        let d = self.a[rx];
        match kind {
            Alu::Add => self.a[rx] = d.wrapping_add(s),
            Alu::Sub => self.a[rx] = d.wrapping_sub(s),
            _ => {
                self.alu(Alu::Cmp, s, d, Long);
            }
        }
        self.fetch(bus)?;
        bus.idle(if kind == Alu::Cmp || (size == Long && mode >= 2 && !(mode == 7 && reg == 4)) { 2 } else { 4 });
        Ok(())
    }

    /// ADDX and SUBX.
    fn extended<B: Bus>(&mut self, bus: &mut B, op: u16, kind: Alu) -> R<()> {
        let (reg, rx) = (usize::from(op & 7), usize::from(op >> 9 & 7));
        let size = Size::of(op >> 6);
        let x = self.x();
        if op & 0x08 == 0 {
            let (s, d) = (self.d[reg], self.d[rx]);
            let r = if kind == Alu::Add { self.add(s, d, x, size, true) } else { self.sub(s, d, x, size, true) };
            self.set_d(rx, r, size);
            self.fetch(bus)?;
            if size == Long {
                bus.idle(4);
            }
            return Ok(());
        }
        bus.idle(2);
        let s = self.read_down(bus, reg, size)?;
        let d = self.read_down(bus, rx, size)?;
        let addr = self.a[rx];
        let r = if kind == Alu::Add { self.add(s, d, x, size, true) } else { self.sub(s, d, x, size, true) };
        if size == Long {
            self.write16(bus, addr.wrapping_add(2), r as u16)?;
            self.fetch(bus)?;
            self.write16(bus, addr, (r >> 16) as u16)
        } else {
            self.fetch(bus)?;
            self.write(bus, addr, size, r)
        }
    }

    /// Reads at -(An) the way ADDX and SUBX do: a long's low word first.
    #[inline]
    fn read_down<B: Bus>(&mut self, bus: &mut B, reg: usize, size: Size) -> R<u32> {
        if size == Long {
            let addr = self.a[reg].wrapping_sub(2);
            self.a[reg] = addr;
            let lo = self.read16(bus, addr)?;
            let addr = addr.wrapping_sub(2);
            self.a[reg] = addr;
            let hi = self.read16(bus, addr)?;
            Ok(u32::from(hi) << 16 | u32::from(lo))
        } else {
            let addr = self.a[reg].wrapping_sub(Self::stride(reg, size));
            self.a[reg] = addr;
            self.read(bus, addr, size)
        }
    }

    fn cmpm<B: Bus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        let (reg, rx) = (usize::from(op & 7), usize::from(op >> 9 & 7));
        let size = Size::of(op >> 6);
        let addr = self.address(bus, 3, reg, size)?;
        let s = self.read(bus, addr, size)?;
        let addr = self.address(bus, 3, rx, size)?;
        let d = self.read(bus, addr, size)?;
        self.alu(Alu::Cmp, s, d, size);
        self.fetch(bus)
    }

    fn exg<B: Bus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        let (reg, rx) = (usize::from(op & 7), usize::from(op >> 9 & 7));
        match op >> 3 & 0x1F {
            0x08 => self.d.swap(rx, reg),
            0x09 => self.a.swap(rx, reg),
            _ => std::mem::swap(&mut self.d[rx], &mut self.a[reg]),
        }
        self.fetch(bus)?;
        bus.idle(2);
        Ok(())
    }

    /// Adds two bytes of decimal digits and X. The flags the manual
    /// leaves undefined come out as the chip's do, by flamewing's account
    /// of how its adder corrects a binary sum.
    fn abcd(&mut self, s: u8, d: u8) -> u8 {
        let (s, d) = (u16::from(s), u16::from(d));
        let sum = s + d + self.x() as u16;
        let binary_carry = ((s & d) | (!sum & s) | (!sum & d)) & 0x88;
        let decimal_carry = (((sum + 0x66) ^ sum) & 0x110) >> 1;
        let carries = binary_carry | decimal_carry;
        let r = sum + (carries - (carries >> 2));
        let mut f = self.sr & !0x1B;
        if (binary_carry | (sum & !r)) & 0x80 != 0 {
            f |= C | X;
        }
        if !sum & r & 0x80 != 0 {
            f |= V;
        }
        if r & 0x80 != 0 {
            f |= N;
        }
        if r & 0xFF != 0 {
            f &= !Z;
        }
        self.sr = f;
        r as u8
    }

    /// `d - s - X` in decimal digits.
    fn sbcd(&mut self, s: u8, d: u8) -> u8 {
        let (s, d) = (u16::from(s), u16::from(d));
        let diff = d.wrapping_sub(s).wrapping_sub(self.x() as u16);
        let borrows = ((!d & s) | (diff & !d) | (diff & s)) & 0x88;
        let r = diff.wrapping_sub(borrows - (borrows >> 2));
        let mut f = self.sr & !0x1B;
        if (borrows | (!diff & r)) & 0x80 != 0 {
            f |= C | X;
        }
        if diff & !r & 0x80 != 0 {
            f |= V;
        }
        if r & 0x80 != 0 {
            f |= N;
        }
        if r & 0xFF != 0 {
            f &= !Z;
        }
        self.sr = f;
        r as u8
    }

    /// ABCD and SBCD.
    fn bcd<B: Bus>(&mut self, bus: &mut B, op: u16, add: bool) -> R<()> {
        let (reg, rx) = (usize::from(op & 7), usize::from(op >> 9 & 7));
        if op & 0x08 == 0 {
            let (s, d) = (self.d[reg] as u8, self.d[rx] as u8);
            let r = if add { self.abcd(s, d) } else { self.sbcd(s, d) };
            self.set_d(rx, r.into(), Byte);
            self.fetch(bus)?;
            bus.idle(2);
            return Ok(());
        }
        bus.idle(2);
        let s = self.read_down(bus, reg, Byte)? as u8;
        let d = self.read_down(bus, rx, Byte)? as u8;
        let r = if add { self.abcd(s, d) } else { self.sbcd(s, d) };
        self.fetch(bus)?;
        self.write8(bus, self.a[rx], r);
        Ok(())
    }

    /// MULU and MULS. They take two cycles for each 1 in the multiplier
    /// (MULU) or each change between its neighboring bits (MULS).
    fn mul<B: Bus>(&mut self, bus: &mut B, op: u16, signed: bool) -> R<()> {
        let (mode, reg, rx) = (usize::from(op >> 3 & 7), usize::from(op & 7), usize::from(op >> 9 & 7));
        if !takes(DATA, mode, reg) {
            return self.illegal(bus, op);
        }
        let s = self.operand(bus, mode, reg, Word)? as u16;
        let d = self.d[rx] as u16;
        let (r, steps) = if signed { ((i32::from(s as i16) * i32::from(d as i16)) as u32, (s ^ s << 1).count_ones()) } else { (u32::from(s) * u32::from(d), s.count_ones()) };
        self.d[rx] = r;
        self.set_nz(r, Long);
        self.fetch(bus)?;
        bus.idle(34 + 2 * steps);
        Ok(())
    }

    fn divu<B: Bus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        let (mode, reg, rx) = (usize::from(op >> 3 & 7), usize::from(op & 7), usize::from(op >> 9 & 7));
        if !takes(DATA, mode, reg) {
            return self.illegal(bus, op);
        }
        let s = self.operand(bus, mode, reg, Word)?;
        let d = self.d[rx];
        if s == 0 {
            self.sr &= !0xF;
            return self.exception(bus, 5, self.pc.wrapping_add(2), 8);
        }
        if d >> 16 >= s {
            self.sr = self.sr & !0xF | N | V;
            bus.idle(6);
            return self.fetch(bus);
        }
        // What the chip's loop of shift and subtract takes, as Jorge Cwik
        // worked it out: a step is longer when nothing carries out, and
        // not as much longer when it subtracts. BlastEm's divu() (Michael
        // Pavone, GPL-3.0-or-later) counts the same.
        let mut cycles = 72;
        let (mut rem, divisor) = (d, s << 16);
        for _ in 0..15 {
            let carried = rem & 0x8000_0000 != 0;
            rem <<= 1;
            if carried {
                rem = rem.wrapping_sub(divisor);
            } else {
                cycles += 4;
                if rem >= divisor {
                    rem = rem.wrapping_sub(divisor);
                    cycles -= 2;
                }
            }
        }
        let (q, r) = (d / s, d % s);
        self.d[rx] = r << 16 | q;
        self.set_nz(q, Word);
        bus.idle(cycles);
        self.fetch(bus)
    }

    fn divs<B: Bus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        let (mode, reg, rx) = (usize::from(op >> 3 & 7), usize::from(op & 7), usize::from(op >> 9 & 7));
        if !takes(DATA, mode, reg) {
            return self.illegal(bus, op);
        }
        let s = self.operand(bus, mode, reg, Word)? as i16;
        let d = self.d[rx] as i32;
        if s == 0 {
            self.sr &= !0xF;
            return self.exception(bus, 5, self.pc.wrapping_add(2), 8);
        }
        // The chip divides the absolute values and puts the signs back. It
        // gives up at once only if the quotient would not fit in 16 bits
        // even without a sign.
        let mut cycles = 12 + if d < 0 { 2 } else { 0 };
        let (ud, us) = (d.unsigned_abs(), u32::from(s.unsigned_abs()));
        if ud >> 16 >= us {
            self.sr = self.sr & !0xF | N | V;
            bus.idle(cycles);
            return self.fetch(bus);
        }
        let (uq, ur) = (ud / us, ud % us);
        // Cwik's count again, which BlastEm's divs() agrees with: the signs
        // cost a little, and each 0 in the quotient's upper 15 bits costs a
        // step more than a 1.
        cycles += 110;
        if s >= 0 {
            if d >= 0 {
                cycles -= 2;
            } else {
                cycles += 2;
            }
        }
        cycles += 2 * (!uq as u16 >> 1).count_ones();
        let q = if (d < 0) != (s < 0) { uq.wrapping_neg() } else { uq };
        let r = if d < 0 { ur.wrapping_neg() } else { ur };
        bus.idle(cycles - 4);
        if uq > 0x8000 || (uq == 0x8000 && (d < 0) == (s < 0)) {
            // Only now, with the sign back on, is it seen not to fit.
            self.sr = self.sr & !0xF | N | V;
        } else {
            self.d[rx] = (r & 0xFFFF) << 16 | q & 0xFFFF;
            self.set_nz(q, Word);
        }
        self.fetch(bus)
    }

    /// One shift or rotate and its flags. `kind` is 0 for arithmetic, 1 for
    /// logical, 2 for a rotate through X and 3 for a plain rotate.
    fn shift(&mut self, kind: u16, left: bool, v: u32, count: u32, size: Size) -> u32 {
        let (bits, m, msb) = (size.bits(), size.mask(), size.msb());
        let v = v & m;
        let mut f = self.sr & X;
        let carry = |f: &mut u16, c: bool| {
            *f = if c { C | X } else { 0 };
        };
        let r = match (kind, left) {
            (0 | 1, true) => {
                if count == 0 {
                    v
                } else {
                    carry(&mut f, count <= bits && v >> (bits - count) & 1 != 0);
                    if kind == 0 {
                        // V if the sign changed at any step.
                        let top = if count + 1 < bits { m & !(m >> (count + 1)) } else { m };
                        if v & top != 0 && (count >= bits || v & top != top) {
                            f |= V;
                        }
                    }
                    if count < bits { v << count & m } else { 0 }
                }
            }
            (1, false) => {
                if count == 0 {
                    v
                } else {
                    carry(&mut f, count <= bits && v >> (count - 1) & 1 != 0);
                    if count < bits { v >> count } else { 0 }
                }
            }
            (0, false) => {
                let sign = v & msb != 0;
                if count == 0 {
                    v
                } else if count < bits {
                    carry(&mut f, v >> (count - 1) & 1 != 0);
                    v >> count | if sign { m & !(m >> count) } else { 0 }
                } else {
                    carry(&mut f, sign);
                    if sign { m } else { 0 }
                }
            }
            (2, _) => {
                // X is one more bit on top of the value.
                let width = bits + 1;
                let k = count % width;
                let wide = u64::from(v) | u64::from(self.x()) << bits;
                let all = (1u64 << width) - 1;
                let wide = if k == 0 {
                    wide
                } else if left {
                    (wide << k | wide >> (width - k)) & all
                } else {
                    (wide >> k | wide << (width - k)) & all
                };
                carry(&mut f, wide >> bits & 1 != 0);
                wide as u32 & m
            }
            (_, true) => {
                let k = count % bits;
                let r = if k == 0 { v } else { (v << k | v >> (bits - k)) & m };
                if count != 0 && r & 1 != 0 {
                    f |= C;
                }
                r
            }
            (_, false) => {
                let k = count % bits;
                let r = if k == 0 { v } else { (v >> k | v << (bits - k)) & m };
                if count != 0 && r & msb != 0 {
                    f |= C;
                }
                r
            }
        };
        if r == 0 {
            f |= Z;
        }
        if r & msb != 0 {
            f |= N;
        }
        self.sr = self.sr & !0x1F | f;
        r
    }

    /// The shifts and rotates: a register by a count, or a word of memory
    /// by one.
    fn shifts<B: Bus>(&mut self, bus: &mut B, op: u16) -> R<()> {
        let (mode, reg, rx) = (usize::from(op >> 3 & 7), usize::from(op & 7), usize::from(op >> 9 & 7));
        let left = op & 0x0100 != 0;
        if op & 0xC0 == 0xC0 {
            if op & 0x0800 != 0 || !takes(MEM_ALT, mode, reg) {
                return self.illegal(bus, op);
            }
            let addr = self.address(bus, mode, reg, Word)?;
            let v = self.read16(bus, addr)?;
            let r = self.shift(op >> 9 & 3, left, v.into(), 1, Word);
            self.fetch(bus)?;
            return self.write16(bus, addr, r as u16);
        }
        let size = Size::of(op >> 6);
        let count = if op & 0x20 != 0 {
            self.d[rx] & 63
        } else if rx == 0 {
            8
        } else {
            rx as u32
        };
        let r = self.shift(op >> 3 & 3, left, self.d[reg], count, size);
        self.set_d(reg, r, size);
        self.fetch(bus)?;
        bus.idle(if size == Long { 4 } else { 2 } + 2 * count);
        Ok(())
    }
}

impl Cpu {
    /// Between instructions, which is the only time a system can save:
    /// the details of an address error don't outlive the step it was in.
    pub fn save_state(&self, w: &mut StateWriter) {
        for v in self.d.iter().chain(&self.a).chain([&self.other_sp, &self.pc]) {
            w.u32(*v);
        }
        w.u16(self.sr);
        w.u16(self.prefetch[0]);
        w.u16(self.prefetch[1]);
        w.bool(self.stopped);
        w.bool(self.halted);
    }

    pub fn load_state(r: &mut StateReader) -> Result<Cpu, StateError> {
        let mut cpu = Cpu::default();
        for v in cpu.d.iter_mut().chain(&mut cpu.a) {
            *v = r.u32()?;
        }
        cpu.other_sp = r.u32()?;
        cpu.pc = r.u32()?;
        cpu.sr = r.u16()? & SR_BITS;
        cpu.prefetch = [r.u16()?, r.u16()?];
        cpu.stopped = r.bool()?;
        cpu.halted = r.bool()?;
        Ok(cpu)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 64 KB of memory, a count of clock cycles, every bus cycle as (kind,
    /// function code, address), the vector an interrupting device gives,
    /// and the levels acknowledged.
    struct Ram {
        bytes: Vec<u8>,
        cycles: u32,
        log: Vec<(char, u8, u32)>,
        vector: Option<u8>,
        acknowledged: Vec<u8>,
    }

    impl Ram {
        fn new() -> Ram {
            Ram { bytes: vec![0; 0x1_0000], cycles: 0, log: Vec::new(), vector: None, acknowledged: Vec::new() }
        }

        fn put(&mut self, addr: usize, words: &[u16]) {
            for (i, w) in words.iter().enumerate() {
                self.bytes[addr + 2 * i..addr + 2 * i + 2].copy_from_slice(&w.to_be_bytes());
            }
        }

        fn word(&self, addr: u32) -> u16 {
            u16::from_be_bytes([self.bytes[addr as usize], self.bytes[addr as usize + 1]])
        }

        fn long(&self, addr: u32) -> u32 {
            u32::from(self.word(addr)) << 16 | u32::from(self.word(addr + 2))
        }

        /// A processor about to run what is at `pc`, with the supervisor's
        /// stack at 0x8000 and the user's at 0x6000.
        fn cpu(&self, pc: u32, sr: u16) -> Cpu {
            let (sp, other_sp) = if sr & S != 0 { (0x8000, 0x6000) } else { (0x6000, 0x8000) };
            let mut cpu = Cpu { sr, pc, other_sp, prefetch: [self.word(pc), self.word(pc + 2)], ..Cpu::default() };
            cpu.a[7] = sp;
            cpu
        }
    }

    impl Bus for Ram {
        fn read_word(&mut self, addr: u32, fc: u8) -> u16 {
            self.cycles += 4;
            self.log.push(('r', fc, addr));
            self.word(addr)
        }
        fn read_byte(&mut self, addr: u32, fc: u8) -> u8 {
            self.cycles += 4;
            self.log.push(('r', fc, addr));
            self.bytes[addr as usize]
        }
        fn write_word(&mut self, addr: u32, fc: u8, value: u16) {
            self.cycles += 4;
            self.log.push(('w', fc, addr));
            self.put(addr as usize, &[value]);
        }
        fn write_byte(&mut self, addr: u32, fc: u8, value: u8) {
            self.cycles += 4;
            self.log.push(('w', fc, addr));
            self.bytes[addr as usize] = value;
        }
        fn test_and_set(&mut self, addr: u32, fc: u8) -> u8 {
            self.cycles += 10;
            self.log.push(('t', fc, addr));
            let v = self.bytes[addr as usize];
            self.bytes[addr as usize] = v | 0x80;
            v
        }
        fn idle(&mut self, cycles: u32) {
            self.cycles += cycles;
        }
        fn acknowledge(&mut self, level: u8) -> Option<u8> {
            self.cycles += 4;
            self.acknowledged.push(level);
            self.vector
        }
    }

    const NOP: u16 = 0x4E71;
    const RTE: u16 = 0x4E73;

    #[test]
    fn a_long_added_to_an_address_register_takes_8_cycles() {
        // ADDQ.l #1,A0 and SUBQ.l #1,A0
        for (op, after) in [(0x5288, 0x0001_0000), (0x5388, 0x0000_FFFE)] {
            let mut ram = Ram::new();
            ram.put(0x1000, &[op, NOP, NOP]);
            let mut cpu = ram.cpu(0x1000, S | 0x1F);
            cpu.a[0] = 0xFFFF;
            cpu.step(&mut ram);
            // The whole register, and no flags.
            assert_eq!((cpu.a[0], cpu.sr, cpu.pc, ram.cycles), (after, S | 0x1F, 0x1002, 8), "{op:04X}");
        }
    }

    /// One division of D0 by D1: what is left in D0, the flags, and the
    /// cycles. Z and C are set going in and N and V clear.
    fn divide(op: u16, dividend: u32, divisor: u16) -> (u32, u16, u32) {
        let mut ram = Ram::new();
        ram.put(0x1000, &[op, NOP, NOP]);
        let mut cpu = ram.cpu(0x1000, S | Z | C);
        (cpu.d[0], cpu.d[1]) = (dividend, divisor.into());
        cpu.step(&mut ram);
        assert_eq!(cpu.pc, 0x1002);
        (cpu.d[0], cpu.sr & 0x1F, ram.cycles)
    }

    const DIVU: u16 = 0x80C1;
    const DIVS: u16 = 0x81C1;

    #[test]
    fn a_division_that_fits_leaves_remainder_and_quotient() {
        // 76 cycles with every step at its shortest, and 4 more each for
        // the 15 that neither carry nor subtract when dividing 1 by 1.
        assert_eq!(divide(DIVU, 1, 1), (1, 0, 76 + 15 * 4));
        // -7 by 2 is -3 and -1 over: 126 cycles for these signs, and 2 more
        // for each 0 in the upper 15 bits of the quotient 3.
        assert_eq!(divide(DIVS, -7i32 as u32, 2), (0xFFFF_FFFD, N, 126 + 14 * 2));
    }

    #[test]
    fn divu_that_overflows_sets_n_and_v_in_10_cycles() {
        assert_eq!(divide(DIVU, 0x0001_0000, 1), (0x0001_0000, N | V, 10));
        assert_eq!(divide(DIVU, 0xFFFF_FFFF, 0xFFFF), (0xFFFF_FFFF, N | V, 10));
    }

    #[test]
    fn divs_gives_up_early_when_the_upper_half_is_as_big_as_the_divisor() {
        // 16 cycles, and 18 when the dividend had to be made positive first.
        assert_eq!(divide(DIVS, 0x0010_0000, 0x0010), (0x0010_0000, N | V, 16));
        assert_eq!(divide(DIVS, 0xFFF0_0000, 0x0010), (0xFFF0_0000, N | V, 18));
        assert_eq!(divide(DIVS, 0x0010_0000, 0xFFF0), (0x0010_0000, N | V, 16));
    }

    #[test]
    fn divs_finds_a_sign_that_does_not_fit_only_at_the_end() {
        // 0x8000 is a quotient the unsigned division is happy with, and it
        // takes its 14 low zeros' worth of long steps: 120 + 14 * 2 cycles.
        assert_eq!(divide(DIVS, 0x0000_8000, 1), (0x0000_8000, N | V, 148));
        // Negative, the same quotient fits: -32768.
        assert_eq!(divide(DIVS, 0x0000_8000, 0xFFFF), (0x0000_8000, N, 122 + 14 * 2));
        // Both negative, it is +32768 again and does not; 124 + 14 * 2.
        assert_eq!(divide(DIVS, 0xFFFF_8000, 0xFFFF), (0xFFFF_8000, N | V, 152));
    }

    #[test]
    fn reset_takes_the_stack_and_the_start_from_the_first_two_vectors() {
        let mut ram = Ram::new();
        ram.put(0, &[0x0000, 0x8000, 0x0000, 0x0400]);
        ram.put(0x400, &[NOP, RTE]);
        // From user mode with trace on, stopped, and nothing useful anywhere.
        let mut cpu = Cpu { sr: T | 0x0300 | X, pc: 0x1234, stopped: true, ..Cpu::default() };
        cpu.a[7] = 0x5555;
        cpu.d[3] = 7;
        cpu.reset(&mut ram);
        assert_eq!((cpu.a[7], cpu.pc, cpu.prefetch), (0x8000, 0x400, [NOP, RTE]));
        assert_eq!(cpu.sr, S | MASK | X);
        assert!(!cpu.stopped && !cpu.halted);
        // The user's stack pointer and the other registers keep what they had.
        assert_eq!((cpu.usp(), cpu.d[3]), (0x5555, 7));
        // Four words of vectors and two of program, all read as supervisor program.
        assert_eq!(ram.log, [0, 2, 4, 6, 0x400, 0x402].map(|addr| ('r', 6, addr)));
        assert_eq!(ram.cycles, 24);
    }

    #[test]
    fn an_interrupt_at_or_below_the_mask_is_refused() {
        let mut ram = Ram::new();
        ram.put(0x1000, &[NOP, NOP]);
        let mut cpu = ram.cpu(0x1000, S | 0x0300);
        let before = cpu.clone();
        assert!(!cpu.interrupt(&mut ram, 3));
        assert!(!cpu.interrupt(&mut ram, 1));
        assert!(!cpu.interrupt(&mut ram, 0));
        assert_eq!(cpu, before);
        assert_eq!((ram.cycles, ram.log.len(), ram.acknowledged.len()), (0, 0, 0));
    }

    #[test]
    fn an_interrupt_above_the_mask_goes_through_its_autovector_in_44_cycles() {
        let mut ram = Ram::new();
        ram.put(0x1000, &[NOP, NOP]);
        ram.put(4 * 28, &[0x0000, 0x2000]);
        ram.put(0x2000, &[RTE, NOP]);
        // In user mode, with trace on and some flags.
        let mut cpu = ram.cpu(0x1000, T | 0x0300 | X | C);
        assert!(cpu.interrupt(&mut ram, 4));
        assert_eq!(ram.acknowledged, [4]);
        // Supervisor, trace off, the mask at the level taken, flags kept.
        assert_eq!(cpu.sr, S | 0x0400 | X | C);
        // The frame goes on the supervisor's stack: SR below the PC.
        assert_eq!((cpu.a[7], cpu.usp()), (0x7FFA, 0x6000));
        assert_eq!((ram.word(0x7FFA), ram.long(0x7FFC)), (T | 0x0300 | X | C, 0x1000));
        assert_eq!((cpu.pc, cpu.prefetch), (0x2000, [RTE, NOP]));
        assert_eq!(ram.cycles, 44);
        // PC low, SR, PC high as supervisor data; the vector; the handler.
        let bus = [('w', 5, 0x7FFE), ('w', 5, 0x7FFA), ('w', 5, 0x7FFC), ('r', 5, 0x70), ('r', 5, 0x72), ('r', 6, 0x2000), ('r', 6, 0x2002)];
        assert_eq!(ram.log, bus);
        // RTE goes back to where it was, in the mode it was in.
        cpu.step(&mut ram);
        assert_eq!((cpu.pc, cpu.sr, cpu.a[7], cpu.ssp()), (0x1000, T | 0x0300 | X | C, 0x6000, 0x8000));
    }

    #[test]
    fn level_7_gets_through_a_mask_of_7() {
        let mut ram = Ram::new();
        ram.put(0x1000, &[NOP, NOP]);
        ram.put(4 * 31, &[0x0000, 0x2000]);
        let mut cpu = ram.cpu(0x1000, S | MASK);
        assert!(!cpu.interrupt(&mut ram, 6));
        assert!(cpu.interrupt(&mut ram, 7));
        assert_eq!((cpu.pc, cpu.sr, cpu.a[7], ram.cycles), (0x2000, S | MASK, 0x7FFA, 44));
        assert_eq!((ram.word(0x7FFA), ram.long(0x7FFC)), (S | MASK, 0x1000));
    }

    #[test]
    fn a_device_can_give_the_vector_itself() {
        let mut ram = Ram::new();
        ram.put(0x1000, &[NOP, NOP]);
        ram.put(4 * 0x40, &[0x0000, 0x3000]);
        ram.put(4 * 26, &[0x0000, 0x2000]);
        ram.vector = Some(0x40);
        let mut cpu = ram.cpu(0x1000, S);
        assert!(cpu.interrupt(&mut ram, 2));
        assert_eq!((cpu.pc, cpu.sr, ram.cycles), (0x3000, S | 0x0200, 44));
        assert_eq!(ram.acknowledged, [2]);
    }

    #[test]
    fn stop_loads_the_status_register_and_waits_for_an_interrupt() {
        let mut ram = Ram::new();
        // STOP #$2300, then a NOP to come back to.
        ram.put(0x1000, &[0x4E72, 0x2300, NOP, NOP]);
        ram.put(4 * 28, &[0x0000, 0x2000]);
        ram.put(0x2000, &[RTE, NOP]);
        let mut cpu = ram.cpu(0x1000, S | MASK);
        cpu.step(&mut ram);
        assert!(cpu.stopped);
        assert_eq!((cpu.sr, ram.cycles, ram.log.len()), (S | 0x0300, 4, 0));
        // Stopped, a step is 4 idle cycles and nothing else.
        let waiting = cpu.clone();
        cpu.step(&mut ram);
        cpu.step(&mut ram);
        assert_eq!(cpu, waiting);
        assert_eq!((ram.cycles, ram.log.len()), (12, 0));
        // The new mask holds level 3 off, and the processor stays stopped.
        assert!(!cpu.interrupt(&mut ram, 3));
        assert!(cpu.stopped);
        // Level 4 wakes it, and what it stacks is the instruction after the STOP.
        assert!(cpu.interrupt(&mut ram, 4));
        assert!(!cpu.stopped);
        assert_eq!((cpu.pc, cpu.sr, cpu.a[7], ram.cycles), (0x2000, S | 0x0400, 0x7FFA, 12 + 44));
        assert_eq!((ram.word(0x7FFA), ram.long(0x7FFC)), (S | 0x0300, 0x1004));
        cpu.step(&mut ram);
        assert_eq!((cpu.pc, cpu.sr, cpu.prefetch, cpu.a[7]), (0x1004, S | 0x0300, [NOP, NOP], 0x8000));
    }

    #[test]
    fn stop_in_user_mode_is_a_privilege_violation() {
        let mut ram = Ram::new();
        ram.put(0x1000, &[0x4E72, 0x2700, NOP]);
        ram.put(4 * 8, &[0x0000, 0x2000]);
        ram.put(0x2000, &[NOP, RTE]);
        let mut cpu = ram.cpu(0x1000, Z);
        cpu.step(&mut ram);
        assert!(!cpu.stopped);
        assert_eq!((cpu.pc, cpu.sr, cpu.a[7], cpu.usp(), ram.cycles), (0x2000, S | Z, 0x7FFA, 0x6000, 34));
        // The frame points back at the STOP.
        assert_eq!((ram.word(0x7FFA), ram.long(0x7FFC)), (Z, 0x1000));
    }

    #[test]
    fn illegal_and_the_a_and_f_lines_go_through_vectors_4_10_and_11() {
        for (op, vector) in [(0x4AFC, 4), (0xA123, 10), (0xF123, 11)] {
            let mut ram = Ram::new();
            ram.put(0x1000, &[op, NOP]);
            for v in [4, 10, 11] {
                ram.put(4 * v, &[0x0000, 0x2000 + 0x100 * v as u16]);
            }
            let target = 0x2000 + 0x100 * vector;
            ram.put(target as usize, &[NOP, RTE]);
            let mut cpu = ram.cpu(0x1000, S | 0x0500 | N);
            cpu.step(&mut ram);
            assert_eq!((cpu.pc, cpu.prefetch, cpu.sr), (target, [NOP, RTE], S | 0x0500 | N), "{op:04X}");
            // The frame holds the instruction's own address.
            assert_eq!((cpu.a[7], ram.word(0x7FFA), ram.long(0x7FFC)), (0x7FFA, S | 0x0500 | N, 0x1000), "{op:04X}");
            assert_eq!(ram.cycles, 34, "{op:04X}");
            assert!(ram.log.contains(&('r', 5, 4 * vector)), "{op:04X}");
        }
    }

    /// The trace exception is taken inside the `step` that ran the traced
    /// instruction, so it comes before any interrupt, which a system can
    /// only offer between steps. That is the chip's order: it takes trace
    /// first, and a waiting interrupt next, before the trace handler's
    /// first instruction. The T that counts is the one the instruction
    /// started with.
    #[test]
    fn trace_takes_vector_9_after_the_instruction_has_run() {
        let mut ram = Ram::new();
        // MOVEQ #5,D0
        ram.put(0x1000, &[0x7005, NOP, NOP]);
        ram.put(4 * 9, &[0x0000, 0x3000]);
        ram.put(4 * 26, &[0x0000, 0x4000]);
        ram.put(0x3000, &[RTE, NOP]);
        let mut cpu = ram.cpu(0x1000, T | S | 0x0100 | Z | X);
        cpu.step(&mut ram);
        assert_eq!(cpu.d[0], 5);
        // The stacked SR has T and the flags as MOVEQ left them; the new one has no T.
        assert_eq!((ram.word(0x7FFA), ram.long(0x7FFC)), (T | S | 0x0100 | X, 0x1002));
        assert_eq!((cpu.sr, cpu.pc, cpu.prefetch, cpu.a[7]), (S | 0x0100 | X, 0x3000, [RTE, NOP], 0x7FFA));
        assert_eq!(ram.cycles, 4 + 34);
        // An interrupt offered now is taken before the trace handler starts,
        // and stacks the handler's address.
        assert!(cpu.interrupt(&mut ram, 2));
        assert_eq!((cpu.pc, ram.long(0x7FF6), cpu.a[7]), (0x4000, 0x3000, 0x7FF4));
    }

    #[test]
    fn an_instruction_that_is_refused_is_not_traced_as_well() {
        let mut ram = Ram::new();
        ram.put(0x1000, &[0x4AFC, NOP]);
        ram.put(4 * 4, &[0x0000, 0x2000]);
        ram.put(4 * 9, &[0x0000, 0x3000]);
        let mut cpu = ram.cpu(0x1000, T | S);
        cpu.step(&mut ram);
        assert_eq!((cpu.pc, cpu.sr, cpu.a[7], ram.cycles), (0x2000, S, 0x7FFA, 34));
        assert_eq!((ram.word(0x7FFA), ram.long(0x7FFC)), (T | S, 0x1000));
    }

    #[test]
    fn an_address_error_while_pushing_an_address_errors_frame_halts_until_reset() {
        let mut ram = Ram::new();
        ram.put(0, &[0x0000, 0x8000, 0x0000, 0x0400]);
        ram.put(0x400, &[NOP, NOP]);
        // MOVE.w (A0),D0 with A0 odd, and the stack pointer odd as well.
        ram.put(0x1000, &[0x3010, NOP]);
        let mut cpu = ram.cpu(0x1000, S);
        cpu.a[0] = 0x3001;
        cpu.a[7] = 0x7FFF;
        cpu.step(&mut ram);
        assert!(cpu.halted);
        // Nothing reached the bus: 4 idle cycles and then the frame's first write failed.
        assert_eq!((ram.cycles, ram.log.len(), cpu.a[7], cpu.d[0]), (4, 0, 0x7FFF, 0));
        // Halted, it takes no steps and no interrupts.
        let halted = cpu.clone();
        cpu.step(&mut ram);
        assert!(!cpu.interrupt(&mut ram, 7));
        assert_eq!(cpu, halted);
        assert_eq!((ram.cycles, ram.log.len()), (8, 0));
        cpu.reset(&mut ram);
        assert!(!cpu.halted);
        assert_eq!((cpu.a[7], cpu.pc, cpu.prefetch), (0x8000, 0x400, [NOP, NOP]));
        cpu.step(&mut ram);
        assert_eq!(cpu.pc, 0x402);
    }
}
