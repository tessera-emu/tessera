//! The SA-1: a second 65C816 in the cartridge, four times as fast as the
//! console's, with 2 KiB of memory of its own, the cartridge's ROM behind
//! a bank switch, and a few machines beside it: timers, arithmetic, a
//! reader of bits, and transfers that turn bitmaps into characters.
//!
//! Ported from bsnes (GPL-3.0-or-later, by Near and the bsnes team), and
//! its timing kept: each of the chip's cycles is steps of two of the
//! console's ticks, with more steps where both processors are at the same
//! memory, and the chip stops at whichever step puts it ahead of the
//! console. Our processor ([`tessera_cpu::wdc65816`]) runs an instruction
//! at a time, so an instruction that is stopped part way is run again
//! from its start when the chip goes on, with what it had already done
//! taken from a record and not done twice.
//!
//! The chip is let catch up as seldom as that allows: each stretch of the
//! console's time is kept, with the address its bus carried, until the
//! console looks at something of the chip's. The chip then runs through
//! the stretches one after another, as it would have run them one at a
//! time.

use std::collections::VecDeque;

use tessera_core::{StateError, StateReader, StateWriter};
use tessera_cpu::wdc65816::{self, Cpu};

use crate::cart::Cart;

/// The cartridge's two memories, which the chip shares with the console.
pub struct Pak<'a> {
    pub rom: &'a [u8],
    /// The battery's memory: BW-RAM.
    pub ram: &'a mut [u8],
}

macro_rules! io_state {
    ($($kind:ident: $($f:ident),+;)+) => {
        fn save(&self, w: &mut StateWriter) {
            $($(w.$kind(self.$f);)+)+
            w.bytes(&self.brf);
        }

        fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
            $($(self.$f = r.$kind()?;)+)+
            r.bytes_into(&mut self.brf)
        }
    };
}

/// The registers, named as bsnes names them.
#[derive(Clone, Copy, Default)]
struct Io {
    // $2200: the console's hold on the chip.
    sa1_irq: bool,
    sa1_rdyb: bool,
    sa1_resb: bool,
    sa1_nmi: bool,
    smeg: u8,
    // $2201, $2202
    cpu_irqen: bool,
    chdma_irqen: bool,
    cpu_irqcl: bool,
    chdma_irqcl: bool,
    // $2203-$2208: where the chip's reset, NMI and IRQ go.
    crv: u16,
    cnv: u16,
    civ: u16,
    // $2209: the chip's hold on the console.
    cpu_irq: bool,
    cpu_ivsw: bool,
    cpu_nvsw: bool,
    cmeg: u8,
    // $220A, $220B
    sa1_irqen: bool,
    timer_irqen: bool,
    dma_irqen: bool,
    sa1_nmien: bool,
    sa1_irqcl: bool,
    timer_irqcl: bool,
    dma_irqcl: bool,
    sa1_nmicl: bool,
    // $220C-$220F: the console's NMI and IRQ vectors, when switched.
    snv: u16,
    siv: u16,
    // $2210-$2215: the timer.
    hvselb: bool,
    ven: bool,
    hen: bool,
    hcnt: u16,
    vcnt: u16,
    // $2220-$2223: which megabyte of ROM is in each quarter.
    cbmode: bool,
    cb: u8,
    dbmode: bool,
    db: u8,
    ebmode: bool,
    eb: u8,
    fbmode: bool,
    fb: u8,
    // $2224-$222A: BW-RAM's blocks and what may be written.
    sbm: u8,
    sw46: bool,
    cbm: u8,
    swen: bool,
    cwen: bool,
    bwp: u8,
    siwp: u8,
    ciwp: u8,
    // $2230-$2239: transfers.
    dmaen: bool,
    dprio: bool,
    cden: bool,
    cdsel: bool,
    dd: bool,
    sd: u8,
    chdend: bool,
    dmasize: u8,
    dmacb: u8,
    dsa: u32,
    dda: u32,
    dtc: u16,
    // $223F-$224F
    bbf: bool,
    brf: [u8; 16],
    // $2250-$2254: arithmetic.
    acm: bool,
    md: bool,
    ma: u16,
    mb: u16,
    // $2258-$225B: the reader of bits.
    hl: bool,
    vb: u8,
    va: u32,
    vbit: u8,
    // $2300, $2301
    cpu_irqfl: bool,
    chdma_irqfl: bool,
    sa1_irqfl: bool,
    timer_irqfl: bool,
    dma_irqfl: bool,
    sa1_nmifl: bool,
    // $2302-$230B
    hcr: u16,
    vcr: u16,
    mr: u64,
    overflow: bool,
}

impl Io {
    io_state! {
        bool: sa1_irq, sa1_rdyb, sa1_resb, sa1_nmi, cpu_irqen, chdma_irqen, cpu_irqcl, chdma_irqcl,
            cpu_irq, cpu_ivsw, cpu_nvsw, sa1_irqen, timer_irqen, dma_irqen, sa1_nmien, sa1_irqcl,
            timer_irqcl, dma_irqcl, sa1_nmicl, hvselb, ven, hen, cbmode, dbmode, ebmode, fbmode,
            sw46, swen, cwen, dmaen, dprio, cden, cdsel, dd, chdend, bbf, acm, md, hl, cpu_irqfl,
            chdma_irqfl, sa1_irqfl, timer_irqfl, dma_irqfl, sa1_nmifl, overflow;
        u8: smeg, cmeg, cb, db, eb, fb, sbm, cbm, bwp, siwp, ciwp, sd, dmasize, dmacb, vb, vbit;
        u16: crv, cnv, civ, snv, siv, hcnt, vcnt, dtc, ma, mb, hcr, vcr;
        u32: dsa, dda, va;
        u64: mr;
    }

    fn power() -> Self {
        Self { sa1_resb: true, db: 1, eb: 2, fb: 3, bwp: 0x0F, vb: 16, ..Self::default() }
    }
}

/// `$00-$3F,$80-$BF:8000-FFFF` and `$C0-$FF`: the ROM.
fn in_rom(addr: u32) -> bool {
    addr & 0x40_8000 == 0x00_8000 || addr & 0xC0_0000 == 0xC0_0000
}

/// Which of the memories the chip shares the console is at: all that its
/// address is asked for. One of [`AT_ROM`], [`AT_BW`] and [`AT_IRAM`], or
/// nothing.
fn shared(addr: u32) -> u8 {
    (in_rom(addr) as u8 * AT_ROM) | (in_bw(addr) as u8 * AT_BW) | ((addr & 0x40_F800 == 0x00_3000) as u8 * AT_IRAM)
}

const AT_ROM: u8 = 1;
const AT_BW: u8 = 2;
const AT_IRAM: u8 = 4;

/// How many steps a cycle takes: one, and more where the console is at
/// the same memory.
fn steps(area: Area, class: u8) -> u16 {
    match area {
        Area::Rom | Area::Jump => 1 + (class & AT_ROM != 0) as u16,
        Area::Bw => 2 + 2 * (class & AT_BW != 0) as u16,
        Area::Iram => 1 + 2 * (class & AT_IRAM != 0) as u16,
        Area::Io | Area::None => 1,
    }
}

/// `$00-$3F,$80-$BF:6000-7FFF` and `$40-$4F`: BW-RAM, for the console.
fn in_bw(addr: u32) -> bool {
    addr & 0x40_E000 == 0x00_6000 || addr & 0xF0_0000 == 0x40_0000
}

/// The ROM as the console is wired to it, `at` with the lower banks'
/// halves already closed up: four quarters, each either where it lies or
/// the megabyte its register names.
fn rom_console(io: &Io, rom: &[u8], mut at: u32) -> u8 {
    // The console's NMI and IRQ vectors, when the chip has taken them.
    match at {
        0x7FEA if io.cpu_nvsw => return io.snv as u8,
        0x7FEB if io.cpu_nvsw => return (io.snv >> 8) as u8,
        0x7FEE if io.cpu_ivsw => return io.siv as u8,
        0x7FEF if io.cpu_ivsw => return (io.siv >> 8) as u8,
        _ => {}
    }
    let low = at < 0x40_0000;
    at &= 0x3F_FFFF;
    let (mode, bank) = match at >> 20 {
        0 => (io.cbmode, io.cb),
        1 => (io.dbmode, io.db),
        2 => (io.ebmode, io.eb),
        _ => (io.fbmode, io.fb),
    };
    if !(low && !mode) {
        at = (bank as u32) << 20 | at & 0x0F_FFFF;
    }
    rom[Cart::mirror(at as usize, rom.len())]
}

/// Close up a lower bank's half: `$00-$3F,$80-$BF:8000-FFFF` to 4 MiB.
fn close_up(addr: u32) -> u32 {
    (addr & 0x80_0000) >> 2 | (addr & 0x3F_0000) >> 1 | addr & 0x7FFF
}

/// The ROM at one of the chip's own addresses.
fn rom_chip(io: &Io, rom: &[u8], addr: u32) -> u8 {
    let addr = addr & 0xFF_FFFF;
    rom_console(io, rom, if addr & 0x40_8000 == 0x00_8000 { close_up(addr) } else { addr })
}

/// A byte of BW-RAM, if the cartridge has any.
fn bw(ram: &[u8], at: u32) -> Option<u8> {
    (!ram.is_empty()).then(|| ram[at as usize % ram.len()])
}

fn bw_put(ram: &mut [u8], at: u32, value: u8) {
    if !ram.is_empty() {
        let n = ram.len();
        ram[at as usize % n] = value;
    }
}

#[derive(Clone)]
pub struct Sa1 {
    /// The processor, as it was when the instruction under way began.
    cpu: Cpu,
    io: Io,
    iram: Box<[u8; 0x800]>,
    /// How far ahead of the console the chip is, in the console's ticks:
    /// it runs while it's behind.
    clock: i64,
    /// The console's time the chip hasn't been given yet: each stretch's
    /// ticks, and the address the console's bus carried through it.
    queue: VecDeque<(u32, u32, u8)>,
    /// How much time that is.
    queued: u32,
    /// The loop the chip is going round, if it's seen to be in one.
    spin: Spin,
    /// That address, for the stretch the chip is in, and which of the
    /// shared memories it's at: [`shared`].
    mar: u32,
    class: u8,
    /// What the chip's own bus last carried.
    mdr: u8,
    /// Where the interrupt it has seen goes.
    vector: u16,
    hcounter: u16,
    vcounter: u16,
    scanlines: u16,
    /// Which line of a character the next register file is.
    dma_line: u8,
    /// The byte a transfer is moving.
    dma_source: u32,
    dma_target: u32,
    /// Whether the console's reads of BW-RAM come as characters.
    char_dma: bool,
    /// The chip's IRQ line to the console.
    irq_line: bool,
    /// Whether an instruction was stopped part way.
    mid: bool,
    /// What that instruction has done so far, each thing's result.
    log: Vec<u8>,
    /// How many of its steps the cycle it was stopped in had been asked
    /// about.
    phase: u8,
    /// How much of the record this run has passed, and whether it has
    /// come to where the chip is ahead: neither outlives a run.
    at: usize,
    ahead: bool,
}

impl Sa1 {
    pub fn new(pal: bool) -> Self {
        Self {
            cpu: Cpu::new(),
            io: Io::power(),
            iram: Box::new([0; 0x800]),
            clock: 0,
            queue: VecDeque::new(),
            queued: 0,
            spin: Spin::default(),
            mar: 0,
            class: 0,
            mdr: 0,
            vector: 0xFFFC,
            hcounter: 0,
            vcounter: 0,
            scanlines: if pal { 312 } else { 262 },
            dma_line: 0,
            dma_source: 0,
            dma_target: 0,
            char_dma: false,
            irq_line: false,
            mid: false,
            log: Vec::new(),
            phase: 0,
            at: 0,
            ahead: false,
        }
    }

    /// The power coming on, or the reset button.
    pub fn power(&mut self) {
        *self = Self::new(self.scanlines == 312);
    }

    pub fn set_pal(&mut self, pal: bool) {
        self.scanlines = if pal { 312 } else { 262 };
    }

    /// Whether the chip is asking the console for an interrupt. Only
    /// the console takes the request back, so one that stands needs no
    /// catching up.
    pub fn irq(&mut self, m: &mut Pak) -> bool {
        if !self.irq_line {
            self.advance(m, false);
        }
        self.irq_line
    }

    /// The console's clock went on by `clocks`, and its bus last carried
    /// the address `mar`.
    pub fn run(&mut self, clocks: u64, mar: u32, m: &mut Pak) {
        let clocks = clocks as u32;
        self.queued += clocks;
        // All the chip asks of the console's address is which of its
        // memories it's at, so time at the same one is one stretch.
        let class = shared(mar);
        match self.queue.back_mut() {
            Some(last) if last.2 == class => last.0 += clocks,
            _ => self.queue.push_back((clocks, mar, class)),
        }
        // A long transfer by the console looks at nothing of the chip's.
        if self.queued >= 512 || self.queue.len() >= 64 {
            self.advance(m, false);
        }
    }

    /// A stretch of the console's time, and the chip through it.
    #[cfg(test)]
    fn go(&mut self, clocks: u64, mar: u32, m: &mut Pak) {
        self.run(clocks, mar, m);
        self.catch_up(m);
    }

    /// Take the console's next stretches of time until the chip is behind
    /// again: whether it is.
    #[inline(always)]
    fn behind(&mut self) -> bool {
        while self.clock >= 0 {
            let Some((clocks, mar, class)) = self.queue.pop_front() else { return false };
            self.queued -= clocks;
            self.clock -= clocks as i64;
            self.mar = mar;
            self.class = class;
        }
        true
    }

    /// Run until the chip is ahead of all the console's time.
    pub fn catch_up(&mut self, m: &mut Pak) {
        self.advance(m, true);
    }

    /// Run through the console's time. A chip found going round a loop
    /// goes round it by the clock alone; with `whole` unset it's left
    /// between two instructions of the loop, short of the console's time
    /// by less than the next one takes, which nothing can tell until the
    /// console writes something the loop reads.
    fn advance(&mut self, m: &mut Pak, whole: bool) {
        // Round a loop, a little time can wait for more.
        if !whole && self.spin.found && self.queued < 192 && self.queue.len() < 48 {
            return;
        }
        loop {
            if !self.mid {
                self.look();
                if self.spin.found {
                    self.go_round(m);
                }
                if self.spin.found {
                    if !whole {
                        return;
                    }
                    // The rest of the time is run for real, to the tick.
                    self.spin.clear();
                }
            }
            if !(self.behind() && self.turn(m)) {
                return;
            }
        }
    }

    /// The next thing the chip does while it's behind: whether there's
    /// more to do after it.
    #[inline(always)]
    fn turn(&mut self, m: &mut Pak) -> bool {
        let halted = self.cpu.stopped || self.cpu.waiting;
        if !self.mid && halted && self.sleeps() {
            // `WAI` or `STP` with nothing to wake it: a step at a time
            // of looking and finding nothing, so through this stretch at
            // once, or as far as the timer's next stop.
            let room = self.until_stop().map_or(i64::MAX, |steps| steps as i64 - 1);
            let steps = ((1 - self.clock) / 2).min(room);
            if steps > 0 {
                self.clock += 2 * steps;
                self.count(steps as u32);
                return true;
            }
        }
        if !self.mid && !halted {
            if self.io.sa1_rdyb || self.io.sa1_resb {
                // Held by the console: only its timer runs, a step at a
                // time, or through all of this stretch at once when it's
                // set to stop nowhere.
                if self.io.hen || self.io.ven {
                    self.clock += 2;
                    self.timer();
                } else {
                    let steps = (1 - self.clock) / 2;
                    self.clock += 2 * steps;
                    self.count(steps as u32);
                }
                return true;
            }
            if self.clock >= -2 && self.queue.is_empty() {
                // One step left, and an instruction or an interrupt
                // starts with one: that step, and no more of it.
                self.clock += 2;
                self.timer();
                self.log.clear();
                self.phase = 1;
                self.mid = true;
                return false;
            }
        }
        if !self.mid {
            self.log.clear();
        }
        self.at = 0;
        self.ahead = false;
        let mut cpu = self.cpu.clone();
        Run { s: self, m: &mut *m, nmi_now: false, calls: 0, opcode: 0 }.unit(&mut cpu);
        self.mid = self.ahead;
        if !self.mid {
            self.cpu = cpu;
            self.spin.looked = false;
        }
        true
    }

    /// Whether a halted processor's looks at its interrupts find none, as
    /// things stand: what [`Run::nmi`] and [`Run::irq`] would say.
    fn sleeps(&self) -> bool {
        let io = &self.io;
        let nmi = io.sa1_nmi && !io.sa1_nmicl;
        let irq = io.timer_irqen && !io.timer_irqcl || io.dma_irqen && !io.dma_irqcl || io.sa1_irq && !io.sa1_irqcl;
        // IRQ is asked after only with interrupts let through.
        !nmi && !(irq && self.cpu.p & 0x04 == 0) && !self.cpu.interrupt_seen()
    }

    /// Between two instructions: note where the processor is, and see
    /// whether it has been exactly here before with nothing written
    /// since. If it has, it's going round a loop, waiting for the console
    /// to write something or to interrupt it, and every time round will
    /// be the last one over again.
    fn look(&mut self) {
        let spin = &mut self.spin;
        if spin.looked || spin.off {
            return;
        }
        if spin.rest > 0 {
            spin.rest -= 1;
            return;
        }
        // Only what was done while noting counts against it.
        if spin.spoiled && !spin.on {
            spin.spoiled = false;
        }
        if spin.spoiled && spin.fail() {
            return;
        }
        let cpu = &self.cpu;
        if cpu.stopped || cpu.waiting || cpu.interrupt_due() || self.io.sa1_rdyb || self.io.sa1_resb {
            if spin.on {
                spin.clear();
            }
            return;
        }
        spin.looked = true;
        let key = cpu.pc as u64 | (cpu.pbr as u64) << 16 | (cpu.p as u64) << 24 | (cpu.a as u64) << 32 | (cpu.x as u64) << 48;
        let first = (0..spin.keys.len()).find(|&i| spin.keys[i] == key && spin.insts[i].0 == *cpu && spin.insts[i].1 == self.mdr);
        if let Some(first) = first {
            // The loop is what ran from there to here.
            let base = spin.insts[first].2;
            spin.insts.drain(..first);
            spin.keys.drain(..first);
            spin.areas.drain(..base as usize);
            for inst in &mut spin.insts {
                inst.2 -= base;
            }
            spin.steps.clear();
            spin.round = [0; 5];
            for i in 0..spin.insts.len() {
                let cycles = &spin.areas[spin.insts[i].2 as usize..spin.end(i)];
                let each = [0, AT_ROM, AT_BW, 0, AT_IRAM].map(|class| cycles.iter().map(|&area| steps(area, class)).sum::<u16>());
                for (round, steps) in spin.round.iter_mut().zip(each) {
                    *round += steps as u32;
                }
                // The most it can take: at its own memory with it all the way.
                let most = cycles.iter().map(|&area| steps(area, AT_ROM | AT_BW | AT_IRAM)).sum();
                spin.steps.push((each, most));
            }
            spin.found = true;
            spin.at = 0;
            spin.fails = 0;
            return;
        }
        if spin.insts.len() >= 16 && spin.fail() {
            return;
        }
        spin.looked = true;
        spin.on = true;
        spin.keys.push(key);
        spin.insts.push((cpu.clone(), self.mdr, spin.areas.len() as u16));
    }

    /// Go round the loop the chip is in for as much of the console's time
    /// as whole instructions fit in: their cycles' steps, which depend on
    /// where the console is, and nothing else of them.
    fn go_round(&mut self, m: &Pak) {
        // What the loop reads is as it was, whoever might have changed it.
        let same = self.spin.reads.iter().all(|&(at, value)| {
            value == if at & Spin::BW != 0 { self.bw_chip(m.ram, at & 0xFF_FFFF) } else { self.iram[at as usize & 0x7FF] }
        });
        if !same {
            self.spin.clear();
            return;
        }
        // The timer's next stop may interrupt the loop: so far and no
        // further by the clock alone. (With no stop ahead, room that can
        // still be doubled.)
        let room = self.until_stop().map_or(i64::MAX / 4, |steps| steps as i64 - 1);
        let (mut at, mut steps, mut stopped) = (self.spin.at, 0i64, false);
        while self.behind() {
            // With the console at one memory for long enough, so many
            // times round, or an instruction, is so many steps.
            let (left, class) = (-self.clock - 2, self.class as usize);
            let round = self.spin.round[class] as i64 * 2;
            if left >= round && (room - steps) * 2 >= round {
                let all = left.min((room - steps) * 2) / round * round;
                self.clock += all;
                steps += all / 2;
                continue;
            }
            let (each, most) = self.spin.steps[at];
            let next = if at + 1 < self.spin.insts.len() { at + 1 } else { 0 };
            if room - steps < most as i64 {
                stopped = true;
                break;
            }
            if left >= each[class] as i64 * 2 {
                self.clock += each[class] as i64 * 2;
                steps += each[class] as i64;
                at = next;
                continue;
            }
            // Otherwise step by step, with time for all of it.
            if self.queued as i64 - self.clock < most as i64 * 2 + 2 {
                break;
            }
            for i in self.spin.insts[at].2 as usize..self.spin.end(at) {
                let area = self.spin.areas[i];
                let mut phase = 0;
                loop {
                    let step = match (area, phase) {
                        (_, 0) | (Area::Bw, 1) => true,
                        (Area::Rom | Area::Jump, 1) => self.class & AT_ROM != 0,
                        (Area::Bw, 2 | 3) => self.class & AT_BW != 0,
                        (Area::Iram, 1 | 2) => self.class & AT_IRAM != 0,
                        _ => break,
                    };
                    phase += 1;
                    if step {
                        self.clock += 2;
                        steps += 1;
                        self.behind();
                    }
                }
            }
            at = next;
        }
        self.count(steps as u32);
        self.cpu.clone_from(&self.spin.insts[at].0);
        self.mdr = self.spin.insts[at].1;
        self.spin.at = at;
        if stopped {
            // Through the timer's stop, the loop is run for real.
            self.spin.clear();
        }
    }

    /// How many steps from now the timer stops, if it's set to: the step
    /// that sets its flag, which may be an interrupt. Nought for a timer
    /// this can't say it of.
    fn until_stop(&self) -> Option<u32> {
        let io = &self.io;
        if !io.hen && !io.ven {
            return None;
        }
        let (line, lines) = (1364, self.scanlines as u32);
        let (h, v, at) = (self.hcounter as u32, self.vcounter as u32, (io.hcnt as u32) << 2);
        if io.hvselb || h >= line || h & 1 != 0 || v >= lines {
            return Some(0);
        }
        // Places it never comes to.
        if io.hen && (at >= line || at & 1 != 0) || io.ven && io.vcnt as u32 >= lines {
            return None;
        }
        let (stop, round) = match (io.hen, io.ven) {
            (true, false) => (at, line),
            (_, true) => (io.vcnt as u32 * line + if io.hen { at } else { 0 }, line * lines),
            (false, false) => unreachable!(),
        };
        let now = if io.ven { v * line + h } else { h };
        let ticks = match (stop + round - now) % round {
            0 => round,
            ticks => ticks,
        };
        Some(ticks / 2)
    }

    /// The timer's counters through `steps` steps, with nothing set to
    /// stop at.
    fn count(&mut self, steps: u32) {
        let total = self.hcounter as u32 + 2 * steps;
        if self.io.hvselb {
            self.vcounter = ((self.vcounter as u32 + (total >> 11)) & 0x1FF) as u16;
            self.hcounter = (total & 0x7FF) as u16;
        } else if self.hcounter < 1364 && self.hcounter & 1 == 0 && self.vcounter < self.scanlines {
            self.vcounter = ((self.vcounter as u32 + total / 1364) % self.scanlines as u32) as u16;
            self.hcounter = (total % 1364) as u16;
        } else {
            // Counters no console could have: step by step.
            for _ in 0..steps {
                self.timer();
            }
        }
    }

    /// The timer's half of a step.
    #[inline(always)]
    fn timer(&mut self) {
        self.hcounter += 2;
        if !self.io.hvselb {
            // Counting lines, as the console does.
            if self.hcounter >= 1364 {
                self.hcounter = 0;
                self.vcounter += 1;
                if self.vcounter >= self.scanlines {
                    self.vcounter = 0;
                }
            }
        } else {
            // Counting straight on, through eighteen bits.
            self.vcounter = (self.vcounter + (self.hcounter >> 11)) & 0x1FF;
            self.hcounter &= 0x7FF;
        }
        if !self.io.hen && !self.io.ven {
            return;
        }
        let h = self.hcounter as u32 == (self.io.hcnt as u32) << 2;
        let v = self.vcounter == self.io.vcnt;
        let hit = match (self.io.hen, self.io.ven) {
            (false, false) => false,
            (true, false) => h,
            (false, true) => v && self.hcounter == 0,
            (true, true) => v && h,
        };
        if hit {
            self.io.timer_irqfl = true;
            if self.io.timer_irqen {
                self.io.timer_irqcl = false;
            }
        }
    }

    // ---- BW-RAM ----

    /// Whether the write-protected area covers `at`.
    fn protected(&self, at: u32) -> bool {
        !self.io.swen && !self.io.cwen && (at & 0x3_FFFF) < 0x100 << self.io.bwp
    }

    /// BW-RAM as pixels of two or four bits.
    fn bitmap(&self, ram: &[u8], at: u32) -> u8 {
        let at = at & 0xF_FFFF;
        if !self.io.bbf {
            bw(ram, at >> 1).unwrap_or(0) >> ((at & 1) * 4) & 15
        } else {
            bw(ram, at >> 2).unwrap_or(0) >> ((at & 3) * 2) & 3
        }
    }

    fn bitmap_put(&self, ram: &mut [u8], at: u32, value: u8) {
        let at = at & 0xF_FFFF;
        let (byte, shift, mask) = if !self.io.bbf { (at >> 1, (at & 1) * 4, 15) } else { (at >> 2, (at & 3) * 2, 3) };
        let old = bw(ram, byte).unwrap_or(0);
        bw_put(ram, byte, old & !(mask << shift) | (value & mask) << shift);
    }

    /// The chip's read of `$6000-$7FFF`, `$40-$5F` or `$60-$6F`.
    fn bw_chip(&self, ram: &[u8], addr: u32) -> u8 {
        if addr & 0x60_0000 == 0x60_0000 {
            self.bitmap(ram, addr)
        } else if addr & 0x40_0000 != 0 {
            bw(ram, addr).unwrap_or(self.mdr)
        } else if !self.io.sw46 {
            bw(ram, (self.io.cbm as u32 & 0x1F) * 0x2000 + (addr & 0x1FFF)).unwrap_or(self.mdr)
        } else {
            self.bitmap(ram, self.io.cbm as u32 * 0x2000 + (addr & 0x1FFF))
        }
    }

    fn bw_chip_put(&self, ram: &mut [u8], addr: u32, value: u8) {
        let linear = |s: &Self, ram: &mut [u8], at: u32| {
            if !s.protected(at) {
                bw_put(ram, at, value);
            }
        };
        if addr & 0x60_0000 == 0x60_0000 {
            self.bitmap_put(ram, addr, value);
        } else if addr & 0x40_0000 != 0 {
            linear(self, ram, addr);
        } else if !self.io.sw46 {
            linear(self, ram, (self.io.cbm as u32 & 0x1F) * 0x2000 + (addr & 0x1FFF));
        } else {
            self.bitmap_put(ram, self.io.cbm as u32 * 0x2000 + (addr & 0x1FFF), value);
        }
    }

    /// Where one of the console's addresses is in BW-RAM: the window at
    /// `$6000` shows the block its register names.
    /// Which byte of the memory an address in BW-RAM comes to.
    fn bw_place(len: usize, at: u32) -> u32 {
        if len == 0 { u32::MAX } else { (at as usize % len) as u32 }
    }

    /// Which byte of the memory one of the chip's own addresses in
    /// BW-RAM is, or `u32::MAX` for one that's a piece of a byte: the
    /// same choices as [`Self::bw_chip`].
    fn bw_chip_place(&self, len: usize, addr: u32) -> u32 {
        if addr & 0x60_0000 == 0x60_0000 {
            u32::MAX
        } else if addr & 0x40_0000 != 0 {
            Self::bw_place(len, addr)
        } else if !self.io.sw46 {
            Self::bw_place(len, (self.io.cbm as u32 & 0x1F) * 0x2000 + (addr & 0x1FFF))
        } else {
            u32::MAX
        }
    }

    fn bw_console(&self, at: u32) -> u32 {
        if at < 0x2000 {
            self.io.sbm as u32 * 0x2000 + at
        } else {
            at
        }
    }

    // ---- Transfers ----

    /// A character conversion of the first kind: the console reads the
    /// bitmap in BW-RAM and finds characters, a character at a time made
    /// in the chip's own memory.
    fn character(&mut self, ram: &[u8], addr: u32) -> u8 {
        if ram.is_empty() {
            return 0;
        }
        let io = self.io;
        let depth = io.dmacb as u32;
        let mask = (1u32 << (6 - depth)) - 1;
        if addr & mask == 0 {
            let bpp = 2u32 << (2 - depth);
            let bpl = (8u32 << io.dmasize) >> depth;
            let bwmask = ram.len() as u32 - 1;
            let tile = (addr.wrapping_sub(io.dsa) & bwmask) >> (6 - depth);
            let (ty, tx) = (tile >> io.dmasize, tile & ((1 << io.dmasize) - 1));
            let mut from = io.dsa.wrapping_add(ty * 8 * bpl).wrapping_add(tx * bpp);
            for y in 0..8u32 {
                let mut data = 0u64;
                for byte in 0..bpp {
                    data |= (ram[(from.wrapping_add(byte) & bwmask) as usize] as u64) << (byte << 3);
                }
                from = from.wrapping_add(bpl);
                let mut out = [0u8; 8];
                for x in 0..8 {
                    for plane in out.iter_mut().take(bpp as usize) {
                        *plane |= ((data & 1) as u8) << (7 - x);
                        data >>= 1;
                    }
                }
                for byte in 0..bpp {
                    let p = io.dda.wrapping_add(y << 1).wrapping_add((byte & 6) << 3).wrapping_add(byte & 1);
                    self.iram[p as usize & 0x7FF] = out[byte as usize];
                }
            }
        }
        self.iram[io.dda.wrapping_add(addr & mask) as usize & 0x7FF]
    }

    /// A character conversion of the second kind: eight pixels from the
    /// register file, turned into a line of a character.
    fn character_line(&mut self) {
        let io = self.io;
        let brf = &io.brf[(self.dma_line as usize & 1) << 3..][..8];
        let bpp = 2u32 << (2 - io.dmacb);
        let mut at = io.dda & 0x7FF;
        at &= !((1 << (7 - io.dmacb)) - 1);
        at += (self.dma_line as u32 & 8) * bpp;
        at += (self.dma_line as u32 & 7) * 2;
        for byte in 0..bpp {
            let mut out = 0;
            for (bit, pixel) in brf.iter().enumerate() {
                out |= ((pixel >> byte) & 1) << (7 - bit);
            }
            self.iram[(at + ((byte & 6) << 3) + (byte & 1)) as usize & 0x7FF] = out;
        }
        self.dma_line = (self.dma_line + 1) & 15;
    }

    /// Move the byte a plain transfer has come to.
    fn dma_byte(&mut self, kind: u8, m: &mut Pak) {
        let (source, target) = (self.dma_source & 0xFF_FFFF, self.dma_target & 0xFF_FFFF);
        let (sd, to_bw) = (kind & 3, kind & 4 != 0);
        let data = match (sd, to_bw) {
            (0, _) => rom_chip(&self.io, m.rom, source),
            (1, false) => bw(m.ram, source).unwrap_or(self.mdr),
            (2, true) => self.iram[source as usize & 0x7FF],
            _ => return,
        };
        if to_bw {
            bw_put(m.ram, target, data);
        } else {
            self.iram[target as usize & 0x7FF] = data;
        }
    }

    /// A plain transfer the console's write began: done at once, the
    /// chip's clock put on by its steps.
    fn dma_at_once(&mut self, m: &mut Pak) {
        loop {
            let more = self.io.dtc != 0;
            self.io.dtc = self.io.dtc.wrapping_sub(1);
            if !more {
                break;
            }
            self.dma_next();
            let kind = self.io.sd | (self.io.dd as u8) << 2;
            for _ in 0..if kind == 0 { 1 } else { 2 } {
                self.clock += 2;
                self.timer();
            }
            self.dma_byte(kind, m);
        }
        self.dma_end();
    }

    fn dma_next(&mut self) {
        self.dma_source = self.io.dsa;
        self.dma_target = self.io.dda;
        self.io.dsa = self.io.dsa.wrapping_add(1);
        self.io.dda = self.io.dda.wrapping_add(1);
    }

    fn dma_end(&mut self) {
        self.io.dma_irqfl = true;
        if self.io.dma_irqen {
            self.io.dma_irqcl = false;
        }
    }

    // ---- Registers ----

    /// The registers both processors write: a transfer's shape and its
    /// two addresses. Whether a plain transfer starts.
    fn write_shared(&mut self, addr: u32, value: u8) -> bool {
        let io = &mut self.io;
        let v = value as u32;
        match 0x2200 | addr & 0x1FF {
            0x2231 => {
                io.chdend = value & 0x80 != 0;
                io.dmasize = (value >> 2 & 7).min(5);
                io.dmacb = (value & 3).min(2);
                if io.chdend {
                    self.char_dma = false;
                }
            }
            0x2232 => io.dsa = io.dsa & 0xFF_FF00 | v,
            0x2233 => io.dsa = io.dsa & 0xFF_00FF | v << 8,
            0x2234 => io.dsa = io.dsa & 0x00_FFFF | v << 16,
            0x2235 => io.dda = io.dda & 0xFF_FF00 | v,
            0x2236 => {
                io.dda = io.dda & 0xFF_00FF | v << 8;
                if io.dmaen {
                    if !io.cden && !io.dd {
                        return true;
                    } else if io.cden && io.cdsel {
                        // The first kind of conversion: the console is
                        // told the first character is ready.
                        self.char_dma = true;
                        io.chdma_irqfl = true;
                        if io.chdma_irqen {
                            io.chdma_irqcl = false;
                            self.irq_line = true;
                        }
                    }
                }
            }
            0x2237 => {
                io.dda = io.dda & 0x00_FFFF | v << 16;
                return io.dmaen && !io.cden && io.dd;
            }
            _ => {}
        }
        false
    }

    /// The console's write to `$2200-$23FF`.
    fn write_console(&mut self, addr: u32, value: u8, m: &mut Pak) {
        let on = |bit: u8| value & bit != 0;
        let io = &mut self.io;
        match 0x2200 | addr & 0x1FF {
            0x2200 => {
                if io.sa1_resb && !on(0x20) {
                    // Let out of reset: the chip starts at its vector.
                    self.cpu.pc = io.crv;
                    self.cpu.pbr = 0;
                    self.cpu.dbr = 0;
                    self.cpu.stopped = false;
                    io.ciwp = 0;
                }
                io.sa1_irq = on(0x80);
                io.sa1_rdyb = on(0x40);
                io.sa1_resb = on(0x20);
                io.sa1_nmi = on(0x10);
                io.smeg = value & 0x0F;
                if io.sa1_irq {
                    io.sa1_irqfl = true;
                    if io.sa1_irqen {
                        io.sa1_irqcl = false;
                    }
                }
                if io.sa1_nmi {
                    io.sa1_nmifl = true;
                    if io.sa1_nmien {
                        io.sa1_nmicl = false;
                    }
                }
            }
            0x2201 => {
                if !io.cpu_irqen && on(0x80) && io.cpu_irqfl {
                    io.cpu_irqcl = false;
                    self.irq_line = true;
                }
                if !io.chdma_irqen && on(0x20) && io.chdma_irqfl {
                    io.chdma_irqcl = false;
                    self.irq_line = true;
                }
                io.cpu_irqen = on(0x80);
                io.chdma_irqen = on(0x20);
            }
            0x2202 => {
                io.cpu_irqcl = on(0x80);
                io.chdma_irqcl = on(0x20);
                if io.cpu_irqcl {
                    io.cpu_irqfl = false;
                }
                if io.chdma_irqcl {
                    io.chdma_irqfl = false;
                }
                if !io.cpu_irqfl && !io.chdma_irqfl {
                    self.irq_line = false;
                }
            }
            0x2203 => io.crv = io.crv & 0xFF00 | value as u16,
            0x2204 => io.crv = io.crv & 0x00FF | (value as u16) << 8,
            0x2205 => io.cnv = io.cnv & 0xFF00 | value as u16,
            0x2206 => io.cnv = io.cnv & 0x00FF | (value as u16) << 8,
            0x2207 => io.civ = io.civ & 0xFF00 | value as u16,
            0x2208 => io.civ = io.civ & 0x00FF | (value as u16) << 8,
            0x2220 => (io.cbmode, io.cb) = (on(0x80), value & 7),
            0x2221 => (io.dbmode, io.db) = (on(0x80), value & 7),
            0x2222 => (io.ebmode, io.eb) = (on(0x80), value & 7),
            0x2223 => (io.fbmode, io.fb) = (on(0x80), value & 7),
            0x2224 => io.sbm = value & 0x1F,
            0x2226 => io.swen = on(0x80),
            0x2228 => io.bwp = value & 0x0F,
            0x2229 => io.siwp = value,
            0x2231..=0x2237 if self.write_shared(addr, value) => self.dma_at_once(m),
            _ => {}
        }
    }

    /// The chip's write to `$2200-$23FF`. Whether a plain transfer starts.
    fn write_chip(&mut self, addr: u32, value: u8) -> bool {
        let on = |bit: u8| value & bit != 0;
        let io = &mut self.io;
        let a = 0x2200 | addr & 0x1FF;
        match a {
            0x2209 => {
                io.cpu_irq = on(0x80);
                io.cpu_ivsw = on(0x40);
                io.cpu_nvsw = on(0x10);
                io.cmeg = value & 0x0F;
                if io.cpu_irq {
                    io.cpu_irqfl = true;
                    if io.cpu_irqen {
                        io.cpu_irqcl = false;
                        self.irq_line = true;
                    }
                }
            }
            0x220A => {
                if !io.sa1_irqen && on(0x80) && io.sa1_irqfl {
                    io.sa1_irqcl = false;
                }
                if !io.timer_irqen && on(0x40) && io.timer_irqfl {
                    io.timer_irqcl = false;
                }
                if !io.dma_irqen && on(0x20) && io.dma_irqfl {
                    io.dma_irqcl = false;
                }
                if !io.sa1_nmien && on(0x10) && io.sa1_nmifl {
                    io.sa1_nmicl = false;
                }
                io.sa1_irqen = on(0x80);
                io.timer_irqen = on(0x40);
                io.dma_irqen = on(0x20);
                io.sa1_nmien = on(0x10);
            }
            0x220B => {
                io.sa1_irqcl = on(0x80);
                io.timer_irqcl = on(0x40);
                io.dma_irqcl = on(0x20);
                io.sa1_nmicl = on(0x10);
                if io.sa1_irqcl {
                    io.sa1_irqfl = false;
                }
                if io.timer_irqcl {
                    io.timer_irqfl = false;
                }
                if io.dma_irqcl {
                    io.dma_irqfl = false;
                }
                if io.sa1_nmicl {
                    io.sa1_nmifl = false;
                }
            }
            0x220C => io.snv = io.snv & 0xFF00 | value as u16,
            0x220D => io.snv = io.snv & 0x00FF | (value as u16) << 8,
            0x220E => io.siv = io.siv & 0xFF00 | value as u16,
            0x220F => io.siv = io.siv & 0x00FF | (value as u16) << 8,
            0x2210 => (io.hvselb, io.ven, io.hen) = (on(0x80), on(0x02), on(0x01)),
            0x2211 => (self.vcounter, self.hcounter) = (0, 0),
            0x2212 => io.hcnt = io.hcnt & 0xFF00 | value as u16,
            0x2213 => io.hcnt = io.hcnt & 0x00FF | (value as u16) << 8,
            0x2214 => io.vcnt = io.vcnt & 0xFF00 | value as u16,
            0x2215 => io.vcnt = io.vcnt & 0x00FF | (value as u16) << 8,
            0x2225 => (io.sw46, io.cbm) = (on(0x80), value & 0x7F),
            0x2227 => io.cwen = on(0x80),
            0x222A => io.ciwp = value,
            0x2230 => {
                io.dmaen = on(0x80);
                io.dprio = on(0x40);
                io.cden = on(0x20);
                io.cdsel = on(0x10);
                io.dd = on(0x04);
                io.sd = value & 3;
                if !io.dmaen {
                    self.dma_line = 0;
                }
            }
            0x2231..=0x2237 => return self.write_shared(addr, value),
            0x2238 => io.dtc = io.dtc & 0xFF00 | value as u16,
            0x2239 => io.dtc = io.dtc & 0x00FF | (value as u16) << 8,
            0x223F => io.bbf = on(0x80),
            0x2240..=0x224F => {
                io.brf[(a & 15) as usize] = value;
                // The file's eighth and sixteenth make a line.
                if a & 7 == 7 && io.dmaen && io.cden && !io.cdsel {
                    self.character_line();
                }
            }
            0x2250 => {
                io.acm = on(0x02);
                io.md = on(0x01);
                if io.acm {
                    io.mr = 0;
                }
            }
            0x2251 => io.ma = io.ma & 0xFF00 | value as u16,
            0x2252 => io.ma = io.ma & 0x00FF | (value as u16) << 8,
            0x2253 => io.mb = io.mb & 0xFF00 | value as u16,
            0x2254 => {
                io.mb = io.mb & 0x00FF | (value as u16) << 8;
                let (a, b) = (io.ma as i16, io.mb as i16);
                if io.acm {
                    // A sum of products, forty bits wide.
                    io.mr = io.mr.wrapping_add((a as i32 * b as i32) as i64 as u64);
                    io.overflow = io.mr >> 40 != 0;
                    io.mr &= (1 << 40) - 1;
                    io.mb = 0;
                } else if !io.md {
                    io.mr = (a as i32 * b as i32) as u32 as u64;
                    io.mb = 0;
                } else {
                    if io.mb == 0 {
                        io.mr = 0;
                    } else {
                        // Signed by unsigned, rounding down, as bsnes
                        // works it out.
                        let divisor = io.mb as u32;
                        let dividend = (a as i32 as u32).wrapping_add(divisor * 65536);
                        let remainder = (dividend % divisor) as u16;
                        let quotient = (dividend / divisor).wrapping_sub(65536) as u16;
                        io.mr = (((remainder as u32) << 16) as i32 | quotient as i32) as i64 as u64;
                    }
                    io.ma = 0;
                    io.mb = 0;
                }
            }
            0x2258 => {
                io.hl = on(0x80);
                io.vb = value & 0x0F;
                if io.vb == 0 {
                    io.vb = 16;
                }
                if !io.hl {
                    io.vbit += io.vb;
                    io.va = io.va.wrapping_add(io.vbit as u32 >> 3);
                    io.vbit &= 7;
                }
            }
            0x2259 => io.va = io.va & 0xFF_FF00 | value as u32,
            0x225A => io.va = io.va & 0xFF_00FF | (value as u32) << 8,
            0x225B => {
                io.va = io.va & 0x00_FFFF | (value as u32) << 16;
                io.vbit = 0;
            }
            _ => {}
        }
        false
    }

    /// A byte for the reader of bits, from wherever its address is.
    fn bits_at(&self, m: &Pak, addr: u32) -> u8 {
        if in_rom(addr) {
            rom_chip(&self.io, m.rom, addr)
        } else if addr & 0x40_E000 == 0x00_6000 || addr & 0xF0_0000 == 0x40_0000 {
            bw(m.ram, addr).unwrap_or(0xFF)
        } else if addr & 0x40_F800 == 0 || addr & 0x40_F800 == 0x3000 {
            self.iram[addr as usize & 0x7FF]
        } else {
            0xFF
        }
    }

    /// The chip's read of `$2200-$23FF`.
    fn read_chip(&mut self, addr: u32, m: &Pak) -> u8 {
        let io = &self.io;
        let bits = |s: &Self| {
            let va = s.io.va;
            let three = [0, 1, 2].map(|i| s.bits_at(m, va.wrapping_add(i)) as u32);
            (three[0] | three[1] << 8 | three[2] << 16) >> s.io.vbit
        };
        match 0x2200 | addr & 0x1FF {
            0x2301 => {
                (io.sa1_irqfl as u8) << 7 | (io.timer_irqfl as u8) << 6 | (io.dma_irqfl as u8) << 5 | (io.sa1_nmifl as u8) << 4 | io.smeg
            }
            0x2302 => {
                self.io.hcr = self.hcounter >> 2;
                self.io.vcr = self.vcounter;
                self.io.hcr as u8
            }
            0x2303 => (io.hcr >> 8) as u8,
            0x2304 => io.vcr as u8,
            0x2305 => (io.vcr >> 8) as u8,
            a @ 0x2306..=0x230A => (io.mr >> ((a - 0x2306) * 8)) as u8,
            0x230B => (io.overflow as u8) << 7,
            0x230C => bits(self) as u8,
            0x230D => {
                let data = bits(self);
                let io = &mut self.io;
                if io.hl {
                    io.vbit += io.vb;
                    io.va = io.va.wrapping_add(io.vbit as u32 >> 3);
                    io.vbit &= 7;
                }
                (data >> 8) as u8
            }
            _ => 0xFF,
        }
    }

    // ---- The console's side ----

    /// The console's read, if the address is the cartridge's: `None`
    /// where nothing answers.
    pub fn read(&mut self, addr: u32, m: &mut Pak) -> Option<Option<u8>> {
        let a = addr & 0xFFFF;
        // The ROM is the chip's to change only at the console's vectors.
        let plain = match addr >> 16 {
            0x00..=0x3F | 0x80..=0xBF => !matches!(a, 0x2200..=0x23FF | 0x3000..=0x37FF | 0x6000..=0x7FFF | 0xFFE0..=0xFFEF),
            0x40..=0x4F => false,
            _ => true,
        };
        if !plain {
            // Nothing the console reads is changed by a chip that's
            // going round a loop.
            self.advance(m, false);
        }
        Some(match addr >> 16 {
            0x00..=0x3F | 0x80..=0xBF => match a {
                0x2200..=0x23FF => (a & 0x1FF == 0x100).then(|| {
                    let io = &self.io;
                    (io.cpu_irqfl as u8) << 7 | (io.cpu_ivsw as u8) << 6 | (io.chdma_irqfl as u8) << 5 | (io.cpu_nvsw as u8) << 4 | io.cmeg
                }),
                0x3000..=0x37FF => Some(self.iram[a as usize & 0x7FF]),
                0x6000..=0x7FFF => self.bw_read(a & 0x1FFF, m),
                0x8000..=0xFFFF => Some(rom_console(&self.io, m.rom, close_up(addr))),
                _ => return None,
            },
            0x40..=0x4F => self.bw_read(addr, m),
            0xC0..=0xFF => Some(rom_console(&self.io, m.rom, addr)),
            0x7E | 0x7F => return None,
            _ => None,
        })
    }

    fn bw_read(&mut self, at: u32, m: &mut Pak) -> Option<u8> {
        let at = self.bw_console(at);
        if self.char_dma {
            return Some(self.character(m.ram, at));
        }
        bw(m.ram, at)
    }

    /// The console's write: whether the address was the cartridge's.
    pub fn write(&mut self, addr: u32, value: u8, m: &mut Pak) -> bool {
        let a = addr & 0xFFFF;
        let chips = match addr >> 16 {
            0x00..=0x3F | 0x80..=0xBF => matches!(a, 0x2200..=0x23FF | 0x3000..=0x37FF | 0x6000..=0x7FFF),
            0x40..=0x4F => true,
            _ => false,
        };
        if chips {
            // A loop the chip is going round goes on round unless this
            // is something it reads, or one of the registers.
            let unread = match a {
                0x3000..=0x37FF if addr & 0x40_0000 == 0 => !self.spin.reads.iter().any(|r| r.0 == a & 0x7FF),
                0x2200..=0x23FF if addr & 0x40_0000 == 0 => false,
                _ => {
                    let at = self.bw_console(if addr & 0x40_0000 == 0 { a & 0x1FFF } else { addr });
                    let place = Self::bw_place(m.ram.len(), at);
                    !self.spin.bw.iter().any(|&read| read == u32::MAX || read == place)
                }
            };
            let whole = !(self.spin.found && unread);
            self.advance(m, whole);
            if whole {
                self.spin.clear();
            }
        }
        match addr >> 16 {
            0x00..=0x3F | 0x80..=0xBF => match a {
                0x2200..=0x23FF => self.write_console(addr, value, m),
                0x3000..=0x37FF => {
                    if self.io.siwp & 1 << (a >> 8 & 7) != 0 {
                        self.iram[a as usize & 0x7FF] = value;
                    }
                }
                0x6000..=0x7FFF => self.bw_write(a & 0x1FFF, value, m),
                0x8000..=0xFFFF => {}
                _ => return false,
            },
            0x40..=0x4F => self.bw_write(addr, value, m),
            0x7E | 0x7F => return false,
            _ => {}
        }
        true
    }

    fn bw_write(&mut self, at: u32, value: u8, m: &mut Pak) {
        let at = self.bw_console(at);
        if !self.protected(at) {
            bw_put(m.ram, at, value);
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        self.cpu.save_state(w);
        self.io.save(w);
        w.bytes(&self.iram[..]);
        w.u64(self.clock as u64);
        w.u32(self.queue.len() as u32);
        for &(clocks, mar, _) in &self.queue {
            w.u32(clocks);
            w.u32(mar);
        }
        w.u32(self.mar);
        w.u8(self.mdr);
        for v in [self.vector, self.hcounter, self.vcounter] {
            w.u16(v);
        }
        w.u8(self.dma_line);
        w.u32(self.dma_source);
        w.u32(self.dma_target);
        for v in [self.char_dma, self.irq_line, self.mid] {
            w.bool(v);
        }
        w.blob(&self.log);
        w.u8(self.phase);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.cpu = Cpu::load_state(r)?;
        self.io.load(r)?;
        r.bytes_into(&mut self.iram[..])?;
        // A step is two ticks: never further from the console than a
        // long transfer.
        self.clock = (r.u64()? as i64).clamp(-(1 << 24), 1 << 24);
        self.queue.clear();
        for _ in 0..r.u32()?.min(64) {
            let (clocks, mar) = (r.u32()?.min(1 << 16), r.u32()? & 0xFF_FFFF);
            self.queue.push_back((clocks, mar, shared(mar)));
        }
        self.queued = self.queue.iter().map(|q| q.0).sum();
        self.spin.clear();
        self.mar = r.u32()? & 0xFF_FFFF;
        self.class = shared(self.mar);
        self.mdr = r.u8()?;
        self.vector = r.u16()?;
        self.hcounter = r.u16()? % 2048;
        self.vcounter = r.u16()? % 512;
        self.dma_line = r.u8()? & 15;
        self.dma_source = r.u32()?;
        self.dma_target = r.u32()?;
        self.char_dma = r.bool()?;
        self.irq_line = r.bool()?;
        self.mid = r.bool()?;
        self.log.clear();
        self.log.extend_from_slice(r.blob()?);
        self.phase = r.u8()?.min(4);
        // What a file may not ask for: shifts past a register's width.
        self.io.dmasize = self.io.dmasize.min(5);
        self.io.dmacb = self.io.dmacb.min(2);
        self.io.bwp &= 0x0F;
        self.io.vbit &= 7;
        self.io.vb = self.io.vb.clamp(1, 16);
        self.io.sd &= 3;
        Ok(())
    }
}

/// The instructions the chip has lately run with nothing written, and the
/// loop they make if the processor came back to where it had been.
///
/// A program that waits for the console goes round a few instructions
/// reading a byte the console will write. Each time round is the same, so
/// only its time has to pass: the steps of each cycle, which are longer
/// while the console is at the same memory.
#[derive(Clone, Default)]
struct Spin {
    /// Before each instruction: the processor, the last byte on the
    /// chip's bus, and where in `areas` its cycles begin.
    insts: Vec<(Cpu, u8, u16)>,
    /// A part of each processor, to look through quickly.
    keys: Vec<u64>,
    /// What each cycle was at.
    areas: Vec<Area>,
    /// What was read of the memory the console can write, and the byte
    /// there: the chip's own memory by its place in it, and BW-RAM by its
    /// address with [`Self::BW`].
    reads: Vec<(u32, u8)>,
    /// Which bytes of BW-RAM were among them, or `u32::MAX` for any.
    bw: Vec<u32>,
    /// How many steps each instruction takes with the console at none of
    /// the shared memories or at one, by [`shared`]; and the most it can
    /// take.
    steps: Vec<([u16; 5], u16)>,
    /// The same for once round the loop.
    round: [u32; 5],
    /// Whether `insts` is a loop, and which of them is next.
    found: bool,
    at: usize,
    /// Whether the instruction about to run has been noted.
    looked: bool,
    /// Whether something was done that a loop gone round by the clock
    /// alone wouldn't do: a write, a register read, an interrupt.
    spoiled: bool,
    /// Whether instructions are being noted at all.
    on: bool,
    /// How many times running nothing was found, and how many
    /// instructions to let go by before looking again: a chip that's
    /// busy isn't asked at every one whether it's waiting.
    fails: u8,
    rest: u16,
    /// Never to look for a loop: what the tests compare the rest with.
    off: bool,
}

impl Spin {
    const BW: u32 = 1 << 31;

    fn clear(&mut self) {
        self.insts.clear();
        self.keys.clear();
        self.areas.clear();
        self.reads.clear();
        self.bw.clear();
        self.found = false;
        self.looked = false;
        self.spoiled = false;
        self.on = false;
    }

    /// What was noted came to nothing: whether to leave off looking for
    /// a while.
    fn fail(&mut self) -> bool {
        self.clear();
        self.fails = (self.fails + 1).min(8);
        if self.fails > 3 {
            self.rest = 1 << self.fails;
        }
        self.rest > 0
    }

    /// Where in `areas` an instruction's cycles end.
    fn end(&self, i: usize) -> usize {
        self.insts.get(i + 1).map_or(self.areas.len(), |next| next.2 as usize)
    }

    /// A cycle the processor went through.
    #[inline(always)]
    fn cycle(&mut self, area: Area) {
        if !self.on {
            return;
        }
        if self.areas.len() < 256 {
            self.areas.push(area);
        } else {
            self.spoiled = true;
        }
    }

    /// A byte read from memory the console can write.
    #[inline(always)]
    fn read(&mut self, at: u32, value: u8) {
        if !self.on || self.reads.iter().any(|r| r.0 == at) {
            return;
        }
        if self.reads.len() < 16 {
            self.reads.push((at, value));
        } else {
            self.spoiled = true;
        }
    }

    /// A byte read from BW-RAM, at one of the chip's addresses, and
    /// which byte of the memory that is.
    fn read_bw(&mut self, addr: u32, value: u8, place: u32) {
        self.read(addr & 0xFF_FFFF | Self::BW, value);
        if !self.bw.contains(&place) {
            self.bw.push(place);
        }
    }
}

/// One run at the instruction under way: the processor's bus.
struct Run<'a, 'b> {
    s: &'a mut Sa1,
    m: &'a mut Pak<'b>,
    /// Whether this look at the interrupts found an NMI.
    nmi_now: bool,
    /// The cycles so far, and the first one's byte: the instruction.
    calls: u32,
    opcode: u8,
}

impl Run<'_, '_> {
    /// Do one thing that mustn't be done twice, or take its result from
    /// the record: nothing at all once the chip is ahead of the console,
    /// when the rest of this run is thrown away.
    #[inline(always)]
    fn once(&mut self, f: impl FnOnce(&mut Self) -> u8) -> u8 {
        if self.s.at < self.s.log.len() {
            self.s.at += 1;
            return self.s.log[self.s.at - 1];
        }
        if self.s.ahead {
            return 0;
        }
        let v = f(self);
        self.s.log.push(v);
        self.s.at += 1;
        v
    }

    /// Two ticks of the console's clock: where the chip stops if that
    /// puts it ahead.
    #[inline(always)]
    fn step(&mut self) {
        self.cycle(Area::None, |_| 0);
    }

    /// Whether the console is at BW-RAM too.
    fn bw_shared(&mut self) -> bool {
        self.once(|r| in_bw(r.s.mar) as u8) != 0
    }

    /// Whether the console is at the chip's own memory too.
    fn iram_shared(&mut self) -> bool {
        self.once(|r| (r.s.mar & 0x40_F800 == 0x00_3000) as u8) != 0
    }

    /// One of the chip's cycles: a step, more steps where the console is
    /// at the same memory, and then `f`. The whole cycle is one thing in
    /// the record; one cut short after a step goes on from the step after
    /// it, which is asked about only then, as the console's bus is by
    /// then.
    #[inline(always)]
    fn cycle(&mut self, area: Area, f: impl FnOnce(&mut Self) -> u8) -> u8 {
        let s = &mut *self.s;
        if s.at < s.log.len() {
            s.at += 1;
            return s.log[s.at - 1];
        }
        if s.ahead {
            return 0;
        }
        let mut phase = std::mem::take(&mut s.phase);
        loop {
            let step = match (area, phase) {
                (_, 0) | (Area::Bw, 1) => true,
                (Area::Rom | Area::Jump, 1) => s.class & AT_ROM != 0,
                (Area::Bw, 2 | 3) => s.class & AT_BW != 0,
                (Area::Iram, 1 | 2) => s.class & AT_IRAM != 0,
                _ => break,
            };
            phase += 1;
            if step {
                s.clock += 2;
                s.timer();
                if !s.behind() {
                    s.phase = phase;
                    s.ahead = true;
                    return 0;
                }
            }
        }
        let v = f(self);
        self.s.log.push(v);
        self.s.at += 1;
        self.s.spin.cycle(area);
        v
    }

    /// A plain transfer, begun by the write the processor is in the
    /// middle of.
    fn dma(&mut self) {
        let base = self.s.at;
        loop {
            let kind = self.once(|r| {
                let io = &mut r.s.io;
                let more = io.dtc != 0;
                io.dtc = io.dtc.wrapping_sub(1);
                if !more {
                    return 0xFF;
                }
                r.s.dma_next();
                r.s.io.sd | (r.s.io.dd as u8) << 2
            });
            if kind == 0xFF {
                break;
            }
            match kind {
                // ROM to BW-RAM.
                4 => {
                    self.step();
                    self.step();
                    for _ in 0..2 {
                        if self.bw_shared() {
                            self.step();
                        }
                    }
                }
                // ROM to the chip's memory.
                0 => {
                    self.step();
                    if self.once(|r| (r.s.mar & 0x40_F800 == 0x00_3000 || in_rom(r.s.mar)) as u8) != 0 {
                        self.step();
                    }
                    if self.iram_shared() {
                        self.step();
                    }
                }
                // Between BW-RAM and the chip's memory.
                1 | 6 => {
                    self.step();
                    self.step();
                    if self.once(|r| (r.s.mar & 0x40_E000 == 0x00_6000 || r.s.mar & 0xF0_0000 == 0x40_0000 || r.s.mar & 0x40_F800 == 0x00_3000) as u8) != 0 {
                        self.step();
                    }
                    if self.bw_shared() {
                        self.step();
                    }
                }
                _ => {}
            }
            self.once(|r| {
                r.s.dma_byte(kind, r.m);
                0
            });
            if self.s.ahead {
                return;
            }
            // A byte moved is behind it: a long transfer isn't gone
            // through again from its start.
            self.s.log.truncate(base);
            self.s.at = base;
        }
        self.once(|r| {
            r.s.dma_end();
            0
        });
    }

    /// What the chip does next: an idle step while the console holds it,
    /// or an instruction, or an interrupt taken.
    fn unit(mut self, cpu: &mut Cpu) {
        let halted = cpu.stopped || cpu.waiting;
        let instruction = !halted && !cpu.interrupt_due();
        cpu.step(&mut self);
        if !instruction {
            return;
        }
        // The program going somewhere else in the ROM costs a step, and a
        // branch does when it lands on an odd address.
        let pc = (cpu.pbr as u32) << 16 | cpu.pc as u32;
        let jumped = match self.opcode {
            0x4C | 0x5C | 0x6C | 0x7C | 0xDC | 0x20 | 0x22 | 0xFC | 0x40 | 0x60 | 0x6B => true,
            0x80 | 0x82 => pc & 1 != 0,
            0x10 | 0x30 | 0x50 | 0x70 | 0x90 | 0xB0 | 0xD0 | 0xF0 => self.calls > 2 && pc & 1 != 0,
            _ => false,
        };
        if jumped && in_rom(pc) {
            self.cycle(Area::Jump, |_| 0);
        }
    }
}

/// What a cycle is at, which says how many steps it may take.
#[derive(Clone, Copy, PartialEq)]
enum Area {
    Io,
    Rom,
    Bw,
    Iram,
    /// Nothing, or no memory at all: one step.
    None,
    /// The step a jump within the ROM costs, and no memory.
    Jump,
}

impl Area {
    /// Where one of the chip's addresses is.
    fn of(addr: u32) -> Self {
        if addr & 0x40_FE00 == 0x00_2200 {
            Area::Io
        } else if in_rom(addr) {
            Area::Rom
        } else if addr & 0x40_E000 == 0x00_6000 || addr & 0xE0_0000 == 0x40_0000 || addr & 0xF0_0000 == 0x60_0000 {
            Area::Bw
        } else if addr & 0x40_F800 == 0 || addr & 0x40_F800 == 0x3000 {
            Area::Iram
        } else {
            Area::None
        }
    }
}

impl wdc65816::Bus for Run<'_, '_> {
    fn read(&mut self, addr: u32) -> u8 {
        let area = Area::of(addr);
        let v = self.cycle(area, |r| {
            let (s, m) = (&mut *r.s, &*r.m);
            s.mdr = match area {
                Area::Io => {
                    s.spin.spoiled = true;
                    s.read_chip(addr, m)
                }
                Area::Rom => rom_chip(&s.io, m.rom, addr),
                Area::Bw => {
                    let value = s.bw_chip(m.ram, addr);
                    if s.spin.on {
                        let place = s.bw_chip_place(m.ram.len(), addr);
                        s.spin.read_bw(addr, value, place);
                    }
                    value
                }
                Area::Iram => {
                    let value = s.iram[addr as usize & 0x7FF];
                    s.spin.read(addr & 0x7FF, value);
                    value
                }
                Area::None | Area::Jump => {
                    s.spin.spoiled = true;
                    s.mdr
                }
            };
            s.mdr
        });
        if self.calls == 0 {
            self.opcode = v;
        }
        self.calls += 1;
        v
    }

    fn write(&mut self, addr: u32, value: u8) {
        self.calls += 1;
        let area = Area::of(addr);
        let dma = self.cycle(area, |r| {
            let (s, m) = (&mut *r.s, &mut *r.m);
            s.mdr = value;
            match area {
                Area::Io => {
                    s.spin.spoiled = true;
                    return s.write_chip(addr, value) as u8;
                }
                // A byte written over itself, as a call made every time
                // round a loop writes where it returns to, changes
                // nothing: it's as good as read.
                Area::Bw if s.spin.on => {
                    let was = s.bw_chip(m.ram, addr);
                    s.bw_chip_put(m.ram, addr, value);
                    if s.bw_chip(m.ram, addr) == was {
                        let place = s.bw_chip_place(m.ram.len(), addr);
                        s.spin.read_bw(addr, was, place);
                    } else {
                        s.spin.spoiled = true;
                    }
                }
                Area::Bw => s.bw_chip_put(m.ram, addr, value),
                Area::Iram => {
                    let at = addr as usize & 0x7FF;
                    let was = s.iram[at];
                    if s.io.ciwp & 1 << (addr >> 8 & 7) != 0 {
                        s.iram[at] = value;
                    }
                    if s.iram[at] == was {
                        s.spin.read(at as u32, was);
                    } else {
                        s.spin.spoiled = true;
                    }
                }
                Area::Rom | Area::None | Area::Jump => s.spin.spoiled = true,
            }
            0
        });
        if dma != 0 {
            self.dma();
        }
    }

    fn idle(&mut self) {
        self.calls += 1;
        self.step();
    }

    fn nmi(&mut self) -> bool {
        self.nmi_now = self.once(|r| {
            let io = &mut r.s.io;
            let seen = io.sa1_nmi && !io.sa1_nmicl;
            if seen {
                io.sa1_nmifl = true;
                io.sa1_nmicl = true;
                r.s.vector = io.cnv;
                r.s.spin.spoiled = true;
            }
            seen as u8
        }) != 0;
        self.nmi_now
    }

    /// Asked only with interrupts let through, and after [`Self::nmi`].
    fn irq(&mut self) -> bool {
        if self.nmi_now {
            return false;
        }
        self.once(|r| {
            let io = &mut r.s.io;
            if io.timer_irqen && !io.timer_irqcl {
                io.timer_irqfl = true;
            } else if io.dma_irqen && !io.dma_irqcl {
                io.dma_irqfl = true;
            } else if io.sa1_irq && !io.sa1_irqcl {
                io.sa1_irqfl = true;
            } else {
                return 0;
            }
            r.s.vector = io.civ;
            r.s.spin.spoiled = true;
            1
        }) != 0
    }

    fn vector(&mut self, _nmi: bool) -> Option<u16> {
        Some(self.once(|r| r.s.vector as u8) as u16 | (self.once(|r| (r.s.vector >> 8) as u8) as u16) << 8)
    }

    fn halts_polled(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chip let out of reset at `program`, at `$00:8000`, with 8 KiB of
    /// BW-RAM, and both open to its writes.
    fn chip(program: &[u8]) -> (Sa1, Vec<u8>, Vec<u8>) {
        let mut rom = vec![0xEA; 0x20_0000];
        rom[..program.len()].copy_from_slice(program);
        let mut ram = vec![0; 0x2000];
        let mut sa1 = Sa1::new(false);
        for (addr, value) in [(0x2203, 0x00), (0x2204, 0x80), (0x2200, 0x00)] {
            sa1.write(addr, value, &mut Pak { rom: &rom, ram: &mut ram });
        }
        sa1.io.ciwp = 0xFF;
        sa1.io.cwen = true;
        (sa1, rom, ram)
    }

    fn state(sa1: &Sa1) -> Vec<u8> {
        let mut w = StateWriter::new();
        sa1.save_state(&mut w);
        w.into_bytes()
    }

    /// `LDA #$80; STA $2230; LDA #$10; STA $2238; STZ $2239; STZ $2232;
    /// LDA #$80; STA $2233; STZ $2234; STZ $2235; LDA #$31; STA $2236`:
    /// sixteen bytes from the ROM's start to `$3100`. Then `JSR` to an
    /// `INC $10; RTS`, `STA $6000`, and `STP`.
    const TRANSFER: [u8; 43] = [
        0xA9, 0x80, 0x8D, 0x30, 0x22, 0xA9, 0x10, 0x8D, 0x38, 0x22, 0x9C, 0x39, 0x22, 0x9C, 0x32, 0x22, 0xA9, 0x80, 0x8D, 0x33,
        0x22, 0x9C, 0x34, 0x22, 0x9C, 0x35, 0x22, 0xA9, 0x31, 0x8D, 0x36, 0x22, 0x20, 0x28, 0x80, 0x8D, 0x00, 0x60, 0xDB, 0xEA,
        0xE6, 0x10, 0x60,
    ];

    #[test]
    fn a_program_and_a_transfer_reach_all_three_memories() {
        let (mut sa1, rom, mut ram) = chip(&TRANSFER);
        sa1.go(2000, 0, &mut Pak { rom: &rom, ram: &mut ram });
        assert_eq!(sa1.iram[0x100..0x110], rom[..16]);
        assert_eq!(sa1.iram[0x10], 1, "the subroutine ran");
        assert_eq!(ram[0], 0x31, "BW-RAM's first block is at $6000");
        assert!(sa1.cpu.stopped);
        assert!(sa1.io.dma_irqfl, "the transfer said it was done");
        assert_eq!(sa1.read(0x00_3110, &mut Pak { rom: &rom, ram: &mut ram }), Some(Some(0)), "and went no further");
    }

    #[test]
    fn stopping_at_every_step_changes_nothing() {
        let (mut whole, rom, mut ram) = chip(&TRANSFER);
        whole.go(600, 0, &mut Pak { rom: &rom, ram: &mut ram });
        for piece in [2, 3, 5, 8] {
            let (mut pieces, rom, mut ram2) = chip(&TRANSFER);
            let mut left = 600;
            while left > 0 {
                let n = piece.min(left);
                pieces.go(n, 0, &mut Pak { rom: &rom, ram: &mut ram2 });
                left -= n;
            }
            assert_eq!(state(&pieces), state(&whole), "in pieces of {piece}");
            assert_eq!(ram2, ram);
        }
    }

    #[test]
    fn time_kept_and_caught_up_later_changes_nothing() {
        let (mut each, rom, mut ram) = chip(&TRANSFER);
        let (mut late, _, mut ram2) = chip(&TRANSFER);
        for i in 0..200u64 {
            // The console at the ROM, at the chip's memory, and elsewhere.
            let (clocks, mar) = (2 + i % 4 * 2, [0x00_8000, 0x00_3000, 0x7E_0000][i as usize % 3]);
            each.go(clocks, mar, &mut Pak { rom: &rom, ram: &mut ram });
            late.run(clocks, mar, &mut Pak { rom: &rom, ram: &mut ram2 });
        }
        assert!(!late.queue.is_empty());
        late.catch_up(&mut Pak { rom: &rom, ram: &mut ram2 });
        assert!(each.cpu.stopped);
        assert_eq!(state(&late), state(&each));
        assert_eq!(ram2, ram);
    }

    /// `LDA $3000; BEQ` back to it; then `STA $3001` and `STP`: a wait
    /// for the console to write something. With `call`, the loop begins
    /// with a `JSR` to an `RTS`.
    fn wait(call: bool) -> Vec<u8> {
        let mut program = vec![0xAD, 0x00, 0x30, 0xF0, 0xFB, 0x8D, 0x01, 0x30, 0xDB];
        if call {
            program.splice(..0, [0x20, 0x10, 0x80]);
            program[7] = 0xF8;
            program.resize(0x11, 0xEA);
            program[0x10] = 0x60;
        }
        program
    }

    /// The console going about its work beside two chips, one of which
    /// never looks for a loop: its time in pieces with its bus at one
    /// memory and another, a look at the IRQ line or a read of the chip's
    /// memory after each, and `poke` written once `at` pieces have gone.
    /// The two are the same, to the tick, all the way. Given back with
    /// whether the first was still in its loop at the end.
    fn beside(program: &[u8], pieces: usize, at: usize, poke: (u32, u8)) -> (Sa1, Sa1, bool) {
        // The console may write the chip's memory too.
        beside_with(program, pieces, at, poke, |sa1| sa1.io.siwp = 0xFF)
    }

    /// [`beside`], with each chip set up by `set` first.
    fn beside_with(program: &[u8], pieces: usize, at: usize, poke: (u32, u8), set: impl Fn(&mut Sa1)) -> (Sa1, Sa1, bool) {
        let (mut quick, rom, mut ram) = chip(program);
        let (mut plain, _, mut ram2) = chip(program);
        plain.spin.off = true;
        set(&mut quick);
        set(&mut plain);
        let mut found = false;
        for i in 0..pieces {
            let clocks = [6, 8, 6, 12, 8, 8, 40, 6, 8, 2, 6, 8, 300][i % 13];
            let mar = [0x00_8000, 0x7E_0000, 0x00_8001, 0x00_3010, 0xC0_0000, 0x00_6000, 0x7E_0001][i % 7];
            for (sa1, ram) in [(&mut quick, &mut ram), (&mut plain, &mut ram2)] {
                let m = &mut Pak { rom: &rom, ram };
                sa1.run(clocks, mar, m);
                match i % 3 {
                    0 => assert!(!sa1.irq(m)),
                    1 => assert_eq!(sa1.read(0x00_3040, m), Some(Some(0))),
                    _ => {}
                }
                if i == at {
                    sa1.write(poke.0, poke.1, m);
                }
            }
            found |= quick.spin.found;
            if i % 5 == 0 || i == at {
                let (mut a, mut b, mut ram_a, mut ram_b) = (quick.clone(), plain.clone(), ram.clone(), ram2.clone());
                a.catch_up(&mut Pak { rom: &rom, ram: &mut ram_a });
                b.catch_up(&mut Pak { rom: &rom, ram: &mut ram_b });
                assert!(state(&a) == state(&b), "after {i} pieces");
                assert_eq!(ram_a, ram_b);
            }
        }
        assert!(found, "the loop was seen");
        let still = quick.spin.found;
        quick.catch_up(&mut Pak { rom: &rom, ram: &mut ram });
        plain.catch_up(&mut Pak { rom: &rom, ram: &mut ram2 });
        assert!(state(&quick) == state(&plain));
        (quick, plain, still)
    }

    #[test]
    fn a_wait_for_the_console_goes_by_the_clock_alone() {
        for call in [false, true] {
            // What the loop waits for is written, and it ends there.
            let (quick, plain, still) = beside(&wait(call), 400, 250, (0x00_3000, 0x5A));
            assert!(quick.cpu.stopped && plain.cpu.stopped);
            assert_eq!(quick.iram[1], 0x5A);
            assert!(!still);
            // Something else is written, and it goes on round.
            let (quick, plain, still) = beside(&wait(call), 400, 250, (0x00_3040, 0));
            assert!(!quick.cpu.stopped && !plain.cpu.stopped);
            assert!(still, "nothing the loop reads was changed");
            // A register is written: the console's interrupt, which the
            // loop is left for.
            let (quick, _, _) = beside(&wait(call), 400, 250, (0x00_2200, 0x80));
            assert!(quick.io.sa1_irq);
        }
    }

    #[test]
    fn a_loop_that_changes_something_is_run_for_real() {
        // `INC $3002; BRA` back to it: a count the console might read.
        let (mut sa1, rom, mut ram) = chip(&[0xEE, 0x02, 0x30, 0x80, 0xFB]);
        let m = &mut Pak { rom: &rom, ram: &mut ram };
        for _ in 0..50 {
            sa1.run(40, 0x7E_0000, m);
            assert!(!sa1.irq(m));
            assert!(!sa1.spin.found);
        }
        // Six steps for the INC and three for the branch, a thousand in all.
        assert_eq!(sa1.read(0x00_3002, m), Some(Some(111)));
    }

    #[test]
    fn a_state_saved_in_a_wait_goes_on_the_same() {
        let (mut sa1, rom, mut ram) = chip(&wait(true));
        sa1.io.siwp = 0xFF;
        let m = &mut Pak { rom: &rom, ram: &mut ram };
        for i in 0..60 {
            sa1.run(10, [0x00_8000, 0x7E_0000][i % 2], m);
            sa1.irq(m);
        }
        assert!(sa1.spin.found && sa1.queued > 0, "in the loop, with time still to go through: {} {} {}", sa1.spin.found, sa1.clock, sa1.queued);
        let mut other = Sa1::new(false);
        other.load_state(&mut StateReader::new(&state(&sa1))).unwrap();
        assert!(!other.spin.found);
        for sa1 in [&mut sa1, &mut other] {
            sa1.run(500, 0x7E_0000, m);
            sa1.write(0x00_3000, 1, m);
            sa1.go(100, 0x7E_0000, m);
            assert!(sa1.cpu.stopped);
        }
        assert_eq!(state(&other), state(&sa1));
    }

    #[test]
    fn memory_the_console_is_at_too_costs_a_step_more() {
        // NOPs: a fetch and an idle step each.
        let (mut alone, rom, mut ram) = chip(&[]);
        alone.go(13, 0x7E_0000, &mut Pak { rom: &rom, ram: &mut ram });
        assert_eq!(alone.cpu.pc, 0x8003);
        let (mut shared, rom, mut ram) = chip(&[]);
        shared.go(13, 0x00_8000, &mut Pak { rom: &rom, ram: &mut ram });
        assert_eq!(shared.cpu.pc, 0x8002);
    }

    #[test]
    fn a_jump_within_the_rom_costs_a_step() {
        // JMP $8003: three fetches and the step, so the NOP after it
        // hasn't finished by the sixth step.
        let (mut sa1, rom, mut ram) = chip(&[0x4C, 0x03, 0x80]);
        sa1.go(11, 0x7E_0000, &mut Pak { rom: &rom, ram: &mut ram });
        assert_eq!(sa1.cpu.pc, 0x8003);
    }

    #[test]
    fn wai_ends_on_the_consoles_nmi_at_the_vector_in_the_register() {
        let (mut sa1, rom, mut ram) = chip(&[0xCB]);
        let m = &mut Pak { rom: &rom, ram: &mut ram };
        sa1.go(100, 0, m);
        assert!(sa1.cpu.waiting);
        assert_eq!(sa1.cpu.pc, 0x8001);
        for (addr, value) in [(0x2205, 0x10), (0x2206, 0x80), (0x2200, 0x10)] {
            sa1.write(addr, value, m);
        }
        sa1.go(40, 0, m);
        assert!(!sa1.cpu.waiting);
        assert!((0x8010..0x8020).contains(&sa1.cpu.pc), "at {:04X}", sa1.cpu.pc);
        assert!(sa1.io.sa1_nmifl);
        // The return address is on the stack, in the chip's own memory.
        assert_eq!(sa1.iram[0x1FE..0x200], [0x01, 0x80]);
    }

    #[test]
    fn the_console_holds_the_chip_with_two_bits() {
        let (mut sa1, rom, mut ram) = chip(&[]);
        let m = &mut Pak { rom: &rom, ram: &mut ram };
        sa1.go(41, 0, m);
        let at = sa1.cpu.pc;
        assert_eq!(at, 0x800A);
        sa1.write(0x2200, 0x40, m);
        sa1.go(400, 0, m);
        assert!(sa1.cpu.pc <= at + 1, "ready held low: nothing runs");
        // Reset held and let go: from the vector again.
        sa1.write(0x2200, 0x20, m);
        sa1.write(0x2200, 0x00, m);
        sa1.go(10, 0, m);
        assert_eq!(sa1.cpu.pc, 0x8002);
    }

    #[test]
    fn the_timer_counts_many_steps_at_once_as_it_counts_each() {
        for linear in [false, true] {
            let mut at_once = Sa1::new(false);
            at_once.io.hvselb = linear;
            let mut each = at_once.clone();
            for steps in [1, 5, 681, 682, 683, 1023, 1024, 100_000, 178_683] {
                at_once.count(steps);
                for _ in 0..steps {
                    each.timer();
                }
                assert_eq!((at_once.hcounter, at_once.vcounter), (each.hcounter, each.vcounter), "{steps} steps");
            }
            assert_ne!((each.hcounter, each.vcounter), (0, 0));
        }
        // A held chip goes through a stretch at once, or step by step.
        let (mut whole, rom, mut ram) = chip(&[]);
        let m = &mut Pak { rom: &rom, ram: &mut ram };
        whole.write(0x2200, 0x40, m);
        let mut pieces = whole.clone();
        whole.go(40_002, 0, m);
        for i in 0..10_000 {
            pieces.go([1, 2, 5][i % 3] + (i == 0) as u64 * 13_337, 0, m);
        }
        assert!(state(&pieces) == state(&whole));
    }

    #[test]
    fn the_timer_says_how_far_off_its_next_stop_is() {
        // Each way of setting it, from a few places: counted step by step
        // until the flag goes up.
        for (hen, ven, hcnt, vcnt) in [(true, false, 100, 0), (false, true, 0, 37), (true, true, 300, 261), (true, false, 0, 0), (false, true, 0, 0)] {
            for start in [0u32, 1, 49, 50, 51, 681, 682, 30_000, 178_000] {
                let mut sa1 = Sa1::new(false);
                (sa1.io.hen, sa1.io.ven, sa1.io.hcnt, sa1.io.vcnt) = (hen, ven, hcnt, vcnt);
                for _ in 0..start {
                    sa1.timer();
                }
                sa1.io.timer_irqfl = false;
                let said = sa1.until_stop().unwrap();
                let mut steps = 0;
                while !sa1.io.timer_irqfl {
                    sa1.timer();
                    steps += 1;
                }
                assert_eq!(said, steps, "{hen} {ven} {hcnt} {vcnt} from {start}");
            }
        }
        // One set to a place it never comes to, and one that isn't set.
        let mut sa1 = Sa1::new(false);
        assert_eq!(sa1.until_stop(), None);
        (sa1.io.ven, sa1.io.vcnt) = (true, 400);
        assert_eq!(sa1.until_stop(), None);
    }

    #[test]
    fn a_wait_goes_by_the_clock_between_the_timers_stops() {
        // `LDA #$01; STA $2210` sets the timer to stop once a line, and
        // `LDA #$40; STA $220A` to interrupt when it does; `CLI`, and the
        // wait. The interrupt's routine, at `$8030`, is `INC $3010`, the
        // request taken back with `LDA #$40; STA $220B`, and `RTI`.
        let mut program = vec![0xA9, 0x01, 0x8D, 0x10, 0x22, 0xA9, 0x40, 0x8D, 0x0A, 0x22, 0x58];
        program.resize(0x20, 0xEA);
        program.extend([0xAD, 0x00, 0x30, 0xF0, 0xFB, 0x8D, 0x01, 0x30, 0xDB]);
        program.resize(0x30, 0xEA);
        program.extend([0xEE, 0x10, 0x30, 0xA9, 0x40, 0x8D, 0x0B, 0x22, 0xA9, 0x00, 0x40]);
        let poke = |sa1: &mut Sa1| {
            (sa1.io.civ, sa1.io.siwp, sa1.io.hcnt) = (0x8030, 0xFF, 100);
        };
        let (quick, plain, _) = beside_with(&program, 1800, 1700, (0x00_3000, 0x5A), poke);
        assert!(quick.cpu.stopped && plain.cpu.stopped);
        assert!(quick.iram[0x10] > 3, "the timer interrupted the wait, {} times", quick.iram[0x10]);
    }

    #[test]
    fn a_halted_chip_sleeps_to_the_tick() {
        // `CLI; WAI; INC $3010; BRA` back to the `WAI`, with the timer
        // stopping once a line and its routine at `$8030` taking the
        // request back: `LDA #$40; STA $220B; RTI`.
        let mut program = vec![0xA9, 0x01, 0x8D, 0x10, 0x22, 0xA9, 0x40, 0x8D, 0x0A, 0x22, 0x58, 0xCB, 0xEE, 0x10, 0x30, 0x80, 0xFA];
        program.resize(0x30, 0xEA);
        program.extend([0xA9, 0x40, 0x8D, 0x0B, 0x22, 0x40]);
        let (mut whole, rom, mut ram) = chip(&program);
        (whole.io.civ, whole.io.hcnt) = (0x8030, 100);
        let mut pieces = whole.clone();
        let m = &mut Pak { rom: &rom, ram: &mut ram };
        // The console's NMI wakes it as well, part of the way through.
        for (clocks, nmi) in [(40_000, true), (30_000, false)] {
            whole.go(clocks, 0x7E_0000, m);
            for i in 0..clocks / 10 {
                pieces.go([1, 2, 5, 9, 33][i as usize % 5], 0x7E_0000, m);
            }
            assert!(state(&pieces) == state(&whole));
            if nmi {
                whole.io.cnv = 0x8030;
                pieces.io.cnv = 0x8030;
                whole.write(0x2200, 0x10, m);
                pieces.write(0x2200, 0x10, m);
            }
        }
        assert!(whole.iram[0x10] > 20, "woken once a line: {}", whole.iram[0x10]);
    }

    #[test]
    fn a_wait_with_its_stack_in_bw_ram_goes_by_the_clock_too() {
        // `LDX #$FF; TXS` won't do in emulation mode, so: `CLC; XCE;
        // LDX #$6FFF; TXS` with wide index registers, then the wait.
        let mut program = vec![0x18, 0xFB, 0xC2, 0x10, 0xA2, 0xFF, 0x6F, 0x9A, 0xE2, 0x30, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA, 0xEA];
        // At $8010: `JSR $8020; LDA $3000; BEQ` back; `STA $3001; STP`.
        program.extend([0x20, 0x20, 0x80, 0xAD, 0x00, 0x30, 0xF0, 0xF8, 0x8D, 0x01, 0x30, 0xDB]);
        program.resize(0x21, 0xEA);
        program[0x20] = 0x60;
        let (quick, plain, _) = beside(&program, 400, 250, (0x00_3000, 0x5A));
        assert!(quick.cpu.stopped && plain.cpu.stopped);
        assert_eq!(quick.cpu.s, 0x6FFF);
    }

    #[test]
    fn arithmetic() {
        let (mut sa1, rom, mut ram) = chip(&[]);
        let m = &Pak { rom: &rom, ram: &mut ram };
        let result = |sa1: &mut Sa1| (0..5).map(|i| sa1.read_chip(0x2306 + i, m) as u64).rev().fold(0, |n, b| n << 8 | b);
        let give = |sa1: &mut Sa1, control: u8, a: i16, b: u16| {
            sa1.write_chip(0x2250, control);
            for (addr, value) in [(0x2251, a as u8), (0x2252, (a >> 8) as u8), (0x2253, b as u8), (0x2254, (b >> 8) as u8)] {
                sa1.write_chip(addr, value);
            }
        };
        give(&mut sa1, 0, -3, 7);
        assert_eq!(result(&mut sa1), 0xFFFF_FFEB, "a signed product, 32 bits");
        give(&mut sa1, 1, -7, 2);
        assert_eq!(result(&mut sa1), 0x0001_FFFC, "a quotient rounded down, and what is left over");
        give(&mut sa1, 1, 7, 0);
        assert_eq!(result(&mut sa1), 0, "nothing by nothing");
        // A sum of products runs over at forty bits.
        give(&mut sa1, 2, 0x7FFF, 0x7FFF);
        assert_eq!(result(&mut sa1), 0x3FFF_0001);
        for _ in 0..1023 {
            for (addr, value) in [(0x2253, 0xFF), (0x2254, 0x7F)] {
                sa1.write_chip(addr, value);
            }
        }
        assert_eq!(sa1.read_chip(0x230B, m), 0);
        for (addr, value) in [(0x2253, 0xFF), (0x2254, 0x7F)] {
            sa1.write_chip(addr, value);
        }
        assert_eq!(sa1.read_chip(0x230B, m), 0x80);
        assert_eq!(result(&mut sa1), (0x3FFF_0001u64 * 1025) & 0xFF_FFFF_FFFF);
    }

    #[test]
    fn the_reader_of_bits_goes_on_by_as_many_as_asked() {
        let (mut sa1, rom, mut ram) = chip(&[0x21, 0x43, 0x65, 0x87]);
        let m = &Pak { rom: &rom, ram: &mut ram };
        for (addr, value) in [(0x2259, 0x00), (0x225A, 0x80), (0x225B, 0x00)] {
            sa1.write_chip(addr, value);
        }
        let word = |sa1: &mut Sa1| sa1.read_chip(0x230C, m) as u16 | (sa1.read_chip(0x230D, m) as u16) << 8;
        assert_eq!(word(&mut sa1), 0x4321);
        // Four bits on, at the write.
        sa1.write_chip(0x2258, 0x04);
        assert_eq!(word(&mut sa1), 0x5432);
        // Twelve bits on at each read of the high byte.
        sa1.write_chip(0x2258, 0x8C);
        assert_eq!(word(&mut sa1), 0x5432);
        assert_eq!(word(&mut sa1), 0x8765);
    }

    #[test]
    fn the_console_reads_a_bitmap_as_characters() {
        let (mut sa1, rom, mut ram) = chip(&[]);
        // Eight pixels of color 1, two bits each, then eight of color 2.
        ram[..4].copy_from_slice(&[0x55, 0x55, 0xAA, 0xAA]);
        let m = &mut Pak { rom: &rom, ram: &mut ram };
        sa1.write_chip(0x2230, 0xB0);
        for (addr, value) in [(0x2231, 0x02), (0x2232, 0x00), (0x2233, 0x00), (0x2234, 0x40), (0x2235, 0x00), (0x2236, 0x30)] {
            sa1.write(addr, value, m);
        }
        assert_eq!(sa1.read(0x00_2300, m), Some(Some(0x20)), "the console is told");
        let four: Vec<u8> = (0..4).map(|i| sa1.read(0x40_0000 + i, m).unwrap().unwrap()).collect();
        assert_eq!(four, [0xFF, 0x00, 0x00, 0xFF], "two planes of the first line, then of the second");
        sa1.write(0x2231, 0x82, m);
        assert_eq!(sa1.read(0x40_0000, m), Some(Some(0x55)), "and the bitmap itself when it's over");
    }

    #[test]
    fn the_rom_is_four_quarters_and_the_vectors_can_be_the_chips() {
        let (mut sa1, mut rom, mut ram) = chip(&[]);
        rom[0x10_0000] = 0x11;
        rom[0x7FEA] = 0x22;
        let m = &mut Pak { rom: &rom, ram: &mut ram };
        assert_eq!(sa1.read(0x20_8000, m), Some(Some(0x11)), "the second megabyte is at $20");
        assert_eq!(sa1.read(0xC0_0000, m), Some(Some(0xEA)));
        sa1.write(0x2220, 0x01, m);
        assert_eq!(sa1.read(0xC0_0000, m), Some(Some(0x11)), "the upper banks follow the register");
        assert_eq!(sa1.read(0x00_8000, m), Some(Some(0xEA)), "the lower ones only when told");
        sa1.write(0x2220, 0x81, m);
        assert_eq!(sa1.read(0x00_8000, m), Some(Some(0x11)));
        sa1.write(0x2220, 0x00, m);
        assert_eq!(sa1.read(0x00_FFEA, m), Some(Some(0x22)));
        for (addr, value) in [(0x220C, 0x34), (0x220D, 0x12), (0x2209, 0x10)] {
            sa1.write_chip(addr, value);
        }
        assert_eq!(sa1.read(0x00_FFEA, m), Some(Some(0x34)));
        assert_eq!(sa1.read(0x00_FFEB, m), Some(Some(0x12)));
    }

    #[test]
    fn memory_is_kept_from_writes() {
        let (mut sa1, rom, mut ram) = chip(&[]);
        let m = &mut Pak { rom: &rom, ram: &mut ram };
        // The chip's own memory, an eighth at a time.
        sa1.write(0x00_3000, 1, m);
        assert_eq!(sa1.iram[0], 0);
        sa1.write(0x2229, 0x01, m);
        sa1.write(0x00_3000, 1, m);
        sa1.write(0x00_3100, 1, m);
        assert_eq!((sa1.iram[0], sa1.iram[0x100]), (1, 0));
        // And the chip's side of it, which a reset closes.
        sa1.write(0x2200, 0x20, m);
        sa1.write(0x2200, 0x00, m);
        assert_eq!(sa1.io.ciwp, 0);
        // BW-RAM's start, unless either side has writing on.
        sa1.io.cwen = false;
        sa1.write(0x2228, 0x01, m);
        sa1.write(0x40_0000, 2, m);
        sa1.write(0x40_0200, 3, m);
        assert_eq!((m.ram[0], m.ram[0x200]), (0, 3));
        sa1.write(0x2226, 0x80, m);
        sa1.write(0x40_0000, 2, m);
        assert_eq!(m.ram[0], 2);
    }

    #[test]
    fn a_state_saved_part_way_goes_on_the_same() {
        let (mut sa1, rom, mut ram) = chip(&TRANSFER);
        sa1.go(301, 0, &mut Pak { rom: &rom, ram: &mut ram });
        let saved = state(&sa1);
        let mut other = Sa1::new(false);
        other.load_state(&mut StateReader::new(&saved)).unwrap();
        assert_eq!(state(&other), saved);
        let mut ram2 = ram.clone();
        sa1.go(700, 0, &mut Pak { rom: &rom, ram: &mut ram });
        other.go(700, 0, &mut Pak { rom: &rom, ram: &mut ram2 });
        assert_eq!(state(&other), state(&sa1));
    }
}
