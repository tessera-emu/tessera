//! MIPS R3000A, the PlayStation's CPU: an interpreter.
//!
//! Every instruction the R3000A has, with what makes it a MIPS I:
//!
//! - **Branch delay slots.** The instruction after a jump or branch runs
//!   before the jump lands. [`Delay`] holds a jump still to land, as the
//!   single-step tests describe it.
//! - **Load delay slots.** A loaded value lands in its register one
//!   instruction late: the next instruction still reads the old value.
//!   `LWL` and `LWR` merge with a load still in flight, so unaligned loads
//!   work as pairs. An instruction that writes the register a pending load
//!   targets wins; a second load to it replaces the first.
//! - **Exceptions** through coprocessor 0: address errors, overflow,
//!   `SYSCALL`, `BREAK`, reserved instructions, coprocessor unusable and
//!   interrupts. In a delay slot, EPC holds the branch's address, and the
//!   PlayStation's extra `TAR` register the branch's target.
//! - **Cache isolation** (status bit 16): stores go to the instruction
//!   cache, not memory. The BIOS uses it to clear the cache.
//!
//! The GTE (coprocessor 2) and the memory map belong to the machine: they
//! come through [`MipsBus`].
//!
//! **Timing:** [`Cpu::cycles`] counts the clock. Each instruction costs 1
//! cycle, plus what the bus says its fetch and memory accesses cost
//! ([`MipsBus::take_cycles`]), plus waits: `MFHI`/`MFLO` wait for a
//! multiply or divide to finish, and reading the GTE (`MFC2`, `CFC2`,
//! `SWC2`) or starting another command waits for its command to finish.
//! The numbers are psx-spx's and DuckStation's; ps1-tests' measurements on
//! hardware check them (docs/systems/psx/test-roms.md).

/// What the CPU reaches: memory and I/O, by physical address after the
/// CPU's own segment mirroring is up to the bus (`0x8000_0000` and
/// `0xA000_0000` mirror the first 512 MB on the PlayStation), and the GTE.
pub trait MipsBus {
    fn load8(&mut self, addr: u32) -> u8;
    fn load16(&mut self, addr: u32) -> u16;
    fn load32(&mut self, addr: u32) -> u32;
    fn store8(&mut self, addr: u32, value: u8);
    fn store16(&mut self, addr: u32, value: u16);
    fn store32(&mut self, addr: u32, value: u32);

    /// An instruction fetch. Defaults to a load; the PlayStation's goes
    /// through the instruction cache.
    fn fetch(&mut self, addr: u32) -> u32 {
        self.load32(addr)
    }

    /// A store while the cache is isolated (status bit 16): it reaches the
    /// cache, not memory. The BIOS clears the instruction cache this way.
    /// By default it goes nowhere.
    fn cache_store(&mut self, _addr: u32, _value: u32) {}

    /// The cycles the accesses since the last call took beyond the
    /// instruction's own one, which the CPU adds to its clock.
    fn take_cycles(&mut self) -> u32 {
        0
    }

    /// The interrupt lines into cause bits 10 to 15 (the PlayStation drives
    /// only the first, from its interrupt controller).
    fn interrupts(&mut self) -> u8 {
        0
    }

    /// `LW` into register `reg`, `SW` from it and `MFC2` into it, for a
    /// bus that follows what the registers hold (the PlayStation's PGXP):
    /// as [`MipsBus::load32`], [`MipsBus::store32`] and
    /// [`MipsBus::cop2_data`].
    fn load32_to(&mut self, addr: u32, _reg: usize) -> u32 {
        self.load32(addr)
    }
    fn store32_from(&mut self, addr: u32, value: u32, _reg: usize) {
        self.store32(addr, value)
    }
    fn cop2_data_to(&mut self, cop_reg: u32, _reg: usize) -> u32 {
        self.cop2_data(cop_reg)
    }

    /// The GTE's data registers (`MFC2`, `MTC2`, `LWC2`, `SWC2`).
    fn cop2_data(&mut self, _reg: u32) -> u32 {
        0
    }
    fn set_cop2_data(&mut self, _reg: u32, _value: u32) {}
    /// `MTC2` from register `reg` and `LWC2` from `addr`, for the same bus:
    /// as [`MipsBus::set_cop2_data`].
    fn set_cop2_data_from(&mut self, cop_reg: u32, value: u32, _reg: usize) {
        self.set_cop2_data(cop_reg, value)
    }
    fn load_cop2(&mut self, cop_reg: u32, addr: u32) {
        let value = self.load32(addr);
        self.set_cop2_data(cop_reg, value);
    }
    /// `SWC2`: GTE data register `reg`, read as `value`, stored at `addr`.
    /// A plain store by default; the PlayStation's also keeps where a
    /// screen position came from, for PGXP.
    fn store_cop2(&mut self, _reg: u32, addr: u32, value: u32) {
        self.store32(addr, value);
    }
    /// Its control registers (`CFC2`, `CTC2`).
    fn cop2_control(&mut self, _reg: u32) -> u32 {
        0
    }
    fn set_cop2_control(&mut self, _reg: u32, _value: u32) {}
    /// A GTE command: the instruction's low 25 bits. Returns how many
    /// cycles it takes; the CPU waits for it only when it needs it.
    fn cop2_command(&mut self, _command: u32) -> u32 {
        0
    }
}

/// Exception codes, as cause bits 2 to 6 hold them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Exception {
    Interrupt = 0,
    /// A load or fetch from a misaligned or forbidden address.
    AddressLoad = 4,
    /// A store to one.
    AddressStore = 5,
    BusFetch = 6,
    BusData = 7,
    Syscall = 8,
    Breakpoint = 9,
    Reserved = 10,
    CopUnusable = 11,
    Overflow = 12,
}

/// A jump on its way: the next instruction is in its delay slot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Delay {
    /// The next instruction is in a branch delay slot.
    pub slot: bool,
    /// The branch was taken: after that instruction, `target` runs.
    pub take: bool,
    /// Where the branch goes, worked out whether it's taken or not.
    pub target: u32,
}

/// Coprocessor 0's registers that do something on the PlayStation. The
/// breakpoint registers (3, 5, 7, 9, 11) are kept but don't break yet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cop0 {
    pub bpc: u32,
    pub bda: u32,
    /// The PlayStation's own: a branch's target, when an exception hits its
    /// delay slot.
    pub tar: u32,
    pub dcic: u32,
    pub bad_vaddr: u32,
    pub bdam: u32,
    pub bpcm: u32,
    pub sr: u32,
    pub cause: u32,
    pub epc: u32,
}

/// Status register bits.
pub mod sr {
    /// Interrupts enabled (the current one of three on a stack).
    pub const IEC: u32 = 1 << 0;
    /// User mode.
    pub const KUC: u32 = 1 << 1;
    /// Stores go to the cache, not memory.
    pub const ISC: u32 = 1 << 16;
    /// Exceptions go to the ROM's vector.
    pub const BEV: u32 = 1 << 22;
    /// The GTE may be used.
    pub const CU2: u32 = 1 << 30;
}

/// The value cop0's register 15 reads: the R3000A's revision.
pub const PRID: u32 = 0x0000_0002;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cpu {
    /// General registers; `regs[0]` stays 0.
    pub regs: [u32; 32],
    pub hi: u32,
    pub lo: u32,
    /// The next instruction's address.
    pub pc: u32,
    pub delay: Delay,
    /// A load in flight: its register (0 for none) and value.
    pub load: (u8, u32),
    pub cop0: Cop0,
    /// Cycles run since power-on.
    pub cycles: u64,
    /// When a multiply or divide in progress finishes, on the same clock.
    pub hilo_ready: u64,
    /// When the GTE's command in progress finishes.
    pub gte_ready: u64,
}

/// How long a multiply takes: by the size of `rs` (or its complement, if
/// negative and signed), 6, 9 or 13 cycles.
fn mult_cycles(rs: u32, signed: bool) -> u64 {
    let v = if signed && (rs as i32) < 0 { !rs } else { rs };
    if v < 0x800 {
        6
    } else if v < 0x10_0000 {
        9
    } else {
        13
    }
}

/// A divide always takes 36 cycles.
const DIV_CYCLES: u64 = 36;

/// The fields of an instruction.
#[derive(Clone, Copy)]
struct Op(u32);

impl Op {
    fn op(self) -> u32 {
        self.0 >> 26
    }
    fn rs(self) -> usize {
        (self.0 >> 21 & 31) as usize
    }
    fn rt(self) -> usize {
        (self.0 >> 16 & 31) as usize
    }
    fn rd(self) -> usize {
        (self.0 >> 11 & 31) as usize
    }
    fn shamt(self) -> u32 {
        self.0 >> 6 & 31
    }
    fn funct(self) -> u32 {
        self.0 & 63
    }
    fn imm(self) -> u32 {
        self.0 & 0xFFFF
    }
    /// The immediate sign-extended.
    fn simm(self) -> u32 {
        self.0 as u16 as i16 as i32 as u32
    }
    fn target(self) -> u32 {
        self.0 & 0x03FF_FFFF
    }
}

/// Where an instruction's work stands while it runs: the load it started,
/// and the one from before it, which lands after it unless it's overruled.
struct Step {
    /// The load from the instruction before: (register, value).
    landing: (u8, u32),
    /// A load this instruction started.
    started: (u8, u32),
}

impl Cpu {
    /// The state at power-on: running the BIOS from its first instruction.
    pub fn new() -> Self {
        Self { pc: 0xBFC0_0000, cop0: Cop0 { sr: sr::BEV, ..Cop0::default() }, ..Self::default() }
    }

    /// Run one instruction (or take an interrupt before it).
    pub fn step(&mut self, bus: &mut impl MipsBus) {
        self.step_with(bus, None);
    }

    /// As [`Cpu::step`], for an instruction the caller knows the cache
    /// holds (a recompiler that has checked): `word`, which fetching it
    /// would give at no cost, so it isn't fetched again.
    pub fn step_cached(&mut self, bus: &mut impl MipsBus, word: u32) {
        self.step_with(bus, Some(word));
    }

    #[inline(always)]
    fn step_with(&mut self, bus: &mut impl MipsBus, word: Option<u32>) {
        let pc = self.pc;
        let delay = std::mem::take(&mut self.delay);
        let mut s = Step { landing: std::mem::take(&mut self.load), started: (0, 0) };

        // Interrupts: the cause bits follow the lines; one is taken if it's
        // unmasked and interrupts are on.
        self.cycles += 1;
        let lines = bus.interrupts() as u32;
        self.cop0.cause = (self.cop0.cause & !0xFC00) | (lines & 0x3F) << 10;
        if self.cop0.sr & sr::IEC != 0 && self.cop0.sr & self.cop0.cause & 0xFF00 != 0 {
            // A GTE command already in the pipeline runs before the
            // interrupt is taken; EPC still points at it, so handlers
            // (the BIOS's included) step over it.
            if pc & 3 == 0 && self.cop0.sr & sr::CU2 != 0 {
                let next = word.unwrap_or_else(|| bus.fetch(pc));
                if next >> 25 == 0x25 {
                    self.gte_command(next, bus);
                }
                self.cycles += bus.take_cycles() as u64;
            }
            return self.exception(Exception::Interrupt, 0, pc, delay, &mut s);
        }

        if pc & 3 != 0 || (self.cop0.sr & sr::KUC != 0 && pc & 0x8000_0000 != 0) {
            self.cop0.bad_vaddr = pc;
            return self.exception(Exception::AddressLoad, 0, pc, delay, &mut s);
        }
        let op = Op(word.unwrap_or_else(|| bus.fetch(pc)));
        self.cycles += bus.take_cycles() as u64;
        self.pc = if delay.slot && delay.take { delay.target } else { pc.wrapping_add(4) };
        let result = self.execute(op, bus, &mut s);
        self.cycles += bus.take_cycles() as u64;
        if let Err(e) = result {
            // Back to where it was, for the exception to say where.
            self.delay = Delay::default();
            return self.exception(e, op.0, pc, delay, &mut s);
        }
        self.finish(&mut s);
    }

    /// Wait for a multiply or divide to finish.
    fn wait_hilo(&mut self) {
        self.cycles = self.cycles.max(self.hilo_ready);
    }

    /// MULT, MULTU, DIV or DIVU (by `funct`) of `rs` and `rt`, started at
    /// `cycles` (the instruction's own first one counted): HI and LO get
    /// the result, ready after the time it takes. Never traps, and touches
    /// nothing else, so a recompiler can run it on its own.
    pub fn multiply_divide(&mut self, funct: u32, rs: u32, rt: u32) {
        match funct {
            0x18 => {
                let r = (rs as i32 as i64) * (rt as i32 as i64);
                (self.hi, self.lo) = ((r >> 32) as u32, r as u32);
                self.hilo_ready = self.cycles + mult_cycles(rs, true) - 1;
            }
            0x19 => {
                let r = rs as u64 * rt as u64;
                (self.hi, self.lo) = ((r >> 32) as u32, r as u32);
                self.hilo_ready = self.cycles + mult_cycles(rs, false) - 1;
            }
            0x1A => {
                self.hilo_ready = self.cycles + DIV_CYCLES - 1;
                let (n, d) = (rs as i32, rt as i32);
                (self.hi, self.lo) = if d == 0 {
                    (rs, if n >= 0 { 0xFFFF_FFFF } else { 1 })
                } else if n == i32::MIN && d == -1 {
                    (0, 0x8000_0000)
                } else {
                    ((n % d) as u32, (n / d) as u32)
                };
            }
            0x1B => {
                self.hilo_ready = self.cycles + DIV_CYCLES - 1;
                (self.hi, self.lo) = if rt == 0 { (rs, 0xFFFF_FFFF) } else { (rs % rt, rs / rt) };
            }
            _ => unreachable!("not a multiply or divide: {funct:#x}"),
        }
    }

    /// Wait for the GTE's command to finish.
    fn wait_gte(&mut self) {
        self.cycles = self.cycles.max(self.gte_ready);
    }

    /// Start a GTE command, once the one before has finished.
    fn gte_command(&mut self, op: u32, bus: &mut impl MipsBus) {
        self.wait_gte();
        let n = bus.cop2_command(op & 0x01FF_FFFF) as u64;
        self.gte_ready = self.cycles + n.saturating_sub(1);
    }

    /// The pending load lands (unless overruled) and the new one starts.
    fn finish(&mut self, s: &mut Step) {
        let (reg, value) = s.landing;
        if reg != 0 {
            self.regs[reg as usize] = value;
        }
        self.load = s.started;
    }

    /// Write a register from an instruction: a pending load to it is
    /// overruled.
    fn set(&mut self, s: &mut Step, reg: usize, value: u32) {
        if reg != 0 {
            self.regs[reg] = value;
            if s.landing.0 as usize == reg {
                s.landing = (0, 0);
            }
        }
    }

    /// Start a load into `reg`, landing after the next instruction. One
    /// still in flight to the same register is replaced.
    fn start_load(&mut self, s: &mut Step, reg: usize, value: u32) {
        if reg != 0 {
            if s.landing.0 as usize == reg {
                s.landing = (0, 0);
            }
            s.started = (reg as u8, value);
        }
    }

    /// Jump after the next instruction (or not, but it's in a delay slot
    /// either way).
    fn branch(&mut self, take: bool, target: u32) {
        self.delay = Delay { slot: true, take, target };
    }

    /// Take an exception for the instruction at `pc` (`op`, for the
    /// coprocessor it names).
    fn exception(&mut self, e: Exception, op: u32, pc: u32, delay: Delay, s: &mut Step) {
        // The load from before still lands.
        s.started = (0, 0);
        self.finish(s);
        let c = &mut self.cop0;
        c.cause = (c.cause & 0xFF00) | (e as u32) << 2 | (op >> 26 & 3) << 28;
        if delay.slot {
            c.epc = pc.wrapping_sub(4);
            c.cause |= 1 << 31 | (delay.take as u32) << 30;
            c.tar = delay.target;
        } else {
            c.epc = pc;
        }
        // Down the mode stack: kernel mode, interrupts off.
        c.sr = (c.sr & !0x3F) | (c.sr << 2 & 0x3F);
        self.pc = if c.sr & sr::BEV != 0 { 0xBFC0_0180 } else { 0x8000_0080 };
        self.delay = Delay::default();
    }

    /// The address of a load or store, or the exception it raises:
    /// misaligned, or the kernel's half from user mode.
    fn address(&mut self, op: Op, align: u32, store: bool) -> Result<u32, Exception> {
        let addr = self.regs[op.rs()].wrapping_add(op.simm());
        if addr & (align - 1) != 0 || (self.cop0.sr & sr::KUC != 0 && addr & 0x8000_0000 != 0) {
            self.cop0.bad_vaddr = addr;
            return Err(if store { Exception::AddressStore } else { Exception::AddressLoad });
        }
        Ok(addr)
    }

    /// Stores reach memory unless the cache is isolated.
    fn isolated(&self) -> bool {
        self.cop0.sr & sr::ISC != 0
    }

    fn execute(&mut self, op: Op, bus: &mut impl MipsBus, s: &mut Step) -> Result<(), Exception> {
        let rs = self.regs[op.rs()];
        let rt = self.regs[op.rt()];
        // Branches count from the instruction fetched next, the delay slot:
        // usually the one after, but for a branch in another's delay slot,
        // that one's target. Links skip the delay slot.
        let next = self.pc;
        let link = next.wrapping_add(4);
        match op.op() {
            0x00 => match op.funct() {
                0x00 => self.set(s, op.rd(), rt << op.shamt()),
                0x02 => self.set(s, op.rd(), rt >> op.shamt()),
                0x03 => self.set(s, op.rd(), (rt as i32 >> op.shamt()) as u32),
                0x04 => self.set(s, op.rd(), rt << (rs & 31)),
                0x06 => self.set(s, op.rd(), rt >> (rs & 31)),
                0x07 => self.set(s, op.rd(), (rt as i32 >> (rs & 31)) as u32),
                0x08 => self.branch(true, rs),
                0x09 => {
                    self.set(s, op.rd(), link);
                    self.branch(true, rs);
                }
                0x0C => return Err(Exception::Syscall),
                0x0D => return Err(Exception::Breakpoint),
                0x10 => {
                    self.wait_hilo();
                    self.set(s, op.rd(), self.hi);
                }
                0x11 => self.hi = rs,
                0x12 => {
                    self.wait_hilo();
                    self.set(s, op.rd(), self.lo);
                }
                0x13 => self.lo = rs,
                0x18..=0x1B => self.multiply_divide(op.funct(), rs, rt),
                0x20 => {
                    let r = (rs as i32).checked_add(rt as i32).ok_or(Exception::Overflow)?;
                    self.set(s, op.rd(), r as u32);
                }
                0x21 => self.set(s, op.rd(), rs.wrapping_add(rt)),
                0x22 => {
                    let r = (rs as i32).checked_sub(rt as i32).ok_or(Exception::Overflow)?;
                    self.set(s, op.rd(), r as u32);
                }
                0x23 => self.set(s, op.rd(), rs.wrapping_sub(rt)),
                0x24 => self.set(s, op.rd(), rs & rt),
                0x25 => self.set(s, op.rd(), rs | rt),
                0x26 => self.set(s, op.rd(), rs ^ rt),
                0x27 => self.set(s, op.rd(), !(rs | rt)),
                0x2A => self.set(s, op.rd(), ((rs as i32) < (rt as i32)) as u32),
                0x2B => self.set(s, op.rd(), (rs < rt) as u32),
                _ => return Err(Exception::Reserved),
            },
            // BLTZ, BGEZ, BLTZAL, BGEZAL. The R3000A decodes only bit 16
            // (greater or equal) and, for linking, bits 17 to 20 being 0x10:
            // other values in the rt field act as one of the four.
            0x01 => {
                let ge = op.rt() & 1 != 0;
                let links = op.rt() & 0x1E == 0x10;
                let take = ((rs as i32) < 0) != ge;
                if links {
                    self.set(s, 31, link);
                }
                self.branch(take, next.wrapping_add(op.simm() << 2));
            }
            0x02 => self.branch(true, (next & 0xF000_0000) | op.target() << 2),
            0x03 => {
                self.set(s, 31, link);
                self.branch(true, (next & 0xF000_0000) | op.target() << 2);
            }
            0x04 => self.branch(rs == rt, next.wrapping_add(op.simm() << 2)),
            0x05 => self.branch(rs != rt, next.wrapping_add(op.simm() << 2)),
            0x06 => self.branch(rs as i32 <= 0, next.wrapping_add(op.simm() << 2)),
            0x07 => self.branch(rs as i32 > 0, next.wrapping_add(op.simm() << 2)),
            0x08 => {
                let r = (rs as i32).checked_add(op.simm() as i32).ok_or(Exception::Overflow)?;
                self.set(s, op.rt(), r as u32);
            }
            0x09 => self.set(s, op.rt(), rs.wrapping_add(op.simm())),
            0x0A => self.set(s, op.rt(), ((rs as i32) < (op.simm() as i32)) as u32),
            0x0B => self.set(s, op.rt(), (rs < op.simm()) as u32),
            0x0C => self.set(s, op.rt(), rs & op.imm()),
            0x0D => self.set(s, op.rt(), rs | op.imm()),
            0x0E => self.set(s, op.rt(), rs ^ op.imm()),
            0x0F => self.set(s, op.rt(), op.imm() << 16),
            0x10 => self.cop0_op(op, s)?,
            0x12 => self.cop2_op(op, bus, s)?,
            // COP1 and COP3: no such coprocessors.
            0x11 | 0x13 => return Err(Exception::CopUnusable),
            0x20 => {
                let a = self.address(op, 1, false)?;
                self.start_load(s, op.rt(), bus.load8(a) as i8 as u32);
            }
            0x21 => {
                let a = self.address(op, 2, false)?;
                self.start_load(s, op.rt(), bus.load16(a) as i16 as u32);
            }
            0x22 | 0x26 => {
                // LWL and LWR: the part of the word on this side of the
                // address, merged with the register (or a load in flight
                // to it). Only those bytes are read, in the largest aligned
                // pieces, as hardware does: it shows in what reading I/O
                // costs (ps1-tests' cpu/access-time).
                let a = self.address(op, 1, false)?;
                let n = a & 3;
                let word = if op.op() == 0x22 {
                    load_bytes(bus, a & !3, n + 1)
                } else {
                    load_bytes(bus, a, 4 - n) << (n * 8)
                };
                let old = if s.landing.0 as usize == op.rt() && op.rt() != 0 { s.landing.1 } else { rt };
                let shift = (a & 3) * 8;
                let value = if op.op() == 0x22 {
                    let keep = 0x00FF_FFFF >> shift;
                    (old & keep) | word << (24 - shift)
                } else {
                    let keep = !(0xFFFF_FFFF >> shift);
                    (old & keep) | word >> shift
                };
                self.start_load(s, op.rt(), value);
            }
            0x23 => {
                let a = self.address(op, 4, false)?;
                self.start_load(s, op.rt(), bus.load32_to(a, op.rt()));
            }
            0x24 => {
                let a = self.address(op, 1, false)?;
                self.start_load(s, op.rt(), bus.load8(a) as u32);
            }
            0x25 => {
                let a = self.address(op, 2, false)?;
                self.start_load(s, op.rt(), bus.load16(a) as u32);
            }
            0x28 => {
                let a = self.address(op, 1, true)?;
                if self.isolated() {
                    bus.cache_store(a, rt);
                } else {
                    bus.store8(a, rt as u8);
                }
            }
            0x29 => {
                let a = self.address(op, 2, true)?;
                if self.isolated() {
                    bus.cache_store(a, rt);
                } else {
                    bus.store16(a, rt as u16);
                }
            }
            0x2A | 0x2E => {
                // SWL and SWR: the register's bytes that fall on this side
                // of the address, stored as the bus can (bytes and
                // halfwords, all within the aligned word).
                let a = self.address(op, 1, true)?;
                if self.isolated() {
                    bus.cache_store(a, rt);
                } else {
                    let base = a & !3;
                    let n = a & 3;
                    let (from, value) = if op.op() == 0x2A {
                        // Bytes base..=a get the register's top n + 1 bytes.
                        (base, rt >> ((3 - n) * 8))
                    } else {
                        // Bytes a..base + 4 get its low 4 - n bytes.
                        (a, rt)
                    };
                    let len = if op.op() == 0x2A { n + 1 } else { 4 - n };
                    store_bytes(bus, from, value, len);
                }
            }
            0x2B => {
                let a = self.address(op, 4, true)?;
                if self.isolated() {
                    bus.cache_store(a, rt);
                } else {
                    bus.store32_from(a, rt, op.rt());
                }
            }
            0x32 => {
                // LWC2: a GTE data register, loaded with the usual delay.
                self.cop2_usable()?;
                let a = self.address(op, 4, false)?;
                bus.load_cop2(op.rt() as u32, a);
            }
            0x3A => {
                self.cop2_usable()?;
                let a = self.address(op, 4, true)?;
                self.wait_gte();
                let value = bus.cop2_data(op.rt() as u32);
                if self.isolated() {
                    bus.cache_store(a, value);
                } else {
                    bus.store_cop2(op.rt() as u32, a, value);
                }
            }
            // LWC0/1/3 and SWC0/1/3.
            0x30 | 0x31 | 0x33 | 0x38 | 0x39 | 0x3B => return Err(Exception::CopUnusable),
            _ => return Err(Exception::Reserved),
        }
        Ok(())
    }

    fn cop2_usable(&self) -> Result<(), Exception> {
        if self.cop0.sr & sr::CU2 == 0 { Err(Exception::CopUnusable) } else { Ok(()) }
    }

    /// Coprocessor 0: moves and `RFE`. User mode may use it only with CU0.
    fn cop0_op(&mut self, op: Op, s: &mut Step) -> Result<(), Exception> {
        if self.cop0.sr & sr::KUC != 0 && self.cop0.sr & 1 << 28 == 0 {
            return Err(Exception::CopUnusable);
        }
        match op.rs() {
            // MFC0, with a load's delay.
            0x00 => {
                let value = self.cop0_read(op.rd()).ok_or(Exception::Reserved)?;
                self.start_load(s, op.rt(), value);
            }
            // MTC0.
            0x04 => self.cop0_write(op.rd(), self.regs[op.rt()]),
            // RFE: back up the mode stack.
            0x10 if op.funct() == 0x10 => {
                let sr = self.cop0.sr;
                self.cop0.sr = (sr & !0xF) | (sr >> 2 & 0xF);
            }
            _ => return Err(Exception::Reserved),
        }
        Ok(())
    }

    fn cop0_read(&self, reg: usize) -> Option<u32> {
        let c = &self.cop0;
        Some(match reg {
            3 => c.bpc,
            5 => c.bda,
            6 => c.tar,
            7 => c.dcic,
            8 => c.bad_vaddr,
            9 => c.bdam,
            11 => c.bpcm,
            12 => c.sr,
            13 => c.cause,
            14 => c.epc,
            15 => PRID,
            _ => return None,
        })
    }

    fn cop0_write(&mut self, reg: usize, value: u32) {
        let c = &mut self.cop0;
        match reg {
            3 => c.bpc = value,
            5 => c.bda = value,
            7 => c.dcic = value,
            9 => c.bdam = value,
            11 => c.bpcm = value,
            12 => c.sr = value,
            // Only the two software interrupt bits can be written.
            13 => c.cause = (c.cause & !0x300) | (value & 0x300),
            // TAR, BadVaddr, EPC and PRId are read only.
            _ => {}
        }
    }

    /// Coprocessor 2, the GTE: moves (with a load's delay into the CPU's
    /// registers) and commands.
    fn cop2_op(&mut self, op: Op, bus: &mut impl MipsBus, s: &mut Step) -> Result<(), Exception> {
        self.cop2_usable()?;
        if op.0 & 1 << 25 != 0 {
            self.gte_command(op.0, bus);
            return Ok(());
        }
        match op.rs() {
            0x00 => {
                self.wait_gte();
                let value = bus.cop2_data_to(op.rd() as u32, op.rt());
                self.start_load(s, op.rt(), value);
            }
            0x02 => {
                self.wait_gte();
                let value = bus.cop2_control(op.rd() as u32);
                self.start_load(s, op.rt(), value);
            }
            0x04 => bus.set_cop2_data_from(op.rd() as u32, self.regs[op.rt()], op.rt()),
            0x06 => bus.set_cop2_control(op.rd() as u32, self.regs[op.rt()]),
            _ => return Err(Exception::Reserved),
        }
        Ok(())
    }
}

/// Store `len` bytes of `value` (lowest first) at `addr`, as the largest
/// aligned pieces that fit.
/// Load `len` bytes from `addr` (lowest first) into the low bytes of the
/// result, as the largest aligned pieces the bus takes, all within one
/// aligned word.
fn load_bytes(bus: &mut impl MipsBus, mut addr: u32, len: u32) -> u32 {
    if len == 4 {
        return bus.load32(addr);
    }
    let (mut value, mut got) = (0u32, 0);
    while got < len {
        if len - got >= 2 && addr & 1 == 0 {
            value |= (bus.load16(addr) as u32) << (8 * got);
            (addr, got) = (addr + 2, got + 2);
        } else {
            value |= (bus.load8(addr) as u32) << (8 * got);
            (addr, got) = (addr + 1, got + 1);
        }
    }
    value
}

fn store_bytes(bus: &mut impl MipsBus, mut addr: u32, mut value: u32, mut len: u32) {
    while len > 0 {
        if len == 4 {
            bus.store32(addr, value);
            return;
        }
        if len >= 2 && addr & 1 == 0 {
            bus.store16(addr, value as u16);
            (addr, value, len) = (addr + 2, value >> 16, len - 2);
        } else {
            bus.store8(addr, value as u8);
            (addr, value, len) = (addr + 1, value >> 8, len - 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Flat memory, word by word.
    #[derive(Default)]
    struct Ram(std::collections::HashMap<u32, u8>);

    impl MipsBus for Ram {
        fn load8(&mut self, addr: u32) -> u8 {
            *self.0.get(&addr).unwrap_or(&0)
        }
        fn load16(&mut self, addr: u32) -> u16 {
            u16::from_le_bytes([self.load8(addr), self.load8(addr + 1)])
        }
        fn load32(&mut self, addr: u32) -> u32 {
            u32::from_le_bytes([self.load8(addr), self.load8(addr + 1), self.load8(addr + 2), self.load8(addr + 3)])
        }
        fn store8(&mut self, addr: u32, value: u8) {
            self.0.insert(addr, value);
        }
        fn store16(&mut self, addr: u32, value: u16) {
            for (i, b) in value.to_le_bytes().into_iter().enumerate() {
                self.store8(addr + i as u32, b);
            }
        }
        fn store32(&mut self, addr: u32, value: u32) {
            for (i, b) in value.to_le_bytes().into_iter().enumerate() {
                self.store8(addr + i as u32, b);
            }
        }
    }

    fn run(program: &[u32]) -> (Cpu, Ram) {
        let mut ram = Ram::default();
        for (i, &w) in program.iter().enumerate() {
            ram.store32(0x1000 + 4 * i as u32, w);
        }
        let mut cpu = Cpu { pc: 0x1000, ..Cpu::default() };
        for _ in program {
            cpu.step(&mut ram);
        }
        (cpu, ram)
    }

    #[test]
    fn mfhi_waits_for_a_multiply_or_divide() {
        // ori r1, r0, 5; ori r2, r0, 7; mult r1, r2; mfhi r3
        let small = [0x3401_0005, 0x3402_0007, 0x0022_0018, 0x0000_1810];
        // 2 instructions, then the multiply's 6 cycles, MFHI's included.
        assert_eq!(run(&small).0.cycles, 2 + 6);
        // lui r1, 0x10 (rs over 0xFFFFF): 13 cycles.
        let big = [0x3C01_0010, 0x3402_0007, 0x0022_0018, 0x0000_1810];
        assert_eq!(run(&big).0.cycles, 2 + 13);
        // div r1, r2, then four other instructions: the wait shrinks by them.
        let div = [0x3401_0005, 0x3402_0007, 0x0022_001A, 0, 0, 0, 0, 0x0000_1810];
        assert_eq!(run(&div).0.cycles, 2 + 36);
        // No wait without MFHI or MFLO.
        let plain = [0x3401_0005, 0x3402_0007, 0x0022_0018, 0];
        assert_eq!(run(&plain).0.cycles, 4);
    }

    #[test]
    fn unaligned_words_load_and_store_in_pairs() {
        // r1 = 0x2000; *(0x2000..) = 11 22 33 44 55 66 77 88
        // LWL r2, 4(r1); LWR r2, 1(r1): the word at 0x2001.
        let (cpu, _) = run(&[
            0x3C01_0000, // lui r1, 0
            0x3421_2000, // ori r1, r1, 0x2000
            0x3C03_4433, // lui r3, 0x4433
            0x3463_2211, // ori r3, r3, 0x2211
            0xAC23_0000, // sw r3, 0(r1)
            0x3C03_8877, // lui r3, 0x8877
            0x3463_6655, // ori r3, r3, 0x6655
            0xAC23_0004, // sw r3, 4(r1)
            0x8822_0004, // lwl r2, 4(r1)
            0x9822_0001, // lwr r2, 1(r1), merging with the load in flight
            0x0000_0000, // nop: r2 lands
        ]);
        assert_eq!(cpu.regs[2], 0x5544_3322);

        // SWL and SWR put it back at 0x2011.
        let (_, ram) = run(&[
            0x3C01_0000, // lui r1, 0
            0x3421_2010, // ori r1, r1, 0x2010
            0x3C02_5544, // lui r2, 0x5544
            0x3442_3322, // ori r2, r2, 0x3322
            0xA822_0004, // swl r2, 4(r1)
            0xB822_0001, // swr r2, 1(r1)
        ]);
        let bytes: Vec<u8> = (0x2010..0x2018).map(|a| *ram.0.get(&a).unwrap_or(&0)).collect();
        assert_eq!(bytes, [0, 0x22, 0x33, 0x44, 0x55, 0, 0, 0]);
    }

    #[test]
    fn exceptions_return_with_rfe() {
        // A syscall: to the vector, interrupts and user mode pushed down.
        let mut ram = Ram::default();
        ram.store32(0x1000, 0x0000_000C);
        let mut cpu = Cpu { pc: 0x1000, ..Cpu::default() };
        cpu.cop0.sr = 0b11;
        cpu.step(&mut ram);
        assert_eq!((cpu.pc, cpu.cop0.epc, cpu.cop0.cause & 0x7C, cpu.cop0.sr & 0x3F), (0x8000_0080, 0x1000, 8 << 2, 0b1100));
        ram.store32(0x8000_0080, 0x4200_0010); // rfe
        cpu.step(&mut ram);
        assert_eq!(cpu.cop0.sr & 0x3F, 0b11);
    }

    #[test]
    fn interrupts_wait_for_the_mask_and_enable() {
        struct Line(bool);
        impl MipsBus for Line {
            fn load8(&mut self, _: u32) -> u8 {
                0
            }
            fn load16(&mut self, _: u32) -> u16 {
                0
            }
            fn load32(&mut self, _: u32) -> u32 {
                0
            }
            fn store8(&mut self, _: u32, _: u8) {}
            fn store16(&mut self, _: u32, _: u16) {}
            fn store32(&mut self, _: u32, _: u32) {}
            fn interrupts(&mut self) -> u8 {
                self.0 as u8
            }
        }
        let mut cpu = Cpu { pc: 0x1000, ..Cpu::default() };
        cpu.step(&mut Line(true));
        assert_eq!(cpu.pc, 0x1004, "interrupts off");
        cpu.cop0.sr = sr::IEC | 1 << 10;
        cpu.step(&mut Line(false));
        assert_eq!(cpu.pc, 0x1008, "no line");
        cpu.step(&mut Line(true));
        assert_eq!((cpu.pc, cpu.cop0.epc, cpu.cop0.cause & 0x7C), (0x8000_0080, 0x1008, 0));
    }
}
