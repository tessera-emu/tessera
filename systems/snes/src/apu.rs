//! The sound unit: an SPC700 with 64 KiB of its own memory, three timers,
//! and four ports to the main processor. It runs a program the game sends
//! it at the start, through the 64-byte boot ROM.
//! The sound chip ([`Dsp`]) makes a sample every 32 of its cycles.
//!
//! The two processors are kept in step to the cycle: games pass bytes
//! between them with no more handshake than their own timing (ActRaiser 2
//! and Illusion of Gaia among them). The SPC700 here runs an instruction
//! at a time, so one that would pass the moment asked for is cut short:
//! its cycles up to that moment are done and remembered, the rest are
//! left, and the instruction is run again from its start the next time,
//! with the cycles already done played back and not done twice.

use crate::dsp::Dsp;
use tessera_core::{StateError, StateReader, StateWriter};
use tessera_cpu::spc700;

/// The boot ROM at `$FFC0`: it clears the stack's page, says it's ready
/// (`$AA`, `$BB` on the first two ports), and takes blocks of a program
/// from the main processor. Sixty-four bytes, the same in every console.
const BOOT_ROM: [u8; 64] = [
    0xCD, 0xEF, 0xBD, 0xE8, 0x00, 0xC6, 0x1D, 0xD0, 0xFC, 0x8F, 0xAA, 0xF4, 0x8F, 0xBB, 0xF5, 0x78, 0xCC, 0xF4, 0xD0, 0xFB, 0x2F, 0x19, 0xEB, 0xF4, 0xD0, 0xFC, 0x7E, 0xF4, 0xD0, 0x0B, 0xE4, 0xF5, 0xCB, 0xF4, 0xD7, 0x00, 0xFC, 0xD0, 0xF3, 0xAB, 0x01, 0x10, 0xEF, 0x7E, 0xF4, 0x10, 0xEB, 0xBA, 0xF6, 0xDA, 0x00, 0xBA, 0xF4, 0xC4, 0xF4, 0xDD,
    0x5D, 0xD0, 0xDB, 0x1F, 0x00, 0x00, 0xC0, 0xFF,
];

/// The sound unit's clock. Its crystal is marked 24.576 MHz, which over
/// 24 would be 1,024,000 cycles a second and 32,000 samples; consoles
/// measure nearer 32,040 samples, and games count on it: An American Tail:
/// Fievel Goes West turns its interrupts on when the sound unit answers,
/// and at 32,000 that falls where the game has not yet made ready for them.
/// The figure is the one bsnes uses.
const CYCLES_PER_SECOND: u64 = 1_025_280;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Timer {
    on: bool,
    /// Cycles toward the timer's own clock: 8 kHz, or 64 kHz for the third.
    divider: u16,
    count: u8,
    target: u8,
    /// What the program reads: four bits, cleared by reading.
    out: u8,
}

/// Everything the SPC700 is wired to.
#[derive(Clone)]
struct Inside {
    ram: Vec<u8>,
    boot_rom: bool,
    /// What the main processor wrote, and what this one did.
    from_cpu: [u8; 4],
    to_cpu: [u8; 4],
    timers: [Timer; 3],
    dsp_addr: u8,
    dsp: Dsp,
    /// Cycles toward the next sample, and the samples not yet taken.
    sample_clock: u8,
    audio: Vec<f32>,
    /// Half cycles run less half cycles asked for, and whether the moment
    /// asked for falls exactly on a half cycle.
    ahead: i64,
    tie: bool,
    /// An instruction cut short: how many of its cycles are done, and
    /// what each one read.
    done: u8,
    seen: [u8; 16],
    /// Where this run of the instruction is, and whether it was cut.
    at: u8,
    cut: bool,
}

/// What a cycle of an instruction is to do.
enum Turn {
    /// Done on an earlier run: this is what it read.
    Again(u8),
    /// Past the moment asked for: not yet.
    Later,
    Now,
}

impl Inside {
    /// Take the next cycle of the instruction. What a cycle does it does
    /// at its end, but for a read of the main processor's ports, which is
    /// taken half way through (after bsnes); and what the main processor
    /// does at the very same moment comes first.
    fn turn(&mut self, port: bool) -> Turn {
        let at = self.at as usize;
        self.at = self.at.saturating_add(1);
        let (owed, needs) = (-self.ahead, if port { 1 } else { 2 });
        if at < self.done as usize {
            Turn::Again(self.seen[at.min(15)])
        } else if self.cut || owed < needs || (owed == needs && self.tie) {
            self.cut = true;
            Turn::Later
        } else {
            self.done += 1;
            self.tick();
            Turn::Now
        }
    }

    fn tick(&mut self) {
        self.ahead += 2;
        self.sample_clock += 1;
        if self.sample_clock == 32 {
            self.sample_clock = 0;
            let (left, right) = self.dsp.sample(&mut self.ram);
            self.audio.extend([left as f32 / 32768.0, right as f32 / 32768.0]);
        }
        for (i, timer) in self.timers.iter_mut().enumerate() {
            timer.divider += 1;
            if timer.divider < if i == 2 { 16 } else { 128 } {
                continue;
            }
            timer.divider = 0;
            if !timer.on {
                continue;
            }
            timer.count = timer.count.wrapping_add(1);
            if timer.count == timer.target {
                timer.count = 0;
                timer.out = (timer.out + 1) & 0x0F;
            }
        }
    }
}

impl spc700::Bus for Inside {
    fn read(&mut self, addr: u16) -> u8 {
        match self.turn(addr & 0xFFFC == 0x00F4) {
            Turn::Again(value) => return value,
            // Whatever it reads, the instruction is thrown away.
            Turn::Later => return 0,
            Turn::Now => {}
        }
        let value = self.read_now(addr);
        self.seen[(self.done as usize - 1).min(15)] = value;
        value
    }

    fn write(&mut self, addr: u16, value: u8) {
        if let Turn::Now = self.turn(false) {
            self.write_now(addr, value);
        }
    }

    fn idle(&mut self) {
        self.turn(false);
    }
}

impl Inside {
    fn read_now(&mut self, addr: u16) -> u8 {
        match addr {
            0x00F2 => self.dsp_addr,
            0x00F3 => self.dsp.read(self.dsp_addr),
            0x00F4..=0x00F7 => self.from_cpu[addr as usize - 0xF4],
            0x00F0 | 0x00F1 | 0x00FA..=0x00FC => 0,
            0x00FD..=0x00FF => std::mem::take(&mut self.timers[addr as usize - 0xFD].out),
            0xFFC0..=0xFFFF if self.boot_rom => BOOT_ROM[addr as usize - 0xFFC0],
            _ => self.ram[addr as usize],
        }
    }

    fn write_now(&mut self, addr: u16, value: u8) {
        // The memory under the registers and the boot ROM takes the write
        // too.
        self.ram[addr as usize] = value;
        match addr {
            0x00F1 => {
                for (i, timer) in self.timers.iter_mut().enumerate() {
                    let on = value & 1 << i != 0;
                    if on && !timer.on {
                        timer.count = 0;
                        timer.out = 0;
                    }
                    timer.on = on;
                }
                if value & 0x10 != 0 {
                    self.from_cpu[0] = 0;
                    self.from_cpu[1] = 0;
                }
                if value & 0x20 != 0 {
                    self.from_cpu[2] = 0;
                    self.from_cpu[3] = 0;
                }
                self.boot_rom = value & 0x80 != 0;
            }
            0x00F2 => self.dsp_addr = value,
            0x00F3 => self.dsp.write(self.dsp_addr, value),
            0x00F4..=0x00F7 => self.to_cpu[addr as usize - 0xF4] = value,
            0x00FA..=0x00FC => self.timers[addr as usize - 0xFA].target = value,
            _ => {}
        }
    }
}

#[derive(Clone)]
pub struct Apu {
    cpu: spc700::Cpu,
    inside: Inside,
    /// The main clock's rate, and how much of a cycle is owed.
    clock: u64,
    fraction: u64,
}

impl Apu {
    /// `clock` is the console's master clock, in hertz.
    pub fn new(clock: u64) -> Self {
        let mut apu = Self {
            cpu: spc700::Cpu::new(),
            inside: Inside { ram: vec![0; 0x1_0000], boot_rom: true, from_cpu: [0; 4], to_cpu: [0; 4], timers: [Timer::default(); 3], dsp_addr: 0, dsp: Dsp::new(), sample_clock: 0, audio: Vec::new(), ahead: 0, done: 0, seen: [0; 16], at: 0, cut: false, tie: false },
            clock,
            fraction: 0,
        };
        apu.reset();
        apu
    }

    pub fn reset(&mut self) {
        self.inside.boot_rom = true;
        self.inside.from_cpu = [0; 4];
        self.inside.to_cpu = [0; 4];
        self.inside.timers = [Timer::default(); 3];
        self.inside.dsp.reset();
        self.cpu = spc700::Cpu::new();
        // The reset's own cycles aren't counted against the clock.
        self.inside.ahead = -64;
        (self.inside.done, self.inside.at, self.inside.cut, self.inside.tie) = (0, 0, false, false);
        self.cpu.reset(&mut self.inside);
        (self.inside.ahead, self.inside.done) = (0, 0);
    }

    /// Go by a console whose master clock is `clock` hertz from here on.
    pub fn set_clock(&mut self, clock: u64) {
        self.fraction = (self.fraction as u128 * clock as u128 / self.clock as u128) as u64;
        self.clock = clock;
    }

    /// Run for `clocks` of the master clock.
    pub fn run(&mut self, clocks: u64) {
        self.fraction += clocks * CYCLES_PER_SECOND * 2;
        let halves = self.fraction / self.clock;
        self.fraction %= self.clock;
        self.inside.ahead -= halves as i64;
        self.inside.tie = self.fraction == 0;
        // As far as it can go: the next cycle may have to wait.
        loop {
            let before = self.inside.ahead;
            self.step();
            if self.inside.ahead == before {
                break;
            }
        }
    }

    /// Run an instruction, or as much of one as there is time for.
    fn step(&mut self) {
        let before = self.cpu.clone();
        (self.inside.at, self.inside.cut) = (0, false);
        self.cpu.step(&mut self.inside);
        if self.inside.cut {
            self.cpu = before;
        } else {
            self.inside.done = 0;
        }
    }

    /// Lines for the debug overlay: where the sound processor is, what
    /// is on the ports, and how the sound chip is set.
    pub fn describe(&self) -> [String; 2] {
        let i = &self.inside;
        [format!("apu: {:04X}{}, ports in {:02X?} out {:02X?}", self.cpu.pc, if self.cpu.stopped { " (stopped)" } else { "" }, i.from_cpu, i.to_cpu), i.dsp.describe()]
    }

    /// Move the sound made since the last call into `out`.
    pub fn drain_audio(&mut self, out: &mut Vec<f32>) {
        out.append(&mut self.inside.audio);
    }

    /// The main processor reads port `n`.
    pub fn read(&self, n: usize) -> u8 {
        self.inside.to_cpu[n & 3]
    }

    pub fn write(&mut self, n: usize, value: u8) {
        self.inside.from_cpu[n & 3] = value;
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        self.cpu.save_state(w);
        let i = &self.inside;
        w.bytes(&i.ram);
        w.bool(i.boot_rom);
        w.bytes(&i.from_cpu);
        w.bytes(&i.to_cpu);
        for t in &i.timers {
            w.bool(t.on);
            w.u16(t.divider);
            w.bytes(&[t.count, t.target, t.out]);
        }
        w.u8(i.dsp_addr);
        i.dsp.save_state(w);
        w.u8(i.sample_clock);
        w.u64(i.ahead as u64);
        w.u8(i.done);
        w.bytes(&i.seen);
        w.u64(self.fraction);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.cpu = spc700::Cpu::load_state(r)?;
        let i = &mut self.inside;
        r.bytes_into(&mut i.ram)?;
        i.boot_rom = r.bool()?;
        r.bytes_into(&mut i.from_cpu)?;
        r.bytes_into(&mut i.to_cpu)?;
        for t in &mut i.timers {
            t.on = r.bool()?;
            t.divider = r.u16()? & 0x7F;
            let mut three = [0; 3];
            r.bytes_into(&mut three)?;
            [t.count, t.target, t.out] = three;
            t.out &= 0x0F;
        }
        i.dsp_addr = r.u8()?;
        i.dsp.load_state(r)?;
        i.sample_clock = r.u8()? & 31;
        i.ahead = (r.u64()? as i64).clamp(-64, 1);
        i.done = r.u8()?.min(16);
        r.bytes_into(&mut i.seen)?;
        self.fraction = r.u64()? % self.clock;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_boot_rom_says_it_is_ready() {
        let mut apu = Apu::new(21_477_273);
        // Clearing the stack's page takes about a thousand cycles.
        apu.run(21_477_273 / 100);
        assert_eq!((apu.read(0), apu.read(1)), (0xAA, 0xBB));
    }

    #[test]
    fn it_runs_the_same_however_its_time_is_cut_up() {
        // One run of a fiftieth of a second, and the same time five
        // clocks at a go: every instruction is cut short somewhere.
        let (mut whole, mut pieces) = (Apu::new(21_477_273), Apu::new(21_477_273));
        let clocks = 21_477_273 / 50;
        whole.run(clocks);
        for _ in 0..clocks / 5 {
            pieces.run(5);
        }
        pieces.run(clocks % 5);
        let state = |apu: &Apu| {
            let mut w = StateWriter::new();
            apu.save_state(&mut w);
            w.into_bytes()
        };
        assert_eq!((pieces.read(0), pieces.read(1)), (0xAA, 0xBB));
        assert!(state(&whole) == state(&pieces), "the two differ");
        assert_eq!(whole.inside.audio, pieces.inside.audio);
    }

    #[test]
    fn the_boot_rom_takes_a_program_and_runs_it() {
        let mut apu = Apu::new(21_477_273);
        let wait = |apu: &mut Apu, value: u8| {
            for _ in 0..1000 {
                apu.run(2000);
                if apu.read(0) == value {
                    return;
                }
            }
            panic!("port 0 never read {value:02X}");
        };
        wait(&mut apu, 0xAA);
        // A block at $0200: MOV $F5,#$42 then a loop on itself.
        let program = [0x8F, 0x42, 0xF5, 0x2F, 0xFE];
        apu.write(1, 1);
        apu.write(2, 0x00);
        apu.write(3, 0x02);
        apu.write(0, 0xCC);
        wait(&mut apu, 0xCC);
        for (n, &byte) in program.iter().enumerate() {
            apu.write(1, byte);
            apu.write(0, n as u8);
            wait(&mut apu, n as u8);
        }
        // No more blocks: start at $0200.
        apu.write(1, 0);
        apu.write(2, 0x00);
        apu.write(3, 0x02);
        apu.write(0, program.len() as u8 + 2);
        wait(&mut apu, program.len() as u8 + 2);
        apu.run(100_000);
        assert_eq!(apu.read(1), 0x42);
    }
}