//! An SH-2 that waits: asleep, or going around a short loop that only
//! reads, until what it reads changes. More than half of what the two do
//! in most games is that.
//!
//! One turn of such a loop is written down, step by step. While what it
//! read stays the same, every turn after it is that one again, so where the
//! SH-2 is at any later cycle is a sum and not a run. Nothing here changes
//! what a program sees, or when: it only gets there sooner. So none of it
//! is in a saved state.
//!
//! A loop that only counts a register down to pass the time is skipped the
//! same way, short of its end.

use tessera_cpu::sh2::Cpu;
use tessera_cpu::sh7604::Sh7604;
use tessera_jit::sh2::Jit;

/// The longest loop looked at, in instructions.
const STEPS: usize = 32;
/// How far back a jump goes to be taken for a loop's, in bytes.
pub const NEAR: u32 = 256;

#[derive(Clone, Copy, Default, PartialEq)]
enum Mode {
    /// Looking out for a loop.
    #[default]
    Off,
    /// Writing a turn down.
    Noting,
    Waiting,
}

/// Before an instruction of the turn: the processor, the two instructions
/// it fetched last, and the cycles since the turn began.
#[derive(Clone)]
struct Step {
    cpu: Cpu,
    fetched: (u32, u32),
    at: u64,
}

#[derive(Clone, Copy)]
pub struct Read {
    pub addr: u32,
    pub size: u8,
    pub value: u32,
    /// Its cycle: since the turn began, once that is known.
    at: u64,
}

#[derive(Default)]
pub struct Wait {
    mode: Mode,
    /// Where the last loop seen starts, the processor there, and how many
    /// jumps back to let pass before looking again.
    head: u32,
    seen: Cpu,
    rest: u8,
    steps: Vec<Step>,
    pub reads: Vec<Read>,
    /// The cycle at which the turn being noted began, and how long one is.
    began: u64,
    length: u64,
    /// The step it's at.
    at: usize,
    used: Vec<u8>,
    /// It did more than read, or not only from one kind of place.
    bad: bool,
    /// It reads registers, whose readers wait for the other SH-2.
    pub registers: bool,
    /// Its recompiler, for when it does something else.
    pub jit: Option<Box<Jit>>,
    /// The register it counts down, one a turn, and that one's value as the
    /// present turn began.
    counter: Option<usize>,
    count: u32,
    /// Look for none: a test compares with that.
    #[cfg(test)]
    pub never: bool,
}

/// The one register that is one less than it was, if all else is the same.
fn counted(was: &Cpu, is: &Cpu) -> Option<usize> {
    let n = (0..16).find(|&n| was.r[n] != is.r[n])?;
    let mut one_less = was.clone();
    one_less.r[n] = was.r[n].wrapping_sub(1);
    (one_less == *is).then_some(n)
}

/// A copy starts over, with a recompiler if this has one.
impl Clone for Wait {
    fn clone(&self) -> Wait {
        let mut wait = Wait::default();
        wait.use_recompiler(self.jit.is_some());
        wait
    }
}

impl Wait {
    pub fn new() -> Wait {
        let mut wait = Wait::default();
        wait.use_recompiler(true);
        wait
    }

    /// Where there can't be one, the interpreter does without.
    pub fn use_recompiler(&mut self, on: bool) {
        if on != self.jit.is_some() {
            self.jit = if on { Jit::new().ok().map(Box::new) } else { None };
        }
    }

    pub fn waiting(&self) -> bool {
        self.mode == Mode::Waiting
    }

    pub fn off(&self) -> bool {
        self.mode == Mode::Off
    }

    pub fn stop(&mut self) {
        self.mode = Mode::Off;
        self.rest = 0;
    }

    /// The processor jumped a little way back, or is asleep.
    pub fn back(&mut self, cpu: &mut Sh7604, time: u64) {
        #[cfg(test)]
        if self.never {
            return;
        }
        if self.rest > 0 {
            self.rest -= 1;
        } else if self.head != cpu.cpu.pc {
            self.head = cpu.cpu.pc;
            self.seen.clone_from(&cpu.cpu);
        } else {
            self.counter = None;
            if self.seen != cpu.cpu {
                self.counter = counted(&self.seen, &cpu.cpu);
                self.seen.clone_from(&cpu.cpu);
                if self.counter.is_none() {
                    // Not one, or not yet: start over in a while.
                    self.head = 1;
                    self.rest = 7;
                    return;
                }
            }
            self.mode = Mode::Noting;
            self.steps.clear();
            self.reads.clear();
            self.used.clear();
            self.used.extend_from_slice(cpu.lines_used());
            self.bad = false;
            self.began = time;
            cpu.watch();
            self.note_step(cpu, time);
        }
    }

    fn note_step(&mut self, cpu: &Sh7604, time: u64) {
        self.steps.push(Step { cpu: cpu.cpu.clone(), fetched: cpu.fetched(), at: time - self.began });
    }

    /// It read this from outside the chip, at this cycle.
    #[inline]
    pub fn note(&mut self, addr: u32, size: u8, value: u32, cycle: u64) {
        if self.mode == Mode::Noting {
            self.reads.push(Read { addr, size, value, at: cycle - self.began });
        }
    }

    /// It did something that isn't only reading.
    #[inline]
    pub fn spoil(&mut self) {
        self.bad = true;
    }

    /// An instruction of the turn being noted is done.
    pub fn stepped(&mut self, cpu: &Sh7604, time: u64) {
        let first = &self.steps[0];
        if self.counter.is_some() {
            // DT, NOP, BF and BF/S, which know nothing of how many are left.
            let at = self.steps[self.steps.len() - 1].cpu.pc;
            let op = cpu.fetched().1 >> (16 - (at & 2) * 8) & 0xFFFF;
            self.bad |= !(op == 9 || op & 0xF0FF == 0x4010 || matches!(op >> 8, 0x8B | 0x8F));
        }
        let same = match self.counter {
            Some(n) => counted(&first.cpu, &cpu.cpu) == Some(n),
            None => cpu.cpu == first.cpu,
        };
        let whole = cpu.cpu.pc == self.head && same && cpu.fetched() == first.fetched;
        let register = |r: &Read| super::quarter(r.addr) == 0;
        self.registers = self.reads.iter().any(register);
        // The registers and the memory are up to date at different times.
        let mixed = self.registers && self.reads.iter().any(|r| matches!(super::quarter(r.addr), 2 | 3));
        let mask = |cpu: &Cpu| cpu.sr >> 4 & 15;
        if self.bad || mixed || cpu.changed() || mask(&cpu.cpu) != mask(&first.cpu) || cpu.lines_used()[..] != self.used[..] || (!whole && self.steps.len() == STEPS) {
            self.mode = Mode::Off;
            self.rest = 63;
        } else if whole {
            self.mode = Mode::Waiting;
            self.length = time - self.began;
            self.at = 0;
            self.count = self.counter.map_or(0, |n| cpu.cpu.r[n]);
        } else {
            self.note_step(cpu, time);
        }
    }

    /// The first instruction at or after a cycle, if it's at one now: the
    /// step and its cycle.
    pub fn first_from(&self, now: u64, cycle: u64) -> (usize, u64) {
        let turn = now - self.steps[self.at].at;
        let turn = turn + (cycle - turn) / self.length * self.length;
        match self.steps.iter().position(|s| turn + s.at >= cycle) {
            Some(i) => (i, turn + self.steps[i].at),
            None => (0, turn + self.length),
        }
    }

    /// The cycle at which it begins the last turn but one, if it counts.
    pub fn nearly_over(&self, now: u64) -> u64 {
        let turn = now - self.steps[self.at].at;
        match self.counter {
            Some(_) => turn + u64::from(self.count.saturating_sub(2)) * self.length,
            None => u64::MAX,
        }
    }

    /// The last read before a cycle, and none if that is before now.
    pub fn last_read(&self, now: u64, before: u64) -> Option<u64> {
        let turn = now - self.steps[self.at].at;
        let turn = turn + (before - turn) / self.length * self.length;
        let here = self.reads.iter().rev().map(|r| turn + r.at).find(|&at| at < before);
        here.or_else(|| (turn + self.reads.last()?.at).checked_sub(self.length)).filter(|&at| at >= now)
    }

    /// The instruction with the first read after a cycle: the step and its
    /// cycle.
    pub fn before_read(&self, now: u64, after: u64) -> (usize, u64) {
        let turn = now - self.steps[self.at].at;
        let after = after.max(now.saturating_sub(1));
        let mut turn = turn + (after + 1).saturating_sub(turn) / self.length * self.length;
        loop {
            if let Some(r) = self.reads.iter().find(|r| turn + r.at > after) {
                let i = self.steps.iter().rposition(|s| s.at <= r.at).unwrap_or(0);
                return (i, turn + self.steps[i].at);
            }
            turn += self.length;
        }
    }

    /// Put the processor at a step, so many cycles on.
    pub fn go(&mut self, cpu: &mut Sh7604, step: usize, cycles: u64) {
        let turns = (self.steps[self.at].at + cycles - self.steps[step].at) / self.length;
        self.at = step;
        let step = &self.steps[step];
        cpu.pass(&step.cpu, step.fetched, cycles);
        if let Some(n) = self.counter {
            self.count -= turns as u32;
            let done = self.steps[0].cpu.r[n] - step.cpu.r[n];
            cpu.cpu.r[n] = self.count - done;
        }
    }
}
