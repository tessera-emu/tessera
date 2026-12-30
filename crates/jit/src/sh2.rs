//! The SH-2 recompiler, for the 32X (docs/systems/sega32x/plan.md, step 6):
//! blocks of SH-2 code compiled through the IR, run on the interpreter's own
//! [`Cpu`], with the same results to the cycle.
//!
//! The interpreter is the reference, and gets whatever is hard. A block
//! does the arithmetic, the branches with their slots, and the loads and
//! stores that the cache or the memory beside the processor answer. A
//! helper does the rest of memory; everything else is a call that runs the
//! interpreter for that one instruction, or ends the block before it.
//!
//! What keeps the results identical:
//! - **The cache decides what runs**, as on the chip. Code runs only
//!   through the cache here, and a block looks whether the cache still has
//!   the line it was compiled from wherever the processor would look for
//!   the next two instructions, unless nothing can have changed since the
//!   last time. The cache keeps which of its lines was used last
//!   ([`Last`]), so that using that one again is nothing to keep track of,
//!   and gives it a mark that is gone once anything about it changes. So
//!   code written over needs no tracking either.
//! - **Every instruction takes its cycles from a countdown**, which ends
//!   where the interpreter would stop: at the end of the turn it's given or
//!   where the chip's timers next do something. A block stops after any
//!   instruction there, and says how it left the processor ([`Site`]).
//! - An interrupt or a DMA transfer can only come of what happens outside a
//!   block, or of a register written, after which a block stops.

use crate::exec::ExecMemory;
use crate::ir::{self, Alu, Block, Byte, ChainCell, Cond, Label, Op, Slot, Src};
use std::collections::HashMap;
use std::mem::offset_of;
use tessera_cpu::sh2::Cpu;
use tessera_cpu::sh7604::{Last, Sh7604, System};

/// What the recompiler needs of a system beyond what the interpreter does.
pub trait JitBus: System {
    /// The memory blocks reach themselves: an address (of the 29 bits a
    /// system sees) is in it when these bits of it are these. Its size is a
    /// power of two.
    const MEMORY: (u32, u32);
    const MEMORY_SIZE: u32;
    /// The cycles a read of it waits. A write doesn't.
    const MEMORY_READ: u32;
    /// That memory, which stays where it is while a block runs.
    fn memory(&mut self) -> *mut u8;
    /// An access comes at this cycle.
    fn begin(&mut self, now: u64);
    /// Whether an address is only memory: reading or writing it does
    /// nothing else.
    fn plain(&self, addr: u32) -> bool;
    /// The long at `addr` if it's memory, to compile from.
    fn code(&self, addr: u32) -> Option<u32>;
    /// Since [`JitBus::begin`], something happened that the machine must
    /// look at before the next instruction.
    fn stopped(&self) -> bool;
    /// The processor went back a little, in a loop without a write, at this
    /// cycle. Whether the machine wants it back.
    fn turn(&mut self, cpu: &mut Sh7604, time: u64) -> bool;
}

/// At most this many instructions in a block.
const MAX_BLOCK: u32 = 40;
/// How far back a loop goes, in bytes, to be shown to [`JitBus::turn`].
const NEAR: u32 = 256;
/// Executable memory; full, it's emptied and blocks are compiled again.
const CODE_SIZE: usize = 32 << 20;
/// How often a place is come to before it's compiled.
const VISITS: u8 = 100;
/// At least this many cycles between two compiled, so that a game that
/// comes to something new doesn't wait for all of it at once.
const APART: u64 = 32000;
const FRONT: usize = 4096;
const SEEN: usize = 1 << 16;

/// Where the processor goes after an instruction.
#[derive(Debug, Clone, Copy, PartialEq)]
enum To {
    Address(u32),
    /// What the context's `target` says.
    Target,
}

/// The processor between two instructions of a block, as far as that is
/// known when compiling.
#[derive(Debug, Clone, Copy)]
struct Site {
    pc: To,
    /// Where the one after goes, if this one is in a branch's slot.
    slot: Option<To>,
    hold: bool,
    fetched: (u32, u32),
}

/// A line of the cache as a block was compiled from it: these bytes of it,
/// and its mark when they were last compared.
#[repr(C)]
struct Cell {
    mark: u32,
    addr: u32,
    mask: u128,
    want: u128,
    block: u32,
}

/// Where a block goes on to, and the two instructions fetched by then.
#[repr(C)]
struct Link {
    cell: ChainCell,
    fetched: u32,
}

/// No [`Site`]: the interpreter has left the processor as it is.
const DONE: u32 = u32::MAX;

/// What a running block reaches through its context pointer.
#[repr(C)]
struct Ctx<B> {
    /// Cycles left, and how many there were when the time was last counted.
    left: i32,
    base: i32,
    /// SR's T.
    t: u32,
    /// Where a branch goes, and where the next block starts.
    target: u32,
    pc: u32,
    addr: u32,
    value: u32,
    temps: [u32; 4],
    /// The [`Site`] at which the block stopped.
    exit: u32,
    generation: u32,
    data: *mut u8,
    last: *mut Last,
    memory: *mut u8,
    sites: *const Site,
    blocks: *const Blocks,
    cpu: *mut Sh7604,
    bus: *mut B,
    time: *mut u64,
    /// A block whose code is no longer what it was compiled from.
    stale: Option<u32>,
}

impl<B: JitBus> Ctx<B> {
    /// Put the processor and the time as they are at a site.
    ///
    /// # Safety
    /// The context's pointers are valid and not otherwise borrowed, and
    /// `site` is one of its sites.
    unsafe fn settle(&mut self, site: u32) {
        let (sh, bus, s) = unsafe { (&mut *self.cpu, &mut *self.bus, *self.sites.add(site as usize)) };
        let spent = (self.base - self.left) as u64;
        self.base = self.left;
        let to = |to: To| match to {
            To::Address(a) => a,
            To::Target => self.target,
        };
        sh.cpu.pc = to(s.pc);
        sh.cpu.next = match s.slot {
            Some(slot) => to(slot),
            None => sh.cpu.pc.wrapping_add(2),
        };
        sh.cpu.delay = s.slot.is_some();
        sh.cpu.hold = s.hold;
        sh.cpu.sr = sh.cpu.sr & !1 | self.t;
        unsafe { *self.time += spent };
        sh.ran(bus, s.fetched, spent);
    }

    /// # Safety
    /// As [`Ctx::settle`].
    unsafe fn now(&self) -> u64 {
        unsafe { *self.time + (self.base - self.left) as u64 }
    }
}

/// Run the instruction at a site on the interpreter. Returns 1 to stop.
unsafe extern "C" fn step<B: JitBus>(ctx: *mut u8, site: usize) -> u32 {
    let c = unsafe { &mut *(ctx as *mut Ctx<B>) };
    unsafe { c.settle(site as u32) };
    let (sh, bus, time) = unsafe { (&mut *c.cpu, &mut *c.bus, &mut *c.time) };
    let next = sh.cpu.next;
    bus.begin(*time);
    sh.watch();
    let cycles = sh.step(bus);
    *time += u64::from(cycles);
    c.left -= cycles as i32;
    c.base = c.left;
    c.t = sh.cpu.sr & 1;
    let stop = c.left <= 0 || sh.cpu.pc != next || sh.cpu.delay || sh.cpu.asleep || sh.cpu.fault != 0 || sh.changed() || bus.stopped();
    if stop {
        c.exit = DONE;
    }
    stop.into()
}

/// What [`load`] and [`store`] are told: the size, and for a load whether
/// it's extended by sign.
fn access(size: u8, signed: bool) -> usize {
    size as usize | (signed as usize) << 8
}

/// Read from `addr` into `value`. Returns 1, with nothing done, for what
/// isn't only memory.
unsafe extern "C" fn load<B: JitBus>(ctx: *mut u8, how: usize) -> u32 {
    let c = unsafe { &mut *(ctx as *mut Ctx<B>) };
    let (sh, bus) = unsafe { (&mut *c.cpu, &mut *c.bus) };
    if c.addr >> 29 > 1 || !bus.plain(c.addr) {
        return 1;
    }
    bus.begin(unsafe { c.now() });
    let v = sh.load(bus, c.addr, how & 0xFF);
    c.value = match how {
        0x101 => v as i8 as u32,
        0x102 => v as i16 as u32,
        _ => v,
    };
    c.left -= bus.waits() as i32;
    0
}

/// Write `value` to `addr`; as [`load`].
unsafe extern "C" fn store<B: JitBus>(ctx: *mut u8, how: usize) -> u32 {
    let c = unsafe { &mut *(ctx as *mut Ctx<B>) };
    let (sh, bus) = unsafe { (&mut *c.cpu, &mut *c.bus) };
    if c.addr >> 29 > 1 || !bus.plain(c.addr) {
        return 1;
    }
    bus.begin(unsafe { c.now() });
    sh.store(bus, c.addr, how & 0xFF, c.value);
    c.left -= bus.waits() as i32;
    0
}

/// Fetch from a line that isn't known to be as it was. Returns 1 if the
/// cache hasn't got it, or it's another.
unsafe extern "C" fn line<B: JitBus>(ctx: *mut u8, cell: usize) -> u32 {
    let c = unsafe { &mut *(ctx as *mut Ctx<B>) };
    let (sh, cell) = unsafe { (&mut *c.cpu, &mut *(cell as *mut Cell)) };
    match sh.use_line(cell.addr) {
        Some((bytes, mark)) if bytes & cell.mask == cell.want => {
            cell.mark = mark;
            0
        }
        Some(_) => {
            c.stale = Some(cell.block);
            1
        }
        None => 1,
    }
}

/// A loop without a write goes back to its start. Returns 1 to stop there.
unsafe extern "C" fn turn<B: JitBus>(ctx: *mut u8, site: usize) -> u32 {
    let c = unsafe { &mut *(ctx as *mut Ctx<B>) };
    unsafe { c.settle(site as u32) };
    let stop = unsafe { (*c.bus).turn(&mut *c.cpu, *c.time) };
    if stop {
        c.exit = DONE;
    }
    stop.into()
}

/// The block to go on in, if there is one.
unsafe extern "C" fn link<B: JitBus>(ctx: *mut u8, to: usize) -> usize {
    let c = unsafe { &mut *(ctx as *mut Ctx<B>) };
    let to = unsafe { &mut *(to as *mut Link) };
    // The second of two instructions fetched together isn't fetched again.
    if c.pc & 1 != 0 || c.pc & 2 != 0 && c.pc & !3 == to.fetched {
        return 0;
    }
    match unsafe { (*c.blocks).get(&c.pc) } {
        Some(&Place::Block { body, .. }) => {
            to.cell = ChainCell { key: c.pc, byte: 0, generation: c.generation, to: body };
            body
        }
        _ => 0,
    }
}

const fn reg(r: usize) -> Slot {
    Slot::State((offset_of!(Sh7604, cpu) + offset_of!(Cpu, r) + 4 * r) as u32)
}
macro_rules! state {
    ($f:ident) => {
        Slot::State((offset_of!(Sh7604, cpu) + offset_of!(Cpu, $f)) as u32)
    };
}
const SR: Slot = state!(sr);
const GBR: Slot = state!(gbr);
const VBR: Slot = state!(vbr);
const MACH: Slot = state!(mach);
const MACL: Slot = state!(macl);
const PR: Slot = state!(pr);
/// 0 in every block.
const ASLEEP: Byte = Byte((offset_of!(Sh7604, cpu) + offset_of!(Cpu, asleep)) as u32);

// The context's layout doesn't depend on the bus.
type AnyCtx = Ctx<()>;
macro_rules! ctx {
    ($f:ident) => {
        Slot::Ctx(offset_of!(AnyCtx, $f) as u32)
    };
}
const LEFT: Slot = ctx!(left);
const T: Slot = ctx!(t);
const TARGET: Slot = ctx!(target);
const PC: Slot = ctx!(pc);
const ADDR: Slot = ctx!(addr);
const VALUE: Slot = ctx!(value);
const EXIT: Slot = ctx!(exit);
const GENERATION: Slot = ctx!(generation);
const fn temp(n: usize) -> Slot {
    Slot::Ctx((offset_of!(AnyCtx, temps) + 4 * n) as u32)
}
const DATA: u32 = offset_of!(AnyCtx, data) as u32;
const LAST: u32 = offset_of!(AnyCtx, last) as u32;
const MEMORY: u32 = offset_of!(AnyCtx, memory) as u32;

/// An address an instruction makes.
#[derive(Clone, Copy)]
enum At {
    Reg(usize),
    /// A register and a number, or R0.
    Plus(Slot, u32),
    PlusR0(usize),
    Known(u32),
}

/// A load or a store: what it moves, and the register it changes by the
/// size, before a store or after a load.
struct Move {
    load: bool,
    size: u8,
    at: At,
    what: Slot,
    step: Option<usize>,
    cycles: u32,
}

/// The load or store that `op` is; `pc` is what it reads as PC.
fn memory(op: u16, pc: u32) -> Option<Move> {
    let (n, m) = ((op >> 8 & 15) as usize, (op >> 4 & 15) as usize);
    let (d, byte) = (u32::from(op & 15), u32::from(op & 0xFF));
    let m1 = |load, size, at, what| Some(Move { load, size, at, what, step: None, cycles: 1 });
    let size = 1 << (op & 3);
    match op >> 12 {
        0x0 if matches!(op & 15, 4..=6) => m1(false, size, At::PlusR0(n), reg(m)),
        0x0 if matches!(op & 15, 0xC..=0xE) => m1(true, size, At::PlusR0(m), reg(n)),
        0x1 => m1(false, 4, At::Plus(reg(n), d * 4), reg(m)),
        0x2 if d < 3 => m1(false, size, At::Reg(n), reg(m)),
        0x2 if matches!(d, 4..=6) => Some(Move { load: false, size, at: At::Reg(n), what: reg(m), step: Some(n), cycles: 1 }),
        0x4 => {
            let (load, what, cycles) = match byte {
                0x02 => (false, MACH, 1),
                0x12 => (false, MACL, 1),
                0x22 => (false, PR, 1),
                0x13 => (false, GBR, 2),
                0x23 => (false, VBR, 2),
                0x06 => (true, MACH, 1),
                0x16 => (true, MACL, 1),
                0x26 => (true, PR, 1),
                0x17 => (true, GBR, 3),
                0x27 => (true, VBR, 3),
                _ => return None,
            };
            Some(Move { load, size: 4, at: At::Reg(n), what, step: Some(n), cycles })
        }
        0x5 => m1(true, 4, At::Plus(reg(m), d * 4), reg(n)),
        0x6 if d < 3 => m1(true, size, At::Reg(m), reg(n)),
        0x6 if matches!(d, 4..=6) => Some(Move { load: true, size, at: At::Reg(m), what: reg(n), step: Some(m), cycles: 1 }),
        0x8 if n < 2 => m1(false, 1 << n, At::Plus(reg(m), d << n), reg(0)),
        0x8 if n == 4 || n == 5 => m1(true, 1 << (n - 4), At::Plus(reg(m), d << (n - 4)), reg(0)),
        0x9 => m1(true, 2, At::Known(pc.wrapping_add(byte * 2)), reg(n)),
        0xD => m1(true, 4, At::Known((pc & !3).wrapping_add(byte * 4)), reg(n)),
        0xC if n < 3 => m1(false, 1 << n, At::Plus(GBR, byte << n), reg(0)),
        0xC if matches!(n, 4..=6) => m1(true, 1 << (n - 4), At::Plus(GBR, byte << (n - 4)), reg(0)),
        _ => None,
    }
}

/// Whether it writes to memory.
fn writes(op: u16) -> bool {
    memory(op, 0).is_some_and(|m| !m.load) || op & 0xF0FF == 0x4003 || op & 0xF0FF == 0x401B || matches!(op >> 8, 0xCD..=0xCF)
}

/// Whether no interrupt is taken right after it.
fn holds(op: u16) -> bool {
    let special = op >> 4 & 15 < 3;
    special && (op >> 12 == 0 && matches!(op & 15, 2 | 0xA) || op >> 12 == 4 && matches!(op & 15, 2 | 3 | 6 | 7 | 0xA | 0xE))
}

#[derive(Clone, Copy, PartialEq)]
enum Branch {
    /// BT and BF, without and with a slot: taken when T is this.
    If(bool, bool, u32),
    /// The others have one: to a place that's known, or in a register from
    /// which it's so far, and whether PR is set.
    To(u32, bool),
    ToReg(Slot, u32, bool),
}

fn branch(op: u16, at: u32) -> Option<Branch> {
    let pc = at.wrapping_add(4);
    let n = (op >> 8 & 15) as usize;
    let near = pc.wrapping_add((op as u8 as i8 as u32) << 1);
    let far = pc.wrapping_add(((i32::from(op) << 20) >> 19) as u32);
    Some(match op >> 12 {
        0x8 if matches!(n, 0x9 | 0xB | 0xD | 0xF) => Branch::If(matches!(n, 0x9 | 0xD), n & 4 != 0, near),
        0xA => Branch::To(far, false),
        0xB => Branch::To(far, true),
        0x0 if op & 0xFF == 0x03 => Branch::ToReg(reg(n), pc, true),
        0x0 if op & 0xFF == 0x23 => Branch::ToReg(reg(n), pc, false),
        0x0 if op == 0x000B => Branch::ToReg(PR, 0, false),
        0x4 if op & 0xFF == 0x0B => Branch::ToReg(reg(n), 0, true),
        0x4 if op & 0xFF == 0x2B => Branch::ToReg(reg(n), 0, false),
        _ => return None,
    })
}

/// The interpreter does it, and the block goes on.
fn left_to_the_interpreter(op: u16) -> bool {
    match op >> 12 {
        0x0 => op & 15 == 0xF,                                   // MAC.L
        0x3 => matches!(op & 15, 0xB | 0xF),                     // SUBV, ADDV
        0x4 => op & 15 == 0xF || matches!(op & 0xFF, 0x1B | 0x03), // MAC.W, TAS, STC.L SR
        0xC => op >> 8 & 15 >= 0xC,                              // a byte at GBR and R0
        _ => false,
    }
}

/// What's known where a path through a block is.
#[derive(Clone, Copy)]
struct Path {
    fetched: (u32, u32),
    hold: bool,
    /// The [`Cell`] of the line last looked at, unless something has been
    /// at the cache since.
    cell: Option<usize>,
}

enum Place {
    /// The interpreter's.
    Never,
    /// `first` is the two instructions of which the first was fetched and
    /// done already, if that's so.
    Block { entry: usize, body: usize, first: u32 },
}

/// What came of [`Jit::run`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ran {
    Some,
    /// Nothing: the next instruction is the interpreter's.
    None,
    /// Nothing, and no block starts here yet. The instructions after it are
    /// best left to the interpreter too, until a jump.
    Cold,
}

type Blocks = HashMap<u32, Place>;

pub struct Jit {
    mem: ExecMemory,
    /// By address; one more for an instruction already fetched.
    blocks: Blocks,
    /// Some of them, to be found sooner.
    front: Box<[(u32, usize); FRONT]>,
    sites: Vec<Site>,
    // Blocks point at these, so they stay where they are.
    #[allow(clippy::vec_box)]
    cells: Vec<Box<Cell>>,
    #[allow(clippy::vec_box)]
    links: Vec<Box<Link>>,
    /// How often each place was come to, or one more than `visits` once
    /// something was compiled there. Two can share one: then they're
    /// only compiled sooner.
    seen: Box<[u8; SEEN]>,
    generation: u32,
    /// When the last one was compiled.
    compiled: u64,
    visits: u8,
    apart: u64,
}

struct Compiler<'a, B> {
    jit: &'a mut Jit,
    cpu: &'a Sh7604,
    bus: &'a B,
    b: Block,
    /// What's rarely run, after the rest.
    cold: Vec<Op>,
    out: Label,
    key: u32,
    start: Label,
    /// Where each site's way out is.
    exits: Vec<(u32, Label)>,
}

fn s(slot: Slot) -> Src {
    Src::Slot(slot)
}

impl<B: JitBus> Compiler<'_, B> {
    fn alu(&mut self, op: Alu, dst: Slot, a: Slot, b: impl Into<Operand>) {
        self.b.push(Op::Alu { op, dst, a: s(a), b: b.into().0 });
    }

    fn set(&mut self, cond: Cond, dst: Slot, a: Slot, b: impl Into<Operand>) {
        self.b.push(Op::Set { cond, dst, a: s(a), b: b.into().0 });
    }

    fn mov(&mut self, dst: Slot, src: impl Into<Operand>) {
        self.b.push(Op::Mov { dst, src: src.into().0 });
    }

    /// Put what `f` makes among what's rarely run.
    fn aside<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let main = std::mem::take(&mut self.b.ops);
        let r = f(self);
        let ops = std::mem::replace(&mut self.b.ops, main);
        self.cold.extend(ops);
        r
    }

    fn site(&mut self, path: &Path, pc: To, slot: Option<To>) -> u32 {
        self.jit.sites.push(Site { pc, slot, hold: path.hold, fetched: path.fetched });
        self.jit.sites.len() as u32 - 1
    }

    /// The way out of the block at a site.
    fn exit(&mut self, site: u32) -> Label {
        if let Some(&(_, l)) = self.exits.iter().find(|e| e.0 == site) {
            return l;
        }
        let l = self.b.label();
        self.exits.push((site, l));
        self.aside(|c| {
            c.b.push(Op::Label(l));
            c.mov(EXIT, site);
            c.b.push(Op::Jump(c.out));
        });
        l
    }

    /// The instruction at `at`, after the look at the cache it takes.
    /// `site` is the one before it.
    fn fetch(&mut self, path: &mut Path, at: u32, site: u32) -> Option<u16> {
        let half = |both: u32| if at & 2 != 0 { both as u16 } else { (both >> 16) as u16 };
        let pair = at & !3;
        if at & 2 != 0 && path.fetched.0 == pair {
            return Some(half(path.fetched.1));
        }
        let both = self.word(pair)?;
        let mask = 0xFFFF_FFFFu128 << (96 - (at & 12) * 8);
        let want = u128::from(both) << (96 - (at & 12) * 8);
        let line_at = at & !15;
        match path.cell.filter(|&c| self.jit.cells[c].addr == line_at) {
            Some(c) => {
                let cell = &mut self.jit.cells[c];
                (cell.mask, cell.want) = (cell.mask | mask, cell.want | want);
            }
            None => {
                self.jit.cells.push(Box::new(Cell { mark: u32::MAX, addr: line_at, mask, want, block: self.key }));
                path.cell = Some(self.jit.cells.len() - 1);
                let cell = &raw const *self.jit.cells[self.jit.cells.len() - 1] as usize;
                let (look, back, exit) = (self.b.label(), self.b.label(), self.exit(site));
                let offset = (at >> 4 & 63) * size_of::<Last>() as u32 + offset_of!(Last, mark) as u32;
                self.b.push(Op::Same { ptr: LAST, offset, cell, to: look });
                self.b.push(Op::Label(back));
                self.aside(|c| {
                    c.b.push(Op::Label(look));
                    c.b.push(Op::Call { f: line::<B>, arg: cell, to: exit, when_zero: false });
                    c.b.push(Op::Jump(back));
                });
            }
        }
        path.fetched = (pair, both);
        Some(half(both))
    }

    fn word(&self, addr: u32) -> Option<u32> {
        self.cpu.peek(addr).or_else(|| self.bus.code(addr))
    }

    fn half(&self, addr: u32) -> Option<u16> {
        Some((self.word(addr & !3)? >> (16 - (addr & 2) * 8)) as u16)
    }

    /// Whether a block may have it, a branch apart: none that needs the
    /// machine to look at the processor before the next.
    fn ordinary(op: u16, slot: bool) -> bool {
        let pc_relative = matches!(op >> 12, 0x9 | 0xD) || op >> 8 == 0xC7;
        !(slot && pc_relative) && (left_to_the_interpreter(op) || memory(op, 0).is_some() || arithmetic_cycles(op).is_some())
    }

    /// An ordinary instruction, at `at`. `after` is the site that follows.
    fn instruction(&mut self, path: &mut Path, op: u16, at: u32, site: u32, after: impl FnOnce(&mut Self, &Path) -> u32) {
        let done = self.b.label();
        path.hold = holds(op);
        if left_to_the_interpreter(op) {
            self.b.push(Op::Call { f: step::<B>, arg: site as usize, to: self.out, when_zero: false });
            path.cell = None;
        } else if let Some(m) = memory(op, at.wrapping_add(4)) {
            self.access(&m, site, done);
            path.cell = None;
            let after = after(self, path);
            let to = self.exit(after);
            self.b.push(Op::Countdown { n: m.cycles, to });
        } else {
            self.arithmetic(op, at);
            let after = after(self, path);
            let to = self.exit(after);
            self.b.push(Op::Countdown { n: arithmetic_cycles(op).unwrap(), to });
        }
        self.b.push(Op::Label(done));
    }

    fn access(&mut self, m: &Move, site: u32, done: Label) {
        let size = u32::from(m.size);
        let before = m.step.filter(|_| !m.load);
        let at = match m.at {
            At::Reg(n) if before.is_some() => {
                self.alu(Alu::Sub, ADDR, reg(n), size);
                ADDR
            }
            At::Reg(n) => reg(n),
            At::Plus(r, 0) => r,
            At::Plus(r, d) => {
                self.alu(Alu::Add, ADDR, r, d);
                ADDR
            }
            At::PlusR0(n) => {
                self.alu(Alu::Add, ADDR, reg(n), reg(0));
                ADDR
            }
            At::Known(a) => {
                self.mov(ADDR, a);
                ADDR
            }
        };
        let (hard, other, back) = (self.b.label(), self.b.label(), self.b.label());
        if size > 1 && !matches!(m.at, At::Known(_)) {
            self.b.push(Op::BranchMasked { a: at, mask: size - 1, value: 0, eq: false, to: hard });
        }
        let (mask, value) = B::MEMORY;
        let here = temp(0);
        if m.load {
            // Straight to its register, unless that is moved on too.
            let to = if m.step.is_some() { VALUE } else { m.what };
            let signed = size < 4;
            let read = |c: &mut Self, ptr, index, mask| {
                c.b.push(Op::Load { size: m.size, signed: signed && size == 1, dst: if size == 1 { to } else { VALUE }, ptr, index, mask });
                if size > 1 {
                    c.b.push(Op::Swap { size: m.size, signed, dst: to, src: VALUE });
                }
            };
            self.b.push(Op::Lookup { ptr: LAST, addr: at, dst: here, miss: other });
            read(self, DATA, here, u32::MAX);
            self.b.push(Op::Label(back));
            if let Some(n) = m.step {
                self.alu(Alu::Add, reg(n), reg(n), size);
                self.mov(m.what, VALUE);
            }
            self.aside(|c| {
                let call = c.b.label();
                c.b.push(Op::Label(other));
                // Past the cache.
                c.b.push(Op::BranchMasked { a: at, mask: mask | 7 << 29, value: value | 1 << 29, eq: false, to: call });
                read(c, MEMORY, at, B::MEMORY_SIZE - 1);
                c.alu(Alu::Sub, LEFT, LEFT, B::MEMORY_READ);
                c.b.push(Op::Jump(back));
                c.b.push(Op::Label(call));
                if at != ADDR {
                    c.mov(ADDR, at);
                }
                c.b.push(Op::Call { f: load::<B>, arg: access(m.size, signed), to: hard, when_zero: false });
                if to != VALUE {
                    c.mov(to, VALUE);
                }
                c.b.push(Op::Jump(back));
            });
        } else {
            let straight = self.b.label();
            let v = if size > 1 { temp(1) } else { m.what };
            self.b.push(Op::BranchMasked { a: at, mask: mask | 3 << 30, value, eq: false, to: other });
            if size > 1 {
                self.b.push(Op::Swap { size: m.size, signed: false, dst: v, src: m.what });
            }
            self.b.push(Op::BranchMasked { a: at, mask: 1 << 29, value: 0, eq: false, to: straight });
            self.b.push(Op::Lookup { ptr: LAST, addr: at, dst: here, miss: other });
            self.b.push(Op::Unmark { ptr: LAST, addr: at });
            self.b.push(Op::Store { size: m.size, ptr: DATA, index: here, mask: u32::MAX, value: s(v) });
            self.b.push(Op::Label(straight));
            self.b.push(Op::Store { size: m.size, ptr: MEMORY, index: at, mask: B::MEMORY_SIZE - 1, value: s(v) });
            self.b.push(Op::Label(back));
            if let Some(n) = before {
                self.mov(reg(n), ADDR);
            }
            self.aside(|c| {
                c.b.push(Op::Label(other));
                if at != ADDR {
                    c.mov(ADDR, at);
                }
                c.mov(VALUE, m.what);
                c.b.push(Op::Call { f: store::<B>, arg: access(m.size, false), to: hard, when_zero: false });
                c.b.push(Op::Jump(back));
            });
        }
        self.aside(|c| {
            c.b.push(Op::Label(hard));
            c.b.push(Op::Call { f: step::<B>, arg: site as usize, to: c.out, when_zero: false });
            c.b.push(Op::Jump(done));
        });
    }

    /// An instruction that only computes.
    fn arithmetic(&mut self, op: u16, at: u32) {
        let (n, m) = (reg((op >> 8 & 15) as usize), reg((op >> 4 & 15) as usize));
        let byte = u32::from(op & 0xFF);
        let signed = op as u8 as i8 as u32;
        let r0 = reg(0);
        let (x, y, z, w) = (temp(0), temp(1), temp(2), temp(3));
        let special = [SR, GBR, VBR];
        let multiply = [MACH, MACL, PR];
        let which = (op >> 4 & 15) as usize;
        match op >> 12 {
            0x0 => match op & 15 {
                0x2 if which == 0 => {
                    self.alu(Alu::And, x, SR, !1u32);
                    self.alu(Alu::Or, n, x, T);
                }
                0x2 => self.mov(n, special[which]),
                0x7 => self.b.push(Op::Mul { signed: false, dst: MACL, high: None, a: s(n), b: s(m) }),
                0x8 if which == 2 => {
                    self.mov(MACH, 0);
                    self.mov(MACL, 0);
                }
                0x8 => self.mov(T, which as u32),
                0x9 if which == 1 => {
                    self.alu(Alu::And, SR, SR, !0x300u32);
                    self.mov(T, 0);
                }
                0x9 if which == 2 => self.mov(n, T),
                0xA => self.mov(n, multiply[which]),
                _ => {}
            },
            0x2 => match op & 15 {
                0x7 => {
                    self.alu(Alu::Shr, x, n, 31);
                    self.alu(Alu::Shr, y, m, 31);
                    self.alu(Alu::And, SR, SR, !0x300u32);
                    self.alu(Alu::Shl, z, x, 8);
                    self.alu(Alu::Or, SR, SR, z);
                    self.alu(Alu::Shl, z, y, 9);
                    self.alu(Alu::Or, SR, SR, z);
                    self.alu(Alu::Xor, T, x, y);
                }
                0x8 => {
                    self.alu(Alu::And, x, n, m);
                    self.set(Cond::Eq, T, x, 0);
                }
                0x9 => self.alu(Alu::And, n, n, m),
                0xA => self.alu(Alu::Xor, n, n, m),
                0xB => self.alu(Alu::Or, n, n, m),
                0xC => {
                    // A byte of nothing in what differs.
                    self.alu(Alu::Xor, x, n, m);
                    self.alu(Alu::Sub, y, x, 0x0101_0101);
                    self.alu(Alu::Xor, x, x, u32::MAX);
                    self.alu(Alu::And, x, x, y);
                    self.alu(Alu::And, x, x, 0x8080_8080);
                    self.set(Cond::Ne, T, x, 0);
                }
                0xD => {
                    self.alu(Alu::Shl, x, m, 16);
                    self.alu(Alu::Shr, y, n, 16);
                    self.alu(Alu::Or, n, x, y);
                }
                0xE => {
                    self.alu(Alu::And, x, n, 0xFFFF);
                    self.alu(Alu::And, y, m, 0xFFFF);
                    self.b.push(Op::Mul { signed: false, dst: MACL, high: None, a: s(x), b: s(y) });
                }
                _ => {
                    for (to, from) in [(x, n), (y, m)] {
                        self.alu(Alu::Shl, to, from, 16);
                        self.alu(Alu::Sar, to, to, 16);
                    }
                    self.b.push(Op::Mul { signed: true, dst: MACL, high: None, a: s(x), b: s(y) });
                }
            },
            0x3 => match op & 15 {
                0x0 => self.set(Cond::Eq, T, n, m),
                0x2 => self.set(Cond::GeU, T, n, m),
                0x3 => self.set(Cond::Ge, T, n, m),
                0x6 => self.set(Cond::LtU, T, m, n),
                0x7 => self.set(Cond::Gt, T, n, m),
                0x4 => {
                    // x: the bit shifted out; y: ones to subtract, zeros to
                    // add; z: the result; w: the carry or borrow.
                    self.alu(Alu::Shr, x, n, 31);
                    self.alu(Alu::Shl, n, n, 1);
                    self.alu(Alu::Or, n, n, T);
                    self.alu(Alu::Shr, y, SR, 9);
                    self.alu(Alu::Shr, z, SR, 8);
                    self.alu(Alu::Xor, y, y, z);
                    self.alu(Alu::And, y, y, 1);
                    self.alu(Alu::Sub, y, y, 1);
                    self.alu(Alu::Xor, z, m, y);
                    self.alu(Alu::Add, z, z, n);
                    self.alu(Alu::Sub, z, z, y);
                    // z < n when adding, n < z when subtracting: turn both
                    // round for the second.
                    self.alu(Alu::Xor, T, z, y);
                    self.alu(Alu::Xor, w, n, y);
                    self.set(Cond::LtU, w, T, w);
                    self.mov(n, z);
                    // Q is this, M and the bit shifted out, exclusively.
                    self.alu(Alu::Xor, x, x, w);
                    self.alu(Alu::Xor, T, x, 1);
                    self.alu(Alu::Shr, z, SR, 1);
                    self.alu(Alu::Shl, x, x, 8);
                    self.alu(Alu::Xor, x, x, z);
                    self.alu(Alu::And, x, x, 0x100);
                    self.alu(Alu::And, SR, SR, !0x100u32);
                    self.alu(Alu::Or, SR, SR, x);
                }
                0x5 | 0xD => self.b.push(Op::Mul { signed: op & 8 != 0, dst: MACL, high: Some(MACH), a: s(n), b: s(m) }),
                0x8 => self.alu(Alu::Sub, n, n, m),
                0xC => self.alu(Alu::Add, n, n, m),
                0xA => {
                    self.set(Cond::LtU, x, n, m);
                    self.alu(Alu::Sub, y, n, m);
                    self.set(Cond::LtU, z, y, T);
                    self.alu(Alu::Sub, n, y, T);
                    self.alu(Alu::Or, T, x, z);
                }
                _ => {
                    self.alu(Alu::Add, y, n, m);
                    self.set(Cond::LtU, x, y, n);
                    self.alu(Alu::Add, n, y, T);
                    self.set(Cond::LtU, z, n, y);
                    self.alu(Alu::Or, T, x, z);
                }
            },
            0x4 => match op & 0xFF {
                0x00 | 0x20 => {
                    self.alu(Alu::Shr, T, n, 31);
                    self.alu(Alu::Shl, n, n, 1);
                }
                0x01 | 0x21 => {
                    self.alu(Alu::And, T, n, 1);
                    self.alu(if op & 0x20 == 0 { Alu::Shr } else { Alu::Sar }, n, n, 1);
                }
                0x04 => {
                    self.alu(Alu::Shr, T, n, 31);
                    self.alu(Alu::Shl, n, n, 1);
                    self.alu(Alu::Or, n, n, T);
                }
                0x05 => {
                    self.alu(Alu::And, T, n, 1);
                    self.alu(Alu::Shr, n, n, 1);
                    self.alu(Alu::Shl, x, T, 31);
                    self.alu(Alu::Or, n, n, x);
                }
                0x24 => {
                    self.alu(Alu::Shr, x, n, 31);
                    self.alu(Alu::Shl, n, n, 1);
                    self.alu(Alu::Or, n, n, T);
                    self.mov(T, x);
                }
                0x25 => {
                    self.alu(Alu::Shl, x, T, 31);
                    self.alu(Alu::And, T, n, 1);
                    self.alu(Alu::Shr, n, n, 1);
                    self.alu(Alu::Or, n, n, x);
                }
                0x08 => self.alu(Alu::Shl, n, n, 2),
                0x18 => self.alu(Alu::Shl, n, n, 8),
                0x28 => self.alu(Alu::Shl, n, n, 16),
                0x09 => self.alu(Alu::Shr, n, n, 2),
                0x19 => self.alu(Alu::Shr, n, n, 8),
                0x29 => self.alu(Alu::Shr, n, n, 16),
                0x10 => {
                    self.alu(Alu::Sub, n, n, 1);
                    self.set(Cond::Eq, T, n, 0);
                }
                0x11 => self.set(Cond::Ge, T, n, 0),
                0x15 => self.set(Cond::Gt, T, n, 0),
                0x1E | 0x2E => self.mov(special[which], n),
                _ => self.mov(multiply[which], n),
            },
            0x6 => match op & 15 {
                0x3 => self.mov(n, m),
                0x7 => self.alu(Alu::Xor, n, m, u32::MAX),
                0x8 => {
                    self.b.push(Op::Swap { size: 2, signed: false, dst: x, src: m });
                    self.alu(Alu::And, y, m, 0xFFFF_0000);
                    self.alu(Alu::Or, n, x, y);
                }
                0x9 => {
                    self.alu(Alu::Shl, x, m, 16);
                    self.alu(Alu::Shr, y, m, 16);
                    self.alu(Alu::Or, n, x, y);
                }
                0xA => {
                    self.set(Cond::Ne, x, m, 0);
                    self.mov(y, 0);
                    self.alu(Alu::Sub, y, y, m);
                    self.set(Cond::LtU, z, y, T);
                    self.alu(Alu::Sub, n, y, T);
                    self.alu(Alu::Or, T, x, z);
                }
                0xB => {
                    self.mov(x, 0);
                    self.alu(Alu::Sub, n, x, m);
                }
                0xC => self.alu(Alu::And, n, m, 0xFF),
                0xD => self.alu(Alu::And, n, m, 0xFFFF),
                low => {
                    let bits = if low == 0xE { 24 } else { 16 };
                    self.alu(Alu::Shl, x, m, bits);
                    self.alu(Alu::Sar, n, x, bits);
                }
            },
            0x7 => self.alu(Alu::Add, n, n, signed),
            0x8 => self.set(Cond::Eq, T, r0, signed),
            0xE => self.mov(n, signed),
            _ => match op >> 8 & 15 {
                0x7 => self.mov(r0, (at.wrapping_add(4) & !3).wrapping_add(byte * 4)),
                0x8 => {
                    self.alu(Alu::And, x, r0, byte);
                    self.set(Cond::Eq, T, x, 0);
                }
                0x9 => self.alu(Alu::And, r0, r0, byte),
                0xA => self.alu(Alu::Xor, r0, r0, byte),
                _ => self.alu(Alu::Or, r0, r0, byte),
            },
        }
    }

    /// Go on at a place, from the instruction at `at`.
    fn go(&mut self, path: &Path, to: To, at: u32) {
        let site = self.site(path, to, None);
        let mut chain = true;
        if let To::Address(a) = to {
            // The second of two instructions fetched together isn't fetched
            // again.
            chain = !(a & 2 != 0 && path.fetched.0 == a & !3);
            let back = at.wrapping_sub(a) < NEAR;
            if chain && back && (a..=at).step_by(2).all(|a| self.half(a).is_some_and(|op| !writes(op))) {
                self.b.push(Op::Call { f: turn::<B>, arg: site as usize, to: self.out, when_zero: false });
            }
            if chain && a == self.key {
                self.b.push(Op::Jump(self.start));
                return;
            }
        }
        if chain {
            match to {
                To::Address(a) => self.mov(PC, a),
                To::Target => self.mov(PC, TARGET),
            }
            self.jit.links.push(Box::new(Link { cell: ChainCell::EMPTY, fetched: path.fetched.0 }));
            let cell = &raw const *self.jit.links[self.jit.links.len() - 1] as usize;
            self.b.push(Op::Chain { f: link::<B>, cell, key: PC, byte: ASLEEP, generation: GENERATION });
        }
        let exit = self.exit(site);
        self.b.push(Op::Jump(exit));
    }

    /// The instruction in the slot of the branch at `at`, and then `to`.
    fn slot(&mut self, mut path: Path, cycles: u32, at: u32, to: To) {
        path.hold = false;
        let site = self.site(&path, To::Address(at + 2), Some(to));
        let exit = self.exit(site);
        self.b.push(Op::Countdown { n: cycles, to: exit });
        let op = self.fetch(&mut path, at + 2, site).expect("looked at already");
        self.instruction(&mut path, op, at + 2, site, |c, path| c.site(path, to, None));
        self.go(&path, to, at);
    }

    /// Compile what starts at `pc`: how many instructions. A block that
    /// stops at its very first leaves nothing right in the site but where
    /// it is: the interpreter fetches that one again.
    fn compile(&mut self, mut pc: u32, mut path: Path) -> u32 {
        let mut site = self.site(&path, To::Address(pc), None);
        for count in 0..MAX_BLOCK {
            let at = pc;
            let Some(op) = self.half(at) else {
                self.go(&path, To::Address(at), at.wrapping_sub(2));
                return count;
            };
            let branch = branch(op, at);
            let slotted = !matches!(branch, None | Some(Branch::If(_, false, _)));
            let fits = match branch {
                Some(_) => !slotted || self.half(at + 2).is_some_and(|op| self::branch(op, 0).is_none() && Self::ordinary(op, true)),
                None => Self::ordinary(op, false),
            };
            // The first of a block may be one already fetched, which the
            // cache may no longer have.
            let op = if at & 2 != 0 && path.fetched.0 == at & !3 { path.fetched.1 as u16 } else { op };
            if !fits {
                let exit = self.exit(site);
                self.b.push(Op::Jump(exit));
                return count;
            }
            self.fetch(&mut path, at, site);
            pc = pc.wrapping_add(2);
            match branch {
                None => {
                    let mut next = None;
                    self.instruction(&mut path, op, at, site, |c, path| *next.insert(c.site(path, To::Address(pc), None)));
                    site = next.unwrap_or_else(|| self.site(&path, To::Address(pc), None));
                }
                Some(Branch::If(when, slot, to)) => {
                    path.hold = false;
                    let taken = self.b.label();
                    self.b.push(Op::Branch { cond: if when { Cond::Ne } else { Cond::Eq }, a: s(T), b: Src::Imm(0), to: taken });
                    site = self.site(&path, To::Address(pc), None);
                    let exit = self.exit(site);
                    self.b.push(Op::Countdown { n: 1, to: exit });
                    let to = To::Address(to);
                    self.aside(|c| {
                        c.b.push(Op::Label(taken));
                        if slot {
                            c.slot(path, 2, at, to);
                        } else {
                            let there = c.site(&path, to, None);
                            let exit = c.exit(there);
                            c.b.push(Op::Countdown { n: 3, to: exit });
                            c.go(&path, to, at);
                        }
                    });
                }
                Some(Branch::To(to, link)) => {
                    if link {
                        self.mov(PR, at.wrapping_add(4));
                    }
                    self.slot(path, 2, at, To::Address(to));
                    return count + 1;
                }
                Some(Branch::ToReg(r, from, link)) => {
                    match from {
                        0 => self.mov(TARGET, r),
                        _ => self.alu(Alu::Add, TARGET, r, from),
                    }
                    if link {
                        self.mov(PR, at.wrapping_add(4));
                    }
                    self.slot(path, 2, at, To::Target);
                    return count + 1;
                }
            }
        }
        self.go(&path, To::Address(pc), pc.wrapping_sub(2));
        MAX_BLOCK
    }
}

/// The cycles of an instruction that only computes.
fn arithmetic_cycles(op: u16) -> Option<u32> {
    let which = op >> 4 & 15;
    let known = match op >> 12 {
        0x0 => match op & 15 {
            0x2 | 0xA => which < 3,
            0x7 => return Some(2),
            0x8 => op >> 4 < 3,
            0x9 => op >> 4 < 2 || which == 2,
            _ => false,
        },
        0x2 => op & 15 >= 7,
        0x3 => match op & 15 {
            0x5 | 0xD => return Some(2),
            0x1 | 0x9 | 0xB | 0xF => false,
            _ => true,
        },
        0x4 => matches!(op & 0xFF, 0x00 | 0x20 | 0x01 | 0x21 | 0x04 | 0x05 | 0x24 | 0x25 | 0x08 | 0x18 | 0x28 | 0x09 | 0x19 | 0x29 | 0x10 | 0x11 | 0x15 | 0x1E | 0x2E | 0x0A | 0x1A | 0x2A),
        0x6 => matches!(op & 15, 3 | 7..=15),
        0x7 | 0xE => true,
        0x8 => op >> 8 & 15 == 8,
        0xC => matches!(op >> 8 & 15, 7..=11),
        _ => false,
    };
    known.then_some(1)
}

/// What [`Compiler::alu`] and the like take second.
struct Operand(Src);

impl From<Slot> for Operand {
    fn from(v: Slot) -> Self {
        Operand(Src::Slot(v))
    }
}

impl From<u32> for Operand {
    fn from(v: u32) -> Self {
        Operand(Src::Imm(v))
    }
}

impl Jit {
    /// Fails where there's no lowering for the host, or no memory to run
    /// code from.
    pub fn new() -> Result<Self, String> {
        if !crate::host::SUPPORTED {
            return Err("no recompiler for this processor yet".into());
        }
        Ok(Jit {
            mem: ExecMemory::new(CODE_SIZE).map_err(|e| e.to_string())?,
            blocks: HashMap::new(),
            front: Box::new([(u32::MAX, 0); FRONT]),
            sites: Vec::new(),
            cells: Vec::new(),
            links: Vec::new(),
            seen: Box::new([0; SEEN]),
            generation: 0,
            compiled: 0,
            visits: VISITS,
            apart: APART,
        })
    }

    /// One that compiles whatever it comes to at once, for tests.
    pub fn eager() -> Result<Self, String> {
        Ok(Jit { visits: 1, apart: 0, ..Jit::new()? })
    }

    fn clear(&mut self) {
        self.mem.clear();
        self.blocks.clear();
        self.sites.clear();
        self.cells.clear();
        self.links.clear();
        self.gone();
    }

    /// A block went, and every [`ChainCell`] with it.
    fn gone(&mut self) {
        self.front.fill((u32::MAX, 0));
        self.generation = (self.generation + 1) % u32::MAX;
    }

    /// Run blocks from where the processor is until a cycle, as the
    /// interpreter would: up to the first instruction to end at or past it.
    /// They can stop sooner.
    pub fn run<B: JitBus>(&mut self, cpu: &mut Sh7604, bus: &mut B, time: &mut u64, until: u64) -> Ran {
        if !cpu.plain() {
            return Ran::None;
        }
        let Some(entry) = self.ready(cpu, bus, *time) else { return Ran::Cold };
        let rest = cpu.rest(bus);
        if rest == 0 {
            return Ran::None;
        }
        let left = (until - *time).min(rest).min(1 << 30) as i32;
        let from = *time;
        let (data, last) = cpu.cache();
        let memory = bus.memory();
        let mut ctx = Ctx::<B> {
            left,
            base: left,
            t: cpu.cpu.sr & 1,
            target: 0,
            pc: 0,
            addr: 0,
            value: 0,
            temps: [0; 4],
            exit: DONE,
            generation: self.generation,
            data,
            last,
            memory,
            sites: self.sites.as_ptr(),
            blocks: &self.blocks,
            cpu,
            bus,
            time,
            stale: None,
        };
        // SAFETY: the block was compiled for this bus type, and what the
        // context points at isn't touched otherwise until it returns.
        unsafe {
            let entry: crate::host::Entry = std::mem::transmute(entry);
            entry(ctx.cpu as *mut u8, &mut ctx as *mut Ctx<B> as *mut u8);
            if ctx.exit != DONE {
                ctx.settle(ctx.exit);
            }
        }
        if let Some(key) = ctx.stale {
            self.blocks.remove(&key);
            self.gone();
        }
        if *time > from { Ran::Some } else { Ran::None }
    }

    /// The block to run, compiled if it's time to.
    fn ready<B: JitBus>(&mut self, cpu: &Sh7604, bus: &B, time: u64) -> Option<usize> {
        let pc = cpu.cpu.pc;
        let fetched = cpu.fetched();
        // The second of two instructions fetched together, with the first
        // done, isn't fetched again.
        let second = pc & 2 != 0 && fetched.0 == pc & !3;
        let key = pc | second as u32;
        let front = (key >> 1 ^ key << 11 ^ key >> 13) as usize % FRONT;
        if self.front[front].0 == key && !second {
            return Some(self.front[front].1);
        }
        // A saved state can take the time back.
        let soon = time.abs_diff(self.compiled) < self.apart;
        let seen = &mut self.seen[(key >> 1 ^ key >> 17) as usize % SEEN];
        if *seen < self.visits || soon && *seen == self.visits {
            *seen = self.visits.min(*seen + 1);
            return None;
        }
        match self.blocks.get(&key) {
            Some(Place::Never) => return None,
            Some(&Place::Block { entry, first, .. }) if !second || first == fetched.1 => {
                self.front[front] = (key, entry);
                return Some(entry);
            }
            _ => {}
        }
        if soon {
            return None;
        }
        self.compiled = time;
        self.seen[(key >> 1 ^ key >> 17) as usize % SEEN] = self.visits + 1;
        if self.mem.capacity() - self.mem.used() < 64 << 10 {
            self.clear();
        }
        let mut b = Block::default();
        let (out, start) = (b.label(), b.label());
        b.push(Op::Label(start));
        let mut c = Compiler { jit: self, cpu, bus, b, cold: Vec::new(), out, key, start, exits: Vec::new() };
        let count = c.compile(pc, Path { fetched: if second { fetched } else { (1, 0) }, hold: false, cell: None });
        let (mut b, cold) = (c.b, c.cold);
        b.ops.extend(cold);
        b.push(Op::Label(out));
        b.push(Op::Return);
        let place = match crate::host::lower(&b) {
            Ok((code, body)) if count > 0 => {
                let at = self.mem.push(&code).expect("there is room");
                let entry = self.mem.address(at) as usize;
                Place::Block { entry, body: entry + body, first: fetched.1 }
            }
            _ => Place::Never,
        };
        let entry = if let Place::Block { entry, .. } = place { Some(entry) } else { None };
        self.blocks.insert(key, place);
        entry
    }
}

/// What a block reads of the countdown is the context's first word.
const _: () = assert!(matches!(ir::COUNTDOWN, Slot::Ctx(0)) && offset_of!(AnyCtx, left) == 0);
