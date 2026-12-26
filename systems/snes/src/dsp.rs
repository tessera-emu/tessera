//! The S-DSP: eight voices of compressed samples (BRR), each with a
//! pitch, an envelope and a volume for each side, mixed with an echo that
//! lives in the sound unit's own memory, about 32,040 times a second.
//!
//! A sample at a time: every voice's step and the mix are done together
//! where the chip spreads them over the 32 cycles between samples, so a
//! register written in the middle of a sample takes effect at the next.
//!
//! The arithmetic is blargg's, from his study of the chip (snes_spc,
//! LGPL-2.1 or later), as bsnes (GPL-3.0) carries it: the decoder and
//! its filters, the envelope's steps and the counter they share, the
//! interpolation, and the echo's clamping.

use tessera_core::{StateError, StateReader, StateWriter};

// Registers, by voice (`x0`-`x9`) and global.
const VOLL: usize = 0;
const PITCHL: usize = 2;
const PITCHH: usize = 3;
const SRCN: usize = 4;
const ADSR0: usize = 5;
const ADSR1: usize = 6;
const GAIN: usize = 7;
const ENVX: usize = 8;
const OUTX: usize = 9;
const MVOLL: usize = 0x0C;
const MVOLR: usize = 0x1C;
const EVOLL: usize = 0x2C;
const EVOLR: usize = 0x3C;
const KON: usize = 0x4C;
const KOFF: usize = 0x5C;
const FLG: usize = 0x6C;
const ENDX: usize = 0x7C;
const EFB: usize = 0x0D;
const PMON: usize = 0x2D;
const NON: usize = 0x3D;
const EON: usize = 0x4D;
const DIR: usize = 0x5D;
const ESA: usize = 0x6D;
const EDL: usize = 0x7D;
const FIR: usize = 0x0F;

/// The counter every rate is taken from goes round in this many samples.
const COUNTER_RANGE: u32 = 2048 * 5 * 3;

/// How many samples each of the 32 rates waits between steps, and where
/// in the counter's round each kind of rate starts. Rate 0 never steps.
const RATES: [u32; 32] = [COUNTER_RANGE + 1, 2048, 1536, 1280, 1024, 768, 640, 512, 384, 320, 256, 192, 160, 128, 96, 80, 64, 48, 40, 32, 24, 20, 16, 12, 10, 8, 6, 5, 4, 3, 2, 1];
const OFFSETS: [u32; 32] = [1, 0, 1040, 536, 0, 1040, 536, 0, 1040, 536, 0, 1040, 536, 0, 1040, 536, 0, 1040, 536, 0, 1040, 536, 0, 1040, 536, 0, 1040, 536, 0, 1040, 0, 0];

/// The interpolation's weights: half of a bell curve, 512 steps.
#[rustfmt::skip]
const GAUSS: [i16; 512] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2,
    2, 2, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 5, 5, 5, 5,
    6, 6, 6, 6, 7, 7, 7, 8, 8, 8, 9, 9, 9, 10, 10, 10,
    11, 11, 11, 12, 12, 13, 13, 14, 14, 15, 15, 15, 16, 16, 17, 17,
    18, 19, 19, 20, 20, 21, 21, 22, 23, 23, 24, 24, 25, 26, 27, 27,
    28, 29, 29, 30, 31, 32, 32, 33, 34, 35, 36, 36, 37, 38, 39, 40,
    41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56,
    58, 59, 60, 61, 62, 64, 65, 66, 67, 69, 70, 71, 73, 74, 76, 77,
    78, 80, 81, 83, 84, 86, 87, 89, 90, 92, 94, 95, 97, 99, 100, 102,
    104, 106, 107, 109, 111, 113, 115, 117, 118, 120, 122, 124, 126, 128, 130, 132,
    134, 137, 139, 141, 143, 145, 147, 150, 152, 154, 156, 159, 161, 163, 166, 168,
    171, 173, 175, 178, 180, 183, 186, 188, 191, 193, 196, 199, 201, 204, 207, 210,
    212, 215, 218, 221, 224, 227, 230, 233, 236, 239, 242, 245, 248, 251, 254, 257,
    260, 263, 267, 270, 273, 276, 280, 283, 286, 290, 293, 297, 300, 304, 307, 311,
    314, 318, 321, 325, 328, 332, 336, 339, 343, 347, 351, 354, 358, 362, 366, 370,
    374, 378, 381, 385, 389, 393, 397, 401, 405, 410, 414, 418, 422, 426, 430, 434,
    439, 443, 447, 451, 456, 460, 464, 469, 473, 477, 482, 486, 491, 495, 499, 504,
    508, 513, 517, 522, 527, 531, 536, 540, 545, 550, 554, 559, 563, 568, 573, 577,
    582, 587, 592, 596, 601, 606, 611, 615, 620, 625, 630, 635, 640, 644, 649, 654,
    659, 664, 669, 674, 678, 683, 688, 693, 698, 703, 708, 713, 718, 723, 728, 732,
    737, 742, 747, 752, 757, 762, 767, 772, 777, 782, 787, 792, 797, 802, 806, 811,
    816, 821, 826, 831, 836, 841, 846, 851, 855, 860, 865, 870, 875, 880, 884, 889,
    894, 899, 904, 908, 913, 918, 923, 927, 932, 937, 941, 946, 951, 955, 960, 965,
    969, 974, 978, 983, 988, 992, 997, 1001, 1005, 1010, 1014, 1019, 1023, 1027, 1032, 1036,
    1040, 1045, 1049, 1053, 1057, 1061, 1066, 1070, 1074, 1078, 1082, 1086, 1090, 1094, 1098, 1102,
    1106, 1109, 1113, 1117, 1121, 1125, 1128, 1132, 1136, 1139, 1143, 1146, 1150, 1153, 1157, 1160,
    1164, 1167, 1170, 1174, 1177, 1180, 1183, 1186, 1190, 1193, 1196, 1199, 1202, 1205, 1207, 1210,
    1213, 1216, 1219, 1221, 1224, 1227, 1229, 1232, 1234, 1237, 1239, 1241, 1244, 1246, 1248, 1251,
    1253, 1255, 1257, 1259, 1261, 1263, 1265, 1267, 1269, 1270, 1272, 1274, 1275, 1277, 1279, 1280,
    1282, 1283, 1284, 1286, 1287, 1288, 1290, 1291, 1292, 1293, 1294, 1295, 1296, 1297, 1297, 1298,
    1299, 1300, 1300, 1301, 1302, 1302, 1303, 1303, 1303, 1304, 1304, 1304, 1304, 1304, 1305, 1305,
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Release,
    Attack,
    Decay,
    Sustain,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Voice {
    /// The last twelve samples decoded, and where the oldest is.
    buf: [i16; 12],
    buf_pos: u8,
    /// Where in the sample it's playing: fourteen bits of fraction.
    interp_pos: u16,
    /// The block being decoded, and the byte of it next to decode.
    brr_addr: u16,
    brr_offset: u8,
    /// Samples left of the five a key-on takes.
    kon_delay: u8,
    stage: Stage,
    env: i32,
    /// The envelope before it's cut to its range, for the bent increase.
    hidden_env: i32,
    /// What the voice last put out, for the next voice's pitch.
    out: i32,
}

#[derive(Clone)]
pub struct Dsp {
    regs: [u8; 128],
    voices: [Voice; 8],
    counter: u32,
    noise: i32,
    /// Keys are looked at every other sample.
    every_other: bool,
    new_kon: u8,
    kon: u8,
    koff: u8,
    echo_offset: u16,
    echo_length: u16,
    echo_hist: [[i16; 2]; 8],
    echo_pos: u8,
}

fn clamp16(v: i32) -> i32 {
    v.clamp(-0x8000, 0x7FFF)
}

impl Default for Dsp {
    fn default() -> Self {
        Self::new()
    }
}

impl Dsp {
    pub fn new() -> Self {
        let mut dsp = Self { regs: [0; 128], voices: [Voice::default(); 8], counter: 0, noise: 0x4000, every_other: true, new_kon: 0, kon: 0, koff: 0, echo_offset: 0, echo_length: 0, echo_hist: [[0; 2]; 8], echo_pos: 0 };
        dsp.reset();
        dsp
    }

    /// The reset line: muted, the echo not written, every key released.
    pub fn reset(&mut self) {
        self.regs[FLG] = 0xE0;
        self.noise = 0x4000;
        self.counter = 0;
        self.every_other = true;
        self.new_kon = 0;
        self.kon = 0;
        self.echo_offset = 0;
        self.echo_hist = [[0; 2]; 8];
        for voice in &mut self.voices {
            *voice = Voice { brr_offset: 1, ..Voice::default() };
        }
    }

    /// A line for the debug overlay.
    pub fn describe(&self) -> String {
        let playing = (0..8).filter(|&v| self.voices[v].env > 0).count();
        format!("dsp: flags {:02X}, volume {} and {}, {playing} voices sounding", self.regs[FLG], self.regs[MVOLL] as i8, self.regs[MVOLR] as i8)
    }

    pub fn read(&self, addr: u8) -> u8 {
        self.regs[addr as usize & 0x7F]
    }

    pub fn write(&mut self, addr: u8, value: u8) {
        if addr & 0x80 != 0 {
            return;
        }
        self.regs[addr as usize] = value;
        match addr as usize {
            KON => self.new_kon = value,
            // Any write clears every voice's flag.
            ENDX => self.regs[ENDX] = 0,
            _ => {}
        }
    }

    /// Whether a rate's step falls on this sample.
    fn steps(&self, rate: usize) -> bool {
        (self.counter + OFFSETS[rate]).is_multiple_of(RATES[rate])
    }

    /// Decode the next four samples of a voice's block.
    fn decode(&mut self, v: usize, ram: &[u8]) {
        let voice = &mut self.voices[v];
        let at = voice.brr_addr.wrapping_add(voice.brr_offset as u16);
        let mut nybbles = (ram[at as usize] as i32) << 8 | ram[at.wrapping_add(1) as usize] as i32;
        let header = ram[voice.brr_addr as usize];
        let (shift, filter) = (header >> 4, header & 0x0C);
        for _ in 0..4 {
            let mut s = (nybbles as i16 >> 12) as i32;
            nybbles <<= 4;
            // A shift past twelve leaves only the sign.
            s = if shift <= 12 { s << shift >> 1 } else { (s >> 3) << 11 };
            let pos = voice.buf_pos as usize;
            let p1 = voice.buf[(pos + 11) % 12] as i32;
            let p2 = voice.buf[(pos + 10) % 12] as i32 >> 1;
            match filter {
                0x04 => s += (p1 >> 1) + ((-p1) >> 5),
                0x08 => s += p1 - p2 + (p2 >> 4) + ((p1 * -3) >> 6),
                0x0C => s += p1 - p2 + ((p1 * -13) >> 7) + ((p2 * 3) >> 4),
                _ => {}
            }
            voice.buf[pos] = (clamp16(s) * 2) as i16;
            voice.buf_pos = (voice.buf_pos + 1) % 12;
        }
    }

    /// Step a voice's envelope.
    fn envelope(&mut self, v: usize) {
        let base = v << 4;
        let voice = self.voices[v];
        let mut env = voice.env;
        if voice.stage == Stage::Release {
            self.voices[v].env = (env - 8).max(0);
            return;
        }
        let adsr0 = self.regs[base | ADSR0];
        let mut data = self.regs[base | ADSR1] as i32;
        let rate;
        if adsr0 & 0x80 != 0 {
            if voice.stage == Stage::Attack {
                rate = (adsr0 as usize & 0x0F) * 2 + 1;
                env += if rate < 31 { 0x20 } else { 0x400 };
            } else {
                env -= 1;
                env -= env >> 8;
                rate = if voice.stage == Stage::Decay { (adsr0 as usize >> 3 & 0x0E) + 0x10 } else { data as usize & 0x1F };
            }
        } else {
            data = self.regs[base | GAIN] as i32;
            let mode = data >> 5;
            if mode < 4 {
                // Set outright.
                env = data * 0x10;
                rate = 31;
            } else {
                rate = data as usize & 0x1F;
                match mode {
                    4 => env -= 0x20,
                    5 => {
                        env -= 1;
                        env -= env >> 8;
                    }
                    // Up in a line, or bent to a quarter of the slope past
                    // three quarters of the way.
                    _ => env += if mode == 7 && voice.hidden_env as u32 >= 0x600 { 0x08 } else { 0x20 },
                }
            }
        }
        let voice = &mut self.voices[v];
        if env >> 8 == data >> 5 && voice.stage == Stage::Decay {
            voice.stage = Stage::Sustain;
        }
        voice.hidden_env = env;
        if !(0..=0x7FF).contains(&env) {
            env = if env < 0 { 0 } else { 0x7FF };
            if voice.stage == Stage::Attack {
                voice.stage = Stage::Decay;
            }
        }
        if self.steps(rate) {
            self.voices[v].env = env;
        }
    }

    /// Make one sample: left and right. `ram` is the sound unit's memory,
    /// which holds the samples and the echo.
    pub fn sample(&mut self, ram: &mut [u8]) -> (i16, i16) {
        // The keys were taken up at the end of every other sample; the
        // voices act on them in the one after.
        let look_at_keys = self.every_other;
        self.counter = if self.counter == 0 { COUNTER_RANGE - 1 } else { self.counter - 1 };
        if self.steps(self.regs[FLG] as usize & 0x1F) {
            let feedback = (self.noise << 13) ^ (self.noise << 14);
            self.noise = (feedback & 0x4000) ^ (self.noise >> 1);
        }

        let dir = (self.regs[DIR] as usize) << 8;
        let (mut main, mut echo) = ([0i32; 2], [0i32; 2]);
        let mut previous = 0;
        for v in 0..8 {
            let (base, bit) = (v << 4, 1u8 << v);
            let entry = (dir + ((self.regs[base | SRCN] as usize) << 2)) & 0xFFFF;
            let word = |at: usize| u16::from_le_bytes([ram[at & 0xFFFF], ram[(at + 1) & 0xFFFF]]);
            let mut pitch = (self.regs[base | PITCHL] as i32 | (self.regs[base | PITCHH] as i32 & 0x3F) << 8) & 0x3FFF;
            if v > 0 && self.regs[PMON] & bit != 0 {
                pitch += ((previous >> 5) * pitch) >> 10;
            }

            let voice = &mut self.voices[v];
            // The block's header, read before a key-on moves to its own.
            let mut header = ram[voice.brr_addr as usize];
            if voice.kon_delay > 0 {
                if voice.kon_delay == 5 {
                    header = 0;
                    voice.brr_addr = word(entry);
                    voice.brr_offset = 1;
                    voice.buf_pos = 0;
                    self.regs[ENDX] &= !bit;
                }
                voice.env = 0;
                voice.hidden_env = 0;
                voice.kon_delay -= 1;
                voice.interp_pos = if voice.kon_delay & 3 != 0 { 0x4000 } else { 0 };
                pitch = 0;
            }

            // The sample between the four nearest decoded ones.
            let offset = (voice.interp_pos >> 4 & 0xFF) as usize;
            let first = (voice.interp_pos >> 12) as usize + voice.buf_pos as usize;
            let sample = |n: usize| voice.buf[(first + n) % 12] as i32;
            let mut out = (GAUSS[255 - offset] as i32 * sample(0)) >> 11;
            out += (GAUSS[511 - offset] as i32 * sample(1)) >> 11;
            out += (GAUSS[256 + offset] as i32 * sample(2)) >> 11;
            out = out as i16 as i32;
            out += (GAUSS[offset] as i32 * sample(3)) >> 11;
            out = clamp16(out) & !1;
            if self.regs[NON] & bit != 0 {
                out = (self.noise * 2) as i16 as i32;
            }
            out = ((out * voice.env) >> 11) & !1;
            voice.out = out;
            previous = out;
            self.regs[base | ENVX] = (voice.env >> 4) as u8;
            self.regs[base | OUTX] = (out >> 8) as u8;

            // The end of a sample that doesn't loop, or the reset flag.
            if self.regs[FLG] & 0x80 != 0 || header & 3 == 1 {
                voice.stage = Stage::Release;
                voice.env = 0;
            }
            if look_at_keys {
                if self.koff & bit != 0 {
                    voice.stage = Stage::Release;
                }
                if self.kon & bit != 0 {
                    voice.kon_delay = 5;
                    voice.stage = Stage::Attack;
                }
            }
            if voice.kon_delay == 0 {
                self.envelope(v);
            }

            // On to the next four samples, and the next block.
            if self.voices[v].interp_pos >= 0x4000 {
                self.decode(v, ram);
                let voice = &mut self.voices[v];
                voice.brr_offset += 2;
                if voice.brr_offset >= 9 {
                    voice.brr_addr = voice.brr_addr.wrapping_add(9);
                    if header & 1 != 0 {
                        voice.brr_addr = word(entry + 2);
                        self.regs[ENDX] |= bit;
                    }
                    voice.brr_offset = 1;
                }
            }
            let voice = &mut self.voices[v];
            voice.interp_pos = ((voice.interp_pos & 0x3FFF) as i32 + pitch).min(0x7FFF) as u16;

            for side in 0..2 {
                let amp = (out * self.regs[base | (VOLL + side)] as i8 as i32) >> 7;
                main[side] = clamp16(main[side] + amp);
                if self.regs[EON] & bit != 0 {
                    echo[side] = clamp16(echo[side] + amp);
                }
            }
        }

        // The echo: what was written a while ago, through eight taps.
        let at = ((self.regs[ESA] as usize) << 8) + self.echo_offset as usize;
        self.echo_pos = (self.echo_pos + 1) & 7;
        let mut result = [0i16; 2];
        for side in 0..2 {
            let a = (at + side * 2) & 0xFFFF;
            let stored = i16::from_le_bytes([ram[a], ram[(a + 1) & 0xFFFF]]);
            self.echo_hist[self.echo_pos as usize][side] = stored >> 1;
            let tap = |n: usize| (self.echo_hist[(self.echo_pos as usize + 1 + n) & 7][side] as i32 * self.regs[FIR | n << 4] as i8 as i32) >> 6;
            // The first seven wrap round; the last is added and stops at
            // the ends.
            let early = (0..7).map(tap).sum::<i32>() as i16 as i32;
            let echo_in = clamp16(early + tap(7)) & !1;

            let mvol = self.regs[if side == 0 { MVOLL } else { MVOLR }] as i8 as i32;
            let evol = self.regs[if side == 0 { EVOLL } else { EVOLR }] as i8 as i32;
            let mixed = clamp16(((main[side] * mvol) >> 7) + ((echo_in * evol) >> 7));
            result[side] = if self.regs[FLG] & 0x40 != 0 { 0 } else { mixed as i16 };

            let back = clamp16(echo[side] + ((echo_in * self.regs[EFB] as i8 as i32) >> 7)) & !1;
            if self.regs[FLG] & 0x20 == 0 {
                [ram[a], ram[(a + 1) & 0xFFFF]] = (back as i16).to_le_bytes();
            }
        }
        self.every_other = !self.every_other;
        if self.every_other {
            // A key's bit clears once it's been acted on.
            self.new_kon &= !self.kon;
            self.kon = self.new_kon;
            self.koff = self.regs[KOFF];
        }
        if self.echo_offset == 0 {
            self.echo_length = (self.regs[EDL] as u16 & 0x0F) << 11;
        }
        self.echo_offset += 4;
        if self.echo_offset >= self.echo_length {
            self.echo_offset = 0;
        }
        (result[0], result[1])
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&self.regs);
        for v in &self.voices {
            for s in v.buf {
                w.u16(s as u16);
            }
            w.bytes(&[v.buf_pos, v.brr_offset, v.kon_delay, v.stage as u8]);
            w.u16(v.interp_pos);
            w.u16(v.brr_addr);
            for n in [v.env, v.hidden_env, v.out] {
                w.u32(n as u32);
            }
        }
        w.u32(self.counter);
        w.u32(self.noise as u32);
        w.bool(self.every_other);
        w.bytes(&[self.new_kon, self.kon, self.koff, self.echo_pos]);
        w.u16(self.echo_offset);
        w.u16(self.echo_length);
        for pair in self.echo_hist {
            w.u16(pair[0] as u16);
            w.u16(pair[1] as u16);
        }
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes_into(&mut self.regs)?;
        for v in &mut self.voices {
            for s in &mut v.buf {
                *s = r.u16()? as i16;
            }
            let mut four = [0; 4];
            r.bytes_into(&mut four)?;
            v.buf_pos = four[0] % 12;
            v.brr_offset = four[1].clamp(1, 7) | 1;
            v.kon_delay = four[2].min(5);
            v.stage = [Stage::Release, Stage::Attack, Stage::Decay, Stage::Sustain][four[3] as usize & 3];
            v.interp_pos = r.u16()? & 0x7FFF;
            v.brr_addr = r.u16()?;
            v.env = (r.u32()? as i32).clamp(0, 0x7FF);
            v.hidden_env = (r.u32()? as i32).clamp(-0x800, 0xFFF);
            v.out = clamp16(r.u32()? as i32);
        }
        self.counter = r.u32()? % COUNTER_RANGE;
        self.noise = r.u32()? as i32 & 0x7FFF;
        self.every_other = r.bool()?;
        let mut four = [0; 4];
        r.bytes_into(&mut four)?;
        [self.new_kon, self.kon, self.koff, self.echo_pos] = four;
        self.echo_pos &= 7;
        self.echo_offset = r.u16()? & 0x7FFC;
        self.echo_length = r.u16()? & 0x7800;
        for pair in &mut self.echo_hist {
            *pair = [r.u16()? as i16, r.u16()? as i16];
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A voice playing one looping block of a square wave, at full volume.
    fn playing() -> (Dsp, Vec<u8>) {
        let mut ram = vec![0u8; 0x1_0000];
        // The directory at $0200: sample 0 starts and loops at $0300.
        ram[0x200..0x204].copy_from_slice(&[0x00, 0x03, 0x00, 0x03]);
        // Shift 12, no filter, loop and end; eight high then eight low.
        ram[0x300..0x309].copy_from_slice(&[0xC3, 0x77, 0x77, 0x77, 0x77, 0x99, 0x99, 0x99, 0x99]);
        let mut dsp = Dsp::new();
        for (reg, value) in [(FLG, 0x20), (DIR, 0x02), (MVOLL, 0x7F), (MVOLR, 0x7F), (VOLL, 0x7F), (VOLL + 1, 0x40), (PITCHL, 0x00), (PITCHH, 0x10), (SRCN, 0), (ADSR0, 0), (GAIN, 0x7F), (KON, 0x01)] {
            dsp.write(reg as u8, value);
        }
        (dsp, ram)
    }

    #[test]
    fn the_weights_come_to_a_whole_at_every_step() {
        // The four weights used together add up to about 2048 wherever
        // between two samples the place is: a wrong entry stands out.
        for offset in 0..256 {
            let sum: i32 = [255 - offset, 511 - offset, 256 + offset, offset].iter().map(|&i| GAUSS[i] as i32).sum();
            assert!((2039..=2050).contains(&sum), "at {offset}: {sum}");
        }
        assert!(GAUSS.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn a_keyed_voice_sounds_and_a_released_one_fades() {
        let (mut dsp, mut ram) = playing();
        let peak = |dsp: &mut Dsp, ram: &mut [u8], n: usize| (0..n).map(|_| dsp.sample(ram)).fold((0, 0), |(l, r), (a, b)| (l.max(a.abs()), r.max(b.abs())));
        let (left, right) = peak(&mut dsp, &mut ram, 400);
        let (left, right) = (left as i32, right as i32);
        assert!(left > 0x3000, "left peaks at {left:#x}");
        assert!(right > left / 3 && right < left * 2 / 3, "right is at half the volume: {right:#x} to {left:#x}");
        assert_eq!(dsp.read(ENDX as u8) & 1, 1, "it has reached its end and looped");
        dsp.write(KOFF as u8, 0x01);
        // Release takes 256 samples from the top.
        peak(&mut dsp, &mut ram, 300);
        assert_eq!(peak(&mut dsp, &mut ram, 100), (0, 0));
        assert_eq!(dsp.read(ENVX as u8), 0);
    }

    #[test]
    fn the_echo_comes_back_after_its_delay() {
        let (mut dsp, mut ram) = playing();
        // 16 ms of delay at $4000, only the echo heard, one tap whole.
        for (reg, value) in [(ESA, 0x40), (EDL, 0x01), (EON, 0x01), (EVOLL, 0x7F), (EVOLR, 0x7F), (MVOLL, 0), (MVOLR, 0), (FIR, 0x7F), (FLG, 0x00)] {
            dsp.write(reg as u8, value);
        }
        let loud = |dsp: &mut Dsp, ram: &mut [u8], n: usize| (0..n).any(|_| dsp.sample(ram).0.abs() > 0x1000);
        // The length is taken up when the echo's place next comes round.
        dsp.sample(&mut ram);
        assert!(!loud(&mut dsp, &mut ram, 500), "nothing before the delay is up");
        assert!(loud(&mut dsp, &mut ram, 600), "and then the voice, a delay late");
    }

    #[test]
    fn a_state_goes_on_to_the_same_samples() {
        let (mut dsp, mut ram) = playing();
        for _ in 0..100 {
            dsp.sample(&mut ram);
        }
        let mut w = StateWriter::new();
        dsp.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut other = Dsp::new();
        other.load_state(&mut StateReader::new(&bytes)).unwrap();
        let mut ram2 = ram.clone();
        for _ in 0..200 {
            assert_eq!(dsp.sample(&mut ram), other.sample(&mut ram2));
        }
    }
}
