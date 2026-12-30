//! The 32X, in the slot between the console and the cartridge: two SH-2s
//! at three times the 68000's clock, 256 KB of memory they share, and a
//! picture and two channels of sound of its own. The plan is in
//! `docs/systems/sega32x/plan.md`.
//!
//! The console leads. This side is run up to the console's clock whenever
//! the 68000 or the Z80 touches something of it, and once in every line of
//! the picture. The two SH-2s take turns of [`TURN`] cycles, and one that
//! touches a register first runs the other up to where it is itself, so
//! that neither misses a message: *Brutal* and *Knuckles' Chaotix* hang if
//! one does. What they leave each other in memory can be a turn late.
//!
//! What each access costs, and which of it has to be exact for which game,
//! are from jgenesis, by jsgroth.

mod adapter;
mod pwm;
mod video;
mod wait;

use tessera_core::{Framebuffer, StateError, StateReader, StateWriter};
use tessera_cpu::sh7604::{Sh7604, System};
use tessera_jit::sh2::{JitBus, Ran};

use adapter::Adapter;
use pwm::Pwm;
use video::{LINE, Video};
use wait::Wait;

/// How many cycles one SH-2 may be ahead of the other.
const TURN: u64 = 64;
const SDRAM: usize = 0x4_0000;

/// The cycles from the SH-2s' reset to a game's own program, by its boot
/// ROM, measured here, for a cartridge with no sum to check: most of it
/// goes on the memory. *Motocross Championship* and *Tough-Man Contest*
/// have the 68000 busy with the picture's registers for some of that time,
/// and stop if an SH-2 takes them first.
const START_TIME: u64 = 3_167_141;
/// Where the vectors in the SH-2s' boot ROMs lead.
const STOP: u32 = 0x13C;

/// The SH-2s' clock is 3/7 of the master's.
fn cycles(clock: u64) -> u64 {
    clock * 3 / 7
}

/// The first master clock at which a cycle has come.
fn clock_of(cycle: u64) -> u64 {
    cycle.saturating_mul(7).div_ceil(3)
}

/// Everything the SH-2s share.
#[derive(Clone)]
struct Board {
    adapter: Adapter,
    video: Video,
    pwm: Pwm,
    sdram: Box<[u8; SDRAM]>,
    /// The SH-2s' boot ROMs, if there are any.
    boot: [Vec<u8>; 2],
    /// A byte on its way to each on the line between them.
    serial: [Option<u8>; 2],
    /// Each that reached for the cartridge while it wasn't there, and
    /// waits for it.
    stalled: [bool; 2],
    /// The cycle of the instruction that last wrote a register, or took a
    /// word from the queue, while that is asked for.
    touched: Option<u64>,
}

/// One SH-2's view of the board, while it runs.
struct Side<'a> {
    which: usize,
    board: &'a mut Board,
    rom: &'a [u8],
    /// Its cycle as the instruction began, and what that has waited since.
    now: u64,
    waits: u32,
    wait: &'a mut Wait,
    /// The other, unless this one is only being caught up.
    other: Option<(&'a mut Sh7604, &'a mut u64, &'a mut Wait)>,
}

impl Side<'_> {
    fn cycle(&self) -> u64 {
        self.now + u64::from(self.waits)
    }

    /// Run the other up to here, before touching what it can see.
    fn meet(&mut self) {
        self.run_other(self.cycle(), false);
    }

    /// Run the other until a cycle, or only until it has touched something
    /// this one can see: the cycle of the instruction that did.
    fn run_other(&mut self, until: u64, heed: bool) -> Option<u64> {
        let (cpu, time, wait) = self.other.take()?;
        self.board.touched = None;
        if *time < until {
            let mut side = Side { which: self.which ^ 1, board: self.board, rom: self.rom, now: 0, waits: 0, wait: &mut *wait, other: None };
            side.run(cpu, time, until, heed);
        }
        self.other = Some((cpu, time, wait));
        self.board.touched
    }

    /// Run this SH-2 until a cycle.
    #[inline]
    fn run(&mut self, cpu: &mut Sh7604, time: &mut u64, until: u64, heed: bool) {
        if let Some(byte) = self.board.serial[self.which].take() {
            cpu.serial_in(byte);
            self.wait.stop();
        }
        let mut cold = false;
        while *time < until {
            if self.board.stalled[self.which] {
                *time = until;
                return;
            }
            if self.wait.waiting() && self.skip(cpu, time, until) {
                return;
            }
            if !cold
                && self.wait.off()
                && let Some(mut jit) = self.wait.jit.take()
            {
                let ran = jit.run(cpu, self, time, until);
                self.wait.jit = Some(jit);
                if ran == Ran::Some {
                    if heed && self.board.touched.is_some() {
                        return;
                    }
                    continue;
                }
                cold = ran == Ran::Cold;
            }
            let from = cpu.cpu.pc;
            self.now = *time;
            *time += u64::from(cpu.step(self));
            cold &= cpu.cpu.pc == from.wrapping_add(2);
            if !self.wait.off() {
                self.wait.stepped(cpu, *time);
            } else if from.wrapping_sub(cpu.cpu.pc) < wait::NEAR {
                self.wait.back(cpu, *time);
            }
            if heed && self.board.touched.is_some() {
                return;
            }
        }
    }

    /// This SH-2 waits: put it where it is at a cycle, if it still waits
    /// then. If not, it's where it reads something new, or where it was.
    #[inline(never)]
    fn skip(&mut self, cpu: &mut Sh7604, time: &mut u64, until: u64) -> bool {
        let over = self.wait.nearly_over(*time);
        if over <= *time {
            self.wait.stop();
            return false;
        }
        let (step, end) = self.wait.first_from(*time, until.min(over));
        if self.board.adapter.rom_to_vram || end - *time >= cpu.rest(self) || !self.same(*time, end) {
            self.wait.stop();
            return false;
        }
        if self.wait.registers
            && self.other.is_some()
            && let Some(last) = self.wait.last_read(*time, end)
            && let Some(touched) = self.run_other(last, true)
        {
            let (step, at) = self.wait.before_read(*time, touched);
            if at > *time {
                self.wait.go(cpu, step, at - *time);
                *time = at;
            }
            self.wait.stop();
            return false;
        }
        self.wait.go(cpu, step, end - *time);
        *time = end;
        if end < until {
            self.wait.stop();
        }
        end >= until
    }

    /// Whether all that the loop reads is as it was, and stays so between
    /// two cycles if the other SH-2 leaves it alone.
    fn same(&mut self, from: u64, to: u64) -> bool {
        self.now = from;
        let reads = std::mem::take(&mut self.wait.reads);
        let same = reads.iter().all(|r| {
            let now = match quarter(r.addr) {
                0 if r.addr & 0xFFFE == 0x410A && !self.board.video.steady(from * 7 / 3, to * 7 / 3) => return false,
                0 => u32::from(self.register(r.addr)),
                2 if !self.board.adapter.sh2_draws => 0xFFFF,
                2 => u32::from(self.board.video.read_frame(r.addr)),
                3 => match (in_sdram(r.addr), r.size) {
                    (None, _) => 0,
                    (Some(at), 1) => u32::from(self.board.sdram[at]),
                    (Some(at), 2) => u32::from(u16::from_be_bytes([self.board.sdram[at], self.board.sdram[at + 1]])),
                    (Some(at), _) => u32::from_be_bytes(self.board.sdram[at..at + 4].try_into().unwrap()),
                },
                _ => r.value,
            };
            now == r.value
        });
        self.waits = 0;
        self.wait.reads = reads;
        same
    }

    fn register(&mut self, addr: u32) -> u16 {
        let now = self.cycle() * 7 / 3;
        if addr & 0xFFFE == 0x4012 {
            self.board.touched = Some(self.now);
            self.wait.spoil();
        }
        let b = &mut *self.board;
        match addr & 0xFFFE {
            0x4000 => b.adapter.read_sh2(0, self.which) | u16::from(b.video.in_blank) << 7,
            0x4004 => u16::from(b.video.every),
            r @ 0x4006..=0x402E => b.adapter.read_sh2(r & 0x3E, self.which),
            r @ 0x4030..=0x403E => b.pwm.read(r),
            r @ 0x4100..=0x43FE => {
                self.waits += 4;
                match r {
                    _ if !b.adapter.sh2_draws => 0xFFFF,
                    0x4100..=0x41FE => b.video.read(r, now),
                    _ => b.video.read_palette(r),
                }
            }
            r @ 0..=0x3FFE => match b.boot[self.which].get(r as usize..r as usize + 2) {
                Some(w) => u16::from_be_bytes([w[0], w[1]]),
                // Without the boot ROM, vectors to a loop that goes nowhere,
                // and that loop: some homebrew leaves the slave in the ROM's.
                None if r < STOP => [0, STOP as u16][r as usize >> 1 & 1],
                None => [0xAFFE, 0x0009][r as usize >> 1 & 1],
            },
            _ => 0,
        }
    }

    fn set_register(&mut self, addr: u32, value: u16) {
        let cycle = self.cycle();
        self.board.touched = Some(self.now);
        let b = &mut *self.board;
        match addr & 0xFFFE {
            0x4000 => {
                b.adapter.write_sh2(0, value, self.which);
                b.video.in_blank = value & 0x80 != 0;
            }
            0x4004 => b.video.set_every(value as u8),
            r @ 0x4006..=0x402E => b.adapter.write_sh2(r & 0x3E, value, self.which),
            r @ 0x4030..=0x403E => b.pwm.write(r, value, true, cycle),
            r @ 0x4100..=0x43FE => {
                self.waits += 4;
                match r {
                    _ if !b.adapter.sh2_draws => {}
                    0x4100..=0x41FE => b.video.write(r, value, cycle * 7 / 3),
                    _ => b.video.write_palette(r, value),
                }
            }
            _ => {}
        }
    }

    /// A word of the cartridge, which costs eight cycles.
    #[inline]
    fn rom_at(&mut self, addr: u32) -> usize {
        // The read is let finish; the one after it isn't begun.
        self.board.stalled[self.which] |= self.board.adapter.rom_to_vram;
        addr as usize & 0x3F_FFFF & (self.rom.len() - 1)
    }

    /// The cost of a word written to the frame.
    fn frame_wait(&mut self) {
        let now = self.cycle();
        self.waits += self.board.video.write_time(now) - 1;
    }
}

/// Which quarter of its space an SH-2's address is in: the registers, the
/// cartridge, the frame or the memory.
#[inline]
fn quarter(addr: u32) -> u32 {
    addr >> 25 & 3
}

/// Whether there is memory there.
#[inline]
fn in_sdram(addr: u32) -> Option<usize> {
    let at = (addr & 0x1FF_FFFF) as usize;
    (at < SDRAM).then_some(at)
}

impl System for Side<'_> {
    fn read8(&mut self, addr: u32) -> u8 {
        match quarter(addr) {
            1 => {
                self.waits += 7;
                self.rom[self.rom_at(addr)]
            }
            3 => {
                let v = in_sdram(addr).map_or(0, |at| self.board.sdram[at]);
                self.wait.note(addr, 1, v.into(), self.cycle());
                self.waits += 9;
                v
            }
            _ => self.read16(addr & !1).to_be_bytes()[addr as usize & 1],
        }
    }

    fn read16(&mut self, addr: u32) -> u16 {
        match quarter(addr) {
            0 => {
                self.meet();
                let at = self.cycle();
                let v = self.register(addr);
                self.wait.note(addr, 2, v.into(), at);
                v
            }
            1 => {
                self.waits += 7;
                let at = self.rom_at(addr);
                u16::from_be_bytes([self.rom[at], self.rom[at + 1]])
            }
            2 => {
                let v = if self.board.adapter.sh2_draws { self.board.video.read_frame(addr) } else { 0xFFFF };
                self.wait.note(addr, 2, v.into(), self.cycle());
                self.waits += 4;
                v
            }
            _ => {
                let v = in_sdram(addr).map_or(0, |at| u16::from_be_bytes([self.board.sdram[at], self.board.sdram[at + 1]]));
                self.wait.note(addr, 2, v.into(), self.cycle());
                self.waits += 9;
                v
            }
        }
    }

    fn read32(&mut self, addr: u32) -> u32 {
        if quarter(addr) == 3 {
            // The whole of a line comes at once, wanted or not.
            let v = in_sdram(addr).map_or(0, |at| u32::from_be_bytes(self.board.sdram[at..at + 4].try_into().unwrap()));
            self.wait.note(addr, 4, v, self.cycle());
            self.waits += 9;
            return v;
        }
        let high = self.read16(addr);
        self.waits += 1;
        u32::from(high) << 16 | u32::from(self.read16(addr | 2))
    }

    fn write8(&mut self, addr: u32, value: u8) {
        self.wait.spoil();
        match quarter(addr) {
            0 => {
                self.meet();
                let waits = self.waits;
                let mut word = match addr & 0xFFFE {
                    // Reading this one would take a word from the queue.
                    0x4012 => [0; 2],
                    _ => self.register(addr).to_be_bytes(),
                };
                self.waits = waits;
                word[addr as usize & 1] = value;
                self.set_register(addr, u16::from_be_bytes(word));
            }
            2 => {
                self.frame_wait();
                if self.board.adapter.sh2_draws {
                    self.board.video.write_frame8(addr, value);
                }
            }
            3 => {
                if let Some(at) = in_sdram(addr) {
                    self.board.sdram[at] = value;
                }
            }
            _ => {}
        }
    }

    fn write16(&mut self, addr: u32, value: u16) {
        self.wait.spoil();
        match quarter(addr) {
            0 => {
                self.meet();
                self.set_register(addr, value);
            }
            2 => {
                self.frame_wait();
                if self.board.adapter.sh2_draws {
                    self.board.video.write_frame16(addr, value);
                }
            }
            3 => {
                if let Some(at) = in_sdram(addr) {
                    self.board.sdram[at..at + 2].copy_from_slice(&value.to_be_bytes());
                }
            }
            _ => {}
        }
    }

    fn write32(&mut self, addr: u32, value: u32) {
        self.wait.spoil();
        if quarter(addr) == 3 {
            if let Some(at) = in_sdram(addr) {
                self.board.sdram[at..at + 4].copy_from_slice(&value.to_be_bytes());
            }
            return;
        }
        self.write16(addr, (value >> 16) as u16);
        self.waits += 1;
        self.write16(addr | 2, value as u16);
    }

    fn read_line(&mut self, addr: u32) -> [u32; 4] {
        self.wait.spoil();
        if let (3, Some(at)) = (quarter(addr), in_sdram(addr)) {
            self.waits += 9;
            let line: &[u8; 16] = self.board.sdram[at..at + 16].try_into().unwrap();
            return std::array::from_fn(|i| u32::from_be_bytes(line[i * 4..i * 4 + 4].try_into().unwrap()));
        }
        [0, 4, 8, 12].map(|i| self.read32(addr + i))
    }

    fn waits(&mut self) -> u32 {
        std::mem::take(&mut self.waits)
    }

    fn interrupt(&mut self) -> u8 {
        self.board.adapter.level(self.which)
    }

    fn dma_request(&mut self, channel: usize) -> bool {
        if channel == 0 { self.board.adapter.dma_request() } else { self.board.pwm.request }
    }

    fn dma_done(&mut self, channel: usize) {
        self.wait.spoil();
        if channel == 1 {
            self.board.pwm.request = false;
        }
    }

    fn serial_out(&mut self, byte: u8) {
        self.wait.spoil();
        self.board.serial[self.which ^ 1] = Some(byte);
    }
}

impl JitBus for Side<'_> {
    const MEMORY: (u32, u32) = (0x1FFC_0000, 0x0600_0000);
    const MEMORY_SIZE: u32 = SDRAM as u32;
    const MEMORY_READ: u32 = 9;

    fn memory(&mut self) -> *mut u8 {
        self.board.sdram.as_mut_ptr()
    }

    fn begin(&mut self, now: u64) {
        self.now = now;
        self.board.touched = None;
    }

    fn plain(&self, addr: u32) -> bool {
        match quarter(addr) {
            0 => false,
            1 => !self.board.adapter.rom_to_vram,
            _ => true,
        }
    }

    fn code(&self, addr: u32) -> Option<u32> {
        let long = |memory: &[u8], at: usize| Some(u32::from_be_bytes(memory.get(at..at + 4)?.try_into().unwrap()));
        match quarter(addr) {
            1 => long(self.rom, addr as usize & 0x3F_FFFF & (self.rom.len() - 1)),
            3 => long(&self.board.sdram[..], in_sdram(addr)?),
            _ => None,
        }
    }

    fn stopped(&self) -> bool {
        self.board.touched.is_some() || self.board.stalled[self.which]
    }

    fn turn(&mut self, cpu: &mut Sh7604, time: u64) -> bool {
        self.wait.back(cpu, time);
        !self.wait.off()
    }
}

#[derive(Clone)]
pub struct S32x {
    /// The master and the slave, and the cycle each has reached.
    cpus: [Sh7604; 2],
    times: [u64; 2],
    waits: [Wait; 2],
    board: Board,
    /// The master clock the console is at, and the one this side is at.
    now: u64,
    ran: u64,
    /// The cycle at which a game is started without the boot ROMs, while
    /// that is still to come.
    starts: Option<u64>,
    /// What the 68000 finds in the cartridge's first 256 bytes.
    vectors: [u8; 0x100],
    /// The boot ROMs there are: the 68000's, the master's and the slave's.
    roms: [Vec<u8>; 3],
}

impl S32x {
    pub fn new(pal: bool) -> S32x {
        S32x {
            cpus: [Sh7604::new(false), Sh7604::new(true)],
            times: [0; 2],
            waits: [0; 2].map(|_| Wait::new()),
            board: Board {
                adapter: Adapter::new(),
                video: Video::new(pal),
                pwm: Pwm::new(),
                sdram: Box::new([0; SDRAM]),
                boot: Default::default(),
                serial: [None; 2],
                stalled: [false; 2],
                touched: None,
            },
            now: 0,
            ran: 0,
            starts: None,
            vectors: own_vectors(),
            roms: Default::default(),
        }
    }

    /// Switched off and on again, with the same boot ROMs.
    pub fn power(&mut self) {
        let roms = std::mem::take(&mut self.roms);
        let compiles = self.compiles();
        *self = S32x::new(self.board.video.pal);
        self.use_recompiler(compiles);
        if roms.iter().all(|r| !r.is_empty()) {
            self.vectors.copy_from_slice(&roms[0]);
            // The horizontal interrupt's is memory, and starts at nothing.
            self.vectors[0x70..0x74].fill(0);
            self.board.boot = [roms[1].clone(), roms[2].clone()];
        }
        self.roms = roms;
    }

    /// One of the three boot ROMs, in the order of [`crate::SEGA_32X_BIOS`],
    /// whose sizes they have. Whether they're all there now, to be used
    /// from the next power-on.
    pub fn set_boot(&mut self, which: usize, rom: &[u8]) -> bool {
        self.roms[which] = rom.to_vec();
        self.roms.iter().all(|r| !r.is_empty())
    }

    /// Run the SH-2s' code compiled, or not.
    pub fn use_recompiler(&mut self, on: bool) {
        self.waits.iter_mut().for_each(|w| w.use_recompiler(on));
    }

    fn compiles(&self) -> bool {
        self.waits[0].jit.is_some()
    }

    pub fn set_pal(&mut self, pal: bool) {
        self.board.video.pal = pal;
    }

    pub fn on(&self) -> bool {
        self.board.adapter.on
    }

    /// The reset button.
    pub fn reset(&mut self) {
        self.board.adapter.reset();
    }

    // ----- keeping step ---------------------------------------------------------

    /// The console is at this clock. This side may be left behind.
    #[inline]
    pub fn run_to(&mut self, clock: u64, rom: &[u8]) {
        self.now = clock;
        if clock >= self.ran + LINE {
            self.catch_up(rom);
        }
    }

    /// Run this side up to the console.
    pub fn catch_up(&mut self, rom: &[u8]) {
        while self.ran < self.now {
            let video = self.board.video.next();
            let sound = self.board.pwm.next();
            let stop = self.now.min(video).min(clock_of(sound)).max(self.ran);
            self.run(cycles(stop), rom);
            self.ran = stop;
            if stop >= video {
                self.board.video.pass(&mut self.board.adapter);
            }
            if self.board.pwm.sample(cycles(stop)) {
                self.board.adapter.sound_timer();
            }
        }
    }

    /// Run both SH-2s until a cycle, a turn at a time.
    fn run(&mut self, until: u64, rom: &[u8]) {
        if !self.board.adapter.running {
            self.times = self.times.map(|t| t.max(until));
            return;
        }
        if let Some(at) = self.starts {
            self.times = [until.min(at); 2];
            if until < at {
                return;
            }
            self.starts = None;
            self.start_game(rom);
        }
        let [master, slave] = &mut self.cpus;
        let [mt, st] = &mut self.times;
        let [mw, sw] = &mut self.waits;
        loop {
            // Whichever is behind.
            let which = usize::from(*st < *mt);
            let (cpu, time, wait, other) = if which == 0 { (&mut *master, &mut *mt, &mut *mw, (&mut *slave, &mut *st, &mut *sw)) } else { (&mut *slave, &mut *st, &mut *sw, (&mut *master, &mut *mt, &mut *mw)) };
            if *time >= until {
                return;
            }
            let stop = until.min(*other.1 + TURN);
            let mut side = Side { which, board: &mut self.board, rom, now: 0, waits: 0, wait, other: Some(other) };
            side.run(cpu, time, stop, false);
        }
    }

    // ----- the picture and the sound ----------------------------------------------

    /// The console's picture is whole at this clock, and starts its next
    /// frame at `next`.
    pub fn frame(&mut self, console: &Framebuffer, clock: u64, next: u64, rom: &[u8]) {
        self.now = clock;
        self.catch_up(rom);
        self.board.video.show(console);
        self.board.video.follow(next);
    }

    pub fn picture(&self) -> &Framebuffer {
        &self.board.video.picture
    }

    /// Add its sound up to this clock to the console's samples.
    pub fn mix(&mut self, out: &mut [f32], filter: Option<f32>, clock: u64, rom: &[u8]) {
        self.now = clock;
        self.catch_up(rom);
        self.board.pwm.play(cycles(clock));
        self.board.pwm.mix(out, filter);
    }

    // ----- the console's side -----------------------------------------------------

    /// A word of the first 256 bytes.
    pub fn vector(&self, addr: u32) -> u16 {
        let at = addr as usize & 0xFE;
        u16::from_be_bytes([self.vectors[at], self.vectors[at + 1]])
    }

    /// The horizontal interrupt's vector is the only one of them a game
    /// can write.
    pub fn write_vector(&mut self, addr: u32, value: u8) {
        if (0x70..0x74).contains(&addr) {
            self.vectors[addr as usize] = value;
        }
    }

    /// The cartridge is where a Genesis has it, for a DMA.
    pub fn rom_to_vram(&self) -> bool {
        self.board.adapter.rom_to_vram
    }

    /// Where in the cartridge an address from 0x880000 to 0x9FFFFF is, if
    /// it's there just now.
    #[inline]
    pub fn in_cartridge(&self, addr: u32) -> Option<u32> {
        if self.board.adapter.rom_to_vram {
            return None;
        }
        match addr {
            0x88_0000..=0x8F_FFFF => Some(addr & 0x7_FFFF),
            0x90_0000..=0x9F_FFFF => Some(u32::from(self.board.adapter.bank) << 20 | addr & 0xF_FFFF),
            _ => None,
        }
    }

    /// A word of the frame being drawn, from 0x840000.
    pub fn read_frame(&mut self, addr: u32, rom: &[u8]) -> u16 {
        self.catch_up(rom);
        if self.board.adapter.sh2_draws { 0xFFFF } else { self.board.video.read_frame(addr) }
    }

    /// The halves of a word of it in `mask`.
    pub fn write_frame(&mut self, addr: u32, value: u16, mask: u16, rom: &[u8]) {
        self.catch_up(rom);
        let video = &mut self.board.video;
        match mask {
            _ if self.board.adapter.sh2_draws => {}
            0xFFFF => video.write_frame16(addr, value),
            0xFF00 => video.write_frame8(addr & !1, (value >> 8) as u8),
            _ => video.write_frame8(addr | 1, value as u8),
        }
    }

    /// The registers from 0xA15100 to 0xA153FF.
    pub fn read(&mut self, addr: u32, rom: &[u8]) -> Option<u16> {
        self.catch_up(rom);
        let b = &self.board;
        Some(match addr & 0x3FE {
            r @ 0x100..=0x12E => b.adapter.read_68k(r & 0x3E),
            r @ 0x130..=0x13E => b.pwm.read(r),
            0x180..=0x3FE if b.adapter.sh2_draws => 0xFFFF,
            r @ 0x180..=0x18E => b.video.read(r, self.now),
            r @ 0x200..=0x3FE => b.video.read_palette(r),
            _ => return None,
        })
    }

    /// The halves of a word of them in `mask`.
    pub fn write(&mut self, addr: u32, value: u16, mask: u16, rom: &[u8]) {
        let value = if mask == 0xFFFF { value } else { value & mask | self.read(addr, rom).unwrap_or(0) & !mask };
        self.catch_up(rom);
        let b = &mut self.board;
        match addr & 0x3FE {
            r @ 0x100..=0x12E => {
                let ran = b.adapter.running;
                b.adapter.write_68k(r & 0x3E, value);
                if !b.adapter.rom_to_vram {
                    b.stalled = [false; 2];
                }
                if b.adapter.running && !ran {
                    self.start(rom);
                }
            }
            r @ 0x130..=0x13E => b.pwm.write(r, value, false, cycles(self.now)),
            0x180..=0x3FE if b.adapter.sh2_draws => {}
            r @ 0x180..=0x18E => b.video.write(r, value, self.now),
            r @ 0x200..=0x3FE => b.video.write_palette(r, value),
            _ => {}
        }
    }

    // ----- starting ---------------------------------------------------------------

    fn own_boot(&self) -> bool {
        self.roms.iter().any(|r| r.is_empty())
    }

    /// The SH-2s are let go of their reset.
    fn start(&mut self, rom: &[u8]) {
        self.times = [cycles(self.now); 2];
        self.board.serial = [None; 2];
        self.waits.iter_mut().for_each(Wait::stop);
        for (which, cpu) in self.cpus.iter_mut().enumerate() {
            let mut side = Side { which, board: &mut self.board, rom, now: 0, waits: 0, wait: &mut Wait::default(), other: None };
            cpu.reset(&mut side);
        }
        self.starts = self.board.adapter.on.then(|| self.times[0] + START_TIME).filter(|_| self.own_boot());
    }

    /// Without the boot ROMs, do as they do once they are content with the
    /// cartridge: clear the memory, copy the game's program into it, set
    /// both processors up and send them on, all from what the cartridge
    /// says at 0x3D4. Not the second they take to add the cartridge up.
    fn start_game(&mut self, rom: &[u8]) {
        let at = |i: usize| i & (rom.len() - 1);
        let word = |i: usize| u16::from_be_bytes([rom[at(i)], rom[at(i + 1)]]);
        let long = |i: usize| u32::from(word(i)) << 16 | u32::from(word(i + 2));
        self.board.sdram.fill(0);
        let (from, to, size) = (long(0x3D4), long(0x3D8), long(0x3DC) as usize);
        for i in (0..size.min(SDRAM)).step_by(2) {
            if let Some(to) = in_sdram(to.wrapping_add(i as u32)) {
                self.board.sdram[to & !1..(to & !1) + 2].copy_from_slice(&word((from as usize & 0x3F_FFFF) + i).to_be_bytes());
            }
        }
        // The sum of all past the header, which the game's own check compares
        // with the header's. That one is given, so that a cheat in the ROM
        // doesn't stop the game.
        self.board.adapter.messages[4] = word(0x18E);
        for (which, cpu) in self.cpus.iter_mut().enumerate() {
            let mut side = Side { which, board: &mut self.board, rom, now: 0, waits: 0, wait: &mut Wait::default(), other: None };
            // How its memory is wired, and the cache on.
            for (i, value) in [0x001, 0x0A8, 0x055, 0xAB8, 0x008, 0x000, 0x059].into_iter().enumerate() {
                cpu.write(&mut side, 0xFFFF_FFE0 + i as u32 * 4, &(0xA55A_0000u32 | value).to_be_bytes());
            }
            cpu.write(&mut side, 0xFFFF_FE92, &[0x11]);
            let cpu = &mut cpu.cpu;
            cpu.jump(long(0x3E0 + which * 4));
            cpu.vbr = long(0x3E8 + which * 4);
            cpu.gbr = 0x2000_4000;
            cpu.r = [0; 16];
            cpu.r[14] = cpu.gbr;
            cpu.r[15] = [0x0604_0000, 0x0603_F800][which];
        }
        for (message, said) in self.board.adapter.messages.iter_mut().zip([b"M_", b"OK", b"S_", b"OK"]) {
            *message = u16::from_be_bytes(*said);
        }
    }

    /// The SH-2s' memory, and both frames.
    pub fn memory(&self, region: &str) -> Option<&[u8]> {
        match region {
            "sdram" => Some(&self.board.sdram[..]),
            "frame" => Some(self.board.video.frames()),
            _ => None,
        }
    }

    pub fn memory_mut(&mut self, region: &str) -> Option<&mut [u8]> {
        (region == "sdram").then_some(&mut self.board.sdram[..])
    }

    /// Both processors, in a line for a developer.
    pub fn describe(&self) -> String {
        let a = &self.board.adapter;
        let [m, s] = [0, 1].map(|i| format!("{:08X}{}", self.cpus[i].cpu.pc, if self.cpus[i].cpu.asleep { " (asleep)" } else { "" }));
        format!("32X: {}, SH-2s {} at {m} and {s}, messages {:04X?}, picture: {}", if a.on { "on" } else { "off" }, if a.running { "running" } else { "held" }, a.messages, self.board.video.describe())
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.section(*b"S32X", 1);
        for (cpu, &time) in self.cpus.iter().zip(&self.times) {
            cpu.save_state(w);
            w.u64(time);
        }
        w.u64(self.now);
        w.u64(self.ran);
        w.u64(self.starts.unwrap_or(0));
        w.bytes(&self.vectors[0x70..0x74]);
        let b = &self.board;
        b.adapter.save_state(w);
        b.video.save_state(w);
        b.pwm.save_state(w);
        w.bytes(&b.sdram[..]);
        for i in 0..2 {
            w.bool(b.serial[i].is_some());
            w.u8(b.serial[i].unwrap_or(0));
            w.bool(b.stalled[i]);
        }
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.section(*b"S32X")?;
        for (cpu, time) in self.cpus.iter_mut().zip(&mut self.times) {
            cpu.load_state(r)?;
            *time = r.u64()?;
        }
        self.now = r.u64()?;
        self.ran = r.u64()?;
        self.starts = Some(r.u64()?).filter(|&at| at != 0);
        self.waits.iter_mut().for_each(Wait::stop);
        r.bytes_into(&mut self.vectors[0x70..0x74])?;
        let b = &mut self.board;
        b.adapter.load_state(r)?;
        b.video.load_state(r)?;
        b.pwm.load_state(r)?;
        r.bytes_into(&mut b.sdram[..])?;
        for i in 0..2 {
            let there = r.bool()?;
            let byte = r.u8()?;
            b.serial[i] = there.then_some(byte);
            b.stalled[i] = r.bool()?;
        }
        Ok(())
    }
}

/// What the 68000 finds in the cartridge's first 256 bytes without the
/// boot ROM: each vector leads to its jump in the table every game has at
/// 0x200 of the cartridge. After them are the two routines Sega's manual
/// has a game call to reach the cartridge's own registers, which are
/// hidden but while the cartridge is where a Genesis has it.
fn own_vectors() -> [u8; 0x100] {
    let mut v = [0; 0x100];
    for i in 1..0x30 {
        v[i * 4..i * 4 + 4].copy_from_slice(&(0x88_0200 + (i as u32 - 1) * 6).to_be_bytes());
    }
    v[0x70..0x74].fill(0);
    const SHOW: [u16; 4] = [0x08F9, 0x0000, 0x00A1, 0x5107]; // bset #0,$A15107
    const HIDE: [u16; 4] = [0x08B9, 0x0000, 0x00A1, 0x5107]; // bclr #0,$A15107
    // A byte, D0, to a register, (A1).
    let one = [&SHOW[..], &[0x1280], &HIDE, &[0x4E75]].concat();
    // Eight bytes from (A0) to the eight registers from 0xA130F1.
    let all = [
        &[0x48E7, 0x0140][..],         // movem.l d7/a1,-(sp)
        &SHOW,
        &[0x43F9, 0x00A1, 0x30F1],     // lea $A130F1,a1
        &[0x7E07],                     // moveq #7,d7
        &[0x1298, 0x5489],             // move.b (a0)+,(a1); addq.l #2,a1
        &[0x51CF, 0xFFFA],             // dbra d7
        &HIDE,
        &[0x4CDF, 0x0280, 0x4E75],     // movem.l (sp)+,d7/a1; rts
    ]
    .concat();
    for (at, words) in [(0xC0, one), (0xD4, all)] {
        for (i, word) in words.into_iter().enumerate() {
            v[at + i * 2..at + i * 2 + 2].copy_from_slice(&word.to_be_bytes());
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_recompiler_stays_off() {
        let mut s = S32x::new(false);
        let can = s.compiles();
        s.use_recompiler(false);
        assert!(!s.compiles() && !s.clone().compiles());
        s.power();
        assert!(!s.compiles());
        s.use_recompiler(true);
        assert_eq!(s.compiles(), can);
    }

    /// The master lets time pass, sends a number and waits for it to come
    /// back; the slave waits for one, keeps it and sends it back.
    #[test]
    fn waiting_and_compiled_code_change_nothing() {
        let programs: [(u32, &[u16]); 2] = [
            (0x400, &[0xE164, 0x4110, 0x8BFD, 0x7301, 0x2831, 0x6291, 0x3320, 0x8BFC, 0xAFF6, 0x0009]),
            (0x500, &[0x6281, 0x3420, 0x89FC, 0x6423, 0x2A42, 0x6BA2, 0x2941, 0xAFF7, 0x0009]),
        ];
        let start = |plain: bool| {
            let mut s = S32x::new(false);
            s.board.adapter.running = true;
            for (which, (at, code)) in programs.iter().enumerate() {
                for (i, op) in code.iter().enumerate() {
                    s.board.sdram[*at as usize + i * 2..][..2].copy_from_slice(&op.to_be_bytes());
                }
                let S32x { cpus, board, waits, .. } = &mut s;
                let mut side = Side { which, board, rom: &[0; 4], now: 0, waits: 0, wait: &mut Wait::default(), other: None };
                cpus[which].write(&mut side, 0xFFFF_FE92, &[0x11]);
                let cpu = &mut cpus[which].cpu;
                (cpu.pc, cpu.next, cpu.sr) = (0x0600_0000 + at, 0x0600_0002 + at, 0xF0);
                cpu.r[8..11].copy_from_slice(&[0x2000_4020, 0x2000_4022, 0x2600_1000]);
                if plain {
                    (waits[which].jit, waits[which].never) = (None, true);
                }
            }
            s
        };
        let state = |s: &S32x| {
            let mut w = StateWriter::new();
            s.cpus.iter().for_each(|c| c.save_state(&mut w));
            (s.times, w.into_bytes(), s.board.sdram.clone())
        };
        let (mut fast, mut plain) = (start(false), start(true));
        let mut waited = [false; 2];
        for i in 1..=2000 {
            fast.run(i * 487, &[0; 4]);
            plain.run(i * 487, &[0; 4]);
            assert!(state(&fast) == state(&plain), "by cycle {}", i * 487);
            waited = [0, 1].map(|w| waited[w] || fast.waits[w].waiting());
        }
        assert_eq!(waited, [true; 2]);
        assert!(plain.cpus[0].cpu.r[3] > 1000, "they talk: {:X?}", plain.cpus.map(|c| c.cpu.r));
    }
}
