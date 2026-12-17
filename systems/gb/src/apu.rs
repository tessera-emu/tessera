//! Audio processing unit: two pulse channels (the first with a frequency
//! sweep), a wave channel and a noise channel, mixed to stereo.
//!
//! Channels are stepped from one timer event to the next rather than once per
//! cycle. Each output sample is the exact average of the (piecewise constant)
//! mixed signal over its time slice, a box filter that removes most of the
//! aliasing, and a high-pass filter then models the DMG's output capacitor,
//! which removes the DC offset the DACs produce.
//!
//! The frame sequencer (lengths, sweep, envelopes) is clocked by the timer's
//! DIV counter, so writing DIV affects it exactly as on hardware.
//!
//! Not modeled: the DMG wave-RAM access glitches while channel 3 plays, and
//! envelope "zombie mode" register writes.

use tessera_core::{StateError, StateReader, StateWriter};

use crate::{AUDIO_RATE, CLOCK_HZ};

const DUTY: [[u8; 8]; 4] = [
    [0, 0, 0, 0, 0, 0, 0, 1], // 12.5%
    [1, 0, 0, 0, 0, 0, 0, 1], // 25%
    [1, 0, 0, 0, 0, 1, 1, 1], // 50%
    [0, 1, 1, 1, 1, 1, 1, 0], // 75%
];

/// Bits that always read as 1, for 0xFF10..=0xFF2F.
const READ_MASK: [u8; 0x20] = [
    0x80, 0x3F, 0x00, 0xFF, 0xBF, // NR10-NR14
    0xFF, 0x3F, 0x00, 0xFF, 0xBF, // unused, NR21-NR24
    0x7F, 0xFF, 0x9F, 0xFF, 0xBF, // NR30-NR34
    0xFF, 0xFF, 0x00, 0x00, 0xBF, // unused, NR41-NR44
    0x00, 0x00, 0x70, // NR50-NR52
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, // unused
];

/// Marks a timer that never fires (noise with shift 14/15).
const NEVER: u32 = u32::MAX;
/// How long after channel 3 reads a sample a DMG's CPU can reach wave RAM,
/// in T-cycles: one 2 MHz APU tick.
const WAVE_ACCESS_WINDOW: u32 = 2;
/// How close to its next sample read retriggering channel 3 corrupts wave
/// RAM on a DMG, in T-cycles: the last 2 MHz tick before it.
const WAVE_RETRIGGER_WINDOW: u32 = 2;

#[derive(Debug, Clone, Default)]
struct Length {
    counter: u16,
    enabled: bool,
}

impl Length {
    /// Returns true when the counter just ran out (the channel turns off).
    fn clock(&mut self) -> bool {
        if self.enabled && self.counter > 0 {
            self.counter -= 1;
            return self.counter == 0;
        }
        false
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

#[derive(Debug, Clone, Default)]
struct Envelope {
    initial: u8,
    up: bool,
    period: u8,
    volume: u8,
    timer: u8,
    /// It hit 0 or 15 and stopped until the next trigger.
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

    /// A write to NRx2 while the channel plays ("zombie mode"): the volume
    /// moves in ways games use for volume changes without a retrigger.
    /// SameBoy's model, measured on hardware; a DMG (and a Color up to
    /// revision C) behaves as a write of 0xFF followed by the new value.
    /// SameBoy also tracks the envelope's clock signal, which is high only
    /// just before a step; it's taken as low here.
    fn zombie_write(&mut self, v: u8, old: u8) {
        self.zombie_step(0xFF, old);
        self.zombie_step(v, 0xFF);
        self.write(v);
    }

    fn zombie_step(&mut self, v: u8, old: u8) {
        let vol = &mut self.volume;
        let mut tick = v & 7 != 0 && old & 7 == 0 && !self.locked;
        if v & 0xF == 8 && old & 0xF == 8 && !self.locked {
            tick = true;
        }
        if (v ^ old) & 8 != 0 {
            if v & 8 != 0 {
                *vol = if old & 7 == 0 && !self.locked { *vol ^ 0xF } else { 0xE_u8.wrapping_sub(*vol) & 0xF };
                tick = false;
            } else {
                *vol = 0x10_u8.wrapping_sub(*vol) & 0xF;
            }
        }
        if tick {
            *vol = if v & 8 != 0 { vol.wrapping_add(1) } else { vol.wrapping_sub(1) } & 0xF;
        }
    }

    fn save(&self, w: &mut StateWriter) {
        // `locked` rides in the direction byte's bit 1 (older states: 0).
        for v in [self.initial, self.up as u8 | (self.locked as u8) << 1, self.period, self.volume, self.timer] {
            w.u8(v);
        }
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.initial = r.u8()?;
        let dir = r.u8()?;
        self.up = dir & 1 != 0;
        self.locked = dir & 2 != 0;
        self.period = r.u8()?;
        self.volume = r.u8()?;
        self.timer = r.u8()?;
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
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
        (2048 - self.freq as u32) * 4
    }

    fn output(&self) -> u8 {
        if self.enabled { DUTY[self.duty as usize][self.pos as usize] * self.env.volume } else { 0 }
    }

    fn clock(&mut self) {
        self.pos = (self.pos + 1) & 7;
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
        self.duty = r.u8()?;
        self.pos = r.u8()?;
        self.freq = r.u16()?;
        self.timer = r.u32()?;
        self.length.load(r)?;
        self.env.load(r)
    }
}

/// Channel 1's frequency sweep.
#[derive(Debug, Clone, Default)]
struct Sweep {
    period: u8,
    negate: bool,
    shift: u8,
    timer: u8,
    enabled: bool,
    shadow: u16,
    /// A subtraction happened since the last trigger; clearing the negate
    /// bit afterwards disables the channel.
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
        self.shift = r.u8()?;
        self.timer = r.u8()?;
        self.enabled = r.bool()?;
        self.negate_used = r.bool()?;
        self.shadow = r.u16()?;
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
struct Wave {
    enabled: bool,
    dac: bool,
    volume_code: u8,
    freq: u16,
    timer: u32,
    pos: u8,
    sample: u8,
    length: Length,
    /// T-cycles since the channel last read a sample from wave RAM: the
    /// DMG's CPU reaches wave RAM only right after one.
    since_read: u32,
}

impl Wave {
    fn period(&self) -> u32 {
        (2048 - self.freq as u32) * 2
    }

    fn output(&self) -> u8 {
        if !self.enabled || self.volume_code == 0 { 0 } else { self.sample >> (self.volume_code - 1) }
    }

    fn save(&self, w: &mut StateWriter) {
        w.bool(self.enabled);
        w.bool(self.dac);
        w.u8(self.volume_code);
        w.u16(self.freq);
        w.u32(self.timer);
        w.u8(self.pos);
        w.u8(self.sample);
        self.length.save(w);
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.enabled = r.bool()?;
        self.dac = r.bool()?;
        self.volume_code = r.u8()?;
        self.freq = r.u16()?;
        self.timer = r.u32()?;
        self.pos = r.u8()?;
        self.sample = r.u8()?;
        // Not saved: as long as the frequency hasn't changed since.
        self.since_read = self.period().saturating_sub(self.timer);
        self.length.load(r)
    }
}

#[derive(Debug, Clone, Default)]
struct Noise {
    enabled: bool,
    dac: bool,
    shift: u8,
    narrow: bool,
    divisor: u8,
    lfsr: u16,
    timer: u32,
    length: Length,
    env: Envelope,
}

impl Noise {
    /// T-cycles between LFSR shifts; `NEVER` for shift 14 and 15, which
    /// stop the channel's clock on hardware.
    fn period(&self) -> u32 {
        if self.shift >= 14 {
            return NEVER;
        }
        let div = if self.divisor == 0 { 8 } else { self.divisor as u32 * 16 };
        div << self.shift
    }

    fn output(&self) -> u8 {
        if self.enabled && self.lfsr & 1 == 0 { self.env.volume } else { 0 }
    }

    fn clock(&mut self) {
        let bit = (self.lfsr ^ (self.lfsr >> 1)) & 1;
        self.lfsr = (self.lfsr >> 1) | (bit << 14);
        if self.narrow {
            self.lfsr = (self.lfsr & !(1 << 6)) | (bit << 6);
        }
    }

    fn save(&self, w: &mut StateWriter) {
        w.bool(self.enabled);
        w.bool(self.dac);
        w.u8(self.shift);
        w.bool(self.narrow);
        w.u8(self.divisor);
        w.u16(self.lfsr);
        w.u32(self.timer);
        self.length.save(w);
        self.env.save(w);
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.enabled = r.bool()?;
        self.dac = r.bool()?;
        self.shift = r.u8()?;
        self.narrow = r.bool()?;
        self.divisor = r.u8()?;
        self.lfsr = r.u16()?;
        self.timer = r.u32()?;
        self.length.load(r)?;
        self.env.load(r)
    }
}

pub struct Apu {
    power: bool,
    /// A Game Boy Color's APU: wave RAM stays reachable while channel 3
    /// plays, and powering off clears and locks everything.
    pub cgb: bool,
    /// Raw register values for 0xFF10..=0xFF25, read back through `READ_MASK`.
    regs: [u8; 0x16],
    ch1: Pulse,
    sweep: Sweep,
    ch2: Pulse,
    ch3: Wave,
    ch4: Noise,
    wave_ram: [u8; 16],
    /// The frame sequencer step that runs next (0..8).
    fs_step: u8,

    // Output stage.
    /// Progress towards the next output sample, in units of 1/CLOCK_HZ
    /// samples (each T-cycle adds AUDIO_RATE).
    phase: u64,
    acc: (f32, f32),
    acc_cycles: u32,
    capacitor: (f32, f32),
    charge: f32,
    out: Vec<f32>,
}

impl Apu {
    /// Power-on state: everything off, as a boot ROM finds it.
    pub fn new() -> Self {
        Self {
            power: false,
            cgb: false,
            regs: [0; 0x16],
            ch1: Pulse::default(),
            sweep: Sweep::default(),
            ch2: Pulse::default(),
            ch3: Wave::default(),
            ch4: Noise::default(),
            wave_ram: [0; 16],
            fs_step: 0,
            phase: 0,
            acc: (0.0, 0.0),
            acc_cycles: 0,
            capacitor: (0.0, 0.0),
            // The DMG's output capacitor loses 0.999958 of its charge per
            // T-cycle (measured by blargg).
            charge: 0.999958f32.powf(CLOCK_HZ as f32 / AUDIO_RATE as f32),
            out: Vec::new(),
        }
    }

    /// The state the DMG boot ROM leaves behind: powered, full volume on
    /// both sides, channel 1 still enabled with its envelope faded to 0.
    pub fn post_boot() -> Self {
        let mut apu = Self::new();
        apu.write(0xFF26, 0x80);
        apu.write(0xFF11, 0x80);
        apu.write(0xFF12, 0xF3);
        apu.write(0xFF25, 0xF3);
        apu.write(0xFF24, 0x77);
        apu.ch1.enabled = true;
        apu.ch1.env.volume = 0;
        // Start with the capacitor charged to the resting level so the
        // first frames don't begin with a thump.
        apu.capacitor = apu.mix();
        apu
    }

    /// What the Super Game Boy's boot ROM leaves: the same, without the chime.
    pub fn post_boot_sgb() -> Self {
        let mut apu = Self::post_boot();
        apu.write(0xFF13, 0xC1);
        apu.write(0xFF14, 0x07);
        apu.ch1.enabled = false;
        apu.capacitor = apu.mix();
        apu
    }

    /// Interleaved stereo samples produced so far.
    pub fn drain(&mut self, out: &mut Vec<f32>) {
        out.append(&mut self.out);
    }

    /// Advance `cycles` T-cycles. `frame_steps` is how many times the DIV
    /// counter's frame-sequencer bit fell during them.
    pub fn tick(&mut self, cycles: u64, frame_steps: u32) {
        if self.power {
            for _ in 0..frame_steps {
                self.frame_step();
            }
        }
        let mut left = cycles as u32;
        while left > 0 {
            let to_sample = (CLOCK_HZ - self.phase).div_ceil(AUDIO_RATE as u64) as u32;
            let mut step = left.min(to_sample);
            if self.power {
                if self.ch1.enabled {
                    step = step.min(self.ch1.timer);
                }
                if self.ch2.enabled {
                    step = step.min(self.ch2.timer);
                }
                if self.ch3.enabled {
                    step = step.min(self.ch3.timer);
                }
                if self.ch4.enabled {
                    step = step.min(self.ch4.timer);
                }
            }

            let (l, r) = self.mix();
            self.acc.0 += l * step as f32;
            self.acc.1 += r * step as f32;
            self.acc_cycles += step;

            if self.power {
                self.advance_channels(step);
            }

            self.phase += step as u64 * AUDIO_RATE as u64;
            if self.phase >= CLOCK_HZ {
                self.phase -= CLOCK_HZ;
                self.emit_sample();
            }
            left -= step;
        }
    }

    fn advance_channels(&mut self, step: u32) {
        if self.ch1.enabled {
            self.ch1.timer -= step;
            if self.ch1.timer == 0 {
                self.ch1.clock();
                self.ch1.timer = self.ch1.period();
            }
        }
        if self.ch2.enabled {
            self.ch2.timer -= step;
            if self.ch2.timer == 0 {
                self.ch2.clock();
                self.ch2.timer = self.ch2.period();
            }
        }
        if self.ch3.enabled {
            self.ch3.timer -= step;
            self.ch3.since_read += step;
            if self.ch3.timer == 0 {
                self.ch3.pos = (self.ch3.pos + 1) & 31;
                self.ch3.sample = self.wave_nibble(self.ch3.pos);
                self.ch3.since_read = 0;
                self.ch3.timer = self.ch3.period();
            }
        }
        if self.ch4.enabled && self.ch4.timer != NEVER {
            self.ch4.timer -= step;
            if self.ch4.timer == 0 {
                self.ch4.clock();
                self.ch4.timer = self.ch4.period();
            }
        }
    }

    fn wave_nibble(&self, pos: u8) -> u8 {
        let byte = self.wave_ram[pos as usize / 2];
        if pos & 1 == 0 { byte >> 4 } else { byte & 0x0F }
    }

    /// Current stereo output before the capacitor, each side in -1..=1.
    fn mix(&self) -> (f32, f32) {
        if !self.power {
            return (0.0, 0.0);
        }
        // A DAC maps digital 0..15 to an analog level; a DAC that is off
        // contributes nothing.
        let dac = |on: bool, d: u8| if on { d as f32 / 7.5 - 1.0 } else { 0.0 };
        let ch = [
            dac(self.ch1.dac, self.ch1.output()),
            dac(self.ch2.dac, self.ch2.output()),
            dac(self.ch3.dac, self.ch3.output()),
            dac(self.ch4.dac, self.ch4.output()),
        ];
        let nr51 = self.regs[0x15];
        let (mut l, mut r) = (0.0, 0.0);
        for (i, a) in ch.iter().enumerate() {
            if nr51 & (0x10 << i) != 0 {
                l += a;
            }
            if nr51 & (0x01 << i) != 0 {
                r += a;
            }
        }
        let nr50 = self.regs[0x14];
        let lv = ((nr50 >> 4) & 7) as f32 + 1.0;
        let rv = (nr50 & 7) as f32 + 1.0;
        (l * lv / 32.0, r * rv / 32.0)
    }

    fn emit_sample(&mut self) {
        let n = self.acc_cycles.max(1) as f32;
        let (l, r) = (self.acc.0 / n, self.acc.1 / n);
        self.acc = (0.0, 0.0);
        self.acc_cycles = 0;

        let out_l = l - self.capacitor.0;
        let out_r = r - self.capacitor.1;
        self.capacitor.0 = l - out_l * self.charge;
        self.capacitor.1 = r - out_r * self.charge;
        self.out.push(out_l.clamp(-1.0, 1.0));
        self.out.push(out_r.clamp(-1.0, 1.0));
    }

    // ----- frame sequencer ---------------------------------------------------

    fn frame_step(&mut self) {
        let step = self.fs_step;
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
        self.fs_step = (step + 1) & 7;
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
            // The new value is checked again immediately.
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

    /// Length-enable and trigger handling shared by all NRx4 registers.
    /// Returns true if the write triggers the channel.
    fn write_length_control(length: &mut Length, enabled: &mut bool, v: u8, max: u16, fs_step: u8) -> bool {
        let trigger = v & 0x80 != 0;
        let was_enabled = length.enabled;
        length.enabled = v & 0x40 != 0;
        // If the next frame-sequencer step won't clock lengths, enabling the
        // length counter clocks it once immediately.
        let next_skips_length = fs_step & 1 == 1;
        if next_skips_length && !was_enabled && length.enabled && length.counter > 0 {
            length.counter -= 1;
            if length.counter == 0 && !trigger {
                *enabled = false;
            }
        }
        if trigger && length.counter == 0 {
            length.counter = if length.enabled && next_skips_length { max - 1 } else { max };
        }
        trigger
    }

    /// PCM12 and PCM34 (0xFF76, 0xFF77 on the Color): the four channels'
    /// digital outputs, two to a byte.
    pub fn pcm12(&self) -> u8 {
        self.ch2.output() << 4 | self.ch1.output()
    }

    pub fn pcm34(&self) -> u8 {
        self.ch4.output() << 4 | self.ch3.output()
    }

    // ----- registers -----------------------------------------------------------

    /// Which wave RAM byte the CPU reaches at `addr`: while channel 3 plays,
    /// only the byte it's playing, and on a DMG only right after the channel
    /// read it (`None` otherwise: reads give 0xFF, writes are lost).
    fn wave_ram_index(&self, addr: u16) -> Option<usize> {
        if !self.ch3.enabled {
            return Some((addr - 0xFF30) as usize);
        }
        let just_read = self.ch3.since_read < WAVE_ACCESS_WINDOW;
        (self.cgb || just_read).then_some(self.ch3.pos as usize / 2)
    }

    pub fn read(&self, addr: u16) -> u8 {
        match addr {
            0xFF30..=0xFF3F => self.wave_ram_index(addr).map_or(0xFF, |i| self.wave_ram[i]),
            0xFF26 => {
                let on = [self.ch1.enabled, self.ch2.enabled, self.ch3.enabled, self.ch4.enabled];
                let bits = on.iter().enumerate().fold(0, |acc, (i, &e)| acc | ((e as u8) << i));
                0x70 | ((self.power as u8) << 7) | bits
            }
            0xFF10..=0xFF25 => self.regs[(addr - 0xFF10) as usize] | READ_MASK[(addr - 0xFF10) as usize],
            0xFF27..=0xFF2F => 0xFF,
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, addr: u16, v: u8) {
        match addr {
            0xFF30..=0xFF3F => {
                if let Some(i) = self.wave_ram_index(addr) {
                    self.wave_ram[i] = v;
                }
                return;
            }
            0xFF26 => {
                let on = v & 0x80 != 0;
                if self.power && !on {
                    self.power_off();
                } else if !self.power && on {
                    self.power = true;
                    self.fs_step = 0;
                    self.ch1.pos = 0;
                    self.ch2.pos = 0;
                    self.ch3.sample = 0;
                }
                return;
            }
            0xFF10..=0xFF25 => {}
            _ => return,
        }
        if !self.power {
            // While powered off, the DMG still accepts length writes; the
            // Color accepts nothing.
            if self.cgb {
                return;
            }
            match addr {
                0xFF11 => self.ch1.length.counter = 64 - (v & 0x3F) as u16,
                0xFF16 => self.ch2.length.counter = 64 - (v & 0x3F) as u16,
                0xFF1B => self.ch3.length.counter = 256 - v as u16,
                0xFF20 => self.ch4.length.counter = 64 - (v & 0x3F) as u16,
                _ => {}
            }
            return;
        }
        let old = std::mem::replace(&mut self.regs[(addr - 0xFF10) as usize], v);
        let fs = self.fs_step;
        match addr {
            // Channel 1
            0xFF10 => {
                let s = &mut self.sweep;
                let negate = v & 0x08 != 0;
                if s.negate && !negate && s.negate_used {
                    self.ch1.enabled = false;
                }
                s.period = (v >> 4) & 7;
                s.negate = negate;
                s.shift = v & 7;
            }
            0xFF11 => {
                self.ch1.duty = v >> 6;
                self.ch1.length.counter = 64 - (v & 0x3F) as u16;
            }
            0xFF12 => {
                if self.ch1.enabled && v & 0xF8 != 0 {
                    self.ch1.env.zombie_write(v, old);
                } else {
                    self.ch1.env.write(v);
                }
                self.ch1.dac = v & 0xF8 != 0;
                if !self.ch1.dac {
                    self.ch1.enabled = false;
                }
            }
            0xFF13 => self.ch1.freq = (self.ch1.freq & 0x700) | v as u16,
            0xFF14 => {
                self.ch1.freq = (self.ch1.freq & 0xFF) | ((v as u16 & 7) << 8);
                if Self::write_length_control(&mut self.ch1.length, &mut self.ch1.enabled, v, 64, fs) {
                    self.ch1.trigger();
                    self.trigger_sweep();
                }
            }
            // Channel 2
            0xFF16 => {
                self.ch2.duty = v >> 6;
                self.ch2.length.counter = 64 - (v & 0x3F) as u16;
            }
            0xFF17 => {
                if self.ch2.enabled && v & 0xF8 != 0 {
                    self.ch2.env.zombie_write(v, old);
                } else {
                    self.ch2.env.write(v);
                }
                self.ch2.dac = v & 0xF8 != 0;
                if !self.ch2.dac {
                    self.ch2.enabled = false;
                }
            }
            0xFF18 => self.ch2.freq = (self.ch2.freq & 0x700) | v as u16,
            0xFF19 => {
                self.ch2.freq = (self.ch2.freq & 0xFF) | ((v as u16 & 7) << 8);
                if Self::write_length_control(&mut self.ch2.length, &mut self.ch2.enabled, v, 64, fs) {
                    self.ch2.trigger();
                }
            }
            // Channel 3
            0xFF1A => {
                self.ch3.dac = v & 0x80 != 0;
                if !self.ch3.dac {
                    self.ch3.enabled = false;
                }
            }
            0xFF1B => self.ch3.length.counter = 256 - v as u16,
            0xFF1C => self.ch3.volume_code = (v >> 5) & 3,
            0xFF1D => self.ch3.freq = (self.ch3.freq & 0x700) | v as u16,
            0xFF1E => {
                self.ch3.freq = (self.ch3.freq & 0xFF) | ((v as u16 & 7) << 8);
                // A DMG retriggering channel 3 just before it reads a sample
                // scrambles the start of wave RAM.
                let corrupts = !self.cgb && self.ch3.enabled && self.ch3.timer <= WAVE_RETRIGGER_WINDOW && v & 0x80 != 0;
                if Self::write_length_control(&mut self.ch3.length, &mut self.ch3.enabled, v, 256, fs) {
                    if corrupts {
                        self.wave_retrigger_corruption();
                    }
                    self.ch3.enabled = self.ch3.dac;
                    self.ch3.pos = 0;
                    // The first sample is fetched a few cycles late.
                    self.ch3.timer = self.ch3.period() + 6;
                }
            }
            // Channel 4
            0xFF20 => self.ch4.length.counter = 64 - (v & 0x3F) as u16,
            0xFF21 => {
                if self.ch4.enabled && v & 0xF8 != 0 {
                    self.ch4.env.zombie_write(v, old);
                } else {
                    self.ch4.env.write(v);
                }
                self.ch4.dac = v & 0xF8 != 0;
                if !self.ch4.dac {
                    self.ch4.enabled = false;
                }
            }
            0xFF22 => {
                self.ch4.shift = v >> 4;
                self.ch4.narrow = v & 0x08 != 0;
                self.ch4.divisor = v & 7;
                // A stopped clock restarts with the new period.
                if self.ch4.timer == NEVER {
                    self.ch4.timer = self.ch4.period();
                }
            }
            0xFF23 => {
                let trigger = Self::write_length_control(&mut self.ch4.length, &mut self.ch4.enabled, v, 64, fs);
                if trigger {
                    self.ch4.enabled = self.ch4.dac;
                    self.ch4.lfsr = 0x7FFF;
                    self.ch4.timer = self.ch4.period();
                    self.ch4.env.trigger();
                }
            }
            _ => {}
        }
    }

    /// The DMG's wave RAM corruption on a retrigger as the channel reads a
    /// sample (SameBoy's majority variant, measured on a DMG): with the next
    /// byte in the first four, it's copied to the first; otherwise its
    /// 4-byte block, its first byte scrambled, is copied over the first four.
    fn wave_retrigger_corruption(&mut self) {
        let next = ((self.ch3.pos as usize + 1) >> 1) & 0xF;
        let w = &mut self.wave_ram;
        if next < 4 {
            w[0] = w[next];
        } else {
            let block = next & !3;
            let (a, b, c) = (w[0], w[block], w[next]);
            w[block] = (a & b) | (a & c) | (b & c);
            w.copy_within(block..block + 4, 0);
        }
    }

    /// Powering off clears every register. On the DMG the length counters
    /// survive; on the Color they don't.
    fn power_off(&mut self) {
        let lengths = if self.cgb {
            [0; 4]
        } else {
            [self.ch1.length.counter, self.ch2.length.counter, self.ch3.length.counter, self.ch4.length.counter]
        };
        self.power = false;
        self.regs = [0; 0x16];
        self.ch1 = Pulse::default();
        self.sweep = Sweep::default();
        self.ch2 = Pulse::default();
        self.ch3 = Wave::default();
        self.ch4 = Noise::default();
        self.ch1.length.counter = lengths[0];
        self.ch2.length.counter = lengths[1];
        self.ch3.length.counter = lengths[2];
        self.ch4.length.counter = lengths[3];
    }

    // ----- save states -------------------------------------------------------

    pub fn save(&self, w: &mut StateWriter) {
        w.bool(self.power);
        w.bytes(&self.regs);
        self.ch1.save(w);
        self.sweep.save(w);
        self.ch2.save(w);
        self.ch3.save(w);
        self.ch4.save(w);
        w.bytes(&self.wave_ram);
        w.u8(self.fs_step);
        w.u64(self.phase);
        for v in [self.acc.0, self.acc.1, self.capacitor.0, self.capacitor.1] {
            w.u32(v.to_bits());
        }
        w.u32(self.acc_cycles);
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.power = r.bool()?;
        r.bytes_into(&mut self.regs)?;
        self.ch1.load(r)?;
        self.sweep.load(r)?;
        self.ch2.load(r)?;
        self.ch3.load(r)?;
        self.ch4.load(r)?;
        r.bytes_into(&mut self.wave_ram)?;
        self.fs_step = r.u8()?;
        self.phase = r.u64()?;
        let mut f = [0f32; 4];
        for v in &mut f {
            *v = f32::from_bits(r.u32()?);
        }
        self.acc = (f[0], f[1]);
        self.capacitor = (f[2], f[3]);
        self.acc_cycles = r.u32()?;
        self.out.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn powered() -> Apu {
        let mut apu = Apu::new();
        apu.write(0xFF26, 0x80);
        apu.write(0xFF24, 0x77);
        apu.write(0xFF25, 0xFF);
        apu
    }

    fn status(apu: &Apu) -> u8 {
        apu.read(0xFF26) & 0x0F
    }

    /// Run whole frame-sequencer steps (8192 T-cycles each).
    fn run_steps(apu: &mut Apu, steps: u32) {
        for _ in 0..steps {
            apu.tick(8192, 1);
        }
    }

    /// Channel 3 playing wave RAM 0x00, 0x11, ... 0xFF at a period of 64
    /// T-cycles (frequency 2016), on a DMG or a Color.
    fn playing_wave(cgb: bool) -> Apu {
        let mut apu = powered();
        apu.cgb = cgb;
        for i in 0..16 {
            apu.write(0xFF30 + i, i as u8 * 0x11);
        }
        apu.write(0xFF1A, 0x80);
        apu.write(0xFF1D, 0xE0);
        apu.write(0xFF1E, 0x87);
        apu
    }

    #[test]
    fn a_dmg_reaches_wave_ram_only_as_channel_3_reads_it() {
        let mut apu = playing_wave(false);
        // The first read is 6 T-cycles late; then one every 64.
        apu.tick(64 + 6 + 64 * 2, 0);
        assert_eq!(apu.read(0xFF30), 0x11, "just read sample 3: byte 1, whatever the address");
        apu.tick(2, 0);
        assert_eq!(apu.read(0xFF30), 0xFF, "a tick later");
        apu.write(0xFF3F, 0x42);
        assert_eq!(apu.wave_ram[15], 0xFF, "the write was lost");
    }

    #[test]
    fn a_color_reaches_the_byte_being_played() {
        let mut apu = playing_wave(true);
        apu.tick(64 + 6 + 64 * 2 + 2, 0);
        assert_eq!(apu.read(0xFF30), 0x11);
        apu.write(0xFF3F, 0x42);
        assert_eq!(apu.wave_ram[1], 0x42);
    }

    #[test]
    fn a_color_clears_lengths_at_power_off_and_ignores_writes() {
        for cgb in [false, true] {
            let mut apu = powered();
            apu.cgb = cgb;
            apu.write(0xFF11, 0x3F);
            apu.write(0xFF26, 0x00);
            assert_eq!(apu.ch1.length.counter, if cgb { 0 } else { 1 }, "cgb {cgb}");
            apu.write(0xFF16, 0x30);
            assert_eq!(apu.ch2.length.counter, if cgb { 0 } else { 16 }, "cgb {cgb}");
        }
    }

    #[test]
    fn zombie_mode_writes_of_08_raise_the_volume() {
        let mut apu = powered();
        apu.write(0xFF17, 0x08); // volume 0, up, no envelope steps
        apu.write(0xFF19, 0x80);
        assert_eq!(apu.ch2.env.volume, 0);
        for _ in 0..3 {
            apu.write(0xFF17, 0x08);
        }
        assert_eq!(apu.ch2.env.volume, 3, "one step per write while playing");
        apu.write(0xFF26, 0x00);
        apu.write(0xFF26, 0x80);
        apu.write(0xFF17, 0x08);
        assert_eq!(apu.ch2.env.volume, 0, "an ordinary write while it's off");
    }

    #[test]
    fn registers_read_back_with_unused_bits_set() {
        let mut apu = powered();
        apu.write(0xFF11, 0x00);
        assert_eq!(apu.read(0xFF11), 0x3F, "length bits are write-only");
        apu.write(0xFF13, 0x12);
        assert_eq!(apu.read(0xFF13), 0xFF, "frequency is write-only");
        assert_eq!(apu.read(0xFF15), 0xFF);
        assert_eq!(apu.read(0xFF26), 0xF0);
    }

    #[test]
    fn trigger_enables_and_length_disables() {
        let mut apu = powered();
        apu.write(0xFF17, 0xF0); // ch2 full volume, DAC on
        apu.write(0xFF16, 64 - 4); // length 4
        apu.write(0xFF19, 0xC0); // trigger with length enabled
        assert_eq!(status(&apu), 0b0010);
        // Lengths clock on even steps: 0, 2, 4, 6 → four clocks in 8 steps.
        run_steps(&mut apu, 7);
        assert_eq!(status(&apu), 0, "length expired");
    }

    #[test]
    fn dac_off_disables_channel_and_blocks_trigger() {
        let mut apu = powered();
        apu.write(0xFF12, 0xF0);
        apu.write(0xFF14, 0x80);
        assert_eq!(status(&apu), 0b0001);
        apu.write(0xFF12, 0x00);
        assert_eq!(status(&apu), 0);
        apu.write(0xFF14, 0x80);
        assert_eq!(status(&apu), 0, "trigger with the DAC off does nothing");
    }

    #[test]
    fn sweep_overflow_disables_channel_one() {
        let mut apu = powered();
        apu.write(0xFF12, 0xF0);
        apu.write(0xFF10, 0x11); // period 1, add, shift 1
        apu.write(0xFF13, 0xFF);
        apu.write(0xFF14, 0x87); // freq 0x7FF: 0x7FF + 0x3FF overflows at once
        assert_eq!(status(&apu), 0, "overflow check on trigger");

        apu.write(0xFF13, 0x00);
        apu.write(0xFF14, 0x84); // freq 0x400 → 0x600 → 0x900 (overflow)
        assert_eq!(status(&apu), 0b0001);
        run_steps(&mut apu, 8);
        assert_eq!(status(&apu), 0);
    }

    #[test]
    fn clearing_negate_after_use_disables_channel_one() {
        let mut apu = powered();
        apu.write(0xFF12, 0xF0);
        apu.write(0xFF10, 0x19); // period 1, negate, shift 1
        apu.write(0xFF13, 0x00);
        apu.write(0xFF14, 0x84);
        assert_eq!(status(&apu), 0b0001);
        apu.write(0xFF10, 0x11);
        assert_eq!(status(&apu), 0);
    }

    #[test]
    fn envelope_fades_out() {
        let mut apu = powered();
        apu.write(0xFF17, 0x21); // volume 2, down, period 1
        apu.write(0xFF19, 0x80);
        assert_eq!(apu.ch2.env.volume, 2);
        run_steps(&mut apu, 8); // one envelope clock per 8 steps
        assert_eq!(apu.ch2.env.volume, 1);
        run_steps(&mut apu, 8);
        assert_eq!(apu.ch2.env.volume, 0);
        run_steps(&mut apu, 8);
        assert_eq!(apu.ch2.env.volume, 0);
    }

    #[test]
    fn power_off_clears_registers_and_ignores_writes() {
        let mut apu = powered();
        apu.write(0xFF12, 0xF0);
        apu.write(0xFF14, 0x80);
        apu.write(0xFF26, 0x00);
        assert_eq!(apu.read(0xFF26), 0x70);
        assert_eq!(apu.read(0xFF12), 0x00);
        apu.write(0xFF12, 0xF0);
        assert_eq!(apu.read(0xFF12), 0x00, "writes ignored while off");
        apu.write(0xFF30, 0xAB);
        assert_eq!(apu.read(0xFF30), 0xAB, "wave RAM still accessible");
    }

    #[test]
    fn noise_lfsr_produces_both_levels() {
        let mut apu = powered();
        apu.write(0xFF21, 0xF0);
        apu.write(0xFF22, 0x00);
        apu.write(0xFF23, 0x80);
        let mut seen = [false; 2];
        for _ in 0..200 {
            apu.tick(8, 0);
            seen[(apu.ch4.lfsr & 1) as usize] = true;
        }
        assert!(seen[0] && seen[1]);
    }

    #[test]
    fn pulse_produces_a_tone_without_dc() {
        let mut apu = powered();
        apu.write(0xFF12, 0xF0);
        // 2048 - 131072 / 440 ≈ 1750: A4.
        let f: u16 = 1750;
        apu.write(0xFF13, f as u8);
        apu.write(0xFF14, 0x80 | (f >> 8) as u8);
        apu.tick(crate::CLOCK_HZ / 2, 0); // settle the capacitor
        let mut out = Vec::new();
        apu.drain(&mut out);
        out.clear();
        apu.tick(crate::CLOCK_HZ / 10, 0);
        apu.drain(&mut out);
        let left: Vec<f32> = out.iter().step_by(2).copied().collect();
        let peak = left.iter().fold(0f32, |m, v| m.max(v.abs()));
        let mean = left.iter().sum::<f32>() / left.len() as f32;
        assert!(peak > 0.2, "audible: {peak}");
        assert!(mean.abs() < 0.02, "no DC offset: {mean}");
        // Zero crossings ≈ 2 × 440 Hz × 0.1 s.
        let crossings = left.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count();
        assert!((80..96).contains(&crossings), "{crossings}");
    }

    #[test]
    fn sample_count_tracks_time_exactly() {
        let mut apu = Apu::post_boot();
        apu.tick(70224 * 60, 0);
        let mut out = Vec::new();
        apu.drain(&mut out);
        assert_eq!(out.len() as u64, AUDIO_RATE as u64 * 70224 * 60 / CLOCK_HZ * 2);
    }
}
