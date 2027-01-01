//! The sound chip's three square waves, with their noise and envelope: an
//! AY-3-8910 of its own. Ported from ymfm; see `fm.rs`.

use tessera_core::{StateError, StateReader, StateWriter};

const LEVELS: [u16; 32] = [
    0, 32, 78, 141, 178, 222, 262, 306, 369, 441, 509, 585, 701, 836, 965, 1112, 1334, 1595, 1853,
    2146, 2576, 3081, 3576, 4135, 5000, 6006, 7023, 8155, 9963, 11976, 14132, 16382,
];

pub struct Squares {
    pub regs: [u8; 16],
    counts: [u16; 3],
    /// A bit for each wave that's up.
    up: u8,
    envelope_count: u32,
    envelope: u32,
    noise_count: u32,
    noise: u32,
    /// It takes nine steps in two samples: the one they share, and whether
    /// its second half is still to come.
    last: i32,
    shared: bool,
}

impl Squares {
    pub fn new() -> Squares {
        Squares {
            regs: [0; 16],
            counts: [0; 3],
            up: 0,
            envelope_count: 0,
            envelope: 0,
            noise_count: 0,
            noise: 1,
            last: 0,
            shared: false,
        }
    }

    /// The reset line, which leaves where it is in the two samples.
    pub fn reset(&mut self) {
        let (last, shared) = (self.last, self.shared);
        *self = Squares {
            last,
            shared,
            ..Squares::new()
        };
    }

    pub fn write(&mut self, at: usize, value: u8) {
        self.regs[at] = value;
        if at == 13 {
            self.envelope = 0;
        }
    }

    fn step(&mut self) {
        let regs = &self.regs;
        for (i, count) in self.counts.iter_mut().enumerate() {
            *count += 1;
            if *count >= u16::from(regs[i * 2]) | u16::from(regs[i * 2 + 1] & 0xF) << 8 {
                self.up ^= 1 << i;
                *count = 0;
            }
        }
        self.noise_count += 1;
        if self.noise_count >> 1 >= u32::from(regs[6] & 0x1F) && self.noise_count != 1 {
            self.noise ^= ((self.noise ^ self.noise >> 3) & 1) << 17;
            self.noise >>= 1;
            self.noise_count = 0;
        }
        self.envelope_count += 1;
        if self.envelope_count >= u32::from(regs[11]) | u32::from(regs[12]) << 8 {
            self.envelope += 1;
            self.envelope_count = 0;
        }
        // The shape: it holds, turns around, starts upward, and goes on.
        let shape = |bit: u8| regs[13] >> bit & 1 != 0;
        let envelope = if (shape(0) || !shape(3)) && self.envelope >= 32 {
            self.envelope = 32;
            if shape(2) != shape(1) && shape(3) {
                31
            } else {
                0
            }
        } else {
            let upward = shape(2) != (shape(1) && self.envelope & 32 != 0);
            (self.envelope & 31) as usize ^ if upward { 0 } else { 31 }
        };
        // Mixed only while on: both its wave and the noise, if it has them.
        let on = (regs[7] | self.up) & (regs[7] >> 3 | (self.noise & 1) as u8 * 7);
        self.last = 0;
        for i in (0..3).filter(|i| on >> i & 1 != 0) {
            let level = regs[8 + i];
            let level = match level & 0x1F {
                0 => 0,
                16.. => envelope,
                level => usize::from(level) * 2 + 1,
            };
            self.last += i32::from(LEVELS[level]);
        }
    }

    /// A sample: four steps and a half.
    pub fn run(&mut self) -> i32 {
        let mut sum = if self.shared { self.last } else { 0 };
        for _ in 0..4 {
            self.step();
            sum += self.last * 2;
        }
        if !self.shared {
            self.step();
            sum += self.last;
        }
        self.shared = !self.shared;
        sum * 2 / 27
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&self.regs);
        self.counts.iter().for_each(|v| w.u16(*v));
        w.u8(self.up);
        w.u32(self.envelope_count);
        w.u32(self.envelope);
        w.u32(self.noise_count);
        w.u32(self.noise);
        w.u32(self.last as u32);
        w.bool(self.shared);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes_into(&mut self.regs)?;
        for count in &mut self.counts {
            *count = r.u16()? & 0xFFF;
        }
        self.up = r.u8()? & 7;
        self.envelope_count = r.u32()? & 0xFFFF;
        // It only matters whether it's past 32, and if that's even.
        self.envelope = r.u32()? & 0xFF_FFFF;
        self.noise_count = r.u32()? & 0xFF;
        self.noise = r.u32()? & 0x1_FFFF;
        self.last = (r.u32()? as i32).clamp(0, 3 * 16382);
        self.shared = r.bool()?;
        Ok(())
    }
}
