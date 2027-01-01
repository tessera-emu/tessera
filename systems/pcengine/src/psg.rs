//! The sound, on the processor's chip: six channels, each a wave of 32
//! steps or whatever the processor feeds it. The last two can make noise,
//! and the second can bend the first one's pitch.
//!
//! After Geargrafx's (GPL-3.0-or-later, Ignacio Sanchez) and Mesen's
//! (GPL-3.0, Sour), whose notes on the noise are Charles MacDonald's.

use crate::state::{Done, Io};

/// The console's clocks in one of the sound's.
const CLOCK: u32 = 6;
/// The sound's clocks in a sample.
const SAMPLE: u32 = 64;
/// Samples a second.
pub const RATE: u32 = (crate::CLOCK / (CLOCK * SAMPLE) as f64) as u32;
/// How much of the difference a sample makes up on the way back to the
/// middle, which the console's output does too.
const HIGH_PASS: f32 = 0.0015;
/// The loudest a channel can be: a step up and down, and its gain.
const LOUDEST: f32 = 31.0 * 4096.0;

/// How loud a channel is, in steps of 1.5 dB down from the loudest. The
/// last is silence.
const GAINS: [i32; 32] = [
    4096, 3446, 2900, 2440, 2053, 1727, 1453, 1223, 1029, 866, 728, 613, 516, 434, 365, 307, 258,
    217, 183, 154, 130, 109, 92, 77, 65, 55, 46, 39, 33, 27, 23, 0,
];
/// How many channels at their loudest fill the sound. No game has all six
/// so loud, and with room for them it would be quieter than other systems.
const LOUD: f32 = 5.0;

#[derive(Debug, Clone, Default)]
struct Channel {
    /// On, fed by the processor, and how loud, as written.
    control: u8,
    balance: u8,
    pitch: u16,
    wave: [u8; 32],
    index: u8,
    /// Clocks until the next step.
    counter: u32,
    fed: u8,
    noise: u8,
    noise_bits: u32,
    noise_counter: u32,
    gains: [i32; 2],
}

impl Channel {
    fn on(&self) -> bool {
        self.control & 0x80 != 0
    }

    fn is_fed(&self) -> bool {
        self.control & 0x40 != 0
    }

    fn period(&self) -> u32 {
        match self.pitch {
            0 => 0x1000,
            p => u32::from(p),
        }
    }

    fn set_gains(&mut self, main: u8) {
        let down = |side: u8| match side & 0x0F {
            0 => 0x1F,
            v => 2 * (15 - usize::from(v)),
        };
        let own = 0x1F - usize::from(self.control & 0x1F);
        for (i, shift) in [4, 0].into_iter().enumerate() {
            let sum = own + down(self.balance >> shift) + down(main >> shift);
            self.gains[i] = GAINS[sum.min(31)];
        }
    }

    /// Play the wave for so many clocks: its steps, each times the clocks it
    /// was there.
    fn play(&mut self, mut clocks: u32, period: u32) -> u32 {
        let mut sum = 0;
        while clocks > 0 {
            let step = self.counter.min(clocks);
            sum += u32::from(self.wave[usize::from(self.index)]) * step;
            clocks -= step;
            self.counter -= step;
            if self.counter == 0 {
                self.counter = period;
                self.index = (self.index + 1) & 31;
            }
        }
        sum
    }

    /// The noise never stops, heard or not.
    fn hiss(&mut self, mut clocks: u32) -> u32 {
        let period = match !self.noise & 0x1F {
            0 => 32,
            n => u32::from(n) * 64,
        };
        let mut sum = 0;
        while clocks > 0 {
            let step = self.noise_counter.min(clocks);
            sum += (self.noise_bits & 1) * 31 * step;
            clocks -= step;
            self.noise_counter -= step;
            if self.noise_counter == 0 {
                self.noise_counter = period;
                let b = self.noise_bits;
                let new = (b ^ b >> 1 ^ b >> 11 ^ b >> 12 ^ b >> 17) & 1;
                self.noise_bits = b >> 1 | new << 17;
            }
        }
        sum
    }

    fn fields(&mut self, io: &mut Io) -> Done {
        io.u8(&mut self.control)?;
        io.u8(&mut self.balance)?;
        io.u16(&mut self.pitch)?;
        io.bytes(&mut self.wave)?;
        io.u8(&mut self.index)?;
        io.u32(&mut self.counter)?;
        io.u8(&mut self.fed)?;
        io.u8(&mut self.noise)?;
        io.u32(&mut self.noise_bits)?;
        io.u32(&mut self.noise_counter)?;
        self.index &= 31;
        self.counter = self.counter.max(1);
        self.noise_counter = self.noise_counter.max(1);
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct Psg {
    channels: [Channel; 6],
    select: u8,
    main: u8,
    /// The bending: how many times slower the second channel is, and how
    /// far it bends the first.
    bend_pitch: u8,
    bend: u8,

    /// The console's clock it has played up to.
    clock: u32,
    to_sample: u32,
    sum: [i32; 2],
    level: [f32; 2],
    /// How loud it is beside the CD's sound.
    pub beside: f32,
    pub out: Vec<f32>,
}

impl Psg {
    pub fn new() -> Psg {
        let mut channels: [Channel; 6] = Default::default();
        for c in &mut channels {
            c.counter = 1;
            c.noise_counter = 1;
            c.noise_bits = 1;
        }
        Psg {
            channels,
            select: 0,
            main: 0,
            bend_pitch: 0,
            bend: 0,
            clock: 0,
            to_sample: SAMPLE,
            sum: [0; 2],
            level: [0.0; 2],
            beside: 1.0,
            out: Vec::new(),
        }
    }

    /// The second channel bends the first, and isn't held still.
    fn bends(&self) -> bool {
        self.bend & 3 != 0 && self.channels[0].on() && self.channels[1].on()
    }

    pub fn write(&mut self, addr: u32, v: u8, clock: u32) {
        self.run(clock);
        match addr & 0x0F {
            0 => self.select = v & 7,
            1 => {
                self.main = v;
                self.channels.iter_mut().for_each(|c| c.set_gains(v));
            }
            8 => self.bend_pitch = v,
            9 => {
                if v & 0x80 != 0 {
                    let slower = if self.bend & 3 != 0 { self.slower() } else { 1 };
                    let c = &mut self.channels[1];
                    c.counter = c.period() * slower;
                    c.index = 0;
                }
                self.bend = v;
            }
            register => {
                let select = usize::from(self.select);
                let Some(c) = self.channels.get_mut(select) else {
                    return;
                };
                match register {
                    2 => c.pitch = c.pitch & 0xF00 | u16::from(v),
                    3 => c.pitch = c.pitch & 0xFF | u16::from(v & 0x0F) << 8,
                    4 => {
                        let was_fed = c.is_fed();
                        c.control = v;
                        if was_fed || c.is_fed() {
                            c.index = 0;
                        }
                        if was_fed && !c.is_fed() {
                            c.counter = c.period();
                        }
                        c.set_gains(self.main);
                    }
                    5 => {
                        c.balance = v;
                        c.set_gains(self.main);
                    }
                    6 if c.is_fed() => c.fed = v & 0x1F,
                    6 => {
                        c.wave[usize::from(c.index)] = v & 0x1F;
                        if !c.on() {
                            c.index = (c.index + 1) & 31;
                        }
                    }
                    7 if select >= 4 => c.noise = v,
                    _ => {}
                }
            }
        }
    }

    fn slower(&self) -> u32 {
        match self.bend_pitch {
            0 => 0x100,
            n => u32::from(n),
        }
    }

    /// Play until the console's clock is `clock`.
    pub fn run(&mut self, clock: u32) {
        let mut clocks = clock.wrapping_sub(self.clock) / CLOCK;
        self.clock = self.clock.wrapping_add(clocks * CLOCK);
        while clocks > 0 {
            let mut step = clocks.min(self.to_sample);
            if self.bends() {
                // The first channel's pitch stays while the second's step
                // does.
                step = step.min(self.channels[1].counter);
            }
            self.play(step);
            clocks -= step;
            self.to_sample -= step;
            if self.to_sample == 0 {
                self.to_sample = SAMPLE;
                self.sample();
            }
        }
    }

    fn play(&mut self, clocks: u32) {
        let bends = self.bends();
        let held = self.bend & 0x80 != 0;
        let bent = bends.then(|| {
            let [first, second, ..] = &self.channels;
            let by = i32::from(second.wave[usize::from(second.index)]) - 16;
            let far = [0, 1, 4, 16][usize::from(self.bend & 3)];
            match (first.period() as i32 + by * far) & 0xFFF {
                0 => 0x1000,
                p => p as u32,
            }
        });
        let slower = if bends { self.slower() } else { 1 };
        for (i, c) in self.channels.iter_mut().enumerate() {
            let noise = if i >= 4 { c.hiss(clocks) } else { 0 };
            if !c.on() {
                continue;
            }
            let period = match i {
                0 => bent.unwrap_or(c.period()),
                1 => c.period() * slower,
                _ => c.period(),
            };
            let still = c.is_fed() || i == 1 && held;
            let wave = if still {
                let v = if c.is_fed() {
                    c.fed
                } else {
                    c.wave[usize::from(c.index)]
                };
                u32::from(v) * clocks
            } else {
                c.play(clocks, period)
            };
            let level = if i >= 4 && c.noise & 0x80 != 0 {
                noise
            } else {
                wave
            };
            // Up and down from the middle, as the later of its two chips
            // has it. The first's went up from silence, and clicked more.
            let level = 2 * level as i32 - 31 * clocks as i32;
            for (sum, gain) in self.sum.iter_mut().zip(c.gains) {
                *sum += level * gain;
            }
        }
    }

    fn sample(&mut self) {
        for (sum, level) in self.sum.iter_mut().zip(&mut self.level) {
            let v = std::mem::take(sum) as f32 * self.beside / (SAMPLE as f32 * LOUDEST * LOUD);
            *level += (v - *level) * HIGH_PASS;
            self.out.push((v - *level).clamp(-1.0, 1.0));
        }
    }

    pub fn fields(&mut self, io: &mut Io) -> Done {
        self.channels.iter_mut().try_for_each(|c| c.fields(io))?;
        io.u8(&mut self.select)?;
        io.u8(&mut self.main)?;
        io.u8(&mut self.bend_pitch)?;
        io.u8(&mut self.bend)?;
        io.u32(&mut self.clock)?;
        io.u32(&mut self.to_sample)?;
        for side in 0..2 {
            io.i32(&mut self.sum[side])?;
            io.f32(&mut self.level[side])?;
        }
        if io.loads() {
            self.to_sample = self.to_sample.clamp(1, SAMPLE);
            self.out.clear();
            let main = self.main;
            self.channels.iter_mut().for_each(|c| c.set_gains(main));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square wave of `pitch` on channel `n`, as loud as it goes.
    fn square(psg: &mut Psg, n: u8, pitch: u16) {
        for (r, v) in [
            (0, n),
            (1, 0xFF),
            (5, 0xFF),
            (2, pitch as u8),
            (3, (pitch >> 8) as u8),
            (4, 0),
        ] {
            psg.write(r, v, 0);
        }
        for i in 0..32 {
            psg.write(6, if i < 16 { 31 } else { 0 }, 0);
        }
        psg.write(4, 0x9F, 0);
    }

    fn rises(psg: &mut Psg) -> usize {
        psg.out.clear();
        let from = psg.clock;
        for i in 1..=60 {
            psg.run(from.wrapping_add((crate::CLOCK / 60.0) as u32 * i));
        }
        let left: Vec<f32> = psg.out.iter().step_by(2).copied().collect();
        left.windows(2)
            .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
            .count()
    }

    #[test]
    fn a_wave_has_its_pitch_and_loudness() {
        let mut psg = Psg::new();
        // 3.58 MHz over 32 steps of 254 clocks: A.
        square(&mut psg, 0, 254);
        let heard = rises(&mut psg);
        assert!((439..=441).contains(&heard), "{heard}");
        assert!((psg.out.len() as i64 / 2 - i64::from(RATE)).abs() < 3);
        let peak = psg.out.iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!((peak - 1.0 / LOUD).abs() < 0.03, "{peak}");
        // 6 dB down on one side only.
        psg.write(5, 0xFD, psg.clock);
        rises(&mut psg);
        let sum = |side: usize| {
            psg.out
                .iter()
                .skip(side)
                .step_by(2)
                .map(|v| v.abs())
                .sum::<f32>()
        };
        assert!((sum(1) / sum(0) - 0.501).abs() < 0.01);
    }

    #[test]
    fn a_slow_second_channel_bends_the_first() {
        let mut psg = Psg::new();
        square(&mut psg, 0, 254);
        square(&mut psg, 1, 0x100);
        // Unheard itself, up 15 or down 16 times 4.
        psg.write(5, 0, 0);
        psg.write(8, 1, 0);
        psg.write(9, 2, 0);
        let both = rises(&mut psg);
        assert!((410..500).contains(&both), "{both}");
        // Held at its first step: 254 + 15 * 4 all the time.
        psg.write(9, 0x82, psg.clock);
        let held = rises(&mut psg);
        assert!((355..=358).contains(&held), "{held}");
    }

    #[test]
    fn noise_comes_round_after_131071_steps() {
        let mut c = Channel {
            noise: 0x1F,
            noise_bits: 1,
            noise_counter: 32,
            ..Channel::default()
        };
        c.hiss(32);
        let mut steps = 1;
        while c.noise_bits != 1 {
            c.hiss(32);
            steps += 1;
        }
        assert_eq!(steps, 131_071);
    }
}
