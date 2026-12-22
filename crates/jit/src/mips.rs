//! The R3000A recompiler (docs/systems/psx/plan.md, step 6): blocks of
//! MIPS code compiled through the IR, run on the interpreter's own [`Cpu`],
//! with the same results to the cycle.
//!
//! The interpreter is the reference, and the recompiler hands it whatever
//! is hard. A block compiles the ALU instructions (going to the
//! interpreter for an overflow's trap), jumps and branches itself, loads
//! and stores of RAM and the scratchpad with their waits for the write
//! queue (`lower_access`), and multiply and divide through small helpers
//! that run the interpreter's own. Everything else (other addresses,
//! waits that reach the machine's next event, DMA, unaligned loads and
//! stores, coprocessors, exceptions) is a call that runs the interpreter
//! for that one instruction, with its cycles paid as the machine pays
//! them. More is made native one kind at a time, checked the same way.
//!
//! What keeps the results identical:
//! - **The instruction cache decides what runs**, as on hardware. At each
//!   cache line a block reaches, it checks that the cache holds the words it
//!   was compiled from. When it doesn't, the interpreter runs that
//!   instruction (fetching it, at a miss's cost) and the block goes on, or
//!   stops if the word it found differs: then the block is compiled again.
//!   So code written over needs no tracking of writes.
//! - **Code in ROM, fetched uncached** (the BIOS through KSEG1), can't
//!   change, so its blocks check nothing. Each instruction fetches as the
//!   CPU does: it waits for the write queue to empty and pays the ROM's
//!   read time; while DMA has the bus, the interpreter runs it.
//! - **The machine is paid when the interpreter would pay it.** Each
//!   instruction takes its cycles from a countdown that ends where the bus
//!   next catches its devices up ([`JitBus::cycles_to_catch_up`]). There the
//!   block pays, and stops if an interrupt is now due, so interrupts land on
//!   the same instruction.
//! - Load and branch delays are worked out while compiling. A block starts
//!   only with no branch pending, and is compiled for the register a load in
//!   flight is landing in, if any.
//! - **Blocks go straight on to the next** when one ends with time left
//!   (`link`): nothing the interpreter checks before an instruction can
//!   have changed without a payment or a call into the bus, which check it
//!   themselves. Blocks at addresses the machine watches are entered only
//!   from it.
//! - **Loops that wait on hardware skip turns** (`poll`): a block that
//!   goes back to itself and only loads and computes repeats a turn exactly
//!   while it starts as the last did and its loads read the same. The bus
//!   says how long each value read surely stays ([`JitBus::steady`]); the
//!   turns up to then, short of the next event, pass as time alone.

use crate::exec::ExecMemory;
use crate::ir::{self, Alu, Byte, ChainCell, Cond, Label, Op, Slot, Src};
use std::cell::UnsafeCell;
use crate::host::Entry;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::marker::PhantomData;
use std::mem::offset_of;
use tessera_cpu::mips::{Cpu, MipsBus, sr};

/// What the recompiler needs of a bus beyond what the interpreter does.
pub trait JitBus: MipsBus {
    /// How many cycles the CPU may run before the rest of the machine is
    /// next caught up: paying that many through [`JitBus::tick`] does it.
    fn cycles_to_catch_up(&self) -> u32;

    /// Pay an instruction's cycles, as the machine does after each one.
    fn tick(&mut self, cycles: u32);

    /// The word the CPU would run at `addr` if it's fetched through the
    /// instruction cache: the cache's copy if it holds one, else memory's.
    /// `None` where the cache doesn't serve fetches (uncached addresses, or
    /// the cache off) or there's no memory to run.
    fn code_word(&self, addr: u32) -> Option<u32>;

    /// Whether the instruction cache is on. It changes only in a call into
    /// the bus.
    fn cache_on(&self) -> bool;

    /// The instruction cache's lines, laid out as [`CACHE_LINE`] says, for
    /// blocks to check they hold the words compiled: 256 of them, the one
    /// for `addr` at `addr >> 4 & 0xFF`. It stays where it is while the bus
    /// does.
    fn icache(&mut self) -> *mut u8;

    /// The word at `addr` if the CPU fetches it uncached from memory that
    /// never changes, whatever the cache does (the PlayStation's BIOS ROM
    /// through KSEG1); `None` elsewhere. Such a fetch waits for the write
    /// queue and for DMA, as a load does.
    fn rom_word(&self, addr: u32) -> Option<u32>;

    /// What a fetch from ROM costs beyond the instruction's own cycle. It
    /// changes only in a call into the bus.
    fn rom_fetch_cycles(&self) -> u32;

    // What blocks load and store themselves, as the PlayStation's bus
    // does: RAM (mirrored under `RAM_MASK` in the first 8 MB) and the 1 KB
    // scratchpad at 1F80_0000h. Anything else is the interpreter's.

    /// What a load from RAM costs beyond the instruction's own cycle.
    const RAM_READ: u32;
    /// How long a store takes to leave the write queue for RAM; the queue
    /// holds four.
    const RAM_WRITE: u32;
    const RAM_MASK: u32;

    /// Main RAM and the scratchpad.
    fn memory(&mut self) -> (*mut u8, *mut u8);

    /// The bus follows words through the CPU (the PlayStation's PGXP), so
    /// compiled loads and stores of them say so ([`JitBus::word_loaded`],
    /// [`JitBus::word_stored`]). Read as blocks are compiled; when it
    /// changes, the cache must be cleared.
    fn follows_words(&self) -> bool {
        false
    }
    /// A block loaded the word `value` from `phys`, in RAM or the
    /// scratchpad, into register `reg`.
    fn word_loaded(&mut self, _phys: u32, _value: u32, _reg: usize) {}
    /// A block is about to store the word `value` at `phys`, in RAM or the
    /// scratchpad, from register `reg`.
    fn word_stored(&mut self, _phys: u32, _value: u32, _reg: usize) {}

    /// Cycles until the stores in the write queue have all reached RAM. A
    /// load from anywhere but the scratchpad waits for them first, and a
    /// store to RAM for room in the queue. Such a wait, if it ends before
    /// the machine is next caught up, changes nothing but the time.
    fn write_queue(&mut self) -> &mut u32;

    /// No DMA transfer is under way that a load would wait for.
    fn dma_idle(&self) -> bool;

    /// Give back cycles taken with [`MipsBus::take_cycles`], for the next
    /// instruction to take.
    fn give_back_cycles(&mut self, cycles: u32);

    /// For skipping loops that wait on hardware: what a load of `size`
    /// bytes at `addr` (aligned) would read at the time the bus has been
    /// paid to, zero-extended, and for how many cycles after that it surely
    /// still would, while no DMA transfer is under way and only loads run
    /// (a value that changes only at the machine's events counts as
    /// `u32::MAX`). `None` if the bus can't tell, or if the load would
    /// change anything but the time.
    fn steady(&self, addr: u32, size: u32) -> Option<(u32, u32)>;
}

/// Where a line of the instruction cache keeps its parts, as byte offsets:
/// a `u32` tag (the physical address over 4 KB), a byte of valid bits (one a
/// word), and the four words. A bus's lines are `#[repr(C)]` in this order.
pub struct CacheLine {
    pub size: u32,
    pub tag: u32,
    pub valid: u32,
    pub data: u32,
}

/// The lines as a `#[repr(C)]` struct of `u32`, `u8` and `[u32; 4]` lays
/// them out.
pub const CACHE_LINE: CacheLine = CacheLine { size: 24, tag: 0, valid: 4, data: 8 };

/// At most this many instructions in a block.
const MAX_BLOCK: usize = 64;

/// Executable memory for compiled blocks; full, it's emptied and blocks are
/// compiled again.
const CODE_SIZE: usize = 32 << 20;

/// An instruction the interpreter may run for a block: where it is, where
/// the block expects to go on after it (`STOPS` to stop after it either
/// way), the word the block was compiled from, the block's key, whether
/// the cache holds the word wherever the block runs it (it does in RAM: the
/// block checks a line before running into it, and only stopping changes
/// the cache), and whether the block is a loop that waits ([`waits`]),
/// whose loads are kept for [`poll`].
#[derive(Debug, Clone, Copy)]
struct Site {
    pc: u32,
    next: u32,
    word: u32,
    block: u64,
    cached: bool,
    poll: bool,
}

/// A load the interpreter ran for a waiting loop's turn: where, its size,
/// and what it read (`None` into r0).
#[derive(Debug, Clone, Copy, Default)]
struct Read {
    addr: u32,
    size: u32,
    value: Option<u32>,
}

/// What a waiting loop's block keeps from its last turn, for [`poll`]: when
/// it ended, how long it took (0 if unknown), [`Jit`]'s count of what had
/// run by then (0 for none: the turn before isn't known), and the
/// registers it left.
#[derive(Debug, Clone, Copy)]
struct Poll {
    start: u32,
    at: u64,
    turn: u64,
    runs: u64,
    regs: [u32; 32],
    load: (u8, u32),
}

const STOPS: u32 = u32::MAX;


/// What a running block reaches through its context pointer. The countdown
/// comes first, where the lowering expects it.
#[repr(C)]
struct Ctx<B> {
    /// Cycles left before the block must pay the machine.
    left: i32,
    /// `left` at the last payment: what's run since is `base - left`.
    base: i32,
    /// When the write queue is empty, as a value of `left`: it has
    /// `left - queue_at` cycles of stores still to write (none if that's 0
    /// or less). The bus's own count is set from it at each payment.
    queue_at: i32,
    /// 1 when no DMA transfer is under way that loads would wait for. Only
    /// the bus starts one, so it's set again after every call into it.
    dma_idle: u32,
    /// [`JitBus::rom_fetch_cycles`], set again after every call too.
    rom_fetch: u32,
    /// The block's own values.
    temps: [u32; 6],
    /// 1 while the instruction cache is on; set again after every call into
    /// the bus.
    cache_on: u32,
    /// [`Jit`]'s count of blocks gone, which ends every [`ChainCell`]
    /// filled in before.
    generation: u32,
    /// Blocks entered, the first included.
    entered: u32,
    ram: *mut u8,
    scratchpad: *mut u8,
    icache: *mut u8,
    /// Cycles the machine charged the CPU as it was paid, taken into the
    /// countdown for the next instruction, and `left` just after.
    waits: u32,
    waits_at: i32,
    /// A block found a word it wasn't compiled from: this one's key.
    stale: Option<u64>,
    /// Stop once the clock reaches this.
    limit: u64,
    cpu: *mut Cpu,
    bus: *mut B,
    /// The blocks to go on to.
    blocks: *const Blocks,
    /// [`Jit`]'s count of blocks entered and instructions interpreted
    /// before this run; with `entered`, what has run.
    runs: u64,
    /// The loads a waiting loop's turn has had the interpreter run (more
    /// than fit: one too many).
    reads: [Read; 4],
    reads_n: u32,
    /// Turns of waiting loops skipped.
    skipped: u64,
}

impl<B: JitBus> Ctx<B> {
    /// The clock as an instruction a block runs sees it as it executes:
    /// what's paid, what's run since, and its own first cycle.
    ///
    /// # Safety
    /// `cpu` is valid.
    unsafe fn now(&self) -> u64 {
        unsafe { (*self.cpu).cycles }.wrapping_add_signed((self.base - self.left) as i64 + 1)
    }

    /// Pay the cycles run since the last payment.
    ///
    /// # Safety
    /// `cpu` and `bus` are valid and not otherwise borrowed.
    unsafe fn settle(&mut self) {
        let unpaid = (self.base - self.left) as u32;
        let (cpu, bus) = unsafe { (&mut *self.cpu, &mut *self.bus) };
        cpu.cycles += unpaid as u64;
        // The write queue as it was before the unpaid cycles, which the
        // payment takes off it: the machine may hold it back meanwhile.
        let queue = self.left - self.queue_at;
        *bus.write_queue() = if queue > 0 { queue as u32 + unpaid } else { 0 };
        bus.tick(unpaid);
        self.base = self.left;
        self.queue_at = self.left - (*bus.write_queue()).min(i32::MAX as u32 / 2) as i32;
    }

    /// Take up the bus's timing where a block goes on after a call into it.
    ///
    /// # Safety
    /// As [`Ctx::settle`].
    unsafe fn resume(&mut self, left: i32) {
        let bus = unsafe { &mut *self.bus };
        self.left = left;
        self.base = left;
        self.waits = 0;
        self.queue_at = left - (*bus.write_queue()).min(i32::MAX as u32 / 2) as i32;
        self.dma_idle = bus.dma_idle() as u32;
        self.rom_fetch = bus.rom_fetch_cycles();
        self.cache_on = bus.cache_on() as u32;
    }

    /// Set the countdown afresh and say whether the block must stop: the
    /// time is up, an interrupt is due, or the CPU is somewhere blocks
    /// don't run. If not, the next instruction starts as the interpreter
    /// starts one: the cause bits follow the interrupt lines. (Stopped, the
    /// interpreter does that itself.)
    ///
    /// # Safety
    /// As [`Ctx::settle`].
    unsafe fn must_stop(&mut self, stopping: bool) -> bool {
        let (cpu, bus) = unsafe { (&mut *self.cpu, &mut *self.bus) };
        let left = self.limit.saturating_sub(cpu.cycles).min(bus.cycles_to_catch_up() as u64).min(i32::MAX as u64 / 2);
        let cause = with_lines(cpu, bus);
        unsafe { self.resume(left as i32) };
        let stop = stopping || left == 0 || interrupt_due(cpu, cause) || cpu.cop0.sr & (sr::ISC | sr::KUC) != 0;
        if !stop {
            cpu.cop0.cause = cause;
            unsafe { self.take_waits() };
        }
        stop
    }

    /// Cycles the machine charged the CPU as it was paid (waiting for a
    /// DMA transfer that has the bus): the interpreter adds them to the
    /// next instruction's, so the block does.
    ///
    /// # Safety
    /// As [`Ctx::settle`].
    unsafe fn take_waits(&mut self) {
        self.waits = unsafe { (*self.bus).take_cycles() }.min(i32::MAX as u32 / 4);
        self.left -= self.waits as i32;
        self.waits_at = self.left;
    }

    /// Pay before the interpreter runs an instruction. Cycles taken for it
    /// as waits go back to the machine, for the interpreter to count with
    /// the instruction's own, as it does; once an instruction has run
    /// since (the countdown has moved), they were its.
    ///
    /// # Safety
    /// As [`Ctx::settle`].
    unsafe fn settle_for_interpreter(&mut self) {
        let waits = if self.left == self.waits_at { std::mem::take(&mut self.waits) } else { 0 };
        self.left += waits as i32;
        unsafe {
            self.settle();
            if waits > 0 {
                (*self.bus).give_back_cycles(waits);
            }
        }
    }
}

/// The cause register as the next instruction will find it: its bits for
/// the interrupt lines follow them.
fn with_lines(cpu: &Cpu, bus: &mut impl MipsBus) -> u32 {
    let lines = bus.interrupts() as u32;
    (cpu.cop0.cause & !0xFC00) | (lines & 0x3F) << 10
}

fn interrupt_due(cpu: &Cpu, cause: u32) -> bool {
    cpu.cop0.sr & sr::IEC != 0 && cpu.cop0.sr & cause & 0xFF00 != 0
}

/// Run one instruction on the interpreter and pay for it: `word`, if the
/// cache is known to hold it, or what it fetches.
fn interpret(cpu: &mut Cpu, bus: &mut impl JitBus, word: Option<u32>) {
    let before = cpu.cycles;
    match word {
        Some(w) => cpu.step_cached(bus, w),
        None => cpu.step(bus),
    }
    bus.tick((cpu.cycles - before) as u32);
}

/// The countdown ran out: pay, and stop if an interrupt is due or the time
/// is up. Returns 1 to stop. `last` says the block ends here anyway, so no
/// next instruction starts.
unsafe extern "C" fn pay<B: JitBus>(ctx: *mut u8, last: usize) -> u32 {
    let ctx = unsafe { &mut *(ctx as *mut Ctx<B>) };
    unsafe {
        ctx.settle();
        if last != 0 {
            return 1;
        }
        ctx.must_stop(false) as u32
    }
}

/// Run the instruction at a site on the interpreter. Returns 1 to stop:
/// for what [`Ctx::must_stop`] stops for, because the CPU didn't go on to
/// the next instruction (an exception, a jump), or because it turned the
/// instruction cache on or off, which the block's checks, a line at a
/// time, wouldn't see until its next line.
unsafe extern "C" fn step<B: JitBus>(ctx: *mut u8, site: usize) -> u32 {
    let cached = unsafe { (*(site as *const Site)).cached };
    unsafe { run_site::<B>(ctx, site, cached) }
}

/// [`step`], fetching the instruction unless `cached`.
///
/// # Safety
/// As [`step`]'s: `ctx` is the running block's and `site` one of its
/// sites.
unsafe fn run_site<B: JitBus>(ctx: *mut u8, site: usize, cached: bool) -> u32 {
    let ctx = unsafe { &mut *(ctx as *mut Ctx<B>) };
    let site = unsafe { &*(site as *const Site) };
    unsafe { ctx.settle_for_interpreter() };
    let (cpu, bus) = unsafe { (&mut *ctx.cpu, &mut *ctx.bus) };
    cpu.pc = site.pc;
    let w = site.word;
    // A waiting loop's load: where it reads, the base read as the
    // interpreter reads it.
    let read = (site.poll && access(w).is_some_and(|(load, ..)| load)).then(|| {
        cpu.regs[(w >> 21 & 31) as usize].wrapping_add(w as u16 as i16 as i32 as u32)
    });
    interpret(cpu, bus, cached.then_some(w));
    if let Some(addr) = read {
        let rt = (w >> 16 & 31) as u8;
        let value = (rt != 0 && cpu.load.0 == rt).then_some(cpu.load.1);
        let size = access(w).map_or(0, |(_, size, _)| size as u32);
        if let Some(r) = ctx.reads.get_mut(ctx.reads_n as usize) {
            *r = Read { addr, size, value };
        }
        ctx.reads_n = (ctx.reads_n + 1).min(ctx.reads.len() as u32 + 1);
    }
    let moved = cpu.pc != site.next || bus.cache_on() as u32 != ctx.cache_on;
    unsafe { ctx.must_stop(moved) as u32 }
}

/// Tell the bus of a word load a block has made, from the instruction `w`:
/// [`lower_access`] left where and what in the temporaries.
unsafe extern "C" fn loaded<B: JitBus>(ctx: *mut u8, w: usize) -> u32 {
    let ctx = unsafe { &mut *(ctx as *mut Ctx<B>) };
    unsafe { (*ctx.bus).word_loaded(ctx.temps[1], ctx.temps[3], w >> 16 & 31) };
    0
}

/// Tell the bus of a word store a block is about to make.
unsafe extern "C" fn storing<B: JitBus>(ctx: *mut u8, w: usize) -> u32 {
    let ctx = unsafe { &mut *(ctx as *mut Ctx<B>) };
    let reg = w >> 16 & 31;
    unsafe { (*ctx.bus).word_stored(ctx.temps[1], (*ctx.cpu).regs[reg], reg) };
    0
}

/// The cache didn't hold an instruction: run it on the interpreter, which
/// fetches it, as [`step`]. If the word it would fetch isn't the one
/// compiled, stop before it instead, and mark the block stale.
unsafe extern "C" fn miss<B: JitBus>(ctx: *mut u8, site: usize) -> u32 {
    let c = unsafe { &mut *(ctx as *mut Ctx<B>) };
    let s = unsafe { &*(site as *const Site) };
    if unsafe { (*c.bus).code_word(s.pc) } != Some(s.word) {
        unsafe {
            c.settle_for_interpreter();
            (*c.cpu).pc = s.pc;
        }
        c.stale = Some(s.block);
        return 1;
    }
    // Fetched, to fill the cache and pay for it.
    unsafe { run_site::<B>(ctx, site, false) }
}

/// MULT, MULTU, DIV or DIVU (`word`), as the interpreter runs it, from the
/// time it starts. Returns 0.
unsafe extern "C" fn multiply_divide<B: JitBus>(ctx: *mut u8, word: usize) -> u32 {
    let c = unsafe { &mut *(ctx as *mut Ctx<B>) };
    let now = unsafe { c.now() };
    let cpu = unsafe { &mut *c.cpu };
    let w = word as u32;
    let paid = std::mem::replace(&mut cpu.cycles, now);
    cpu.multiply_divide(w & 63, cpu.regs[(w >> 21 & 31) as usize], cpu.regs[(w >> 16 & 31) as usize]);
    cpu.cycles = paid;
    0
}

/// MFHI or MFLO (`word`): wait for a multiply or divide to finish, as the
/// interpreter does (only the CPU waits), then move. Returns 0.
unsafe extern "C" fn move_from_hilo<B: JitBus>(ctx: *mut u8, word: usize) -> u32 {
    let c = unsafe { &mut *(ctx as *mut Ctx<B>) };
    let now = unsafe { c.now() };
    let cpu = unsafe { &mut *c.cpu };
    if cpu.hilo_ready > now {
        c.left -= (cpu.hilo_ready - now) as i32;
    }
    let (w, rd) = (word as u32, word >> 11 & 31);
    if rd != 0 {
        cpu.regs[rd] = if w & 63 == 0x10 { cpu.hi } else { cpu.lo };
    }
    0
}

/// The end of a turn of a waiting loop ([`waits`]): skip the turns after
/// it that would only repeat it. A turn repeats the last when it started
/// as that one did (the registers this one left are the last one's) and
/// its loads read the same. Once two turns in a row have taken the same
/// time, with nothing else run between them and no DMA transfer under way
/// (the CPU's time can't change but at an event), the next turns each take
/// that long too, and read what this one did as long as the bus says each
/// load's value stays ([`JitBus::steady`]). So whole turns are skipped up
/// to before the first of those ends, or the next event: the time passes,
/// and nothing else changes, as the interpreter would leave it. The
/// devices are caught up once for the time instead of at each read, which
/// leaves them as they'd be: they run event by event. Returns 0.
unsafe extern "C" fn poll<B: JitBus>(ctx: *mut u8, cell: usize) -> u32 {
    let c = unsafe { &mut *(ctx as *mut Ctx<B>) };
    let p = unsafe { &mut *(cell as *mut Poll) };
    let reads = std::mem::take(&mut c.reads_n) as usize;
    let (cpu, bus) = unsafe { (&*c.cpu, &*c.bus) };
    if cpu.pc != p.start {
        p.runs = 0;
        return 0;
    }
    let unpaid = (c.base - c.left) as u64;
    let now = cpu.cycles + unpaid;
    let runs = c.runs + c.entered as u64;
    let repeats = p.runs != 0 && p.runs + 1 == runs && now > p.at && p.regs == cpu.regs && p.load == cpu.load;
    let turn = if repeats { now - p.at } else { 0 };
    let mut at = now;
    if turn > 0 && turn == p.turn && c.left > 1 && bus.dma_idle() && reads <= c.reads.len() {
        // Short of the next event, and of the first load to read otherwise.
        let mut window = (c.left - 1) as u64;
        for r in &c.reads[..reads] {
            let mask = u32::MAX >> (32 - 8 * r.size);
            window = match bus.steady(r.addr, r.size) {
                Some((value, stays)) if r.value.is_none_or(|v| v & mask == value) => window.min((stays as u64).saturating_sub(unpaid)),
                _ => 0,
            };
        }
        let skip = window / turn;
        if skip > 0 {
            c.left -= (skip * turn) as i32;
            at += skip * turn;
            c.skipped += skip;
        }
    }
    *p = Poll { start: p.start, at, turn, runs, regs: cpu.regs, load: cpu.load };
    0
}

/// Whether a block is a loop that waits: it goes back to its first
/// instruction, and does nothing but loads and ALU work (no stores, no
/// coprocessor, no multiply or divide), so a turn that starts as the last
/// one did and reads what it read repeats it exactly.
fn waits(code: &[(u32, u32)]) -> bool {
    let n = code.len();
    if n < 2 || !is_branch(code[n - 2].1) {
        return false;
    }
    let (at, w) = code[n - 2];
    let next = at.wrapping_add(4);
    let target = match w >> 26 {
        1 | 4..=7 => next.wrapping_add((w as u16 as i16 as i32 as u32) << 2),
        2 => (next & 0xF000_0000) | (w & 0x03FF_FFFF) << 2,
        _ => return false,
    };
    let only_reads = |w: u32| match w >> 26 {
        0 => matches!(w & 63, 0x00 | 0x02 | 0x03 | 0x04 | 0x06 | 0x07 | 0x20..=0x27 | 0x2A | 0x2B),
        0x08..=0x0F => true,
        _ => access(w).is_some_and(|(load, ..)| load),
    };
    target == code[0].0 && code.iter().enumerate().all(|(i, &(_, w))| i == n - 2 || only_reads(w))
}

/// A block ran to its end with time left: where it goes on, if that's
/// compiled, kept in the block's cell for next time. Nothing has happened
/// since the last instruction began that the interpreter would start the
/// next one differently for: only paying the machine and calls into the
/// bus change the interrupt lines, the status register or the clock's
/// limit, and each of those decides whether to stop itself. The block it
/// goes on to checks its own words against the cache first, as every block
/// does.
unsafe extern "C" fn link<B: JitBus>(ctx: *mut u8, cell: usize) -> usize {
    let ctx = unsafe { &mut *(ctx as *mut Ctx<B>) };
    let cpu = unsafe { &*ctx.cpu };
    // Misaligned or uncached code (but ROM) has no block, so stops here.
    let key = cpu.pc as u64 | (cpu.load.0 as u64) << 32;
    match unsafe { (*ctx.blocks).get(&key) } {
        Some(b) if b.linkable => {
            let cell = cell as *mut ChainCell;
            unsafe { *cell = ChainCell { key: cpu.pc, byte: cpu.load.0 as u32, generation: ctx.generation, to: b.body } };
            b.body
        }
        _ => 0,
    }
}

// Where the interpreter keeps what blocks read and write.
const fn reg(r: u32) -> Slot {
    Slot::State(offset_of!(Cpu, regs) as u32 + 4 * r)
}
const HI: Slot = Slot::State(offset_of!(Cpu, hi) as u32);
const LO: Slot = Slot::State(offset_of!(Cpu, lo) as u32);
const PC: Slot = Slot::State(offset_of!(Cpu, pc) as u32);
const LOAD_REG: Byte = Byte(offset_of!(Cpu, load.0) as u32);
const LOAD_VALUE: Slot = Slot::State(offset_of!(Cpu, load.1) as u32);
const IN_SLOT: Byte = Byte(offset_of!(Cpu, delay.slot) as u32);
const TAKE: Byte = Byte(offset_of!(Cpu, delay.take) as u32);
const TARGET: Slot = Slot::State(offset_of!(Cpu, delay.target) as u32);

// And where the block keeps its own. The context's layout up to `ram`
// doesn't depend on the bus, so any bus type gives the offsets.
type AnyCtx = Ctx<()>;
const LEFT: Slot = Slot::Ctx(offset_of!(AnyCtx, left) as u32);
const QUEUE_AT: Slot = Slot::Ctx(offset_of!(AnyCtx, queue_at) as u32);
const DMA_IDLE: Slot = Slot::Ctx(offset_of!(AnyCtx, dma_idle) as u32);
const ROM_FETCH: Slot = Slot::Ctx(offset_of!(AnyCtx, rom_fetch) as u32);
const fn temp(n: u32) -> Slot {
    Slot::Ctx(offset_of!(AnyCtx, temps) as u32 + 4 * n)
}
const CACHE_ON: Slot = Slot::Ctx(offset_of!(AnyCtx, cache_on) as u32);
const GENERATION: Slot = Slot::Ctx(offset_of!(AnyCtx, generation) as u32);
const ENTERED: Slot = Slot::Ctx(offset_of!(AnyCtx, entered) as u32);
const RAM: u32 = offset_of!(AnyCtx, ram) as u32;
const SCRATCHPAD: u32 = offset_of!(AnyCtx, scratchpad) as u32;
const ICACHE: u32 = offset_of!(AnyCtx, icache) as u32;

/// A load or store a block does itself: its size, and for loads whether
/// it's extended by sign.
fn access(w: u32) -> Option<(bool, u8, bool)> {
    Some(match w >> 26 {
        0x20 => (true, 1, true),
        0x21 => (true, 2, true),
        0x23 => (true, 4, false),
        0x24 => (true, 1, false),
        0x25 => (true, 2, false),
        0x28 => (false, 1, false),
        0x29 => (false, 2, false),
        0x2B => (false, 4, false),
        _ => return None,
    })
}

/// Lower a load or store of RAM or the scratchpad, which goes to `slow`
/// (before changing anything) for whatever the bus must do itself: a
/// misaligned or other address, or a wait. `pending` is the register a
/// load from before lands in. Timing as `Bus::read` and `Bus::write` have
/// it on the PlayStation. With `follow`, the bus is told of a word's.
fn lower_access<B: JitBus>(b: &mut ir::Block, w: u32, (load, size, signed): (bool, u8, bool), pending: Option<u32>, follow: bool, slow: Label) {
    let (rs, rt) = (w >> 21 & 31, w >> 16 & 31);
    let simm = w as u16 as i16 as i32 as u32;
    let (addr, phys, t, value) = (temp(0), temp(1), temp(2), temp(3));
    let s = Src::Slot;
    let (ram, done) = (b.label(), b.label());
    let tell = |b: &mut ir::Block, f: ir::Helper| {
        if follow && size == 4 {
            let next = b.label();
            b.push(Op::Call { f, arg: w as usize, to: next, when_zero: false });
            b.push(Op::Label(next));
        }
    };
    b.push(Op::Alu { op: Alu::Add, dst: addr, a: src(rs), b: Src::Imm(simm) });
    if size > 1 {
        b.push(Op::Alu { op: Alu::And, dst: t, a: s(addr), b: Src::Imm(size as u32 - 1) });
        b.push(Op::Branch { cond: Cond::Ne, a: s(t), b: Src::Imm(0), to: slow });
    }
    // Stores through KSEG1 wait for the write queue; KSEG2 is registers.
    let top = if load { 0xC000_0000 } else { 0xA000_0000 };
    b.push(Op::Branch { cond: Cond::GeU, a: s(addr), b: Src::Imm(top), to: slow });
    b.push(Op::Alu { op: Alu::And, dst: phys, a: s(addr), b: Src::Imm(0x1FFF_FFFF) });
    b.push(Op::Branch { cond: Cond::LtU, a: s(phys), b: Src::Imm(0x0080_0000), to: ram });
    b.push(Op::Alu { op: Alu::Sub, dst: t, a: s(phys), b: Src::Imm(0x1F80_0000) });
    b.push(Op::Branch { cond: Cond::GeU, a: s(t), b: Src::Imm(0x400), to: slow });
    // The scratchpad: no waiting, no cost.
    if load {
        b.push(Op::Load { size, signed, dst: value, ptr: SCRATCHPAD, index: phys, mask: 0x3FF });
    } else {
        tell(b, storing::<B>);
        b.push(Op::Store { size, ptr: SCRATCHPAD, index: phys, mask: 0x3FF, value: src(rt) });
    }
    b.push(Op::Jump(done));
    // RAM. `t` is what's left of the write queue as the instruction starts.
    // Waiting for it costs only time, unless the wait reaches where the
    // machine is next caught up (the end of the countdown): then the bus
    // runs the devices in the middle of the instruction, so the
    // interpreter does it.
    b.push(Op::Label(ram));
    if load {
        // It waits for the queue to empty (its first cycle passes first)
        // and for DMA; then the queue is empty.
        let ready = b.label();
        b.push(Op::Branch { cond: Cond::Eq, a: s(DMA_IDLE), b: Src::Imm(0), to: slow });
        b.push(Op::Alu { op: Alu::Sub, dst: t, a: s(LEFT), b: s(QUEUE_AT) });
        b.push(Op::Branch { cond: Cond::Le, a: s(t), b: Src::Imm(1), to: ready });
        b.push(Op::Alu { op: Alu::Sub, dst: t, a: s(t), b: Src::Imm(1) });
        b.push(Op::Branch { cond: Cond::Ge, a: s(t), b: s(LEFT), to: slow });
        b.push(Op::Alu { op: Alu::Sub, dst: LEFT, a: s(LEFT), b: s(t) });
        b.push(Op::Label(ready));
        b.push(Op::Load { size, signed, dst: value, ptr: RAM, index: phys, mask: B::RAM_MASK });
        b.push(Op::Mov { dst: QUEUE_AT, src: s(LEFT) });
        b.push(Op::Alu { op: Alu::Sub, dst: LEFT, a: s(LEFT), b: Src::Imm(B::RAM_READ) });
    } else {
        // Into the queue, once it has room: it holds four, so a store
        // waits for the oldest to leave when it's full.
        let (room, at_least_one, full) = (b.label(), b.label(), 1 + 3 * B::RAM_WRITE);
        b.push(Op::Alu { op: Alu::Sub, dst: t, a: s(LEFT), b: s(QUEUE_AT) });
        b.push(Op::Branch { cond: Cond::Le, a: s(t), b: Src::Imm(full), to: room });
        b.push(Op::Alu { op: Alu::Sub, dst: value, a: s(t), b: Src::Imm(full) });
        b.push(Op::Branch { cond: Cond::Ge, a: s(value), b: s(LEFT), to: slow });
        b.push(Op::Alu { op: Alu::Sub, dst: LEFT, a: s(LEFT), b: s(value) });
        b.push(Op::Mov { dst: t, src: Src::Imm(full) });
        b.push(Op::Label(room));
        b.push(Op::Branch { cond: Cond::Ge, a: s(t), b: Src::Imm(1), to: at_least_one });
        b.push(Op::Mov { dst: t, src: Src::Imm(1) });
        b.push(Op::Label(at_least_one));
        b.push(Op::Alu { op: Alu::Add, dst: t, a: s(t), b: Src::Imm(B::RAM_WRITE) });
        b.push(Op::Alu { op: Alu::Sub, dst: QUEUE_AT, a: s(LEFT), b: s(t) });
        tell(b, storing::<B>);
        b.push(Op::Store { size, ptr: RAM, index: phys, mask: B::RAM_MASK, value: src(rt) });
    }
    b.push(Op::Label(done));
    if load {
        tell(b, loaded::<B>);
    }
    // The load from before lands, unless this one replaces it; this one
    // starts.
    if let Some(p) = pending
        && !(load && p == rt)
    {
        b.push(Op::Mov { dst: reg(p), src: s(LOAD_VALUE) });
    }
    if load && rt != 0 {
        b.push(Op::Mov { dst: LOAD_VALUE, src: s(value) });
        b.push(Op::StoreByte { dst: LOAD_REG, value: rt as u8 });
    } else if pending.is_some() {
        b.push(Op::Mov { dst: LOAD_VALUE, src: Src::Imm(0) });
        b.push(Op::StoreByte { dst: LOAD_REG, value: 0 });
    }
}

/// An instruction's fetch from ROM, as `Bus::read` makes it on the
/// PlayStation: once the write queue has emptied (its first cycle passes
/// first), the ROM's read time. DMA under way goes to `slow`, before
/// anything changes. For an instruction that may go to the interpreter
/// after all (a load or store, or one that traps), what it changes is kept
/// in temporaries 4 and 5.
fn fetch_from_rom(b: &mut ir::Block, keep: bool, slow: Label) {
    let s = Src::Slot;
    let (t, empty) = (temp(2), b.label());
    b.push(Op::Branch { cond: Cond::Eq, a: s(DMA_IDLE), b: Src::Imm(0), to: slow });
    if keep {
        b.push(Op::Mov { dst: temp(4), src: s(LEFT) });
        b.push(Op::Mov { dst: temp(5), src: s(QUEUE_AT) });
    }
    b.push(Op::Alu { op: Alu::Sub, dst: t, a: s(LEFT), b: s(QUEUE_AT) });
    b.push(Op::Branch { cond: Cond::Le, a: s(t), b: Src::Imm(1), to: empty });
    b.push(Op::Alu { op: Alu::Sub, dst: LEFT, a: s(LEFT), b: s(t) });
    b.push(Op::Alu { op: Alu::Add, dst: LEFT, a: s(LEFT), b: Src::Imm(1) });
    b.push(Op::Label(empty));
    b.push(Op::Mov { dst: QUEUE_AT, src: s(LEFT) });
    b.push(Op::Alu { op: Alu::Sub, dst: LEFT, a: s(LEFT), b: s(ROM_FETCH) });
}

/// Go to `miss` unless the instruction cache is on and holds `words` from
/// `pc` on, all in its line, so fetching them costs nothing: the line's tag
/// is `pc`'s (the R3000A's physical address, the top three bits off),
/// their valid bits are set, and its words are these.
fn check_line(b: &mut ir::Block, pc: u32, words: &[u32], miss: Label) {
    let l = CACHE_LINE;
    let (base, first) = ((pc >> 4 & 0xFF) * l.size, pc >> 2 & 3);
    let valid = ((1 << words.len()) - 1) << first;
    b.push(Op::Branch { cond: Cond::Eq, a: Src::Slot(CACHE_ON), b: Src::Imm(0), to: miss });
    let mut test = |size, offset, mask, value| b.push(Op::Test { size, ptr: ICACHE, offset, mask, cond: Cond::Ne, value, to: miss });
    test(4, base + l.tag, u32::MAX, (pc & 0x1FFF_FFFF) >> 12);
    test(1, base + l.valid, valid, valid);
    for (k, &w) in (first..).zip(words) {
        test(4, base + l.data + 4 * k, u32::MAX, w);
    }
}

fn src(r: u32) -> Src {
    if r == 0 { Src::Imm(0) } else { Src::Slot(reg(r)) }
}

fn is_branch(w: u32) -> bool {
    match w >> 26 {
        0 => matches!(w & 63, 0x08 | 0x09),
        1..=7 => true,
        _ => false,
    }
}

/// The register an instruction starts a load into, landing after the next.
fn loads(w: u32) -> Option<u32> {
    let (op, rs, rt) = (w >> 26, w >> 21 & 31, w >> 16 & 31);
    let load = match op {
        0x20..=0x26 => true,
        0x10 => rs == 0,
        0x12 => w & 1 << 25 == 0 && (rs == 0 || rs == 2),
        _ => false,
    };
    (load && rt != 0).then_some(rt)
}

/// ADD, ADDI and SUB, which trap on overflow (signed): the interpreter
/// takes those, before anything changes.
fn traps(w: u32) -> bool {
    w >> 26 == 0x08 || (w >> 26 == 0 && matches!(w & 63, 0x20 | 0x22))
}

/// `dst = a + x` (or `a - x`), going to `slow` instead if it overflows.
fn add_or_trap(b: &mut ir::Block, sub: bool, dst: u32, a: Src, x: Src, slow: Label) -> Option<Option<u32>> {
    let (r, p, q) = (temp(0), temp(1), temp(2));
    let s = Src::Slot;
    b.push(Op::Alu { op: if sub { Alu::Sub } else { Alu::Add }, dst: r, a, b: x });
    // Overflow: the operands' signs (the second's flipped for a subtract)
    // agree, and the result's doesn't.
    if sub {
        b.push(Op::Alu { op: Alu::Xor, dst: p, a, b: x });
        b.push(Op::Alu { op: Alu::Xor, dst: q, a, b: s(r) });
    } else {
        b.push(Op::Alu { op: Alu::Xor, dst: p, a, b: s(r) });
        b.push(Op::Alu { op: Alu::Xor, dst: q, a: x, b: s(r) });
    }
    b.push(Op::Alu { op: Alu::And, dst: p, a: s(p), b: s(q) });
    b.push(Op::Branch { cond: Cond::Lt, a: s(p), b: Src::Imm(0), to: slow });
    if dst == 0 {
        return Some(None);
    }
    b.push(Op::Mov { dst: reg(dst), src: s(r) });
    Some(Some(dst))
}

/// Lower an instruction the block runs itself; `None` if it's one for the
/// interpreter. `Some(reg)` names the register it writes, if any. One that
/// may trap ([`traps`]) goes to `slow` for the interpreter first.
fn lower<B: JitBus>(b: &mut ir::Block, pc: u32, w: u32, slow: Label) -> Option<Option<u32>> {
    let (op, rs, rt, rd, sa) = (w >> 26, w >> 21 & 31, w >> 16 & 31, w >> 11 & 31, w >> 6 & 31);
    let simm = w as u16 as i16 as i32 as u32;
    let zimm = w & 0xFFFF;
    let (next, link) = (pc.wrapping_add(4), pc.wrapping_add(8));
    let relative = next.wrapping_add(simm << 2);
    let alu = |b: &mut ir::Block, op, dst: u32, a, x| {
        if dst == 0 {
            return Some(None);
        }
        b.push(Op::Alu { op, dst: reg(dst), a, b: x });
        Some(Some(dst))
    };
    let set = |b: &mut ir::Block, cond, dst: u32, a, x| {
        if dst == 0 {
            return Some(None);
        }
        b.push(Op::Set { cond, dst: reg(dst), a, b: x });
        Some(Some(dst))
    };
    let mov = |b: &mut ir::Block, dst: u32, value| {
        if dst == 0 {
            return None;
        }
        b.push(Op::Mov { dst: reg(dst), src: value });
        Some(dst)
    };
    // A branch: whether it's taken and where, for after the delay slot.
    let branch = |b: &mut ir::Block, take: Option<(Cond, Src, Src)>, target: Src| {
        match take {
            Some((cond, a, x)) => b.push(Op::SetByte { cond, dst: TAKE, a, b: x }),
            None => b.push(Op::StoreByte { dst: TAKE, value: 1 }),
        }
        b.push(Op::StoreByte { dst: IN_SLOT, value: 1 });
        b.push(Op::Mov { dst: TARGET, src: target });
    };
    // A helper's call, which never branches.
    let call = |b: &mut ir::Block, f: ir::Helper| {
        let next = b.label();
        b.push(Op::Call { f, arg: w as usize, to: next, when_zero: false });
        b.push(Op::Label(next));
    };
    match op {
        0 => match w & 63 {
            0x00 => alu(b, Alu::Shl, rd, src(rt), Src::Imm(sa)),
            0x02 => alu(b, Alu::Shr, rd, src(rt), Src::Imm(sa)),
            0x03 => alu(b, Alu::Sar, rd, src(rt), Src::Imm(sa)),
            0x04 => alu(b, Alu::Shl, rd, src(rt), src(rs)),
            0x06 => alu(b, Alu::Shr, rd, src(rt), src(rs)),
            0x07 => alu(b, Alu::Sar, rd, src(rt), src(rs)),
            0x08 => {
                branch(b, None, src(rs));
                Some(None)
            }
            0x09 => {
                // The target is read before the link is written: rd may be rs.
                branch(b, None, src(rs));
                Some(mov(b, rd, Src::Imm(link)))
            }
            0x10 | 0x12 => {
                call(b, move_from_hilo::<B>);
                Some((rd != 0).then_some(rd))
            }
            0x11 => {
                b.push(Op::Mov { dst: HI, src: src(rs) });
                Some(None)
            }
            0x13 => {
                b.push(Op::Mov { dst: LO, src: src(rs) });
                Some(None)
            }
            0x20 => add_or_trap(b, false, rd, src(rs), src(rt), slow),
            0x21 => alu(b, Alu::Add, rd, src(rs), src(rt)),
            0x22 => add_or_trap(b, true, rd, src(rs), src(rt), slow),
            0x23 => alu(b, Alu::Sub, rd, src(rs), src(rt)),
            0x24 => alu(b, Alu::And, rd, src(rs), src(rt)),
            0x25 => alu(b, Alu::Or, rd, src(rs), src(rt)),
            0x26 => alu(b, Alu::Xor, rd, src(rs), src(rt)),
            0x27 => alu(b, Alu::Nor, rd, src(rs), src(rt)),
            0x18..=0x1B => {
                call(b, multiply_divide::<B>);
                Some(None)
            }
            0x2A => set(b, Cond::Lt, rd, src(rs), src(rt)),
            0x2B => set(b, Cond::LtU, rd, src(rs), src(rt)),
            _ => None,
        },
        // BLTZ, BGEZ and the linking two, decoded as the R3000A does (only
        // bit 16, and bits 17 to 20 for linking).
        1 => {
            let cond = if rt & 1 != 0 { Cond::Ge } else { Cond::Lt };
            branch(b, Some((cond, src(rs), Src::Imm(0))), Src::Imm(relative));
            Some(if rt & 0x1E == 0x10 { mov(b, 31, Src::Imm(link)) } else { None })
        }
        2 | 3 => {
            branch(b, None, Src::Imm((next & 0xF000_0000) | (w & 0x03FF_FFFF) << 2));
            Some(if op == 3 { mov(b, 31, Src::Imm(link)) } else { None })
        }
        4..=7 => {
            let take = match op {
                4 => (Cond::Eq, src(rs), src(rt)),
                5 => (Cond::Ne, src(rs), src(rt)),
                6 => (Cond::Le, src(rs), Src::Imm(0)),
                _ => (Cond::Gt, src(rs), Src::Imm(0)),
            };
            branch(b, Some(take), Src::Imm(relative));
            Some(None)
        }
        0x08 => add_or_trap(b, false, rt, src(rs), Src::Imm(simm), slow),
        0x09 => alu(b, Alu::Add, rt, src(rs), Src::Imm(simm)),
        0x0A => set(b, Cond::Lt, rt, src(rs), Src::Imm(simm)),
        0x0B => set(b, Cond::LtU, rt, src(rs), Src::Imm(simm)),
        0x0C => alu(b, Alu::And, rt, src(rs), Src::Imm(zimm)),
        0x0D => alu(b, Alu::Or, rt, src(rs), Src::Imm(zimm)),
        0x0E => alu(b, Alu::Xor, rt, src(rs), Src::Imm(zimm)),
        0x0F => Some(mov(b, rt, Src::Imm(zimm << 16))),
        _ => None,
    }
}

/// A block's code and the records its calls point at, which must stay put
/// while it lives.
struct Compiled {
    entry: Entry,
    /// Where blocks going on to it enter, and whether they may.
    body: usize,
    linkable: bool,
    /// The first is the block's first instruction.
    sites: Box<[Site]>,
    /// Where the block last went on to.
    _exit: Box<UnsafeCell<ChainCell>>,
    /// A waiting loop's last turn.
    _poll: Option<Box<UnsafeCell<Poll>>>,
}

/// The word a block would be compiled from at `addr`: through the cache, or
/// from ROM.
fn word_at(bus: &impl JitBus, addr: u32) -> Option<u32> {
    bus.code_word(addr).or_else(|| bus.rom_word(addr))
}

/// A block's words, from `pc`: up to a jump or branch and its delay slot,
/// a watched address, or what the cache doesn't serve. Code in ROM makes
/// a block of its own.
fn gather(bus: &impl JitBus, pc: u32, watch: &[u32]) -> Vec<(u32, u32)> {
    let mut code: Vec<(u32, u32)> = Vec::new();
    let watched = |addr: u32| watch.contains(&(addr & 0x1FFF_FFFF));
    let rom = bus.rom_word(pc).is_some();
    let mut at = pc;
    while code.len() < MAX_BLOCK {
        if (!code.is_empty() && watched(at)) || at & 3 != 0 {
            break;
        }
        let word = if rom { bus.rom_word(at) } else { bus.code_word(at) };
        let Some(word) = word else { break };
        let slot = code.last().is_some_and(|&(_, w)| is_branch(w));
        code.push((at, word));
        if slot {
            return code;
        }
        at = at.wrapping_add(4);
    }
    // A branch whose delay slot couldn't come too waits for the next block.
    if code.last().is_some_and(|&(_, w)| is_branch(w)) {
        code.pop();
    }
    code
}

/// Compile the code from `pc`, with a load into `pending` landing after its
/// first instruction (0 for none). `None` if there's nothing to compile.
fn compile<B: JitBus>(mem: &mut ExecMemory, bus: &B, pc: u32, pending: u32, watch: &[u32]) -> Result<Option<Compiled>, String> {
    let code = gather(bus, pc, watch);
    let n = code.len();
    if n == 0 {
        return Ok(None);
    }
    let rom = bus.rom_word(pc).is_some();
    let ends_in_branch = n >= 2 && is_branch(code[n - 2].1);
    let key = pc as u64 | (pending as u64) << 32;
    let waiting = waits(&code).then(|| Box::new(UnsafeCell::new(Poll { start: pc, at: 0, turn: 0, runs: 0, regs: [0; 32], load: (0, 0) })));
    let sites: Box<[Site]> = code
        .iter()
        .enumerate()
        .map(|(i, &(pc, word))| Site {
            pc,
            next: if i == n - 1 { STOPS } else { pc.wrapping_add(4) },
            word,
            block: key,
            cached: !rom,
            poll: waiting.is_some(),
        })
        .collect();
    // The block's words from each instruction to the end of its line.
    let line = |i: usize| -> Vec<u32> { code[i..].iter().take_while(|&&(at, _)| at >> 4 == code[i].0 >> 4).map(|&(_, w)| w).collect() };
    let line_start = |i: usize| i == 0 || code[i].0 & 0xF == 0;
    let exit = Box::new(UnsafeCell::new(ChainCell::EMPTY));

    let mut b = ir::Block::default();
    let labels = |b: &mut ir::Block| -> Vec<Label> { (0..n).map(|_| b.label()).collect() };
    let (chk, body, after, miss_l, pay_l) = (labels(&mut b), labels(&mut b), labels(&mut b), labels(&mut b), labels(&mut b));
    let (slow_l, undo_l) = (labels(&mut b), labels(&mut b));
    let (end, ret) = (b.label(), b.label());
    let site = |i: usize| &sites[i] as *const Site as usize;

    // Counted, for the stats.
    b.push(Op::Alu { op: Alu::Add, dst: ENTERED, a: Src::Slot(ENTERED), b: Src::Imm(1) });
    let mut native = vec![false; n];
    let mut accesses = vec![false; n];
    let mut trapping = vec![false; n];
    let mut pending = (pending != 0).then_some(pending);
    for i in 0..n {
        let (at, w) = code[i];
        if !rom && line_start(i) {
            b.push(Op::Label(chk[i]));
            check_line(&mut b, at, &line(i), miss_l[i]);
        }
        b.push(Op::Label(body[i]));
        // A branch in a delay slot counts from the first one's target: the
        // interpreter's.
        let in_slot = ends_in_branch && i == n - 1;
        let acc = access(w);
        // Lowered aside first, to know whether the block runs it itself.
        let mut own = ir::Block { ops: Vec::new(), labels: b.labels };
        let slow = if rom { undo_l[i] } else { slow_l[i] };
        let lowered = if acc.is_some() || (in_slot && is_branch(w)) { None } else { lower::<B>(&mut own, at, w, slow) };
        b.labels = own.labels;
        trapping[i] = lowered.is_some() && traps(w);
        if rom && (acc.is_some() || lowered.is_some()) {
            fetch_from_rom(&mut b, acc.is_some() || trapping[i], slow_l[i]);
        }
        if let Some(acc) = acc {
            lower_access::<B>(&mut b, w, acc, pending, bus.follows_words(), if rom { undo_l[i] } else { slow_l[i] });
            b.push(Op::Countdown { n: 1, to: pay_l[i] });
            native[i] = true;
            accesses[i] = true;
            pending = loads(w);
            b.push(Op::Label(after[i]));
            continue;
        }
        match lowered {
            Some(written) => {
                b.ops.extend(own.ops);
                native[i] = true;
                // The load from before lands, unless this overruled it.
                if let Some(p) = pending.take() {
                    if written != Some(p) {
                        b.push(Op::Mov { dst: reg(p), src: Src::Slot(LOAD_VALUE) });
                    }
                    b.push(Op::StoreByte { dst: LOAD_REG, value: 0 });
                    b.push(Op::Mov { dst: LOAD_VALUE, src: Src::Imm(0) });
                }
                b.push(Op::Countdown { n: 1, to: pay_l[i] });
            }
            None => {
                b.push(Op::Call { f: step::<B>, arg: site(i), to: ret, when_zero: false });
                pending = loads(w);
            }
        }
        b.push(Op::Label(after[i]));
    }

    // The end: on to the branch's target, or the next instruction.
    b.push(Op::Label(end));
    let fall = code[n - 1].0.wrapping_add(4);
    if ends_in_branch {
        let (taken, done) = (b.label(), b.label());
        b.push(Op::BranchByte { byte: TAKE, to: taken });
        b.push(Op::Mov { dst: PC, src: Src::Imm(fall) });
        b.push(Op::Jump(done));
        b.push(Op::Label(taken));
        b.push(Op::Mov { dst: PC, src: Src::Slot(TARGET) });
        b.push(Op::Label(done));
        b.push(Op::StoreByte { dst: IN_SLOT, value: 0 });
        b.push(Op::StoreByte { dst: TAKE, value: 0 });
        b.push(Op::Mov { dst: TARGET, src: Src::Imm(0) });
    } else {
        b.push(Op::Mov { dst: PC, src: Src::Imm(fall) });
    }
    if let Some(p) = &waiting {
        let next = b.label();
        b.push(Op::Call { f: poll::<B>, arg: p.get() as usize, to: next, when_zero: false });
        b.push(Op::Label(next));
    }
    // With time left, straight on to the next block.
    b.push(Op::Branch { cond: Cond::Le, a: Src::Slot(LEFT), b: Src::Imm(0), to: ret });
    b.push(Op::Chain { f: link::<B>, cell: exit.get() as usize, key: PC, byte: LOAD_REG, generation: GENERATION });
    b.push(Op::Label(ret));
    b.push(Op::Return);

    // Out of the way: cache checks within a line after a miss, the misses,
    // and paying the machine.
    for i in 0..n {
        if !rom {
            if !line_start(i) {
                b.push(Op::Label(chk[i]));
                check_line(&mut b, code[i].0, &line(i), miss_l[i]);
                b.push(Op::Jump(body[i]));
            }
            b.push(Op::Label(miss_l[i]));
            b.push(Op::Call { f: miss::<B>, arg: site(i), to: ret, when_zero: false });
            b.push(Op::Jump(if i + 1 < n { chk[i + 1] } else { end }));
        }
        if accesses[i] || trapping[i] || (rom && native[i]) {
            if rom && (accesses[i] || trapping[i]) {
                // The interpreter fetches the instruction again: as it was
                // before this one's fetch.
                b.push(Op::Label(undo_l[i]));
                b.push(Op::Mov { dst: LEFT, src: Src::Slot(temp(4)) });
                b.push(Op::Mov { dst: QUEUE_AT, src: Src::Slot(temp(5)) });
            }
            // What the bus must do itself, the interpreter does.
            b.push(Op::Label(slow_l[i]));
            b.push(Op::Call { f: step::<B>, arg: site(i), to: ret, when_zero: false });
            b.push(Op::Jump(after[i]));
        }
        if native[i] {
            b.push(Op::Label(pay_l[i]));
            b.push(Op::Call { f: pay::<B>, arg: (i + 1 == n) as usize, to: after[i], when_zero: true });
            if i + 1 < n {
                b.push(Op::Mov { dst: PC, src: Src::Imm(code[i].0.wrapping_add(4)) });
                b.push(Op::Return);
            } else {
                b.push(Op::Jump(after[i]));
            }
        }
    }

    let (bytes, body) = crate::host::lower(&b)?;
    let Some(offset) = mem.push(&bytes) else { return Err("full".into()) };
    let start = mem.address(offset);
    // SAFETY: the bytes are a lowered block, entered at their start.
    let entry = unsafe { std::mem::transmute::<*const u8, Entry>(start) };
    // The machine watches for the CPU arriving at a watched address, so
    // blocks there are entered only from it.
    let linkable = !watch.contains(&(pc & 0x1FFF_FFFF));
    Ok(Some(Compiled { entry, body: start as usize + body, linkable, sites, _exit: exit, _poll: waiting }))
}

/// A block's key, the guest address and the register a load is landing in,
/// hashed cheaply.
#[derive(Default)]
struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn write(&mut self, _: &[u8]) {
        unreachable!("keys are u64")
    }
    fn write_u64(&mut self, key: u64) {
        let h = key.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = h ^ h >> 32;
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

/// Counts, for measuring.
#[derive(Debug, Clone, Copy, Default)]
pub struct Stats {
    pub blocks_run: u64,
    /// Of `blocks_run`: gone on to from another block.
    pub linked: u64,
    pub interpreted: u64,
    pub compiled: u64,
    pub stale: u64,
    /// Of `interpreted`: delay slots a block stopped before.
    pub in_slot: u64,
    /// Of `interpreted`: code the cache doesn't serve.
    pub uncached: u64,
    /// Turns of loops waiting on hardware skipped.
    pub skipped: u64,
}

type Blocks = HashMap<u64, Compiled, BuildHasherDefault<KeyHasher>>;

/// The recompiler for one machine's CPU and bus.
pub struct Jit<B> {
    mem: ExecMemory,
    blocks: Blocks,
    watch: Vec<u32>,
    /// Counts the blocks gone, so the cells blocks kept of where they went
    /// on to are taken only while those are all still there.
    generation: u32,
    /// Blocks entered and instructions interpreted, so a waiting loop can
    /// tell its turns came one straight after another.
    runs: u64,
    pub stats: Stats,
    _bus: PhantomData<fn(&mut B)>,
}

impl<B: JitBus> Jit<B> {
    /// A recompiler whose blocks never run on past the physical addresses
    /// in `watch`, so the machine can catch the CPU arriving at them.
    /// Fails where there's no lowering for the host yet.
    pub fn new(watch: &[u32]) -> Result<Self, String> {
        if !crate::host::SUPPORTED {
            return Err("no recompiler for this processor yet".into());
        }
        Ok(Self {
            mem: ExecMemory::new(CODE_SIZE).map_err(|e| e.to_string())?,
            blocks: HashMap::default(),
            watch: watch.to_vec(),
            generation: 0,
            runs: 0,
            stats: Stats::default(),
            _bus: PhantomData,
        })
    }

    /// Forget every block. Blocks from ROM are never checked against it,
    /// so a machine whose ROM is replaced calls this.
    pub fn clear(&mut self) {
        self.blocks.clear();
        self.mem.clear();
        self.gone();
    }

    /// The CPU ran other than through [`Jit::step`], or its state was
    /// replaced (a state loaded): what waiting loops kept of their last
    /// turns is out of date.
    pub fn ran_outside(&mut self) {
        self.runs += 2;
    }

    /// A block went: every cell is out of date. (`u32::MAX` is a cell's
    /// that was never filled in.)
    fn gone(&mut self) {
        self.generation = (self.generation + 1) % u32::MAX;
    }

    fn remove(&mut self, key: u64) {
        self.stats.stale += 1;
        self.blocks.remove(&key);
        self.gone();
    }

    /// Run a block, or one instruction on the interpreter where a block
    /// can't run, stopping by `limit` on the CPU's clock as the interpreter
    /// would: at the first instruction to end at or past it.
    pub fn step(&mut self, cpu: &mut Cpu, bus: &mut B, limit: u64) {
        match self.ready(cpu, bus, limit) {
            Some(entry) => self.run(entry, cpu, bus, limit),
            None => {
                self.stats.interpreted += 1;
                self.runs += 1;
                interpret(cpu, bus, None);
            }
        }
    }

    /// The block to run next, compiled if it must be; `None` to interpret.
    fn ready(&mut self, cpu: &mut Cpu, bus: &mut B, limit: u64) -> Option<Entry> {
        self.stats.in_slot += cpu.delay.slot as u64;
        if cpu.delay.slot || cpu.cycles >= limit || cpu.cop0.sr & (sr::ISC | sr::KUC) != 0 || cpu.pc & 3 != 0 {
            return None;
        }
        // As the interpreter starts an instruction.
        let cause = with_lines(cpu, bus);
        if interrupt_due(cpu, cause) {
            return None;
        }
        cpu.cop0.cause = cause;
        let key = cpu.pc as u64 | (cpu.load.0 as u64) << 32;
        // A block whose first word has changed is compiled again here, so
        // a block always runs at least its first instruction.
        match self.blocks.get(&key) {
            Some(b) if Some(b.sites[0].word) == word_at(bus, cpu.pc) => return Some(b.entry),
            Some(_) => self.remove(key),
            None => {}
        }
        let mut compiled = compile(&mut self.mem, bus, cpu.pc, cpu.load.0 as u32, &self.watch);
        if compiled.as_ref().is_err_and(|e| e == "full") {
            self.clear();
            compiled = compile(&mut self.mem, bus, cpu.pc, cpu.load.0 as u32, &self.watch);
        }
        let Some(block) = compiled.expect("a block compiles") else {
            self.stats.uncached += 1;
            return None;
        };
        self.stats.compiled += 1;
        let entry = block.entry;
        self.blocks.insert(key, block);
        Some(entry)
    }

    fn run(&mut self, entry: Entry, cpu: &mut Cpu, bus: &mut B, limit: u64) {
        let left = limit.saturating_sub(cpu.cycles).min(bus.cycles_to_catch_up() as u64).min(i32::MAX as u64 / 2) as i32;
        let (ram, scratchpad) = bus.memory();
        let icache = bus.icache();
        let mut ctx = Ctx::<B> {
            left,
            base: left,
            queue_at: 0,
            dma_idle: 0,
            rom_fetch: 0,
            temps: [0; 6],
            cache_on: 0,
            generation: self.generation,
            entered: 0,
            ram,
            scratchpad,
            icache,
            waits: 0,
            waits_at: 0,
            stale: None,
            limit,
            cpu,
            bus,
            blocks: &self.blocks,
            runs: self.runs,
            reads: [Read::default(); 4],
            reads_n: 0,
            skipped: 0,
        };
        // SAFETY: the block was compiled for this bus type, and the CPU and
        // bus behind the context aren't touched otherwise until it returns.
        unsafe {
            ctx.resume(left);
            ctx.take_waits();
            entry(ctx.cpu as *mut u8, &mut ctx as *mut Ctx<B> as *mut u8);
            ctx.settle();
        }
        self.stats.blocks_run += ctx.entered as u64;
        self.stats.linked += ctx.entered as u64 - 1;
        self.stats.skipped += ctx.skipped;
        self.runs += ctx.entered as u64;
        if let Some(key) = ctx.stale {
            self.remove(key);
        }
    }
}
