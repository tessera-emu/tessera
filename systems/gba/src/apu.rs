//! Sound: the Game Boy's four channels, two FIFOs of samples that timers
//! play and DMA fills, and the mixer that adds them up.
//!
//! The mixer looks at its inputs at a fixed rate that `SOUNDBIAS` picks,
//! 32,768 times a second or two, four or eight times that, as the
//! handheld's pulse-width output does. What goes to the host is 32,768
//! samples a second, each the average of the looks in it.
//!
//! The FIFOs, the levels and the register masks follow NanoBoyAdvance
//! (GPL-3.0-or-later), whose author measured them on a handheld; the
//! channels' length and sweep corner cases are the Game Boy's, as mGBA
//! (MPL-2.0) keeps them here too.
//!
//! Not here: the low bits the output drops at the faster rates, and
//! whatever the handheld's amplifier does to the sound after that.

use tessera_core::{StateError, StateReader, StateWriter};

const DUTY: [[u8; 8]; 4] = [
    [0, 0, 0, 0, 0, 0, 0, 1], // 12.5%
    [1, 0, 0, 0, 0, 0, 0, 1], // 25%
    [1, 0, 0, 0, 0, 1, 1, 1], // 50%
    [0, 1, 1, 1, 1, 1, 1, 0], // 75%
];

/// Cycles between steps of the sequencer that clocks lengths, the sweep
/// and envelopes: 512 a second.
const SEQUENCER: u64 = 32_768;
/// Cycles to one sample for the host.
const OUT: u64 = 512;
/// Marks a timer that never fires (noise with shift 14 or 15).
const NEVER: u32 = u32::MAX;
/// What bits 0 and 1 of `SOUNDCNT_H` multiply the four channels by.
const PSG_VOLUME: [i32; 4] = [1, 2, 4, 0];

/// Which bits of 0x60 to 0x81 read back, a byte each.
const READ_MASK: [u8; 0x22] = [
    0x7F, 0x00, 0xC0, 0xFF, 0x00, 0x40, 0x00, 0x00, // channel 1
    0xC0, 0xFF, 0x00, 0x00, 0x00, 0x40, 0x00, 0x00, // channel 2
    0xE0, 0x00, 0x00, 0xE0, 0x00, 0x40, 0x00, 0x00, // channel 3
    0x00, 0xFF, 0x00, 0x00, 0xFF, 0x40, 0x00, 0x00, // channel 4
    0x77, 0xFF, // SOUNDCNT_L
];

#[derive(Clone, Default)]
struct Length {
    counter: u16,
    enabled: bool,
}

impl Length {
    /// True when the counter just ran out: the channel turns off.
    fn clock(&mut self) -> bool {
        if self.enabled && self.counter > 0 {
            self.counter -= 1;
            return self.counter == 0;
        }
        false
    }

    /// A write to a channel's last register. Turning the length on in the
    /// half of the sequencer that doesn't clock it clocks it once more.
    /// True for a trigger.
    fn control(&mut self, channel_on: &mut bool, v: u8, max: u16, next_step: u8) -> bool {
        let trigger = v & 0x80 != 0;
        let was = self.enabled;
        self.enabled = v & 0x40 != 0;
        let skips = next_step & 1 == 1;
        if skips && !was && self.enabled && self.counter > 0 {
            self.counter -= 1;
            if self.counter == 0 && !trigger {
                *channel_on = false;
            }
        }
        if trigger && self.counter == 0 {
            self.counter = if self.enabled && skips { max - 1 } else { max };
        }
        trigger
    }

    fn save(&self, w: &mut StateWriter) {
        w.u16(self.counter);
        w.bool(self.enabled);
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.counter = r.u16()?;
        self.enabled = r.bool()?;
        Ok(())
    }
}

#[derive(Clone, Default)]
struct Envelope {
    initial: u8,
    up: bool,
    period: u8,
    volume: u8,
    timer: u8,
    /// It reached 0 or 15 and stopped until the next trigger.
    locked: bool,
}

impl Envelope {
    fn write(&mut self, v: u8) {
        self.initial = v >> 4;
        self.up = v & 0x08 != 0;
        self.period = v & 0x07;
    }

    fn trigger(&mut self) {
        self.volume = self.initial;
        self.locked = false;
        self.timer = if self.period == 0 { 8 } else { self.period };
    }

    fn clock(&mut self) {
        if self.period == 0 {
            return;
        }
        self.timer = self.timer.saturating_sub(1);
        if self.timer == 0 {
            self.timer = self.period;
            if self.locked {
                return;
            }
            if self.up && self.volume < 15 {
                self.volume += 1;
            } else if !self.up && self.volume > 0 {
                self.volume -= 1;
            } else {
                self.locked = true;
            }
        }
    }

    fn save(&self, w: &mut StateWriter) {
        for v in [self.initial, self.up as u8, self.period, self.volume, self.timer, self.locked as u8] {
            w.u8(v);
        }
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.initial = r.u8()?;
        self.up = r.bool()?;
        self.period = r.u8()?;
        self.volume = r.u8()?;
        self.timer = r.u8()?;
        self.locked = r.bool()?;
        Ok(())
    }
}

#[derive(Clone, Default)]
struct Pulse {
    enabled: bool,
    dac: bool,
    duty: u8,
    pos: u8,
    freq: u16,
    timer: u32,
    length: Length,
    env: Envelope,
}

impl Pulse {
    fn period(&self) -> u32 {
        (2048 - self.freq as u32) * 16
    }

    /// Eight steps either side of the middle, times the volume.
    fn output(&self) -> i32 {
        if !self.enabled {
            return 0;
        }
        let high = DUTY[self.duty as usize][self.pos as usize] != 0;
        if high { 8 * self.env.volume as i32 } else { -8 * self.env.volume as i32 }
    }

    fn advance(&mut self, mut cycles: u32) {
        if !self.enabled {
            return;
        }
        while cycles >= self.timer {
            cycles -= self.timer;
            self.pos = (self.pos + 1) & 7;
            self.timer = self.period();
        }
        self.timer -= cycles;
    }

    fn trigger(&mut self) {
        self.enabled = self.dac;
        self.timer = self.period();
        self.env.trigger();
    }

    fn save(&self, w: &mut StateWriter) {
        w.bool(self.enabled);
        w.bool(self.dac);
        w.u8(self.duty);
        w.u8(self.pos);
        w.u16(self.freq);
        w.u32(self.timer);
        self.length.save(w);
        self.env.save(w);
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.enabled = r.bool()?;
        self.dac = r.bool()?;
        self.duty = r.u8()? & 3;
        self.pos = r.u8()? & 7;
        self.freq = r.u16()? & 0x7FF;
        self.timer = r.u32()?;
        self.length.load(r)?;
        self.env.load(r)
    }
}

/// Channel 1's frequency sweep.
#[derive(Clone, Default)]
struct Sweep {
    period: u8,
    negate: bool,
    shift: u8,
    timer: u8,
    enabled: bool,
    shadow: u16,
    /// It subtracted since the last trigger: turning subtraction off
    /// afterwards turns the channel off.
    negate_used: bool,
}

impl Sweep {
    fn calc(&mut self) -> u16 {
        let delta = self.shadow >> self.shift;
        if self.negate {
            self.negate_used = true;
            self.shadow - delta
        } else {
            self.shadow + delta
        }
    }

    fn reload_timer(&mut self) {
        self.timer = if self.period == 0 { 8 } else { self.period };
    }

    fn save(&self, w: &mut StateWriter) {
        for v in [self.period, self.negate as u8, self.shift, self.timer, self.enabled as u8, self.negate_used as u8] {
            w.u8(v);
        }
        w.u16(self.shadow);
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.period = r.u8()?;
        self.negate = r.bool()?;
        self.shift = r.u8()? & 7;
        self.timer = r.u8()?;
        self.enabled = r.bool()?;
        self.negate_used = r.bool()?;
        self.shadow = r.u16()? & 0x7FF;
        Ok(())
    }
}

/// Channel 3: 4-bit samples from memory, in two banks of 32 that can
/// play one after the other.
#[derive(Clone, Default)]
struct Wave {
    enabled: bool,
    dac: bool,
    /// Both banks play, as one of 64.
    double: bool,
    /// The bank the register picks, and the one playing now.
    bank: u8,
    playing: u8,
    volume: u8,
    /// Three quarters, whatever `volume` says.
    force: bool,
    freq: u16,
    timer: u32,
    pos: u8,
    sample: u8,
    length: Length,
}

impl Wave {
    fn period(&self) -> u32 {
        (2048 - self.freq as u32) * 8
    }

    fn output(&self) -> i32 {
        if !self.enabled {
            return 0;
        }
        let by = if self.force { 3 } else { [0, 4, 2, 1][self.volume as usize] };
        (self.sample as i32 - 8) * 4 * by
    }

    fn advance(&mut self, mut cycles: u32, ram: &[[u8; 16]; 2]) {
        if !self.enabled {
            return;
        }
        while cycles >= self.timer {
            cycles -= self.timer;
            self.pos = (self.pos + 1) & 31;
            if self.pos == 0 && self.double {
                self.playing ^= 1;
            }
            let byte = ram[self.playing as usize][self.pos as usize / 2];
            self.sample = if self.pos & 1 == 0 { byte >> 4 } else { byte & 0x0F };
            self.timer = self.period();
        }
        self.timer -= cycles;
    }

    fn save(&self, w: &mut StateWriter) {
        for v in [self.enabled, self.dac, self.double, self.force] {
            w.bool(v);
        }
        for v in [self.bank, self.playing, self.volume, self.pos, self.sample] {
            w.u8(v);
        }
        w.u16(self.freq);
        w.u32(self.timer);
        self.length.save(w);
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        for v in [&mut self.enabled, &mut self.dac, &mut self.double, &mut self.force] {
            *v = r.bool()?;
        }
        self.bank = r.u8()? & 1;
        self.playing = r.u8()? & 1;
        self.volume = r.u8()? & 3;
        self.pos = r.u8()? & 31;
        self.sample = r.u8()? & 15;
        self.freq = r.u16()? & 0x7FF;
        self.timer = r.u32()?;
        self.length.load(r)
    }
}

#[derive(Clone, Default)]
struct Noise {
    enabled: bool,
    dac: bool,
    shift: u8,
    narrow: bool,
    divisor: u8,
    lfsr: u16,
    /// The bit that last fell off the end.
    high: bool,
    timer: u32,
    length: Length,
    env: Envelope,
}

impl Noise {
    fn period(&self) -> u32 {
        if self.shift >= 14 {
            return NEVER;
        }
        let div = if self.divisor == 0 { 32 } else { self.divisor as u32 * 64 };
        div << self.shift
    }

    fn output(&self) -> i32 {
        if !self.enabled {
            return 0;
        }
        if self.high { 8 * self.env.volume as i32 } else { -8 * self.env.volume as i32 }
    }

    fn advance(&mut self, mut cycles: u32) {
        if !self.enabled || self.timer == NEVER {
            return;
        }
        while cycles >= self.timer {
            cycles -= self.timer;
            self.high = self.lfsr & 1 != 0;
            self.lfsr >>= 1;
            if self.high {
                self.lfsr ^= if self.narrow { 0x60 } else { 0x6000 };
            }
            self.timer = self.period();
            if self.timer == NEVER {
                return;
            }
        }
        self.timer -= cycles;
    }

    fn trigger(&mut self) {
        self.enabled = self.dac;
        self.lfsr = if self.narrow { 0x40 } else { 0x4000 };
        self.timer = self.period();
        self.env.trigger();
    }

    fn save(&self, w: &mut StateWriter) {
        for v in [self.enabled, self.dac, self.narrow, self.high] {
            w.bool(v);
        }
        w.u8(self.shift);
        w.u8(self.divisor);
        w.u16(self.lfsr);
        w.u32(self.timer);
        self.length.save(w);
        self.env.save(w);
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        for v in [&mut self.enabled, &mut self.dac, &mut self.narrow, &mut self.high] {
            *v = r.bool()?;
        }
        self.shift = r.u8()? & 15;
        self.divisor = r.u8()? & 7;
        self.lfsr = r.u16()?;
        self.timer = r.u32()?;
        self.length.load(r)?;
        self.env.load(r)
    }
}

/// Seven words a game or a DMA writes, a word being played a byte at a
/// time, and the byte that sounds.
#[derive(Clone, Default)]
struct Fifo {
    data: [u32; 7],
    rd: u8,
    wr: u8,
    count: u8,
    pipe: u32,
    pipe_left: u8,
    latch: i8,
}

impl Fifo {
    /// Empties the words waiting; the one being played goes on.
    fn reset(&mut self) {
        self.data = [0; 7];
        (self.rd, self.wr, self.count) = (0, 0, 0);
    }

    /// A write of `size` bytes at `offset` in the register. Each makes a
    /// whole word of its own, the rest of it what that place in the queue
    /// held before. A write to a full queue empties it.
    fn write(&mut self, offset: u32, size: u32, value: u32) {
        let mask = if size == 4 { u32::MAX } else { ((1u32 << (size * 8)) - 1) << (offset * 8) };
        let slot = &mut self.data[self.wr as usize];
        *slot = *slot & !mask | (value << (offset * 8)) & mask;
        if self.count == 7 {
            self.reset();
            return;
        }
        self.wr = (self.wr + 1) % 7;
        self.count += 1;
    }

    /// Its timer ran out: the next byte sounds. True when it's time to
    /// ask for more.
    fn clock(&mut self) -> bool {
        let ask = self.count <= 3;
        if self.pipe_left == 0 && self.count > 0 {
            self.pipe = self.data[self.rd as usize];
            self.rd = (self.rd + 1) % 7;
            self.count -= 1;
            self.pipe_left = 4;
        }
        self.latch = self.pipe as i8;
        if self.pipe_left > 0 {
            self.pipe >>= 8;
            self.pipe_left -= 1;
        }
        ask
    }

    fn save(&self, w: &mut StateWriter) {
        for v in self.data {
            w.u32(v);
        }
        for v in [self.rd, self.wr, self.count, self.pipe_left, self.latch as u8] {
            w.u8(v);
        }
        w.u32(self.pipe);
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        for v in &mut self.data {
            *v = r.u32()?;
        }
        self.rd = r.u8()? % 7;
        self.wr = r.u8()? % 7;
        self.count = r.u8()?.min(7);
        self.pipe_left = r.u8()?.min(4);
        self.latch = r.u8()? as i8;
        self.pipe = r.u32()?;
        Ok(())
    }
}

pub struct Apu {
    /// Bit 7 of `SOUNDCNT_X`.
    on: bool,
    /// 0x60 to 0x81 as written.
    regs: [u8; 0x22],
    ch1: Pulse,
    sweep: Sweep,
    ch2: Pulse,
    ch3: Wave,
    ch4: Noise,
    wave_ram: [[u8; 16]; 2],
    /// The sequencer step that runs next, and when.
    step: u8,
    next_step: u64,
    control: u16,
    bias: u16,
    fifo: [Fifo; 2],

    /// How far the channels have run, when the mixer looks next, and what
    /// it has seen since the last sample it gave the host.
    at: u64,
    next_look: u64,
    sum: (i32, i32),
    looks: i32,
    out: Vec<f32>,
}

impl Default for Apu {
    fn default() -> Self {
        Self::new()
    }
}

impl Apu {
    pub fn new() -> Self {
        Self {
            on: false,
            regs: [0; 0x22],
            ch1: Pulse::default(),
            sweep: Sweep::default(),
            ch2: Pulse::default(),
            ch3: Wave::default(),
            ch4: Noise::default(),
            wave_ram: [[0; 16]; 2],
            step: 0,
            next_step: SEQUENCER,
            control: 0,
            bias: 0x200,
            fifo: [Fifo::default(), Fifo::default()],
            at: 0,
            next_look: OUT,
            sum: (0, 0),
            looks: 0,
            out: Vec::new(),
        }
    }

    /// Interleaved stereo samples made so far.
    pub fn drain(&mut self, out: &mut Vec<f32>) {
        out.append(&mut self.out);
    }

    fn interval(&self) -> u64 {
        OUT >> (self.bias >> 14)
    }

    /// Catch up with the machine's clock.
    pub fn run(&mut self, to: u64) {
        while self.at < to {
            let mut next = to.min(self.next_look);
            if self.on {
                next = next.min(self.next_step);
            }
            let cycles = (next - self.at) as u32;
            if self.on {
                self.ch1.advance(cycles);
                self.ch2.advance(cycles);
                self.ch3.advance(cycles, &self.wave_ram);
                self.ch4.advance(cycles);
            }
            self.at = next;
            if self.on && next == self.next_step {
                self.sequencer_step();
                self.next_step += SEQUENCER;
            }
            if next == self.next_look {
                self.look();
                self.next_look += self.interval();
            }
        }
    }

    /// The mixer takes its inputs as they stand.
    fn look(&mut self) {
        self.sum.0 += self.mix(true);
        self.sum.1 += self.mix(false);
        self.looks += 1;
        if self.at.is_multiple_of(OUT) {
            let scale = 1.0 / (512.0 * self.looks as f32);
            self.out.push(self.sum.0 as f32 * scale);
            self.out.push(self.sum.1 as f32 * scale);
            self.sum = (0, 0);
            self.looks = 0;
        }
    }

    /// One side's level, around zero: ten bits, the middle of which the
    /// bias register sets.
    fn mix(&self, left: bool) -> i32 {
        if !self.on {
            return 0;
        }
        let cnt = u16::from_le_bytes([self.regs[0x20], self.regs[0x21]]);
        let (enables, master) = if left { (cnt >> 12, cnt >> 4 & 7) } else { (cnt >> 8 & 15, cnt & 7) };
        let channels = [self.ch1.output(), self.ch2.output(), self.ch3.output(), self.ch4.output()];
        let mut psg = 0;
        for (i, v) in channels.iter().enumerate() {
            if enables & (1 << i) != 0 {
                psg += v;
            }
        }
        let mut level = (psg * PSG_VOLUME[(self.control & 3) as usize] * (master as i32 + 1)) >> 5;
        for (n, fifo) in self.fifo.iter().enumerate() {
            let side = if left { 9 } else { 8 } + 4 * n;
            if self.control & (1 << side) != 0 {
                level += fifo.latch as i32 * if self.control & (4 << n) != 0 { 4 } else { 2 };
            }
        }
        let bias = (self.bias & 0x3FE) as i32;
        (level + bias).clamp(0, 0x3FF) - bias
    }

    fn sequencer_step(&mut self) {
        let step = self.step;
        if step & 1 == 0 {
            if self.ch1.length.clock() {
                self.ch1.enabled = false;
            }
            if self.ch2.length.clock() {
                self.ch2.enabled = false;
            }
            if self.ch3.length.clock() {
                self.ch3.enabled = false;
            }
            if self.ch4.length.clock() {
                self.ch4.enabled = false;
            }
        }
        if step == 2 || step == 6 {
            self.clock_sweep();
        }
        if step == 7 {
            self.ch1.env.clock();
            self.ch2.env.clock();
            self.ch4.env.clock();
        }
        self.step = (step + 1) & 7;
    }

    fn clock_sweep(&mut self) {
        let s = &mut self.sweep;
        s.timer = s.timer.saturating_sub(1);
        if s.timer != 0 {
            return;
        }
        s.reload_timer();
        if !s.enabled || s.period == 0 {
            return;
        }
        let new = s.calc();
        if new > 2047 {
            self.ch1.enabled = false;
        } else if s.shift != 0 {
            s.shadow = new;
            self.ch1.freq = new;
            if s.calc() > 2047 {
                self.ch1.enabled = false;
            }
        }
    }

    fn trigger_sweep(&mut self) {
        let s = &mut self.sweep;
        s.shadow = self.ch1.freq;
        s.reload_timer();
        s.enabled = s.period != 0 || s.shift != 0;
        s.negate_used = false;
        if s.shift != 0 && s.calc() > 2047 {
            self.ch1.enabled = false;
        }
    }

    /// A timer ran out at `at`: the FIFOs it plays move on. A bit for
    /// each that wants its DMA.
    pub fn timer_overflow(&mut self, timer: usize, at: u64) -> u8 {
        if !self.on {
            return 0;
        }
        self.run(at);
        let mut asks = 0;
        for n in 0..2 {
            if (self.control >> (10 + 4 * n) & 1) as usize == timer && self.fifo[n].clock() {
                asks |= 1 << n;
            }
        }
        asks
    }

    /// A write to a FIFO's register: `offset` and `size` in bytes.
    pub fn fifo_write(&mut self, n: usize, offset: u32, size: u32, value: u32) {
        self.fifo[n].write(offset, size, value);
    }

    /// The sixteen bytes of wave memory a game reaches: the bank that
    /// isn't picked to play.
    pub fn wave_read(&self, at: usize) -> u8 {
        self.wave_ram[(self.ch3.bank ^ 1) as usize][at & 15]
    }

    /// A register by its even address, 0x60 to 0x8A.
    pub fn read(&self, reg: u32) -> u16 {
        match reg {
            0x60..=0x80 => {
                let i = reg as usize - 0x60;
                u16::from_le_bytes([self.regs[i] & READ_MASK[i], self.regs[i + 1] & READ_MASK[i + 1]])
            }
            0x82 => self.control & 0x770F,
            0x84 => {
                let on = [self.ch1.enabled, self.ch2.enabled, self.ch3.enabled, self.ch4.enabled];
                let mut v = (self.on as u16) << 7;
                for (i, on) in on.iter().enumerate() {
                    v |= (*on as u16) << i;
                }
                v
            }
            0x88 => self.bias & 0xC3FE,
            _ => 0,
        }
    }

    /// A byte written to 0x60..0xA0.
    pub fn write(&mut self, addr: u32, v: u8) {
        match addr {
            0x60..=0x81 => {
                // Off, the channels take nothing.
                if self.on {
                    self.regs[addr as usize - 0x60] = v;
                    self.write_channel(addr, v);
                }
            }
            0x82 => self.control = self.control & 0xFF00 | v as u16,
            0x83 => {
                self.control = self.control & 0x00FF | (v as u16) << 8;
                if v & 0x08 != 0 {
                    self.fifo[0].reset();
                }
                if v & 0x80 != 0 {
                    self.fifo[1].reset();
                }
            }
            0x84 => {
                let on = v & 0x80 != 0;
                if self.on && !on {
                    // The channels and their registers clear; wave
                    // memory stays, and so does the byte each FIFO was
                    // playing.
                    self.regs = [0; 0x22];
                    self.ch1 = Pulse::default();
                    self.sweep = Sweep::default();
                    self.ch2 = Pulse::default();
                    self.ch3 = Wave::default();
                    self.ch4 = Noise::default();
                    self.fifo[0].reset();
                    self.fifo[1].reset();
                } else if !self.on && on {
                    self.step = 0;
                    self.next_step = self.at + SEQUENCER;
                }
                self.on = on;
            }
            0x88 => self.bias = self.bias & 0xFF00 | (v & 0xFE) as u16,
            0x89 => {
                self.bias = self.bias & 0x00FF | (v as u16 & 0xC3) << 8;
                // The mixer keeps to whole multiples of its interval.
                let every = self.interval();
                self.next_look = (self.at / every + 1) * every;
            }
            0x90..=0x9F => self.wave_ram[(self.ch3.bank ^ 1) as usize][addr as usize & 15] = v,
            _ => {}
        }
    }

    fn write_channel(&mut self, addr: u32, v: u8) {
        let step = self.step;
        match addr {
            0x60 => {
                let s = &mut self.sweep;
                s.period = (v >> 4) & 7;
                let negate = v & 0x08 != 0;
                if s.negate && !negate && s.negate_used {
                    self.ch1.enabled = false;
                }
                s.negate = negate;
                s.shift = v & 7;
            }
            0x62 | 0x68 => {
                let ch = if addr == 0x62 { &mut self.ch1 } else { &mut self.ch2 };
                ch.duty = v >> 6;
                ch.length.counter = 64 - (v & 0x3F) as u16;
            }
            0x63 | 0x69 => {
                let ch = if addr == 0x63 { &mut self.ch1 } else { &mut self.ch2 };
                ch.env.write(v);
                ch.dac = v & 0xF8 != 0;
                ch.enabled &= ch.dac;
            }
            0x64 | 0x6C => {
                let ch = if addr == 0x64 { &mut self.ch1 } else { &mut self.ch2 };
                ch.freq = ch.freq & 0x700 | v as u16;
            }
            0x65 | 0x6D => {
                let ch = if addr == 0x65 { &mut self.ch1 } else { &mut self.ch2 };
                ch.freq = ch.freq & 0xFF | (v as u16 & 7) << 8;
                if ch.length.control(&mut ch.enabled, v, 64, step) {
                    ch.trigger();
                    if addr == 0x65 {
                        self.trigger_sweep();
                    }
                }
            }
            0x70 => {
                let ch = &mut self.ch3;
                ch.double = v & 0x20 != 0;
                ch.bank = (v >> 6) & 1;
                if !ch.enabled {
                    ch.playing = ch.bank;
                }
                ch.dac = v & 0x80 != 0;
                ch.enabled &= ch.dac;
            }
            0x72 => self.ch3.length.counter = 256 - v as u16,
            0x73 => {
                self.ch3.volume = (v >> 5) & 3;
                self.ch3.force = v & 0x80 != 0;
            }
            0x74 => self.ch3.freq = self.ch3.freq & 0x700 | v as u16,
            0x75 => {
                let ch = &mut self.ch3;
                ch.freq = ch.freq & 0xFF | (v as u16 & 7) << 8;
                if ch.length.control(&mut ch.enabled, v, 256, step) {
                    ch.enabled = ch.dac;
                    ch.pos = 0;
                    ch.playing = if ch.double { 0 } else { ch.bank };
                    ch.timer = ch.period();
                }
            }
            0x78 => self.ch4.length.counter = 64 - (v & 0x3F) as u16,
            0x79 => {
                let ch = &mut self.ch4;
                ch.env.write(v);
                ch.dac = v & 0xF8 != 0;
                ch.enabled &= ch.dac;
            }
            0x7C => {
                let ch = &mut self.ch4;
                ch.divisor = v & 7;
                ch.narrow = v & 0x08 != 0;
                ch.shift = v >> 4;
                if ch.timer == NEVER {
                    ch.timer = ch.period();
                }
            }
            0x7D => {
                let ch = &mut self.ch4;
                if ch.length.control(&mut ch.enabled, v, 64, step) {
                    ch.trigger();
                }
            }
            _ => {}
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.bool(self.on);
        w.bytes(&self.regs);
        self.ch1.save(w);
        self.sweep.save(w);
        self.ch2.save(w);
        self.ch3.save(w);
        self.ch4.save(w);
        w.bytes(&self.wave_ram[0]);
        w.bytes(&self.wave_ram[1]);
        w.u8(self.step);
        w.u16(self.control);
        w.u16(self.bias);
        for f in &self.fifo {
            f.save(w);
        }
        for v in [self.next_step, self.at, self.next_look] {
            w.u64(v);
        }
        for v in [self.sum.0, self.sum.1, self.looks] {
            w.u32(v as u32);
        }
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.on = r.bool()?;
        r.bytes_into(&mut self.regs)?;
        self.ch1.load(r)?;
        self.sweep.load(r)?;
        self.ch2.load(r)?;
        self.ch3.load(r)?;
        self.ch4.load(r)?;
        r.bytes_into(&mut self.wave_ram[0])?;
        r.bytes_into(&mut self.wave_ram[1])?;
        self.step = r.u8()? & 7;
        self.control = r.u16()?;
        self.bias = r.u16()?;
        for f in &mut self.fifo {
            f.load(r)?;
        }
        for v in [&mut self.next_step, &mut self.at, &mut self.next_look] {
            *v = r.u64()?;
        }
        self.sum = (r.u32()? as i32, r.u32()? as i32);
        self.looks = r.u32()? as i32;
        // A state can't leave the mixer waiting on a time that's gone.
        if self.next_look <= self.at {
            let every = self.interval();
            self.next_look = (self.at / every + 1) * every;
        }
        if self.next_step <= self.at {
            self.next_step = self.at + SEQUENCER;
        }
        self.out.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on() -> Apu {
        let mut apu = Apu::new();
        apu.write(0x84, 0x80);
        apu
    }

    #[test]
    fn a_sample_every_512_cycles() {
        let mut apu = Apu::new();
        apu.run(512 * 100 + 5);
        assert_eq!(apu.out.len(), 200);
        // Faster looks, the same number of samples.
        apu.write(0x89, 0xC2);
        apu.run(512 * 200);
        assert_eq!(apu.out.len(), 400);
    }

    #[test]
    fn a_fifo_plays_a_word_low_byte_first_and_asks_for_more() {
        let mut apu = on();
        // FIFO A on both sides at full volume, on timer 0.
        apu.write(0x82, 0x04);
        apu.write(0x83, 0x43);
        apu.fifo_write(0, 0, 4, 0x0403_0201);
        let mut heard = Vec::new();
        for i in 0..5u64 {
            assert_eq!(apu.timer_overflow(0, i * 100), 1, "three words or fewer: ask");
            heard.push(apu.fifo[0].latch);
        }
        assert_eq!(heard, [1, 2, 3, 4, 0]);
        assert_eq!(apu.mix(true), 0);
        apu.fifo[0].latch = 100;
        assert_eq!(apu.mix(true), 400);
        apu.fifo[0].latch = -128;
        assert_eq!(apu.mix(false), -512);
        // Timer 1 is the other one's.
        assert_eq!(apu.timer_overflow(1, 600), 2);
    }

    #[test]
    fn a_full_fifo_stops_asking_and_an_eighth_word_empties_it() {
        let mut apu = on();
        apu.write(0x83, 0x40);
        for i in 0..4 {
            apu.fifo_write(0, 0, 4, i);
        }
        assert_eq!(apu.timer_overflow(0, 10), 0);
        for i in 0..4 {
            apu.fifo_write(0, 0, 4, i);
        }
        assert_eq!(apu.fifo[0].count, 7);
        apu.fifo_write(0, 0, 4, 9);
        assert_eq!(apu.fifo[0].count, 0);
    }

    #[test]
    fn a_square_wave_at_the_right_pitch() {
        let mut apu = on();
        apu.write(0x80, 0x77);
        apu.write(0x81, 0x11);
        apu.write(0x82, 0x02);
        apu.write(0x62, 0x80);
        apu.write(0x63, 0xF0);
        // 2048 - 1024 = 1024: 131072 / 1024 = 128 Hz.
        apu.write(0x64, 0x00);
        apu.write(0x65, 0x84);
        assert_eq!(apu.read(0x84), 0x81);
        apu.run(16_777_216);
        let left: Vec<f32> = apu.out.iter().step_by(2).copied().collect();
        let rises = left.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        assert!((127..=129).contains(&rises), "{rises} cycles in a second");
        // Full volume on one channel: 120 * 4 * 8 / 32 of 512.
        let peak = left.iter().fold(0.0f32, |a, v| a.max(*v));
        assert!((peak - 120.0 / 512.0).abs() < 0.001, "{peak}");
    }

    #[test]
    fn the_length_turns_a_channel_off() {
        let mut apu = on();
        apu.write(0x63, 0xF0);
        apu.write(0x62, 0x3F);
        apu.write(0x65, 0xC0);
        assert_eq!(apu.read(0x84) & 1, 1);
        apu.run(SEQUENCER * 2);
        assert_eq!(apu.read(0x84) & 1, 0);
    }

    #[test]
    fn off_clears_the_channels_and_keeps_wave_memory() {
        let mut apu = on();
        apu.write(0x90, 0xAB);
        apu.write(0x80, 0x77);
        apu.write(0x84, 0x00);
        assert_eq!(apu.read(0x80), 0);
        apu.write(0x80, 0x77);
        assert_eq!(apu.read(0x80), 0, "nothing is taken while it's off");
        assert_eq!(apu.wave_read(0), 0xAB);
    }

    #[test]
    fn a_state_comes_back() {
        let mut apu = on();
        apu.write(0x63, 0xF3);
        apu.write(0x65, 0x87);
        apu.fifo_write(1, 0, 4, 0x1234_5678);
        apu.run(100_000);
        let mut w = StateWriter::new();
        apu.save(&mut w);
        let bytes = w.into_bytes();
        let mut other = Apu::new();
        other.load(&mut StateReader::new(&bytes)).unwrap();
        apu.out.clear();
        apu.run(400_000);
        other.run(400_000);
        assert_eq!(apu.out, other.out);
    }
}
