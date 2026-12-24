//! VRC7's sound: a cut-down Yamaha YM2413 (OPLL), six voices of one sine
//! wave bending another. The envelopes and rounding follow emu2413 (MIT,
//! Mitsutaka Okazaki), and the fifteen built-in instruments are the ones
//! Nuke.YKT read from the chip.
//!
//! emu2413 is copyright (c) 2001-2019 Mitsutaka Okazaki, under the MIT
//! license: "Permission is hereby granted, free of charge, to any person
//! obtaining a copy of this software and associated documentation files (the
//! "Software"), to deal in the Software without restriction, including
//! without limitation the rights to use, copy, modify, merge, publish,
//! distribute, sublicense, and/or sell copies of the Software, and to permit
//! persons to whom the Software is furnished to do so, subject to the
//! following conditions: The above copyright notice and this permission
//! notice shall be included in all copies or substantial portions of the
//! Software. THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND."

use std::sync::OnceLock;

use tessera_core::StateError;

use super::chip::Io;

/// CPU cycles a sample takes: the chip's own crystal runs at twice the
/// CPU's clock, and it needs 72 of its cycles.
const CYCLES: u8 = 36;

const INSTRUMENTS: [[u8; 8]; 15] = [
    [0x03, 0x21, 0x05, 0x06, 0xE8, 0x81, 0x42, 0x27],
    [0x13, 0x41, 0x14, 0x0D, 0xD8, 0xF6, 0x23, 0x12],
    [0x11, 0x11, 0x08, 0x08, 0xFA, 0xB2, 0x20, 0x12],
    [0x31, 0x61, 0x0C, 0x07, 0xA8, 0x64, 0x61, 0x27],
    [0x32, 0x21, 0x1E, 0x06, 0xE1, 0x76, 0x01, 0x28],
    [0x02, 0x01, 0x06, 0x00, 0xA3, 0xE2, 0xF4, 0xF4],
    [0x21, 0x61, 0x1D, 0x07, 0x82, 0x81, 0x11, 0x07],
    [0x23, 0x21, 0x22, 0x17, 0xA2, 0x72, 0x01, 0x17],
    [0x35, 0x11, 0x25, 0x00, 0x40, 0x73, 0x72, 0x01],
    [0xB5, 0x01, 0x0F, 0x0F, 0xA8, 0xA5, 0x51, 0x02],
    [0x17, 0xC1, 0x24, 0x07, 0xF8, 0xF8, 0x22, 0x12],
    [0x71, 0x23, 0x11, 0x06, 0x65, 0x74, 0x18, 0x16],
    [0x01, 0x02, 0xD3, 0x05, 0xC9, 0x95, 0x03, 0x02],
    [0x61, 0x63, 0x0C, 0x00, 0x94, 0xC0, 0x33, 0xF6],
    [0x21, 0x72, 0x0D, 0x00, 0xC1, 0xD5, 0x56, 0x06],
];

/// Twice the frequency multiplier.
const MULTIPLIER: [u32; 16] = [1, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 20, 24, 24, 30, 30];
/// Vibrato by the top three bits of the frequency, over its eight steps.
const VIBRATO: [[i32; 8]; 8] = [
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 1, 0, 0, 0, -1, 0],
    [0, 1, 2, 1, 0, -1, -2, -1],
    [0, 1, 3, 1, 0, -1, -3, -1],
    [0, 2, 4, 2, 0, -2, -4, -2],
    [0, 2, 5, 2, 0, -2, -5, -2],
    [0, 3, 6, 3, 0, -3, -6, -3],
    [0, 3, 7, 3, 0, -3, -7, -3],
];
/// How much quieter high notes get, in half decibels, by the frequency's
/// top four bits.
const KEY_LEVEL: [f32; 16] = [
    0.0, 18.0, 24.0, 27.75, 30.0, 32.25, 33.75, 35.25, 36.0, 37.5, 38.25, 39.0, 39.75, 40.5, 41.25,
    42.0,
];
/// Which of eight ticks move the envelope, by the rate's low two bits.
const STEPS: [[u8; 8]; 4] = [
    [0, 1, 0, 1, 0, 1, 0, 1],
    [0, 1, 0, 1, 1, 1, 0, 1],
    [0, 1, 1, 1, 0, 1, 1, 1],
    [0, 1, 1, 1, 1, 1, 1, 1],
];
/// The envelope's quietest, and where a note counts as over.
const MUTE: u8 = 127;
const QUIET: u8 = 123;
const NEGATIVE: u16 = 0x8000;

struct Tables {
    /// A quarter sine as attenuation, and the way back from it.
    log_sin: [u16; 256],
    exp: [u16; 256],
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| Tables {
        log_sin: std::array::from_fn(|i| {
            let x = (i as f64 + 0.5) * std::f64::consts::PI / 512.0;
            (-x.sin().log2() * 256.0).round() as u16
        }),
        exp: std::array::from_fn(|i| (((i as f64 / 256.0).exp2() - 1.0) * 1024.0).round() as u16),
    })
}

/// The wave at `phase` (of 1,024), as attenuation and a sign.
fn wave(t: &Tables, phase: i32, half: bool) -> u16 {
    let i = phase as usize & 0xFF;
    let level = if phase & 0x100 == 0 {
        t.log_sin[i]
    } else {
        t.log_sin[255 - i]
    };
    match phase & 0x200 != 0 {
        false => level,
        true if half => 0xFFF,
        true => level | NEGATIVE,
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Stage {
    Attack,
    Decay,
    Sustain,
    #[default]
    Release,
    /// Fading what was playing before a new note starts.
    Damp,
}

#[derive(Debug, Clone, Default)]
struct Operator {
    phase: u32,
    envelope: u8,
    stage: Stage,
    out: [i32; 2],
}

/// What an operator's half of an instrument says.
struct Patch {
    tremolo: bool,
    vibrato: bool,
    sustained: bool,
    key_rate: bool,
    multiplier: u32,
    key_level: u8,
    half_wave: bool,
    attack: u8,
    decay: u8,
    sustain: u8,
    release: u8,
}

impl Patch {
    fn new(p: &[u8; 8], carrier: usize) -> Self {
        let flags = p[carrier];
        Self {
            tremolo: flags & 0x80 != 0,
            vibrato: flags & 0x40 != 0,
            sustained: flags & 0x20 != 0,
            key_rate: flags & 0x10 != 0,
            multiplier: MULTIPLIER[flags as usize & 0x0F],
            key_level: p[2 + carrier] >> 6,
            half_wave: p[3] & (0x08 << carrier) != 0,
            attack: p[4 + carrier] >> 4,
            decay: p[4 + carrier] & 0x0F,
            sustain: p[6 + carrier] >> 4,
            release: p[6 + carrier] & 0x0F,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Voice {
    freq: u16,
    block: u8,
    key: bool,
    sustain: bool,
    instrument: u8,
    volume: u8,
    ops: [Operator; 2],
}

impl Voice {
    fn set_key(&mut self, key: bool) {
        if key && !self.key {
            for op in &mut self.ops {
                op.stage = Stage::Damp;
            }
        } else if !key && self.key {
            self.ops[1].stage = Stage::Release;
        }
        self.key = key;
    }

    /// The rate now, as its upper and lower parts; `None` if it stands
    /// still.
    fn rate(&self, op: usize, patch: &Patch) -> (u8, u8) {
        // The modulator only moves with the key down.
        if op == 0 && !self.key {
            return (0, 0);
        }
        let rate = match self.ops[op].stage {
            Stage::Attack => patch.attack,
            Stage::Decay => patch.decay,
            Stage::Sustain if patch.sustained => 0,
            Stage::Sustain => patch.release,
            Stage::Release if self.sustain => 5,
            Stage::Release if patch.sustained => patch.release,
            Stage::Release => 7,
            Stage::Damp => 12,
        };
        if rate == 0 {
            return (0, 0);
        }
        let key = self.key_scale(patch);
        ((rate + (key >> 2)).min(15), key & 3)
    }

    fn key_scale(&self, patch: &Patch) -> u8 {
        let note = self.block << 1 | (self.freq >> 8) as u8;
        if patch.key_rate { note } else { note >> 2 }
    }

    fn move_envelope(&mut self, op: usize, patch: &Patch, counter: u32) {
        let (high, low) = self.rate(op, patch);
        let steps = &STEPS[low as usize];
        let shift = if (1..12).contains(&high) {
            13 - high
        } else {
            0
        };
        let mask = (1u32 << shift) - 1;
        let slow = steps[(counter >> shift & 7) as usize];
        let fast = steps[(counter >> 1 & 6) as usize];
        let fast_odd = steps[(counter >> 1 & 6 | counter & 1) as usize];
        let instant = patch.attack + (self.key_scale(patch) >> 2) >= 15;
        let o = &mut self.ops[op];
        if o.stage == Stage::Attack {
            if o.envelope > 0 && counter & mask & !3 == 0 {
                let step = match high {
                    0 | 15 => 0,
                    12 => 4 - fast,
                    13 => 3 - fast,
                    14 => 2 - fast,
                    _ => slow * 4,
                };
                if step > 0 {
                    o.envelope = o.envelope.saturating_sub((o.envelope >> step) + 1);
                }
            }
        } else if high > 0 && counter & mask == 0 {
            let step = match high {
                13 => fast_odd,
                14 => fast + 1,
                15 => 2,
                _ => slow,
            };
            o.envelope = (o.envelope + step).min(MUTE);
        }
        match o.stage {
            Stage::Damp if o.envelope >= QUIET && counter & mask == 0 => {
                if instant {
                    o.stage = Stage::Decay;
                    o.envelope = 0;
                } else {
                    o.stage = Stage::Attack;
                }
                if op == 1 {
                    self.ops[0].phase = 0;
                    self.ops[1].phase = 0;
                }
            }
            Stage::Attack if o.envelope == 0 => o.stage = Stage::Decay,
            Stage::Decay if o.envelope >> 3 == patch.sustain => o.stage = Stage::Sustain,
            _ => {}
        }
    }

    /// Attenuation from the level (`base`, of 63) and how high the note is.
    fn attenuation(&self, base: u8, key_level: u8) -> u32 {
        let base = base as u32 * 2;
        if key_level == 0 {
            return base;
        }
        let db = KEY_LEVEL[self.freq as usize >> 5 & 15] - 6.0 * (7 - self.block) as f32;
        if db <= 0.0 {
            return base;
        }
        base + ((db as u32 >> (3 - key_level)) as f32 / 0.375) as u32
    }

    fn output(&self, t: &Tables, op: usize, patch: &Patch, bend: i32, quiet: u32) -> i32 {
        let o = &self.ops[op];
        if o.envelope >= QUIET {
            return 0;
        }
        let w = wave(t, (o.phase >> 9) as i32 + bend, patch.half_wave);
        let quiet = (o.envelope as u32 + quiet).min(MUTE as u32) << 4;
        let at = (w & !NEGATIVE) as u32 + quiet;
        let level = (t.exp[(at & 0xFF ^ 0xFF) as usize] as i32 + 1024) >> (at >> 8);
        (if w & NEGATIVE != 0 { !level } else { level }) << 1
    }
}

#[derive(Debug, Clone)]
pub struct Opll {
    selected: u8,
    custom: [u8; 8],
    voices: [Voice; 6],
    /// Samples so far, which the envelopes, tremolo and vibrato go by.
    counter: u32,
    wait: u8,
    sum: i32,
}

impl Opll {
    pub fn new() -> Self {
        let mut voices: [Voice; 6] = Default::default();
        for op in voices.iter_mut().flat_map(|v| &mut v.ops) {
            op.envelope = MUTE;
        }
        Self {
            selected: 0,
            custom: [0; 8],
            voices,
            counter: 0,
            wait: CYCLES,
            sum: 0,
        }
    }

    pub fn select(&mut self, reg: u8) {
        self.selected = reg;
    }

    pub fn write(&mut self, v: u8) {
        let reg = self.selected;
        if reg < 8 {
            self.custom[reg as usize] = v;
            return;
        }
        let Some(voice) = self.voices.get_mut(reg as usize & 0x0F) else {
            return;
        };
        match reg >> 4 {
            1 => voice.freq = voice.freq & 0x100 | v as u16,
            2 => {
                voice.freq = voice.freq & 0x0FF | (v as u16 & 1) << 8;
                voice.block = v >> 1 & 7;
                voice.sustain = v & 0x20 != 0;
                voice.set_key(v & 0x10 != 0);
            }
            3 => {
                voice.instrument = v >> 4;
                voice.volume = v & 0x0F;
            }
            _ => {}
        }
    }

    /// One CPU cycle.
    pub fn clock(&mut self) {
        self.wait -= 1;
        if self.wait == 0 {
            self.wait = CYCLES;
            self.sample();
        }
    }

    fn sample(&mut self) {
        let t = tables();
        self.counter = self.counter.wrapping_add(1);
        let counter = self.counter;
        let step = (counter >> 6) % 210;
        let tremolo = match step {
            0..104 => step / 8,
            104..107 => 13,
            _ => 12 - (step - 107) / 8,
        };
        self.sum = 0;
        for v in &mut self.voices {
            let instrument = match v.instrument {
                0 => &self.custom,
                n => &INSTRUMENTS[n as usize - 1],
            };
            let patches = [Patch::new(instrument, 0), Patch::new(instrument, 1)];
            for (op, patch) in patches.iter().enumerate() {
                let bend = if patch.vibrato {
                    VIBRATO[v.freq as usize >> 6 & 7][(counter >> 10 & 7) as usize]
                } else {
                    0
                };
                let freq = (v.freq as i32 * 2 + bend) as u32;
                let o = &mut v.ops[op];
                o.phase = o
                    .phase
                    .wrapping_add(((freq * patch.multiplier) << v.block) >> 2)
                    & 0x7_FFFF;
                v.move_envelope(op, patch, counter);
            }
            let quiet = |p: &Patch| if p.tremolo { tremolo } else { 0 };
            let feedback = match instrument[3] & 7 {
                0 => 0,
                n => (v.ops[0].out[0] + v.ops[0].out[1]) >> (9 - n),
            };
            let [modulator, carrier] = &patches;
            let level = v.attenuation(instrument[2] & 0x3F, modulator.key_level) + quiet(modulator);
            let bend = v.output(t, 0, modulator, feedback, level);
            v.ops[0].out = [bend, v.ops[0].out[0]];
            let level = v.attenuation(v.volume << 2, carrier.key_level) + quiet(carrier);
            self.sum += v.output(t, 1, carrier, bend & !1, level) >> 1;
        }
    }

    /// Calls of [`Self::clock`] before the next sample.
    pub fn steady(&self) -> u32 {
        self.wait as u32 - 1
    }

    /// The level now: a voice at full is about 0.3 either way.
    pub fn level(&self) -> f32 {
        self.sum as f32 / 6818.0
    }

    pub fn sync(&mut self, io: &mut Io) -> Result<(), StateError> {
        io.u8s([&mut self.selected, &mut self.wait])?;
        self.wait = self.wait.clamp(1, CYCLES);
        io.bytes(&mut self.custom)?;
        io.u32(&mut self.counter)?;
        io.i32(&mut self.sum)?;
        for v in &mut self.voices {
            io.u16s([&mut v.freq])?;
            v.freq &= 0x1FF;
            io.u8s([&mut v.block, &mut v.instrument, &mut v.volume])?;
            v.block &= 7;
            v.instrument &= 15;
            v.volume &= 15;
            io.bools([&mut v.key, &mut v.sustain])?;
            for o in &mut v.ops {
                io.u32(&mut o.phase)?;
                let mut stage = o.stage as u8;
                io.u8s([&mut o.envelope, &mut stage])?;
                o.envelope = o.envelope.min(MUTE);
                o.stage = match stage {
                    0 => Stage::Attack,
                    1 => Stage::Decay,
                    2 => Stage::Sustain,
                    3 => Stage::Release,
                    _ => Stage::Damp,
                };
                for out in &mut o.out {
                    io.i32(out)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::chip::PULSE;
    use super::*;

    fn play(instrument: u8, samples: usize) -> Vec<i32> {
        let mut fm = Opll::new();
        // An A: 440 Hz is 291 in block 4 at 49,716 Hz.
        for (reg, v) in [(0x30, instrument << 4), (0x10, 0x22), (0x20, 0x19)] {
            fm.select(reg);
            fm.write(v);
        }
        (0..samples)
            .map(|_| {
                fm.sample();
                fm.sum
            })
            .collect()
    }

    #[test]
    fn a_note_has_its_pitch() {
        // The flute's carrier plays the note itself.
        let out = play(4, 49_716 / 2);
        let tail = &out[out.len() / 2..];
        let rises = tail.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
        assert!(
            (105..=115).contains(&rises),
            "{rises} waves in a quarter second"
        );
        assert!(tail.iter().any(|&s| s > 200), "it can be heard");
    }

    #[test]
    fn as_loud_against_a_pulse_as_measured() {
        // The nearest it has to a square wave, at full volume.
        let mut fm = Opll::new();
        let patch = [0x22, 0x21, 0x20, 0x07, 0xF0, 0xF0, 0x0F, 0x0F];
        let regs = (0..)
            .zip(patch)
            .chain([(0x30, 0), (0x10, 0x22), (0x20, 0x19)]);
        for (reg, v) in regs {
            fm.select(reg);
            fm.write(v);
        }
        let mut power = 0.0;
        for _ in 0..49_716 {
            fm.sample();
            power += fm.level() * fm.level();
        }
        let db = 20.0 * ((power / 49_716.0).sqrt() / (PULSE / 2.0)).log10();
        assert!((db - 11.3).abs() < 0.3, "{db} dB");
    }

    #[test]
    fn nothing_plays_with_no_key_down() {
        let mut fm = Opll::new();
        for _ in 0..1000 {
            fm.sample();
            assert_eq!(fm.sum, 0);
        }
    }
}
