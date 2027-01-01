//! The sound chip's seven channels of samples, each dot of them a step up
//! or down in four bits (ADPCM). Ported from ymfm; see `fm.rs`.

use tessera_core::{StateError, StateReader, StateWriter};

/// The sizes of a step, and where the three lower bits take it next.
const STEPS: [i32; 49] = [
    16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130,
    143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796,
    876, 963, 1060, 1166, 1282, 1411, 1552,
];
const NEXT: [i8; 8] = [-1, -1, -1, -1, 2, 5, 7, 9];

/// The same of the seventh channel: its step is multiplied, in 64ths.
const SCALE: [i32; 8] = [57, 57, 57, 57, 77, 102, 128, 153];
const SMALLEST: i32 = 127;
const LARGEST: i32 = 24576;

/// A step of four bits: seven eighths, or up to fifteen, of `size`.
fn step(bits: u8, size: i32) -> i32 {
    let by = (2 * i32::from(bits & 7) + 1) * size / 8;
    if bits & 8 != 0 { -by } else { by }
}

#[derive(Default, Clone, Copy)]
struct Drum {
    playing: bool,
    /// The byte's second half is next.
    half: bool,
    byte: u8,
    at: u32,
    value: i32,
    size: u8,
}

/// Six channels at one pitch, mostly for drums and voices.
pub struct Drums {
    regs: [u8; 0x30],
    channels: [Drum; 6],
}

impl Drums {
    pub fn new() -> Drums {
        let mut regs = [0; 0x30];
        // On both sides and loud: some games never say.
        regs[8..14].fill(0xDF);
        Drums {
            regs,
            channels: Default::default(),
        }
    }

    pub fn write(&mut self, at: usize, value: u8) {
        self.regs[at] = value;
        if at != 0 {
            return;
        }
        for i in (0..6).filter(|i| value >> i & 1 != 0) {
            if value & 0x80 != 0 {
                self.channels[i].playing = false;
            } else {
                self.channels[i] = Drum {
                    playing: true,
                    at: self.word(0x10 + i) << 8,
                    ..Drum::default()
                };
            }
        }
    }

    fn word(&self, at: usize) -> u32 {
        u32::from(self.regs[at]) | u32::from(self.regs[at + 8]) << 8
    }

    /// The next of every channel; gives a bit for each that got to its end.
    pub fn run(&mut self, samples: &[u8]) -> u8 {
        let mut ended = 0;
        for i in 0..6 {
            if !self.channels[i].playing {
                self.channels[i].value = 0;
                continue;
            }
            let end = (self.word(0x20 + i) + 1) << 8;
            let channel = &mut self.channels[i];
            if !channel.half {
                // Only 20 bits are compared.
                if (channel.at ^ end) & 0xF_FFFF == 0 {
                    (channel.playing, channel.value) = (false, 0);
                    ended |= 1 << i;
                    continue;
                }
                channel.byte = samples.get(channel.at as usize).copied().unwrap_or(0);
                channel.at += 1;
            }
            let bits = if channel.half {
                channel.byte & 0xF
            } else {
                channel.byte >> 4
            };
            channel.half = !channel.half;
            // Twelve bits, which wrap around.
            channel.value = (channel.value + step(bits, STEPS[usize::from(channel.size)])) & 0xFFF;
            channel.size = channel
                .size
                .saturating_add_signed(NEXT[usize::from(bits & 7)])
                .min(48);
        }
        ended
    }

    pub fn add_to(&self, out: &mut [i32; 2]) {
        for (i, channel) in self.channels.iter().enumerate() {
            let control = self.regs[8 + i];
            let quiet = u32::from(control & 0x1F ^ 0x1F) + u32::from(self.regs[1] & 0x3F ^ 0x3F);
            if quiet >= 63 {
                continue;
            }
            let value = i32::from((channel.value << 4) as i16);
            let value = (value * (15 - (quiet & 7)) as i32 >> (5 + (quiet >> 3))) & !3;
            for (side, out) in out.iter_mut().enumerate() {
                if control & 0x80 >> side != 0 {
                    *out += value;
                }
            }
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&self.regs);
        for channel in &self.channels {
            w.bool(channel.playing);
            w.bool(channel.half);
            w.u8(channel.byte);
            w.u32(channel.at);
            w.u32(channel.value as u32);
            w.u8(channel.size);
        }
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes_into(&mut self.regs)?;
        for channel in &mut self.channels {
            channel.playing = r.bool()?;
            channel.half = r.bool()?;
            channel.byte = r.u8()?;
            channel.at = r.u32()? & 0x1FF_FFFF;
            channel.value = (r.u32()? & 0xFFF) as i32;
            channel.size = r.u8()?.min(48);
        }
        Ok(())
    }
}

/// One channel at any pitch, often for music.
pub struct Melody {
    regs: [u8; 0x10],
    playing: bool,
    /// It got to the end, since it was last told to play.
    pub ended: bool,
    /// Up to eight samples to come, the next in the highest bits.
    queue: u32,
    queued: u8,
    /// How far it is from the last value to this one, in 65,536ths.
    part: u16,
    at: u32,
    value: i32,
    size: i32,
    out: [i32; 2],
}

impl Melody {
    pub fn new() -> Melody {
        let mut regs = [0; 0x10];
        regs[0xC..0xE].fill(0xFF);
        Melody {
            regs,
            playing: false,
            ended: false,
            queue: 0,
            queued: 0,
            part: 0,
            at: 0,
            value: 0,
            size: SMALLEST,
            out: [0; 2],
        }
    }

    fn word(&self, at: usize) -> u32 {
        u32::from(self.regs[at]) | u32::from(self.regs[at + 1]) << 8
    }

    pub fn write(&mut self, at: usize, value: u8) {
        self.regs[at] = value;
        if at != 0 {
            return;
        }
        if value & 1 != 0 {
            self.ended |= self.playing;
            self.playing = false;
            return;
        }
        self.playing = value & 0x80 != 0;
        if self.playing {
            // Where it starts is read when the first byte is.
            self.at = u32::MAX;
            (self.queue, self.queued, self.part) = (0, 0, 0);
            (self.value, self.size, self.out[1]) = (0, SMALLEST, 0);
            self.ended = false;
        }
    }

    fn take(&mut self, count: u8) -> u8 {
        let taken = self.queue >> (32 - 4 * u32::from(count));
        self.queue <<= 4 * count;
        self.queued = self.queued.saturating_sub(count);
        taken as u8
    }

    pub fn run(&mut self, samples: &[u8]) {
        if !self.playing {
            self.out[0] = self.out[1];
            self.part = 0;
            return;
        }
        let (part, over) = self.part.overflowing_add(self.word(9) as u16);
        self.part = part;
        if !over {
            return;
        }
        let repeats = self.regs[0] & 0x10 != 0;
        if self.queued != 0 {
            let bits = self.take(1);
            self.value = (self.value + step(bits, self.size)).clamp(-32768, 32767);
            self.size = (self.size * SCALE[usize::from(bits & 7)] / 64).clamp(SMALLEST, LARGEST);
            self.out = [self.out[1], self.value];
            if self.queued == 0 {
                (self.value, self.size) = (0, SMALLEST);
                self.ended = true;
                self.playing = repeats;
            }
        }
        if self.playing && self.queued < 3 {
            if self.at == u32::MAX {
                self.at = self.word(2) << 8;
            }
            let byte = samples.get(self.at as usize).copied().unwrap_or(0);
            self.queue |= u32::from(byte) << (24 - 4 * u32::from(self.queued));
            self.queued += 2;
            if self.goes_on() {
                return;
            }
            // The last three are never heard.
            self.take(3);
            if repeats {
                self.at = self.word(2) << 8;
            }
        }
    }

    /// On to the next byte, unless that was the last one.
    fn goes_on(&mut self) -> bool {
        if self.at & 0xFF == 0xFF {
            if self.at >> 8 == self.word(4) {
                return false;
            }
            if self.at >> 8 == self.word(0xC) {
                self.at = 0;
                return true;
            }
        }
        self.at = (self.at + 1) & 0xFF_FFFF;
        true
    }

    pub fn add_to(&self, out: &mut [i32; 2]) {
        let part = i64::from(self.part);
        // Between the two values, in a straight line.
        let value = i64::from(self.out[0]) * (0x1_0000 - part) + i64::from(self.out[1]) * part;
        let value = (value >> 16) as i32 * i32::from(self.regs[0xB]) >> 9;
        for (side, out) in out.iter_mut().enumerate() {
            if self.regs[1] & 0x80 >> side != 0 {
                *out += value;
            }
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&self.regs);
        w.bool(self.playing);
        w.bool(self.ended);
        w.u32(self.queue);
        w.u8(self.queued);
        w.u16(self.part);
        w.u32(self.at);
        w.u32(self.value as u32);
        w.u32(self.size as u32);
        self.out.iter().for_each(|v| w.u32(*v as u32));
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes_into(&mut self.regs)?;
        self.playing = r.bool()?;
        self.ended = r.bool()?;
        self.queue = r.u32()?;
        self.queued = r.u8()?.min(4);
        self.part = r.u16()?;
        self.at = r.u32()?;
        self.value = (r.u32()? as i32).clamp(-32768, 32767);
        self.size = (r.u32()? as i32).clamp(SMALLEST, LARGEST);
        for out in &mut self.out {
            *out = (r.u32()? as i32).clamp(-32768, 32767);
        }
        Ok(())
    }
}
