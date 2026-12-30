//! The sound chip, Ricoh's RF5C164: eight voices that each play bytes out
//! of 64 KB of the chip's own memory, at a speed, a loudness and a place
//! between left and right of their own.
//!
//! How a voice starts, loops and is read back follows BlastEm's
//! `rf5c164.c` (GPL-3.0-or-later), by Michael Pavone. The chip gives one
//! sample for every 384 cycles of the second processor, and here a whole
//! sample is made at once: what the chip does within those cycles, and
//! when in them a write lands, isn't kept.

use tessera_core::{StateError, StateReader, StateWriter};

/// The chip's memory.
pub const MEMORY: usize = 0x1_0000;
/// A byte that isn't sound but the end of it: the voice goes to its loop.
const END: u8 = 0xFF;
/// A voice's place in the memory, with eleven bits below the byte.
const PLACE: u32 = 0x7FF_FFFF;
/// The most sound kept for a listener who isn't taking it, in samples of
/// left and right, and how much is gathered before any is given.
const MOST_HEARD: usize = 4096;
const GATHERED: usize = 512;

#[derive(Clone, Copy, Default)]
struct Voice {
    loud: u8,
    /// Left in the low four bits, right in the high.
    sides: u8,
    speed: u16,
    /// Where it goes at the end of its sound, and the page it starts on.
    again: u16,
    start: u8,
    at: u32,
    /// The byte it is playing, kept while it finds its loop.
    byte: u8,
    /// It was just let play; and it has just met the end.
    starting: bool,
    ended: bool,
}

#[derive(Clone)]
pub struct Pcm {
    ram: Vec<u8>,
    voices: [Voice; 8],
    /// Which voice the registers are, and which 4 KB of memory shows.
    chosen: u8,
    bank: u8,
    /// The chip is making sound, and a bit for each voice held silent.
    sounding: bool,
    silent: u8,
    /// What has been made and not yet heard.
    heard: Vec<i16>,
    flowing: bool,
    into: f64,
    low: [f32; 2],
}

impl Pcm {
    pub fn new() -> Pcm {
        Pcm {
            ram: vec![0; MEMORY],
            voices: [Voice::default(); 8],
            chosen: 0,
            bank: 0,
            sounding: false,
            silent: 0xFF,
            heard: Vec::new(),
            flowing: false,
            into: 0.0,
            low: [0.0; 2],
        }
    }

    /// A byte from the chip, at an address of its own: the registers low,
    /// the memory from 0x1000.
    pub fn read(&self, at: u16) -> u8 {
        match at {
            // Where each voice has got to, the two bytes of its place.
            0x10..=0x1F => {
                let voice = &self.voices[usize::from(at >> 1 & 7)];
                (voice.at >> if at & 1 != 0 { 19 } else { 11 }) as u8
            }
            // The memory can't be read while the chip plays from it.
            0x1000.. if !self.sounding => self.ram[self.memory(at)],
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, at: u16, value: u8) {
        let voice = &mut self.voices[usize::from(self.chosen)];
        match at {
            0 => voice.loud = value,
            1 => voice.sides = value,
            2 => voice.speed = voice.speed & 0xFF00 | u16::from(value),
            3 => voice.speed = voice.speed & 0xFF | u16::from(value) << 8,
            4 => voice.again = voice.again & 0xFF00 | u16::from(value),
            5 => voice.again = voice.again & 0xFF | u16::from(value) << 8,
            6 => voice.start = value,
            7 => {
                self.sounding = value & 0x80 != 0;
                if value & 0x40 != 0 {
                    self.chosen = value & 7;
                } else {
                    self.bank = value & 0xF;
                }
            }
            8 => {
                // A voice let go starts from its first page.
                let freed = self.silent & !value;
                for (i, voice) in self.voices.iter_mut().enumerate() {
                    voice.starting |= freed & 1 << i != 0;
                }
                self.silent = value;
            }
            0x1000.. => self.put(at, value),
            _ => {}
        }
    }

    /// A byte into the memory that shows: the processor's, or the disc
    /// controller's.
    pub fn put(&mut self, at: u16, value: u8) {
        let at = self.memory(at);
        self.ram[at] = value;
    }

    fn memory(&self, at: u16) -> usize {
        usize::from(self.bank) << 12 | usize::from(at & 0xFFF)
    }

    /// One sample, of every voice. Kept out of the gate array's count:
    /// built into it, a game with no Sega CD at all ran 8% slower.
    #[inline(never)]
    pub fn tick(&mut self) {
        let mut sum = [0i32; 2];
        if self.sounding {
            for (i, voice) in self.voices.iter_mut().enumerate() {
                if self.silent & 1 << i != 0 {
                    // A silent voice waits at its start.
                    voice.at = u32::from(voice.start) << 19;
                    continue;
                }
                if std::mem::take(&mut voice.starting) {
                    voice.at = u32::from(voice.start) << 19;
                    voice.ended = false;
                } else if std::mem::take(&mut voice.ended) {
                    voice.at = u32::from(voice.again) << 11;
                }
                // The end is not played: the byte before it sounds once
                // more while the voice turns back.
                match self.ram[(voice.at >> 11) as usize] {
                    END => voice.ended = true,
                    byte => voice.byte = byte,
                }
                voice.at = (voice.at + u32::from(voice.speed)) & PLACE;
                // Seven bits of size under a sign, with the sign set for up.
                let size = i32::from(voice.byte & 0x7F) * i32::from(voice.loud);
                let level = if voice.byte & 0x80 != 0 { size } else { -size };
                sum[0] += (level * i32::from(voice.sides & 0xF)) >> 5;
                sum[1] += (level * i32::from(voice.sides >> 4)) >> 5;
            }
        }
        if self.heard.len() >= MOST_HEARD * 2 {
            self.heard.drain(..2);
        }
        self.heard.extend(sum.map(|side| side.clamp(-0x8000, 0x7FFF) as i16));
    }

    /// Adds what has been made to the console's sound, which takes `ratio`
    /// of this chip's samples to one of its own. `smooth` is how far the
    /// low-pass filter moves toward each sample, 1 for no filter.
    pub fn mix(&mut self, out: &mut [f32], ratio: f64, level: f32, smooth: f32) {
        let pairs = self.heard.len() / 2;
        if !self.flowing {
            if pairs < GATHERED {
                return;
            }
            self.flowing = true;
            self.into = 0.0;
        }
        let mut at = self.into;
        for frame in out.as_chunks_mut::<2>().0 {
            let i = at as usize;
            if i + 1 >= pairs {
                break;
            }
            let part = (at - i as f64) as f32;
            for side in 0..2 {
                let (a, b) = (f32::from(self.heard[i * 2 + side]), f32::from(self.heard[i * 2 + 2 + side]));
                let now = (a + (b - a) * part) / 32768.0;
                self.low[side] += (now - self.low[side]) * smooth;
                frame[side] += self.low[side] * level;
            }
            at += ratio;
        }
        let gone = (at as usize).min(pairs);
        self.heard.drain(..gone * 2);
        self.into = at - gone as f64;
        let left = self.heard.len() / 2;
        if left < 2 {
            self.flowing = false;
            self.heard.clear();
        } else if left > 2 * GATHERED {
            // The listener fell behind, as when the app was held.
            self.heard.drain(..(left - GATHERED) * 2);
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&self.ram);
        for voice in &self.voices {
            w.u8(voice.loud);
            w.u8(voice.sides);
            w.u16(voice.speed);
            w.u16(voice.again);
            w.u8(voice.start);
            w.u32(voice.at);
            w.u8(voice.byte);
            w.bool(voice.starting);
            w.bool(voice.ended);
        }
        w.u8(self.chosen);
        w.u8(self.bank);
        w.bool(self.sounding);
        w.u8(self.silent);
        w.u32((self.heard.len() / 2) as u32);
        for &sample in &self.heard {
            w.u16(sample as u16);
        }
        w.bool(self.flowing);
        w.u64(self.into.to_bits());
        for side in self.low {
            w.u32(side.to_bits());
        }
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes_into(&mut self.ram)?;
        for voice in &mut self.voices {
            voice.loud = r.u8()?;
            voice.sides = r.u8()?;
            voice.speed = r.u16()?;
            voice.again = r.u16()?;
            voice.start = r.u8()?;
            voice.at = r.u32()? & PLACE;
            voice.byte = r.u8()?;
            voice.starting = r.bool()?;
            voice.ended = r.bool()?;
        }
        self.chosen = r.u8()? & 7;
        self.bank = r.u8()? & 0xF;
        self.sounding = r.bool()?;
        self.silent = r.u8()?;
        let pairs = (r.u32()? as usize).min(MOST_HEARD);
        self.heard.clear();
        for _ in 0..pairs * 2 {
            self.heard.push(r.u16()? as i16);
        }
        self.flowing = r.bool()?;
        self.into = f64::from_bits(r.u64()?);
        if !(0.0..2.0).contains(&self.into) {
            self.into = 0.0;
        }
        for side in &mut self.low {
            *side = f32::from_bits(r.u32()?);
            if !side.is_finite() {
                *side = 0.0;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chip with a sound of four bytes and its end at 0x2000, and the
    /// first voice set to play it a byte a sample, on the left only.
    fn chip() -> Pcm {
        let mut pcm = Pcm::new();
        pcm.write(7, 0x02);
        for (i, byte) in [0x81, 0x82, 0x03, 0x04, END].into_iter().enumerate() {
            pcm.write(0x1000 + i as u16, byte);
        }
        pcm.write(7, 0xC0);
        for (register, value) in [(0, 0x20), (1, 0x0F), (2, 0x00), (3, 0x08), (4, 0x02), (5, 0x20), (6, 0x20)] {
            pcm.write(register, value);
        }
        pcm
    }

    fn samples(pcm: &mut Pcm, n: usize) -> Vec<(i16, i16)> {
        pcm.heard.clear();
        for _ in 0..n {
            pcm.tick();
        }
        pcm.heard.chunks(2).map(|pair| (pair[0], pair[1])).collect()
    }

    #[test]
    fn a_voice_plays_its_bytes_and_goes_back_at_the_end() {
        let mut pcm = chip();
        assert_eq!(samples(&mut pcm, 2), [(0, 0); 2], "held silent");
        pcm.write(8, 0xFE);
        // 0x20 loud and all the way left: fifteen to each step of a byte.
        let heard = samples(&mut pcm, 8);
        let left: Vec<i16> = heard.iter().map(|pair| pair.0).collect();
        // The end sounds as the byte before it, then back to the third.
        assert_eq!(left, [15, 30, -45, -60, -60, -45, -60, -60]);
        assert!(heard.iter().all(|pair| pair.1 == 0));
        // Its place reads back, the low byte and the page.
        assert_eq!((pcm.read(0x10), pcm.read(0x11)), (0x05, 0x20));
        // Held again, it waits at its start.
        pcm.write(8, 0xFF);
        assert_eq!(samples(&mut pcm, 1), [(0, 0)]);
        assert_eq!((pcm.read(0x10), pcm.read(0x11)), (0x00, 0x20));
    }

    #[test]
    fn the_memory_shows_a_bank_at_a_time_and_not_while_sounding() {
        let mut pcm = chip();
        assert_eq!(pcm.read(0x1000), 0xFF, "sounding");
        pcm.write(7, 0x02);
        assert_eq!(pcm.read(0x1001), 0x82);
        pcm.write(7, 0x03);
        assert_eq!(pcm.read(0x1001), 0x00);
        // Choosing a voice leaves the bank be.
        pcm.write(7, 0x45);
        assert_eq!((pcm.bank, pcm.chosen), (3, 5));
    }

    #[test]
    fn a_state_keeps_the_voices() {
        let mut pcm = chip();
        pcm.write(8, 0xFE);
        samples(&mut pcm, 3);
        let mut w = StateWriter::new();
        pcm.save_state(&mut w);
        let mut other = Pcm::new();
        other.load_state(&mut StateReader::new(&w.into_bytes())).unwrap();
        assert_eq!(samples(&mut pcm, 6), samples(&mut other, 6));
    }
}
