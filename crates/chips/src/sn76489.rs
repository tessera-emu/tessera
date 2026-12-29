//! The SN76489: three square waves and a noise, each with sixteen
//! volumes. Texas Instruments' own is in the SG-1000, and Sega's copy is
//! inside the video chips of the consoles after it, the Genesis's too.
//!
//! Ported from BlastEm's `psg.c`, by Michael Pavone (GPL-3.0-or-later),
//! which is Sega's; [`Maker`] says where the two part.

use tessera_core::{StateError, StateReader, StateWriter};

/// A volume step is 2 dB. The loudest is 8,191 here, so the four voices
/// together fit sixteen bits; 15 is silence.
const VOLUMES: [i16; 16] = [8191, 6507, 5168, 4105, 3261, 2590, 2057, 1642, 1298, 1031, 819, 650, 516, 410, 326, 0];

/// Whose chip it is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Maker {
    /// The noise's shift register is 16 bits long and takes its new bit
    /// from bits 0 and 3, and a square wave with a period of 0 turns over
    /// on every step.
    #[default]
    Sega,
    /// The register is 15 bits long and takes its new bit from bits 0 and
    /// 1, and a period of 0 is the longest there is, 1,024.
    TexasInstruments,
}

impl Maker {
    /// The noise's register as it starts: its top bit alone.
    fn top(self) -> u16 {
        match self {
            Maker::Sega => 0x8000,
            Maker::TexasInstruments => 0x4000,
        }
    }
}

#[derive(Clone, Default)]
pub struct Psg {
    maker: Maker,
    /// What each voice counts down from: a tone's 10 bits, or the noise's
    /// rate.
    period: [u16; 4],
    counter: [u16; 4],
    /// Which half of its wave each voice is in.
    high: [bool; 4],
    volume: [u8; 4],
    /// The register the last byte with bit 7 set chose, for the byte that
    /// follows it.
    latch: u8,
    /// The noise's shift register, and the bit it last pushed out.
    shift: u16,
    noise: bool,
    /// White noise, not the buzz of a single bit going round.
    white: bool,
    /// The noise runs at the third tone's rate.
    follows: bool,
}

impl Psg {
    pub fn new(maker: Maker) -> Psg {
        // The chip comes up silent, and the noise's register with one bit.
        Psg { maker, volume: [15; 4], shift: maker.top(), period: [0, 0, 0, 0x10], ..Psg::default() }
    }

    pub fn write(&mut self, value: u8) {
        if value & 0x80 != 0 {
            self.latch = value & 0x70;
            let voice = usize::from(value >> 5 & 3);
            if value & 0x10 != 0 {
                self.volume[voice] = value & 0xF;
            } else if voice == 3 {
                self.follows = value & 3 == 3;
                self.period[3] = if self.follows { self.period[2] } else { 0x10 << (value & 3) };
                self.white = value & 4 != 0;
                self.shift = self.maker.top();
            } else {
                self.set_period(voice, self.period[voice] & 0x3F0 | u16::from(value & 0xF));
            }
        } else if self.latch & 0x10 == 0 {
            let voice = usize::from(self.latch >> 5 & 3);
            if voice != 3 {
                self.set_period(voice, u16::from(value) << 4 & 0x3F0 | self.period[voice] & 0xF);
            }
        }
    }

    fn set_period(&mut self, voice: usize, period: u16) {
        self.period[voice] = period;
        if voice == 2 && self.follows {
            self.period[3] = period;
        }
    }

    /// One step of the chip, which is 16 of its clock's ticks: 240 master
    /// clocks on a Genesis.
    pub fn step(&mut self) {
        for i in 0..4 {
            self.counter[i] = self.counter[i].saturating_sub(1);
            if self.counter[i] != 0 {
                continue;
            }
            self.counter[i] = match (self.maker, self.period[i]) {
                (Maker::TexasInstruments, 0) => 0x400,
                (_, period) => period,
            };
            self.high[i] = !self.high[i];
            if i == 3 && self.high[3] {
                self.noise = self.shift & 1 != 0;
                // The other bit the new one comes from, for white noise.
                let tap = match self.maker {
                    Maker::Sega => self.shift >> 3,
                    Maker::TexasInstruments => self.shift >> 1,
                };
                let new = (self.shift ^ if self.white { tap } else { 0 }) & 1;
                self.shift = (self.shift >> 1) | (new * self.maker.top());
            }
        }
    }

    /// What the chip's one pin holds now.
    pub fn output(&self) -> i32 {
        self.voices().iter().sum()
    }

    /// What each voice adds to it: the Game Gear puts them left and right.
    pub fn voices(&self) -> [i32; 4] {
        let on = [self.high[0], self.high[1], self.high[2], self.noise];
        std::array::from_fn(|i| if on[i] { i32::from(VOLUMES[usize::from(self.volume[i])]) } else { 0 })
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        for i in 0..4 {
            w.u16(self.period[i]);
            w.u16(self.counter[i]);
            w.bool(self.high[i]);
            w.u8(self.volume[i]);
        }
        w.u8(self.latch);
        w.u16(self.shift);
        w.bool(self.noise);
        w.bool(self.white);
        w.bool(self.follows);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        for i in 0..4 {
            self.period[i] = r.u16()? & 0x3FF;
            self.counter[i] = r.u16()?;
            self.high[i] = r.bool()?;
            self.volume[i] = r.u8()? & 0xF;
        }
        self.latch = r.u8()?;
        self.shift = r.u16()?;
        self.noise = r.bool()?;
        self.white = r.bool()?;
        self.follows = r.bool()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_comes_up_silent() {
        let mut psg = Psg::new(Maker::Sega);
        for _ in 0..100 {
            psg.step();
            assert_eq!(psg.output(), 0);
        }
    }

    #[test]
    fn a_tone_turns_over_every_period() {
        let mut psg = Psg::new(Maker::Sega);
        // The first tone: period 0x0FE in two bytes, then full volume.
        psg.write(0x8E);
        psg.write(0x0F);
        psg.write(0x90);
        assert_eq!(psg.period[0], 0xFE);
        let mut turns = 0;
        let mut last = psg.output();
        for _ in 0..0xFE * 10 {
            psg.step();
            turns += u32::from(psg.output() != last);
            last = psg.output();
        }
        assert_eq!(turns, 10);
        assert!(last == 0 || last == 8191);
    }

    #[test]
    fn white_noise_comes_round() {
        assert_eq!(noise_length(Maker::Sega), 57_337);
        assert_eq!(noise_length(Maker::TexasInstruments), 32_767);
    }

    fn noise_length(maker: Maker) -> u32 {
        let mut psg = Psg::new(maker);
        // White noise at the fastest rate.
        psg.write(0xE4);
        let start = psg.shift;
        let mut bits = 0u32;
        loop {
            // A bit is pushed out every other time the counter runs down.
            for _ in 0..0x20 {
                psg.step();
            }
            bits += 1;
            if psg.shift == start {
                break;
            }
        }
        bits
    }

    #[test]
    fn a_period_of_0_is_the_longest_on_texas_instruments_chip() {
        for (maker, turns) in [(Maker::Sega, 0x2000), (Maker::TexasInstruments, 8)] {
            let mut psg = Psg::new(maker);
            psg.write(0x90);
            let mut last = psg.output();
            let mut turned = 0;
            for _ in 0..0x2000 {
                psg.step();
                turned += u32::from(psg.output() != last);
                last = psg.output();
            }
            assert_eq!(turned, turns, "{maker:?}");
        }
    }

    #[test]
    fn the_noise_can_run_at_the_third_tones_rate() {
        let mut psg = Psg::new(Maker::Sega);
        psg.write(0xE7);
        psg.write(0xC5);
        psg.write(0x01);
        assert_eq!((psg.period[2], psg.period[3]), (0x15, 0x15));
    }

    #[test]
    fn a_state_saved_and_loaded_goes_on_the_same() {
        let mut psg = Psg::new(Maker::Sega);
        for byte in [0x85, 0x03, 0x92, 0xE5, 0xF1] {
            psg.write(byte);
        }
        for _ in 0..1000 {
            psg.step();
        }
        let mut w = StateWriter::new();
        psg.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut copy = Psg::new(Maker::Sega);
        copy.load_state(&mut StateReader::new(&bytes)).unwrap();
        for _ in 0..5000 {
            psg.step();
            copy.step();
            assert_eq!(psg.output(), copy.output());
        }
    }
}
