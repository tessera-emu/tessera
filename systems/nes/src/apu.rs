//! The 2A03's sound: two pulse channels, a triangle, noise and the delta
//! modulation channel (DMC), with the frame counter that clocks their
//! envelopes, sweeps and length counters. Written from the NESdev wiki's APU
//! pages; the PAL figures are Mesen's (GPL-3.0).
//!
//! Each CPU cycle produces one mixed level; those are averaged down to
//! [`AUDIO_RATE`] and passed through the console's high-pass filters.
//! The cartridge's own sound, if it has any, is mixed in before the filters.

use tessera_core::{StateError, StateReader, StateWriter};

use crate::Tv;

pub const AUDIO_RATE: u32 = 48_000;

const LENGTHS: [u8; 32] = [
    10, 254, 20, 2, 40, 4, 80, 6, 160, 8, 60, 10, 14, 12, 26, 14, 12, 16, 24, 18, 48, 20, 96, 22,
    192, 24, 72, 26, 16, 28, 32, 30,
];
const DUTIES: [u8; 4] = [0b0100_0000, 0b0110_0000, 0b0111_1000, 0b1001_1111];
const TRIANGLE: [u8; 32] = [
    15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12,
    13, 14, 15,
];
const NOISE_PERIODS: [u16; 16] = [
    4, 8, 16, 32, 64, 96, 128, 160, 202, 254, 380, 508, 762, 1016, 2034, 4068,
];
const NOISE_PERIODS_PAL: [u16; 16] = [
    4, 8, 14, 30, 60, 88, 118, 148, 188, 236, 354, 472, 708, 944, 1890, 3778,
];
const DMC_RATES_PAL: [u16; 16] = [
    398, 354, 316, 298, 276, 236, 210, 198, 176, 148, 132, 118, 98, 78, 66, 50,
];
/// The frame counter's steps, in CPU cycles: the quarters, the cycle the
/// interrupt is first raised, and the end of the longer sequence.
const STEPS: [u32; 5] = [7457, 14913, 22371, 29828, 37281];
const STEPS_PAL: [u32; 5] = [8313, 16627, 24939, 33252, 41565];
const DMC_RATES: [u16; 16] = [
    428, 380, 340, 320, 286, 254, 226, 214, 190, 160, 142, 128, 106, 84, 72, 54,
];

/// How much longer a channel plays. The half-frame clock comes between a
/// write and what it does here: a new halt flag takes hold after it, and a
/// new length is lost if that clock had one to count down.
#[derive(Debug, Clone, Default)]
struct Length {
    count: u8,
    halt: bool,
    new_halt: bool,
    /// The length written, and what `count` was then.
    new: Option<(u8, u8)>,
}

impl Length {
    fn load_index(&mut self, v: u8) {
        self.new = Some((LENGTHS[v as usize >> 3], self.count));
    }

    fn clock(&mut self) {
        if self.count > 0 && !self.halt {
            self.count -= 1;
        }
    }

    /// What was written takes hold.
    fn apply(&mut self) {
        self.halt = self.new_halt;
        if let Some((new, was)) = self.new.take()
            && self.count == was
        {
            self.count = new;
        }
    }

    fn save(&self, w: &mut StateWriter) {
        w.u8(self.count);
        w.bool(self.halt);
        w.bool(self.new_halt);
        w.bool(self.new.is_some());
        let (new, was) = self.new.unwrap_or_default();
        w.u8(new);
        w.u8(was);
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.count = r.u8()?;
        self.halt = r.bool()?;
        self.new_halt = r.bool()?;
        let some = r.bool()?;
        let new = (r.u8()?, r.u8()?);
        self.new = some.then_some(new);
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
struct Envelope {
    start: bool,
    constant: bool,
    volume: u8,
    divider: u8,
    decay: u8,
}

impl Envelope {
    fn clock(&mut self, looping: bool) {
        if self.start {
            self.start = false;
            self.decay = 15;
            self.divider = self.volume;
        } else if self.divider == 0 {
            self.divider = self.volume;
            if self.decay > 0 {
                self.decay -= 1;
            } else if looping {
                self.decay = 15;
            }
        } else {
            self.divider -= 1;
        }
    }

    fn output(&self) -> u8 {
        if self.constant {
            self.volume
        } else {
            self.decay
        }
    }

    fn write(&mut self, v: u8) {
        self.constant = v & 0x10 != 0;
        self.volume = v & 0x0F;
    }

    fn save(&self, w: &mut StateWriter) {
        for v in [self.start, self.constant] {
            w.bool(v);
        }
        for v in [self.volume, self.divider, self.decay] {
            w.u8(v);
        }
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.start = r.bool()?;
        self.constant = r.bool()?;
        // What it puts out picks from the mixer's tables.
        self.volume = r.u8()? & 0x0F;
        self.divider = r.u8()?;
        self.decay = r.u8()? & 0x0F;
        Ok(())
    }
}

/// `n` clocks of a timer that counts down to 0 and starts again from
/// `from`. Returns how many times it did.
fn run_down(timer: &mut u16, from: u16, n: u32) -> u32 {
    if n <= *timer as u32 {
        *timer -= n as u16;
        return 0;
    }
    let past = n - *timer as u32 - 1;
    let round = from as u32 + 1;
    *timer = from - (past % round) as u16;
    1 + past / round
}

#[derive(Debug, Clone, Default)]
pub struct Pulse {
    /// Pulse 1 negates its sweep in ones' complement.
    first: bool,
    /// MMC5's have no sweep, nor its limits on the pitch.
    plain: bool,
    enabled: bool,
    duty: u8,
    step: u8,
    period: u16,
    timer: u16,
    length: Length,
    envelope: Envelope,
    sweep_enabled: bool,
    sweep_period: u8,
    sweep_negate: bool,
    sweep_shift: u8,
    sweep_divider: u8,
    sweep_reload: bool,
}

impl Pulse {
    pub fn mmc5() -> Self {
        Self {
            plain: true,
            ..Self::default()
        }
    }

    pub fn enable(&mut self, on: bool) {
        self.enabled = on;
        if !on {
            self.length.count = 0;
        }
    }

    pub fn playing(&self) -> bool {
        self.length.count > 0
    }

    pub fn clock_quarter(&mut self) {
        self.envelope.clock(self.length.halt);
    }

    fn target(&self) -> u16 {
        let change = self.period >> self.sweep_shift;
        if self.sweep_negate {
            self.period
                .wrapping_sub(change)
                .wrapping_sub(self.first as u16)
        } else {
            self.period + change
        }
    }

    fn muted(&self) -> bool {
        !self.plain && (self.period < 8 || (!self.sweep_negate && self.target() > 0x7FF))
    }

    pub fn write(&mut self, reg: u16, v: u8) {
        match reg & 3 {
            0 => {
                self.duty = v >> 6;
                self.length.new_halt = v & 0x20 != 0;
                self.envelope.write(v);
            }
            1 if self.plain => {}
            1 => {
                self.sweep_enabled = v & 0x80 != 0;
                self.sweep_period = (v >> 4) & 7;
                self.sweep_negate = v & 0x08 != 0;
                self.sweep_shift = v & 7;
                self.sweep_reload = true;
            }
            2 => self.period = (self.period & 0x700) | v as u16,
            _ => {
                self.period = (self.period & 0xFF) | ((v as u16 & 7) << 8);
                if self.enabled {
                    self.length.load_index(v);
                }
                self.step = 0;
                self.envelope.start = true;
            }
        }
        if self.plain {
            self.length.apply();
        }
    }

    /// `n` calls of [`Self::clock_timer`].
    fn run_timer(&mut self, n: u32) {
        let steps = run_down(&mut self.timer, self.period, n);
        self.step = (self.step as u32 + steps) as u8 & 7;
    }

    /// What it puts out stays 0 whatever its timer does.
    fn quiet(&self) -> bool {
        self.length.count == 0 || self.muted() || self.envelope.output() == 0
    }

    /// Calls of [`Self::clock_timer`] that can't change what it puts out.
    pub fn steady(&self) -> u32 {
        if self.quiet() {
            u32::MAX
        } else {
            self.timer as u32
        }
    }

    /// Clocked every other CPU cycle.
    pub fn clock_timer(&mut self) {
        if self.timer == 0 {
            self.timer = self.period;
            self.step = (self.step + 1) & 7;
        } else {
            self.timer -= 1;
        }
    }

    pub fn clock_half(&mut self) {
        self.length.clock();
        if self.sweep_divider == 0 && self.sweep_enabled && self.sweep_shift > 0 && !self.muted() {
            self.period = self.target();
        }
        if self.sweep_divider == 0 || self.sweep_reload {
            self.sweep_divider = self.sweep_period;
            self.sweep_reload = false;
        } else {
            self.sweep_divider -= 1;
        }
    }

    pub fn output(&self) -> u8 {
        if self.length.count == 0
            || self.muted()
            || DUTIES[self.duty as usize] & (0x80 >> self.step) == 0
        {
            0
        } else {
            self.envelope.output()
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        for v in [
            self.enabled,
            self.sweep_enabled,
            self.sweep_negate,
            self.sweep_reload,
        ] {
            w.bool(v);
        }
        for v in [
            self.duty,
            self.step,
            self.sweep_period,
            self.sweep_shift,
            self.sweep_divider,
        ] {
            w.u8(v);
        }
        w.u16(self.period);
        w.u16(self.timer);
        self.length.save(w);
        self.envelope.save(w);
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.enabled = r.bool()?;
        self.sweep_enabled = r.bool()?;
        self.sweep_negate = r.bool()?;
        self.sweep_reload = r.bool()?;
        for v in [
            &mut self.duty,
            &mut self.step,
            &mut self.sweep_period,
            &mut self.sweep_shift,
            &mut self.sweep_divider,
        ] {
            *v = r.u8()?;
        }
        self.duty &= 3;
        self.step &= 7;
        self.period = r.u16()?;
        self.timer = r.u16()?;
        self.length.load(r)?;
        self.envelope.load(r)
    }
}

#[derive(Debug, Clone, Default)]
struct Triangle {
    enabled: bool,
    control: bool,
    reload_value: u8,
    linear: u8,
    reload: bool,
    period: u16,
    timer: u16,
    step: u8,
    length: Length,
}

impl Triangle {
    fn write(&mut self, reg: u16, v: u8) {
        match reg & 3 {
            0 => {
                self.control = v & 0x80 != 0;
                self.length.new_halt = self.control;
                self.reload_value = v & 0x7F;
            }
            2 => self.period = (self.period & 0x700) | v as u16,
            3 => {
                self.period = (self.period & 0xFF) | ((v as u16 & 7) << 8);
                if self.enabled {
                    self.length.load_index(v);
                }
                self.reload = true;
            }
            _ => {}
        }
    }

    fn clock_timer(&mut self) {
        if self.timer == 0 {
            self.timer = self.period;
            if self.length.count > 0 && self.linear > 0 {
                self.step = (self.step + 1) & 31;
            }
        } else {
            self.timer -= 1;
        }
    }

    /// `n` calls of [`Self::clock_timer`].
    fn run_timer(&mut self, n: u32) {
        let steps = run_down(&mut self.timer, self.period, n);
        if !self.quiet() {
            self.step = (self.step as u32 + steps) as u8 & 31;
        }
    }

    /// It stays on its step.
    fn quiet(&self) -> bool {
        self.length.count == 0 || self.linear == 0
    }

    fn clock_quarter(&mut self) {
        if self.reload {
            self.linear = self.reload_value;
        } else if self.linear > 0 {
            self.linear -= 1;
        }
        if !self.control {
            self.reload = false;
        }
    }

    fn clock_half(&mut self) {
        self.length.clock();
    }

    fn output(&self) -> u8 {
        // Periods under 2 are ultrasonic; games use them to silence it,
        // which on hardware leaves the level at the midpoint.
        if self.period < 2 {
            7
        } else {
            TRIANGLE[self.step as usize]
        }
    }

    fn save(&self, w: &mut StateWriter) {
        for v in [self.enabled, self.control, self.reload] {
            w.bool(v);
        }
        for v in [self.reload_value, self.linear, self.step] {
            w.u8(v);
        }
        w.u16(self.period);
        w.u16(self.timer);
        self.length.save(w);
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.enabled = r.bool()?;
        self.control = r.bool()?;
        self.reload = r.bool()?;
        for v in [&mut self.reload_value, &mut self.linear, &mut self.step] {
            *v = r.u8()?;
        }
        self.step &= 31;
        self.period = r.u16()?;
        self.timer = r.u16()?;
        self.length.load(r)?;
        Ok(())
    }
}

#[derive(Debug, Clone)]
struct Noise {
    enabled: bool,
    periods: &'static [u16; 16],
    short_mode: bool,
    period: u16,
    timer: u16,
    shift: u16,
    length: Length,
    envelope: Envelope,
}

impl Default for Noise {
    fn default() -> Self {
        Self {
            enabled: false,
            short_mode: false,
            periods: &NOISE_PERIODS,
            period: NOISE_PERIODS[0],
            timer: 0,
            shift: 1,
            length: Length::default(),
            envelope: Envelope::default(),
        }
    }
}

impl Noise {
    fn write(&mut self, reg: u16, v: u8) {
        match reg & 3 {
            0 => {
                self.length.new_halt = v & 0x20 != 0;
                self.envelope.write(v);
            }
            2 => {
                self.short_mode = v & 0x80 != 0;
                self.period = self.periods[v as usize & 0x0F];
            }
            3 => {
                if self.enabled {
                    self.length.load_index(v);
                }
                self.envelope.start = true;
            }
            _ => {}
        }
    }

    fn clock_timer(&mut self) {
        self.run_timer(1);
    }

    /// `n` calls of [`Self::clock_timer`].
    fn run_timer(&mut self, n: u32) {
        for _ in 0..run_down(&mut self.timer, self.period - 1, n) {
            let other = if self.short_mode { 6 } else { 1 };
            let feedback = (self.shift ^ (self.shift >> other)) & 1;
            self.shift = (self.shift >> 1) | (feedback << 14);
        }
    }

    fn clock_half(&mut self) {
        self.length.clock();
    }

    fn output(&self) -> u8 {
        if self.length.count == 0 || self.shift & 1 != 0 {
            0
        } else {
            self.envelope.output()
        }
    }

    fn save(&self, w: &mut StateWriter) {
        w.bool(self.enabled);
        w.bool(self.short_mode);
        for v in [self.period, self.timer, self.shift] {
            w.u16(v);
        }
        self.length.save(w);
        self.envelope.save(w);
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.enabled = r.bool()?;
        self.short_mode = r.bool()?;
        self.period = r.u16()?.max(1);
        self.timer = r.u16()?;
        self.shift = r.u16()?;
        self.length.load(r)?;
        self.envelope.load(r)
    }
}

#[derive(Debug, Clone)]
struct Dmc {
    rates: &'static [u16; 16],
    irq_enabled: bool,
    looping: bool,
    rate: u16,
    timer: u16,
    level: u8,
    sample_addr: u16,
    sample_len: u16,
    addr: u16,
    remaining: u16,
    buffer: Option<u8>,
    shift: u8,
    bits: u8,
    silent: bool,
    irq: bool,
    /// Cycles until 0x4015 turning it on, or off, takes hold.
    on_in: u8,
    off_in: u8,
    /// Cycles until the end of the sample takes hold.
    tail: u8,
    /// It was turned off: a byte it asked for isn't wanted now.
    stop: bool,
}

impl Default for Dmc {
    fn default() -> Self {
        Self {
            irq_enabled: false,
            looping: false,
            rates: &DMC_RATES,
            rate: DMC_RATES[0],
            timer: 0,
            level: 0,
            sample_addr: 0xC000,
            sample_len: 1,
            addr: 0xC000,
            remaining: 0,
            buffer: None,
            shift: 0,
            bits: 8,
            silent: true,
            irq: false,
            on_in: 0,
            off_in: 0,
            tail: 0,
            stop: false,
        }
    }
}

impl Dmc {
    fn write(&mut self, reg: u16, v: u8) {
        match reg & 3 {
            0 => {
                self.irq_enabled = v & 0x80 != 0;
                self.looping = v & 0x40 != 0;
                // A timer that starts again in this very cycle takes the new rate.
                let started = self.timer == self.rate - 1;
                self.rate = self.rates[v as usize & 0x0F];
                if started {
                    self.timer = self.rate - 1;
                }
                if !self.irq_enabled {
                    self.irq = false;
                }
            }
            1 => self.level = v & 0x7F,
            2 => self.sample_addr = 0xC000 | (v as u16) << 6,
            _ => self.sample_len = (v as u16) << 4 | 1,
        }
    }

    /// 0x4015 is written, `get` saying on which kind of cycle.
    fn enable(&mut self, on: bool, get: bool) {
        let wait = if get { 3 } else { 2 };
        if !on {
            self.off_in = wait;
        } else if self.remaining == 0 {
            self.restart();
            self.on_in = wait;
        }
        self.irq = false;
    }

    fn count_down(&mut self) {
        self.on_in = self.on_in.saturating_sub(1);
        if self.tail > 0 {
            self.tail -= 1;
            self.stop |= self.tail == 0;
        }
        if self.off_in > 0 {
            self.off_in -= 1;
            if self.off_in == 0 {
                self.remaining = 0;
                self.stop = true;
            }
        }
    }

    fn counting(&self) -> bool {
        self.on_in > 0 || self.off_in > 0 || self.tail > 0
    }

    fn restart(&mut self) {
        self.addr = self.sample_addr;
        self.remaining = self.sample_len;
    }

    fn clock_timer(&mut self) {
        self.run_timer(1);
    }

    /// `n` calls of [`Self::clock_timer`].
    fn run_timer(&mut self, n: u32) {
        for _ in 0..run_down(&mut self.timer, self.rate - 1, n) {
            self.step();
        }
    }

    /// Nothing is playing or waiting to.
    fn quiet(&self) -> bool {
        self.silent && self.buffer.is_none()
    }

    fn step(&mut self) {
        if !self.silent {
            if self.shift & 1 != 0 {
                if self.level <= 125 {
                    self.level += 2;
                }
            } else if self.level >= 2 {
                self.level -= 2;
            }
        }
        self.shift >>= 1;
        self.bits -= 1;
        if self.bits == 0 {
            self.bits = 8;
            match self.buffer.take() {
                Some(b) => {
                    self.silent = false;
                    self.shift = b;
                }
                None => self.silent = true,
            }
        }
    }

    /// Cycles until it could want a byte.
    fn quiet_until(&self) -> u32 {
        if self.remaining == 0 {
            u32::MAX
        } else if self.buffer.is_none() {
            1
        } else {
            self.timer as u32 + 1 + (self.bits as u32 - 1) * self.rate as u32
        }
    }

    /// The address of the next sample byte, if the reader wants one.
    fn wants(&self) -> Option<u16> {
        (self.buffer.is_none() && (self.remaining > 0 || self.tail > 0) && self.on_in == 0)
            .then_some(self.addr)
    }

    fn fill(&mut self, byte: u8) {
        if self.remaining == 0 {
            return;
        }
        self.buffer = Some(byte);
        self.addr = if self.addr == 0xFFFF {
            0x8000
        } else {
            self.addr + 1
        };
        self.remaining -= 1;
        if self.remaining == 0 {
            if self.looping {
                self.restart();
            } else {
                // That there's no more takes a moment to get through: a
                // buffer emptied before it does asks for a byte, and halts
                // the CPU for a cycle.
                self.tail = 3;
                self.irq |= self.irq_enabled;
            }
        }
    }

    fn save(&self, w: &mut StateWriter) {
        for v in [
            self.irq_enabled,
            self.looping,
            self.silent,
            self.irq,
            self.buffer.is_some(),
        ] {
            w.bool(v);
        }
        for v in [
            self.rate,
            self.timer,
            self.sample_addr,
            self.sample_len,
            self.addr,
            self.remaining,
        ] {
            w.u16(v);
        }
        let buffer = self.buffer.unwrap_or(0);
        for v in [
            self.level,
            buffer,
            self.shift,
            self.bits,
            self.on_in,
            self.off_in,
            self.tail,
        ] {
            w.u8(v);
        }
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.irq_enabled = r.bool()?;
        self.looping = r.bool()?;
        self.silent = r.bool()?;
        self.irq = r.bool()?;
        let buffered = r.bool()?;
        for v in [
            &mut self.rate,
            &mut self.timer,
            &mut self.sample_addr,
            &mut self.sample_len,
            &mut self.addr,
            &mut self.remaining,
        ] {
            *v = r.u16()?;
        }
        self.rate = self.rate.max(1);
        self.level = r.u8()? & 0x7F;
        let b = r.u8()?;
        self.buffer = buffered.then_some(b);
        self.shift = r.u8()?;
        self.bits = r.u8()?.clamp(1, 8);
        self.on_in = r.u8()?;
        self.off_in = r.u8()?;
        self.tail = r.u8()?;
        Ok(())
    }
}

/// A first-order high- or low-pass filter, as on the console's output.
#[derive(Debug, Clone, Default)]
struct Filter {
    k: f32,
    high: bool,
    prev_in: f32,
    prev_out: f32,
}

impl Filter {
    fn new(cutoff: f32, high: bool) -> Self {
        let rc = 1.0 / (2.0 * std::f32::consts::PI * cutoff);
        let dt = 1.0 / AUDIO_RATE as f32;
        let k = if high { rc / (rc + dt) } else { dt / (rc + dt) };
        Self {
            k,
            high,
            prev_in: 0.0,
            prev_out: 0.0,
        }
    }

    fn run(&mut self, x: f32) -> f32 {
        let y = if self.high {
            self.k * (self.prev_out + x - self.prev_in)
        } else {
            self.prev_out + self.k * (x - self.prev_out)
        };
        self.prev_in = x;
        self.prev_out = y;
        y
    }
}

pub struct Apu {
    /// The CPU's clock in Hz, as a fraction.
    clock: (u64, u64),
    steps: [u32; 5],
    pulse: [Pulse; 2],
    triangle: Triangle,
    noise: Noise,
    dmc: Dmc,
    five_step: bool,
    irq_inhibit: bool,
    /// What 0x4015 says of the frame counter's interrupt, which it can say
    /// without there being one, and the interrupt.
    frame_flag: bool,
    frame_irq: bool,
    /// 0x4015 was read: the flag clears as the next get cycle begins.
    clear_flag: bool,
    /// Something was written that the next cycle takes in.
    fresh: bool,
    /// CPU cycles into the frame counter's sequence.
    frame_cycle: u32,
    /// The last value written to 0x4017, which a reset writes again.
    last_4017: u8,
    /// CPU cycles until a 0x4017 write restarts the sequence (0: none due).
    frame_reset_in: u8,
    odd_cycle: bool,
    /// The channels' level, which stays as it is for the next `asleep`
    /// cycles. The last `slept` cycles haven't reached the timers yet.
    level: f32,
    asleep: u32,
    slept: u32,
    // Resampling.
    phase: u64,
    sum: f32,
    count: u32,
    filters: [Filter; 2],
    out: Vec<f32>,
    pulse_table: [f32; 31],
    tnd_table: Box<[f32; 203]>,
}

impl Apu {
    pub fn new(tv: Tv) -> Self {
        let mut pulse_table = [0.0; 31];
        for (n, v) in pulse_table.iter_mut().enumerate().skip(1) {
            *v = 95.52 / (8128.0 / n as f32 + 100.0);
        }
        let mut tnd_table = Box::new([0.0; 203]);
        for (n, v) in tnd_table.iter_mut().enumerate().skip(1) {
            *v = 163.67 / (24329.0 / n as f32 + 100.0);
        }
        let mut apu = Self {
            clock: tv.clock(),
            steps: STEPS,
            pulse: [
                Pulse {
                    first: true,
                    ..Pulse::default()
                },
                Pulse::default(),
            ],
            triangle: Triangle::default(),
            noise: Noise::default(),
            dmc: Dmc::default(),
            five_step: false,
            irq_inhibit: false,
            frame_flag: false,
            frame_irq: false,
            clear_flag: false,
            fresh: false,
            frame_cycle: 0,
            last_4017: 0,
            // At power-on the console acts as if 0x4017 had just been
            // written with 0.
            frame_reset_in: 3,
            odd_cycle: false,
            level: 0.0,
            asleep: 0,
            slept: 0,
            phase: 0,
            sum: 0.0,
            count: 0,
            filters: [
                // A recording of an NES playing volumes.nes (nes-test-roms)
                // settles from a jump in level this slowly, not at the
                // 90 Hz often given, and keeps a 1 kHz square flat.
                Filter::new(10.0, true),
                Filter::new(14_000.0, false),
            ],
            out: Vec::new(),
            pulse_table,
            tnd_table,
        };
        apu.set_tv(tv);
        apu
    }

    pub fn set_tv(&mut self, tv: Tv) {
        self.wake();
        self.clock = tv.clock();
        self.phase %= self.clock.0;
        // Dendy's chip keeps the NTSC console's figures.
        let pal = tv == Tv::Pal;
        self.steps = if pal { STEPS_PAL } else { STEPS };
        self.noise.periods = if pal {
            &NOISE_PERIODS_PAL
        } else {
            &NOISE_PERIODS
        };
        self.dmc.rates = if pal { &DMC_RATES_PAL } else { &DMC_RATES };
    }

    pub fn irq(&self) -> bool {
        self.frame_irq || self.dmc.irq
    }

    pub fn write(&mut self, addr: u16, v: u8) {
        self.wake();
        self.fresh = true;
        match addr {
            0x4000..=0x4003 => self.pulse[0].write(addr, v),
            0x4004..=0x4007 => self.pulse[1].write(addr, v),
            0x4008..=0x400B => self.triangle.write(addr, v),
            0x400C..=0x400F => self.noise.write(addr, v),
            0x4010..=0x4013 => self.dmc.write(addr, v),
            0x4015 => {
                self.pulse[0].enabled = v & 0x01 != 0;
                self.pulse[1].enabled = v & 0x02 != 0;
                self.triangle.enabled = v & 0x04 != 0;
                self.noise.enabled = v & 0x08 != 0;
                for p in &mut self.pulse {
                    if !p.enabled {
                        p.length.count = 0;
                    }
                }
                if !self.triangle.enabled {
                    self.triangle.length.count = 0;
                }
                if !self.noise.enabled {
                    self.noise.length.count = 0;
                }
                self.dmc.enable(v & 0x10 != 0, self.odd_cycle);
            }
            0x4017 => {
                self.last_4017 = v;
                self.irq_inhibit = v & 0x40 != 0;
                if self.irq_inhibit {
                    self.frame_flag = false;
                    self.frame_irq = false;
                }
                // The sequence restarts 3 or 4 CPU cycles later, depending
                // on where in the APU's two-cycle beat the write lands.
                self.frame_reset_in = if self.odd_cycle { 4 } else { 3 };
            }
            _ => {}
        }
    }

    /// A read of 0x4015.
    pub fn read_status(&mut self) -> u8 {
        self.wake();
        let v = (self.pulse[0].playing()) as u8
            | ((self.pulse[1].playing()) as u8) << 1
            | ((self.triangle.length.count > 0) as u8) << 2
            | ((self.noise.length.count > 0) as u8) << 3
            | ((self.dmc.remaining > 0) as u8) << 4
            | (self.frame_flag as u8) << 6
            | (self.dmc.irq as u8) << 7;
        self.clear_flag = true;
        v
    }

    /// The status without the read's side effect, for debuggers.
    pub fn peek_status(&self) -> u8 {
        (self.pulse[0].playing()) as u8
            | ((self.pulse[1].playing()) as u8) << 1
            | (self.frame_flag as u8) << 6
    }

    fn clock_quarter(&mut self) {
        self.pulse[0].clock_quarter();
        self.pulse[1].clock_quarter();
        self.noise.envelope.clock(self.noise.length.halt);
        self.triangle.clock_quarter();
    }

    fn clock_half(&mut self) {
        self.pulse[0].clock_half();
        self.pulse[1].clock_half();
        self.triangle.clock_half();
        self.noise.clock_half();
    }

    /// The Reset button: as if 0x4015 were written with 0 and 0x4017 with
    /// what it last had, and the frame IRQ cleared.
    pub fn reset(&mut self) {
        self.write(0x4015, 0);
        self.write(0x4017, self.last_4017);
        self.frame_flag = false;
        self.frame_irq = false;
    }

    fn clock_frame_counter(&mut self) {
        if self.frame_reset_in > 0 {
            self.frame_reset_in -= 1;
            if self.frame_reset_in == 0 {
                self.five_step = self.last_4017 & 0x80 != 0;
                self.frame_cycle = 0;
                if self.five_step {
                    self.clock_quarter();
                    self.clock_half();
                }
                return;
            }
        }
        self.frame_cycle += 1;
        let irq = !self.irq_inhibit;
        let [first, half, third, raise, long] = self.steps;
        let at = self.frame_cycle;
        if at == first || at == third {
            self.clock_quarter();
        } else if at == half {
            self.clock_quarter();
            self.clock_half();
        } else if self.five_step {
            if at == long {
                self.clock_quarter();
                self.clock_half();
            } else if at > long {
                self.frame_cycle = 0;
            }
        } else if at >= raise {
            // The interrupt is raised three cycles in a row, and the flag
            // is in the first two even with it off.
            self.frame_irq |= irq;
            self.frame_flag = irq || at <= raise + 1;
            if at == raise + 1 {
                self.clock_quarter();
                self.clock_half();
            } else if at > raise + 1 {
                self.frame_cycle = 0;
            }
        }
    }

    /// Bring the timers up to now.
    pub fn settle(&mut self) {
        let n = std::mem::take(&mut self.slept);
        self.frame_cycle += n;
        self.triangle.run_timer(n);
        self.noise.run_timer(n);
        self.dmc.run_timer(n);
        // The pulses' come every other cycle.
        let pulses = (n + !self.odd_cycle as u32) / 2;
        self.odd_cycle ^= n & 1 != 0;
        self.pulse[0].run_timer(pulses);
        self.pulse[1].run_timer(pulses);
    }

    /// Before a change to the channels: the next cycle works all out again.
    fn wake(&mut self) {
        self.settle();
        self.asleep = 0;
    }

    /// How many cycles from now the level can't change in, nor anything
    /// else that shows.
    fn quiet_cycles(&self) -> u32 {
        if self.frame_reset_in > 0 || self.clear_flag || self.fresh || self.dmc.counting() {
            return 0;
        }
        let [first, half, third, raise, long] = self.steps;
        let last = if self.five_step { long } else { raise };
        let mut n = [first, half, third, last]
            .into_iter()
            .find(|&at| at > self.frame_cycle)
            .map_or(0, |at| at - self.frame_cycle - 1);
        if !self.triangle.quiet() {
            n = n.min(self.triangle.timer as u32);
        }
        if self.noise.length.count > 0 {
            n = n.min(self.noise.timer as u32);
        }
        if !self.dmc.quiet() {
            n = n.min(self.dmc.timer as u32);
        }
        for p in &self.pulse {
            if !p.quiet() {
                n = n.min(p.timer as u32 * 2 + self.odd_cycle as u32);
            }
        }
        n
    }

    /// One cycle of everything, and the level after it.
    fn step(&mut self) {
        self.settle();
        self.odd_cycle = !self.odd_cycle;
        if self.clear_flag && self.odd_cycle {
            self.clear_flag = false;
            self.frame_flag = false;
            self.frame_irq = false;
        }
        self.dmc.count_down();
        self.clock_frame_counter();
        if std::mem::take(&mut self.fresh) {
            for p in &mut self.pulse {
                p.length.apply();
            }
            self.triangle.length.apply();
            self.noise.length.apply();
        }
        self.triangle.clock_timer();
        self.noise.clock_timer();
        self.dmc.clock_timer();
        if self.odd_cycle {
            self.pulse[0].clock_timer();
            self.pulse[1].clock_timer();
        }
        let pulse = self.pulse_table[(self.pulse[0].output() + self.pulse[1].output()) as usize];
        let tnd = 3 * self.triangle.output() as usize
            + 2 * self.noise.output() as usize
            + self.dmc.level as usize;
        self.level = pulse + self.tnd_table[tnd];
        self.asleep = self.quiet_cycles();
    }

    /// Advance `n` CPU cycles, with the cartridge's sound at `extra` if it
    /// makes any. Returns the address of a DMC sample byte to
    /// fetch, if it wants one; hand it over with [`Apu::dmc_fill`].
    pub fn run(&mut self, mut n: u32, extra: Option<f32>) -> Option<u16> {
        while n > 0 {
            let mut same = n.min(self.asleep);
            if same > 0 {
                self.asleep -= same;
                self.slept += same;
            } else {
                self.step();
                same = 1;
            }
            n -= same;
            self.mix(same, extra);
        }
        self.dmc.wants()
    }

    /// How many cycles from now the APU could raise its interrupt or want a
    /// sample byte, at the soonest: it can be run that late, but for writes
    /// and reads. At least one.
    pub fn quiet_until(&mut self) -> u32 {
        self.settle();
        if self.frame_reset_in > 0 || self.clear_flag || self.dmc.counting() {
            return 1;
        }
        let frame = if self.five_step || self.irq_inhibit {
            u32::MAX
        } else {
            self.steps[3].saturating_sub(self.frame_cycle)
        };
        frame.min(self.dmc.quiet_until()).max(1)
    }

    /// `n` cycles at this level: all up to the next sample's end at once.
    #[inline]
    fn mix(&mut self, mut n: u32, extra: Option<f32>) {
        let level = self.level + extra.unwrap_or(0.0);
        let step = AUDIO_RATE as u64 * self.clock.1;
        while n > 0 {
            // Most often one cycle, which doesn't need the division.
            let now = match n {
                1 => 1,
                _ => n.min((self.clock.0 - self.phase).div_ceil(step) as u32),
            };
            n -= now;
            if extra.is_some() {
                // One at a time, to round as the cartridge's every cycle did.
                for _ in 0..now {
                    self.sum += level;
                }
            } else {
                self.sum += level * now as f32;
            }
            self.count += now;
            self.phase += step * now as u64;
            if self.phase >= self.clock.0 {
                self.phase -= self.clock.0;
                let mut s = self.sum / self.count as f32;
                self.sum = 0.0;
                self.count = 0;
                for f in &mut self.filters {
                    s = f.run(s);
                }
                // The console's mix peaks near 1.0 with everything at full, and a
                // cartridge can add as much again.
                let gain = if extra.is_some() { 1.1 } else { 1.5 };
                let s = (s * gain).clamp(-1.0, 1.0);
                self.out.push(s);
                self.out.push(s);
            }
        }
    }

    /// Whether the sample channel was turned off since this was last asked.
    pub fn dmc_stopped(&mut self) -> bool {
        std::mem::take(&mut self.dmc.stop)
    }

    pub fn dmc_fill(&mut self, byte: u8) {
        self.wake();
        self.dmc.fill(byte);
    }

    pub fn drain(&mut self, out: &mut Vec<f32>) {
        out.append(&mut self.out);
    }

    pub fn save(&self, w: &mut StateWriter) {
        self.pulse[0].save(w);
        self.pulse[1].save(w);
        self.triangle.save(w);
        self.noise.save(w);
        self.dmc.save(w);
        for v in [
            self.five_step,
            self.irq_inhibit,
            self.frame_flag,
            self.frame_irq,
            self.clear_flag,
            self.fresh,
            self.odd_cycle,
        ] {
            w.bool(v);
        }
        w.u32(self.frame_cycle);
        w.u8(self.last_4017);
        w.u8(self.frame_reset_in);
        w.u64(self.phase);
        // The resampler and filters, so sound after a load matches exactly.
        w.u32(self.sum.to_bits());
        w.u32(self.count);
        for f in &self.filters {
            w.u32(f.prev_in.to_bits());
            w.u32(f.prev_out.to_bits());
        }
    }

    /// `version` is the whole state's.
    pub fn load(&mut self, r: &mut StateReader, version: u16) -> Result<(), StateError> {
        self.pulse[0].load(r)?;
        self.pulse[1].load(r)?;
        self.triangle.load(r)?;
        self.noise.load(r)?;
        self.dmc.load(r)?;
        self.five_step = r.bool()?;
        self.irq_inhibit = r.bool()?;
        self.frame_flag = r.bool()?;
        self.frame_irq = r.bool()?;
        self.clear_flag = r.bool()?;
        self.fresh = r.bool()?;
        self.odd_cycle = r.bool()?;
        self.frame_cycle = r.u32()?;
        self.last_4017 = r.u8()?;
        self.frame_reset_in = r.u8()?.min(4);
        self.phase = r.u64()? % self.clock.0;
        self.sum = f32::from_bits(r.u32()?);
        self.count = r.u32()?;
        for (i, f) in self.filters.iter_mut().enumerate() {
            // There was another between these.
            if i == 1 && version < 6 {
                r.u64()?;
            }
            f.prev_in = f32::from_bits(r.u32()?);
            f.prev_out = f32::from_bits(r.u32()?);
        }
        self.out.clear();
        (self.asleep, self.slept) = (0, 0);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(apu: &mut Apu, cycles: u32) {
        for _ in 0..cycles {
            apu.run(1, None);
        }
    }

    #[test]
    fn makes_48000_samples_a_second() {
        let mut apu = Apu::new(Tv::Ntsc);
        run(&mut apu, 1_789_773);
        let mut out = Vec::new();
        apu.drain(&mut out);
        assert_eq!(out.len(), 2 * 48_000);
    }

    #[test]
    fn a_pulse_note_sounds_and_its_length_runs_out() {
        let mut apu = Apu::new(Tv::Ntsc);
        apu.write(0x4015, 0x01);
        apu.write(0x4000, 0xBF); // 50% duty, halt off? (0x20 set = halt): constant volume 15
        apu.write(0x4002, 0xFD);
        apu.write(0x4003, 0x08); // length index 1: 254
        run(&mut apu, 1);
        assert_eq!(apu.read_status() & 1, 1);
        run(&mut apu, 30_000);
        let mut out = Vec::new();
        apu.drain(&mut out);
        let peak = out.iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!(peak > 0.1, "peak {peak}");
        // Length 2 (index 3) runs out after two half frames.
        apu.write(0x4000, 0x9F);
        apu.write(0x4003, 0x18);
        run(&mut apu, 30_000);
        assert_eq!(apu.read_status() & 1, 0);
    }

    #[test]
    fn the_frame_counter_raises_its_irq_unless_inhibited() {
        let mut apu = Apu::new(Tv::Ntsc);
        run(&mut apu, 29_834);
        assert!(apu.irq());
        assert_eq!(apu.read_status() & 0x40, 0x40);
        run(&mut apu, 2);
        assert!(!apu.irq(), "reading the status clears it");
        apu.write(0x4017, 0x40);
        run(&mut apu, 40_000);
        assert!(!apu.irq());
    }

    #[test]
    fn the_dmc_asks_for_its_samples() {
        let mut apu = Apu::new(Tv::Ntsc);
        apu.write(0x4012, 0x01); // 0xC040
        apu.write(0x4013, 0x00); // one byte
        apu.write(0x4010, 0x8F); // IRQ on, fastest
        apu.write(0x4015, 0x10);
        assert_eq!(apu.run(1, None), None, "not at once");
        assert_eq!(apu.run(1, None), Some(0xC040));
        apu.dmc_fill(0xFF);
        assert!(apu.irq(), "the last byte read raises the IRQ");
        assert_eq!(apu.run(1, None), None);
    }
}
