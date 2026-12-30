//! Both sound chips, run against the master clock and mixed into one
//! stream at the FM chip's own rate.
//!
//! The FM chip takes a step every 42 master clocks, and 24 steps make a
//! sample: 53,267 a second on a 60 Hz console. The other chip steps every
//! 240 master clocks and is averaged over each sample.

use tessera_chips::sn76489::{Maker, Psg};
use tessera_core::{StateError, StateReader, StateWriter};

use crate::ym2612::{Model, Ym2612};

/// Master clocks in a step of the FM chip: six ticks of its clock, which
/// is the 68000's.
const FM_STEP: u64 = 42;
/// Steps of the FM chip in a sample: one for each of its 24 operators.
const FM_STEPS: u8 = 24;
/// Master clocks in a step of the other chip: sixteen ticks of the Z80's
/// clock.
const PSG_STEP: u64 = 240;

/// The FM chip's sum over a sample that is taken as full volume. One
/// voice at its loudest is 777, so all six (4,662) and the other chip
/// (892) fit with room to spare.
const FULL: f32 = 8192.0;
/// One voice of the other chip at its loudest (8,191) against one of the
/// FM chip's (777 over a sample): 0.29, as BlastEm mixes them.
const PSG_LEVEL: f32 = 223.0 / 8191.0;

/// The first consoles' output is rolled off above about 3.4 kHz, which is
/// a good part of how they sound. One pole, at the sample rate above.
pub const LOW_PASS: f32 = 0.3296;

pub struct Sound {
    pub fm: Ym2612,
    pub psg: Psg,
    /// The master clock of the FM chip's next step, and of the other's.
    fm_at: u64,
    psg_at: u64,
    /// How far through a sample the FM chip is, and the sums so far.
    step: u8,
    sum: [i32; 2],
    psg_sum: i32,
    /// The filter's memory, left and right.
    low: [f32; 2],
    /// Whether the first consoles' filter is in the way.
    pub filter: bool,
    /// Samples since they were last taken: left, right, left, right.
    out: Vec<f32>,
}

impl Sound {
    pub fn new() -> Sound {
        Sound {
            fm: Ym2612::new(Model::Ym2612),
            psg: Psg::new(Maker::Sega),
            fm_at: 0,
            psg_at: 0,
            step: 0,
            sum: [0; 2],
            psg_sum: 0,
            low: [0.0; 2],
            filter: true,
            out: Vec::with_capacity(4096),
        }
    }

    /// Run both chips up to a master clock. Time that is already behind
    /// them costs nothing.
    pub fn run_to(&mut self, clock: u64) {
        while self.fm_at + FM_STEP <= clock {
            // A whole sample with nothing written or read in it, which the
            // FM chip gives several times quicker than its steps.
            if self.step == 0 && self.fm_at + FM_STEP * u64::from(FM_STEPS) <= clock {
                self.sum = self.fm.clock_sample();
                for _ in 0..FM_STEPS {
                    self.run_psg();
                    self.psg_sum += self.psg.output();
                    self.fm_at += FM_STEP;
                }
                self.sample();
                continue;
            }
            self.run_psg();
            let [left, right] = self.fm.clock();
            self.sum[0] += i32::from(left);
            self.sum[1] += i32::from(right);
            self.psg_sum += self.psg.output();
            self.fm_at += FM_STEP;
            self.step += 1;
            if self.step == FM_STEPS {
                self.sample();
            }
        }
    }

    /// Run the other chip up to the FM chip's next step.
    #[inline]
    fn run_psg(&mut self) {
        while self.psg_at <= self.fm_at {
            self.psg.step();
            self.psg_at += PSG_STEP;
        }
    }

    /// The FM chip's reset line. It starts its sample over, and so does
    /// the one being added up.
    pub fn reset_fm(&mut self, clock: u64) {
        self.run_to(clock);
        self.fm.reset();
        self.step = 0;
        self.sum = [0; 2];
        self.psg_sum = 0;
    }

    fn sample(&mut self) {
        let psg = self.psg_sum as f32 / f32::from(FM_STEPS) * PSG_LEVEL;
        for side in 0..2 {
            let level = (self.sum[side] as f32 + psg) / FULL;
            self.low[side] += (level - self.low[side]) * LOW_PASS;
            self.out.push(if self.filter { self.low[side] } else { level }.clamp(-1.0, 1.0));
        }
        self.step = 0;
        self.sum = [0; 2];
        self.psg_sum = 0;
    }

    pub fn drain(&mut self, out: &mut Vec<f32>) {
        out.append(&mut self.out);
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.section(*b"MDSN", 1);
        w.u64(self.fm_at);
        w.u64(self.psg_at);
        w.u8(self.step);
        w.u32(self.sum[0] as u32);
        w.u32(self.sum[1] as u32);
        w.u32(self.psg_sum as u32);
        w.u32(self.low[0].to_bits());
        w.u32(self.low[1].to_bits());
        self.fm.save_state(w);
        self.psg.save_state(w);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.section(*b"MDSN")?;
        self.fm_at = r.u64()?;
        self.psg_at = r.u64()?;
        self.step = r.u8()? % FM_STEPS;
        self.sum = [r.u32()? as i32, r.u32()? as i32];
        self.psg_sum = r.u32()? as i32;
        self.low = [f32::from_bits(r.u32()?), f32::from_bits(r.u32()?)];
        self.fm.load_state(r)?;
        self.psg.load_state(r)?;
        self.out.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sample_at_once_is_the_same_as_its_steps() {
        for model in [Model::Ym2612, Model::Ym3438] {
            let (mut long, mut short) = (Sound::new(), Sound::new());
            let mut random = 1u32;
            let mut clock = 0;
            for _ in 0..3_000 {
                random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let write = random >> 8;
                for s in [&mut long, &mut short] {
                    s.fm.set_model(model);
                    s.fm.write((write >> 8) as u8 & 3, write as u8);
                    s.psg.write((write >> 16) as u8);
                }
                let until = clock + u64::from(random >> 20);
                long.run_to(until);
                // Never far enough for a whole sample at once.
                while clock < until {
                    clock = (clock + FM_STEP).min(until);
                    short.run_to(clock);
                }
            }
            assert!(long.out == short.out && long.out.len() > 10_000);
            assert!(long.out.iter().any(|&s| s.abs() > 0.05));
        }
    }
}
