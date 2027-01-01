//! The sound chip's four FM voices, of four operators each.
//!
//! This is a port to Rust of ymfm by Aaron Giles, from
//! <https://github.com/aaronsgiles/ymfm> at commit
//! 52955dc5d1f6cd709569d3493bfea954a8addb05: this file of `ymfm_fm.ipp` and
//! `ymfm_opn.cpp`, `samples.rs` of `ymfm_adpcm.cpp` and `squares.rs` of
//! `ymfm_ssg.cpp`. It was checked against the C++: both were given the same
//! register writes, and every sample and every read were the same.
//!
//! ```text
//! BSD 3-Clause License
//!
//! Copyright (c) 2021, Aaron Giles
//! All rights reserved.
//!
//! Redistribution and use in source and binary forms, with or without
//! modification, are permitted provided that the following conditions are met:
//!
//! 1. Redistributions of source code must retain the above copyright notice, this
//!    list of conditions and the following disclaimer.
//!
//! 2. Redistributions in binary form must reproduce the above copyright notice,
//!    this list of conditions and the following disclaimer in the documentation
//!    and/or other materials provided with the distribution.
//!
//! 3. Neither the name of the copyright holder nor the names of its
//!    contributors may be used to endorse or promote products derived from
//!    this software without specific prior written permission.
//!
//! THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
//! AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
//! IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
//! DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
//! FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
//! DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
//! SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
//! CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
//! OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
//! OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//! ```

use std::sync::LazyLock;

use tessera_core::{StateError, StateReader, StateWriter};

// What an envelope is doing.
const ATTACK: u8 = 0;
const DECAY: u8 = 1;
const SUSTAIN: u8 = 2;
const RELEASE: u8 = 3;

/// As quiet as an envelope gets, and from where on it can't be heard.
const SILENT: u16 = 0x3FF;
const QUIET: u16 = 0x380;
/// The rate from which an attack is over at once.
const AT_ONCE: u8 = 62;

// What holds a key down.
const BY_REGISTER: u8 = 1;
const BY_TIMER: u8 = 2;

/// Samples between looks at which voices have died away.
const LOOK: u16 = 4096;

/// A quarter of a sine as an attenuation, 256 to a halving, and what an
/// attenuation's last eight bits leave of full volume.
static TABLES: LazyLock<([u16; 256], [u16; 256])> = LazyLock::new(|| {
    let sine = |i: usize| {
        let turn = (2 * i + 1) as f64 * std::f64::consts::PI / 1024.0;
        (-turn.sin().log2() * 256.0).round() as u16
    };
    let power = |i: usize| {
        let whole = ((255 - i) as f64 / 256.0).exp2();
        (whole * 1024.0).round() as u16 * 4
    };
    (std::array::from_fn(sine), std::array::from_fn(power))
});

/// How much an envelope moves in each of eight steps, by the rate, a hex
/// digit each.
const MOVES: [u32; 64] = {
    let mut moves = [0x1010_1010; 64];
    let usual = [0x1010_1010, 0x1011_1010, 0x1110_1110, 0x1111_1110];
    let mut rate = 8;
    while rate < 48 {
        moves[rate] = usual[rate % 4];
        rate += 1;
    }
    let first = [
        0,
        0,
        0x1010_1010,
        0x1010_1010,
        0x1010_1010,
        0x1010_1010,
        0x1110_1110,
        0x1110_1110,
    ];
    let fast = [0x1111_1111, 0x2111_2111, 0x2121_2121, 0x2221_2221];
    let mut i = 0;
    while i < 8 {
        moves[i] = first[i];
        i += 1;
    }
    let mut i = 0;
    while i < 12 {
        moves[48 + i] = fast[i % 4] << (i / 4);
        i += 1;
    }
    while i < 16 {
        moves[48 + i] = 0x8888_8888;
        i += 1;
    }
    moves
};

/// How far off its pitch an operator is, by the note, for 1 to 3.
const DETUNE: [[u8; 3]; 32] = [
    [0, 1, 2],
    [0, 1, 2],
    [0, 1, 2],
    [0, 1, 2],
    [1, 2, 2],
    [1, 2, 3],
    [1, 2, 3],
    [1, 2, 3],
    [1, 2, 4],
    [1, 3, 4],
    [1, 3, 4],
    [1, 3, 5],
    [2, 4, 5],
    [2, 4, 6],
    [2, 4, 6],
    [2, 5, 7],
    [2, 5, 8],
    [3, 6, 8],
    [3, 6, 9],
    [3, 7, 10],
    [4, 8, 11],
    [4, 8, 12],
    [4, 9, 13],
    [5, 10, 14],
    [5, 11, 16],
    [6, 12, 17],
    [6, 13, 19],
    [7, 14, 20],
    [8, 16, 22],
    [8, 16, 22],
    [8, 16, 22],
    [8, 16, 22],
];

/// Two shifts of the pitch for each depth of vibrato and each of the slow
/// wave's eight steps: what's added of it.
const VIBRATO: [[u8; 8]; 6] = [
    [0x77; 8],
    [0x77, 0x77, 0x77, 0x77, 0x72, 0x72, 0x72, 0x72],
    [0x77, 0x77, 0x77, 0x72, 0x72, 0x72, 0x17, 0x17],
    [0x77, 0x77, 0x72, 0x72, 0x17, 0x17, 0x12, 0x12],
    [0x77, 0x77, 0x72, 0x17, 0x17, 0x17, 0x12, 0x07],
    [0x77, 0x77, 0x17, 0x12, 0x07, 0x07, 0x02, 0x01],
];

/// The slow wave's speeds: samples in a step.
const SLOW: [u8; 8] = [109, 78, 72, 68, 63, 45, 9, 6];

/// The registers of an operator, from the first's.
const OPERATORS: [usize; 4] = [0, 8, 4, 12];
/// Those of the voices: the chip has six like the YM2608, and two of them
/// aren't connected.
const VOICES: [usize; 4] = [1, 2, 0x101, 0x102];
/// The one whose operators can have a pitch each.
const SPECIAL: usize = 1;

/// How the operators of a voice are connected: where the second, third and
/// fourth are bent by (an index into what's been worked out so far), and a
/// bit for each of the first three that is heard.
const CONNECTIONS: [([u8; 3], u8); 8] = [
    ([1, 2, 3], 0),
    ([0, 5, 3], 0),
    ([0, 2, 6], 0),
    ([1, 0, 7], 0),
    ([1, 0, 3], 2),
    ([1, 1, 1], 6),
    ([1, 0, 0], 6),
    ([0, 0, 0], 7),
];

#[derive(Default, Clone, Copy)]
struct Operator {
    phase: u32,
    envelope: u16,
    doing: u8,
    /// The shape of the envelope is upside down for now.
    flipped: bool,
    key: bool,
    /// What holds the key down: the two bits above.
    held: u8,

    // From here on, made of the registers.
    rates: [u8; 4],
    sustain: u16,
    level: u16,
    tremolo: bool,
    /// The shape: bit 3 if there's one.
    shape: u8,
    detune: u32,
    multiple: u32,
    pitch: u16,
    step: u32,
}

#[derive(Default, Clone, Copy)]
struct Voice {
    operators: [Operator; 4],
    /// The first operator's last three values, the newest last.
    back: [i32; 3],
    heard: bool,

    // Made of the registers.
    connection: u8,
    feedback: u8,
    sides: [bool; 2],
    vibrato: u8,
    tremolo: u8,
}

pub struct Fm {
    pub regs: Box<[u8; 0x200]>,
    voices: [Voice; 4],
    /// Counts the samples by threes, in steps of four.
    counter: u32,
    slow: u32,
    tremolo: u32,
    /// Something was written since the last sample.
    written: bool,
    since_look: u16,
}

impl Operator {
    fn shaped(&self) -> bool {
        self.shape & 8 != 0
    }

    fn upside_down(&self) -> bool {
        self.shaped() && self.flipped != (self.shape & 4 != 0)
    }

    fn attack(&mut self, again: bool) {
        if self.doing == ATTACK {
            return;
        }
        self.doing = ATTACK;
        if !again {
            self.flipped = false;
            self.phase = 0;
        }
        if self.rates[0] >= AT_ONCE {
            self.envelope = 0;
        }
    }

    fn press(&mut self, key: bool) {
        if key == self.key {
            return;
        }
        self.key = key;
        if key {
            self.attack(false);
        } else if self.doing != RELEASE {
            self.doing = RELEASE;
            if self.upside_down() {
                self.envelope = 0x200u16.wrapping_sub(self.envelope) & 0x3FF;
            }
            self.flipped = false;
        }
    }

    /// The envelope's shape, once it's down by half.
    fn run_shape(&mut self) {
        if self.envelope & 0x200 == 0 {
            return;
        }
        let (holds, turns) = (self.shape & 1 != 0, self.shape & 2 != 0);
        if turns {
            self.flipped = holds || !self.flipped;
        }
        if holds {
            if self.doing != ATTACK && turns == (self.shape & 4 != 0) {
                self.envelope = SILENT;
            }
        } else {
            if self.doing == DECAY || self.doing == SUSTAIN {
                self.attack(true);
            }
            if !turns {
                self.phase = 0;
            }
        }
        if self.doing == RELEASE {
            self.envelope = SILENT;
        }
    }

    fn run_envelope(&mut self, counter: u32) {
        if self.doing == ATTACK && self.envelope == 0 {
            self.doing = DECAY;
        }
        if self.doing == DECAY && self.envelope >= self.sustain {
            self.doing = SUSTAIN;
        }
        let rate = self.rates[usize::from(self.doing)];
        let shift = u32::from(rate >> 2);
        let counter = counter << shift;
        if counter & 0x7FF != 0 {
            return;
        }
        let step = counter >> shift.max(11) & 7;
        let by = (MOVES[usize::from(rate)] >> (step * 4) & 0xF) as u16;
        if self.doing == ATTACK {
            if rate < AT_ONCE {
                let left = i32::from(self.envelope);
                self.envelope = (left + ((!left * i32::from(by)) >> 4)) as u16;
            }
        } else {
            if !self.shaped() {
                self.envelope += by;
            } else if self.envelope < 0x200 {
                self.envelope += by * 4;
            }
            self.envelope = self.envelope.min(SILENT);
        }
    }

    /// Its value, when it's bent by `by`.
    fn value(&self, tables: &([u16; 256], [u16; 256]), by: i32, tremolo: u32) -> i32 {
        if self.envelope > QUIET {
            return 0;
        }
        let mut quiet = u32::from(self.envelope);
        if self.key && self.upside_down() {
            quiet = 0x200u32.wrapping_sub(quiet) & 0x3FF;
        }
        if self.tremolo {
            quiet += tremolo;
        }
        let quiet = (quiet + u32::from(self.level)).min(u32::from(SILENT)) << 2;
        let at = (self.phase >> 10).wrapping_add_signed(by);
        let quarter = (at ^ if at & 0x100 != 0 { 0xFF } else { 0 }) & 0xFF;
        let quiet = u32::from(tables.0[quarter as usize]) + quiet;
        let value = i32::from(tables.1[(quiet & 0xFF) as usize] >> (quiet >> 8).min(15));
        if at & 0x200 != 0 { -value } else { value }
    }
}

/// An operator's pitch with its octave shifted in, and `by` added to it.
fn step(pitch: u16, by: i32, detune: u32, multiple: u32) -> u32 {
    let note = ((u32::from(pitch & 0x7FF) << 1).wrapping_add_signed(by)) & 0xFFF;
    let step = (note << (pitch >> 11 & 7) >> 2).wrapping_add(detune) & 0x1_FFFF;
    step * multiple >> 1
}

impl Fm {
    pub fn new() -> Fm {
        let mut regs = Box::new([0; 0x200]);
        for voice in 0..3 {
            regs[0xB4 + voice] = 0xC0;
            regs[0x1B4 + voice] = 0xC0;
        }
        let mut voices = [Voice::default(); 4];
        for operator in voices.iter_mut().flat_map(|v| &mut v.operators) {
            (operator.envelope, operator.doing) = (SILENT, RELEASE);
        }
        Fm {
            regs,
            voices,
            counter: 0,
            slow: 0,
            tremolo: 0,
            written: true,
            since_look: 0,
        }
    }

    /// The reset line, which leaves its counters running.
    pub fn reset(&mut self) {
        *self = Fm {
            counter: self.counter,
            slow: self.slow,
            tremolo: self.tremolo,
            ..Fm::new()
        };
    }

    pub fn write(&mut self, at: usize, value: u8) {
        self.written = true;
        // A pitch's upper half waits for the lower one.
        if at & 0xF0 == 0xA0 {
            let waits = 0xB8 | at >> 3 & 1;
            if at & 3 == 3 {
            } else if at & 4 != 0 {
                self.regs[waits] = value & 0x3F;
            } else {
                self.regs[at] = value;
                self.regs[at | 4] = self.regs[waits];
            }
            return;
        }
        if at & 0xF8 == 0xB8 {
            return;
        }
        self.regs[at] = value;
        if at == 0x28 {
            let voice = usize::from(value & 3) | usize::from(value & 4) << 6;
            if let Some(voice) = VOICES.iter().position(|v| *v == voice) {
                self.hold(voice, value >> 4, BY_REGISTER);
            }
        }
    }

    fn hold(&mut self, voice: usize, operators: u8, by: u8) {
        for (i, operator) in self.voices[voice].operators.iter_mut().enumerate() {
            operator.held &= !by;
            if operators >> i & 1 != 0 {
                operator.held |= by;
            }
        }
    }

    /// The first timer is up: it can press the keys of one voice.
    pub fn timer(&mut self) {
        if self.regs[0x27] >> 6 == 2 {
            self.hold(SPECIAL, 0xF, BY_TIMER);
            self.written = true;
        }
    }

    /// Takes in what was written, for all voices.
    fn look(&mut self) {
        let mut again = false;
        for voice in 0..4 {
            self.read_registers(voice);
            self.voices[voice].heard = false;
            for i in 0..4 {
                let operator = &mut self.voices[voice].operators[i];
                // The timer's press lasts for a sample.
                again |= operator.held & BY_TIMER != 0;
                operator.press(operator.held != 0);
                operator.held &= !BY_TIMER;
                let heard = operator.doing != RELEASE || operator.envelope < QUIET;
                self.voices[voice].heard |= heard;
            }
        }
        self.written = again;
        self.since_look = 0;
    }

    fn read_registers(&mut self, number: usize) {
        let regs = &self.regs;
        let base = VOICES[number];
        let pitch =
            |high: usize, low: usize| u16::from(regs[high] & 0x3F) << 8 | u16::from(regs[low]);
        let voice = &mut self.voices[number];
        voice.connection = regs[base + 0xB0] & 7;
        voice.feedback = regs[base + 0xB0] >> 3 & 7;
        let sides = regs[base + 0xB4];
        voice.sides = [sides & 0x80 != 0, sides & 0x40 != 0];
        voice.tremolo = sides >> 4 & 3;
        voice.vibrato = if regs[0x22] & 8 != 0 { sides & 7 } else { 0 };
        for (i, operator) in voice.operators.iter_mut().enumerate() {
            let reg = |at: usize| regs[at + base + OPERATORS[i]];
            operator.pitch = match i {
                0..3 if number == SPECIAL && regs[0x27] >> 6 != 0 => {
                    // $A9, $AA and $A8, in the order of the operators.
                    let at = [1, 2, 0][i];
                    pitch(0xAC + at, 0xA8 + at)
                }
                _ => pitch(base + 0xA4, base + 0xA0),
            };
            // The octave and two bits for where in it.
            let low = 0xFE80u32 >> (operator.pitch >> 7 & 0xF) & 1;
            let note = u32::from(operator.pitch >> 10 & 0xF) << 1 | low;
            let detune = reg(0x30) >> 4 & 7;
            operator.detune = match detune & 3 {
                0 => 0,
                by => u32::from(DETUNE[note as usize][usize::from(by) - 1]),
            };
            if detune & 4 != 0 {
                operator.detune = operator.detune.wrapping_neg();
            }
            operator.multiple = (u32::from(reg(0x30) & 0xF) * 2).max(1);
            operator.step = step(operator.pitch, 0, operator.detune, operator.multiple);
            operator.level = u16::from(reg(0x40) & 0x7F) << 3;
            let sustain = u16::from(reg(0x80) >> 4);
            operator.sustain = (sustain | (sustain + 1) & 0x10) << 5;
            let faster = (note as u8) >> (reg(0x50) >> 6 ^ 3);
            operator.rates = [
                (reg(0x50) & 0x1F) * 2,
                (reg(0x60) & 0x1F) * 2,
                (reg(0x70) & 0x1F) * 2,
                (reg(0x80) & 0xF) * 4 + 2,
            ]
            .map(|rate| {
                if rate == 0 {
                    0
                } else {
                    (rate + faster).min(63)
                }
            });
            operator.tremolo = reg(0x60) & 0x80 != 0;
            operator.shape = reg(0x90) & 0xF;
        }
    }

    /// The slow wave behind tremolo and vibrato; gives the vibrato's step.
    fn run_slow(&mut self) -> i32 {
        if self.regs[0x22] & 8 == 0 {
            self.slow = 0;
            self.tremolo = 0x3F;
            return 0;
        }
        let part = self.slow & 0xFF;
        self.slow = self.slow.wrapping_add(1);
        if part >= u32::from(SLOW[usize::from(self.regs[0x22] & 7)]) {
            self.slow = self.slow.wrapping_add(0x101 - part);
        }
        self.tremolo = self.slow >> 8 & 0x3F ^ if self.slow >> 14 & 1 == 0 { 0x3F } else { 0 };
        let by = self.slow >> 10 & 7 ^ if self.slow >> 13 & 1 != 0 { 7 } else { 0 };
        if self.slow >> 14 & 1 != 0 {
            -(by as i32)
        } else {
            by as i32
        }
    }

    /// A sample of all voices, left and right. Every third one is a step
    /// for the envelopes, and for the sample channels: then it says so.
    pub fn run(&mut self) -> ([i32; 2], bool) {
        if self.written || self.since_look >= LOOK {
            self.look();
        } else {
            self.since_look += 1;
        }
        self.counter = self
            .counter
            .wrapping_add(if self.counter & 3 == 2 { 2 } else { 1 });
        let third = self.counter & 3 == 0;
        let vibrato = self.run_slow();
        let hold = self.regs[0x21] & 8 != 0;
        let tables = &*TABLES;
        let mut out = [0; 2];
        for voice in &mut self.voices {
            voice.back.copy_within(1.., 0);
            for operator in &mut voice.operators {
                if operator.shaped() {
                    operator.run_shape();
                } else {
                    operator.flipped = false;
                }
                if third {
                    operator.run_envelope(self.counter >> 2);
                }
                if hold {
                    operator.phase = 0;
                }
                let step = match voice.vibrato {
                    0 => operator.step,
                    depth => {
                        let by = bend(operator.pitch >> 4 & 0x7F, depth, vibrato);
                        step(operator.pitch, by, operator.detune, operator.multiple)
                    }
                };
                operator.phase = operator.phase.wrapping_add(step);
            }
            if voice.heard {
                let tremolo = self.tremolo << 1 >> ((1 << (voice.tremolo ^ 3)) - 1);
                let value = voice.value(tables, tremolo);
                for (out, on) in out.iter_mut().zip(voice.sides) {
                    *out += if on { value } else { 0 };
                }
            }
        }
        (out, third)
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&self.regs[..]);
        for voice in &self.voices {
            for operator in &voice.operators {
                w.u32(operator.phase);
                w.u16(operator.envelope);
                w.u8(operator.doing);
                w.bool(operator.flipped);
                w.bool(operator.key);
                w.u8(operator.held);
            }
            voice.back.iter().for_each(|v| w.u32(*v as u32));
            w.bool(voice.heard);
        }
        w.u32(self.counter);
        w.u32(self.slow);
        w.u32(self.tremolo);
        w.bool(self.written);
        w.u16(self.since_look);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes_into(&mut self.regs[..])?;
        for voice in &mut self.voices {
            for operator in &mut voice.operators {
                operator.phase = r.u32()?;
                operator.envelope = r.u16()? & SILENT;
                operator.doing = r.u8()? & 3;
                operator.flipped = r.bool()?;
                operator.key = r.bool()?;
                operator.held = r.u8()?;
            }
            for back in &mut voice.back {
                // No more than an operator gives.
                *back = (r.u32()? as i32).clamp(-0x2000, 0x2000);
            }
            voice.heard = r.bool()?;
        }
        self.counter = r.u32()?;
        self.slow = r.u32()?;
        self.tremolo = r.u32()? & 0x3F;
        self.written = r.bool()?;
        self.since_look = r.u16()?;
        (0..4).for_each(|voice| self.read_registers(voice));
        Ok(())
    }
}

/// What the slow wave adds to a pitch, by the upper seven bits of that.
fn bend(pitch: u16, depth: u8, wave: i32) -> i32 {
    let shifts = VIBRATO[usize::from(depth.min(5))][wave.unsigned_abs() as usize & 7];
    let by = i32::from(pitch >> (shifts & 0xF)) + i32::from(pitch >> (shifts >> 4));
    let by = by << depth.saturating_sub(5) >> 2;
    if wave < 0 { -by } else { by }
}

impl Voice {
    fn value(&mut self, tables: &([u16; 256], [u16; 256]), tremolo: u32) -> i32 {
        let by = match self.feedback {
            0 => 0,
            feedback => (self.back[0] + self.back[1]) >> (10 - feedback),
        };
        let [first, second, third, fourth] = &self.operators;
        let first = first.value(tables, by, tremolo);
        self.back[2] = first;
        if self.sides == [false; 2] {
            return 0;
        }
        let (from, heard) = CONNECTIONS[usize::from(self.connection)];
        // So far: nothing, the first three, a place for the fourth, and the
        // sums of 1 and 2, 1 and 3, and 2 and 3.
        let mut so_far = [0, first, 0, 0, 0, 0, 0, 0];
        let by = |so_far: &[i32; 8], i: usize| so_far[usize::from(from[i])] >> 1;
        so_far[2] = second.value(tables, by(&so_far, 0), tremolo);
        so_far[5] = first + so_far[2];
        so_far[3] = third.value(tables, by(&so_far, 1), tremolo);
        so_far[6] = first + so_far[3];
        so_far[7] = so_far[2] + so_far[3];
        let last = fourth.value(tables, by(&so_far, 2), tremolo) >> 1;
        (0..3).fold(last, |sum, i| {
            sum + if heard >> i & 1 != 0 {
                so_far[i + 1] >> 1
            } else {
                0
            }
        })
    }
}
