//! The MDEC, the movie decoder: compressed macroblocks in (run-length
//! coded DCT coefficients, the CPU having undone the stream's own coding),
//! pixels out, 16×16 a macroblock in color or 8×8 in gray (psx-spx's
//! "MDEC").
//!
//! Data goes in through DMA channel 0 and comes out through channel 1;
//! decoding happens once a command's words are all in, at once here.

use std::collections::VecDeque;

/// Where each coefficient of the zigzag order goes in the 8×8 block.
const ZIGZAG: [usize; 64] = [
    0, 1, 5, 6, 14, 15, 27, 28, 2, 4, 7, 13, 16, 26, 29, 42, 3, 8, 12, 17, 25, 30, 41, 43, 9, 11,
    18, 24, 31, 40, 44, 53, 10, 19, 23, 32, 39, 45, 52, 54, 20, 22, 33, 38, 46, 51, 55, 60, 21, 34,
    37, 47, 50, 56, 59, 61, 35, 36, 48, 49, 57, 58, 62, 63,
];

pub struct Mdec {
    /// The command being collected, and the words it still wants.
    command: u32,
    wanted: usize,
    input: Vec<u32>,
    pub output: VecDeque<u32>,
    luma_quant: [u8; 64],
    chroma_quant: [u8; 64],
    scale: [i16; 64],
    /// Control: data-in (DMA0) and data-out (DMA1) requests enabled.
    control: u32,
    /// The inverse of ZIGZAG.
    zagzig: [usize; 64],
}

impl Default for Mdec {
    fn default() -> Self {
        Self::new()
    }
}

impl Mdec {
    pub fn new() -> Self {
        let mut zagzig = [0; 64];
        for (i, &z) in ZIGZAG.iter().enumerate() {
            zagzig[z] = i;
        }
        Self {
            command: 0,
            wanted: 0,
            input: Vec::new(),
            output: VecDeque::new(),
            luma_quant: [0; 64],
            chroma_quant: [0; 64],
            scale: [0; 64],
            control: 0,
            zagzig,
        }
    }

    /// MDEC1 read: the status.
    pub fn status(&self) -> u32 {
        let words_left = (self.wanted as u32).wrapping_sub(1) & 0xFFFF;
        let c = self.command;
        (self.output.is_empty() as u32) << 31
            | ((self.wanted > 0) as u32) << 29
            | ((self.control >> 30 & 1 != 0 && self.wanted > 0) as u32) << 28
            | ((self.control >> 29 & 1 != 0 && !self.output.is_empty()) as u32) << 27
            | (c >> 27 & 3) << 25
            | (c >> 26 & 1) << 24
            | (c >> 25 & 1) << 23
            | words_left
    }

    /// MDEC1 write: control.
    pub fn set_control(&mut self, value: u32) {
        if value & 1 << 31 != 0 {
            *self = Self {
                luma_quant: self.luma_quant,
                chroma_quant: self.chroma_quant,
                scale: self.scale,
                ..Self::new()
            };
        }
        self.control = value & 0x6000_0000;
    }

    /// MDEC0 read: the next word of pixels.
    pub fn read(&mut self) -> u32 {
        self.output.pop_front().unwrap_or(0)
    }

    /// MDEC0 write: a command, or a word of its data.
    pub fn write(&mut self, word: u32) {
        if self.wanted == 0 {
            self.command = word;
            self.input.clear();
            self.wanted = match word >> 29 {
                1 => (word & 0xFFFF) as usize,
                2 => {
                    if word & 1 != 0 {
                        32
                    } else {
                        16
                    }
                }
                3 => 32,
                _ => 0,
            };
            return;
        }
        self.input.push(word);
        self.wanted -= 1;
        if self.wanted == 0 {
            self.run();
        }
    }

    fn run(&mut self) {
        let bytes: Vec<u8> = self.input.iter().flat_map(|w| w.to_le_bytes()).collect();
        match self.command >> 29 {
            1 => self.decode(),
            2 => {
                self.luma_quant.copy_from_slice(&bytes[..64]);
                if self.command & 1 != 0 {
                    self.chroma_quant.copy_from_slice(&bytes[64..128]);
                }
            }
            3 => {
                for (i, s) in self.scale.iter_mut().enumerate() {
                    *s = i16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]]);
                }
            }
            _ => {}
        }
    }

    /// Decode every macroblock in the input.
    fn decode(&mut self) {
        let halves: Vec<u16> = self
            .input
            .iter()
            .flat_map(|&w| [w as u16, (w >> 16) as u16])
            .collect();
        let depth = self.command >> 27 & 3;
        let signed = self.command & 1 << 26 != 0;
        let bit15 = ((self.command >> 25 & 1) as u16) << 15;
        let mut at = 0;
        let mut pixels: Vec<u8> = Vec::new();
        while at < halves.len() {
            pixels.clear();
            if depth >= 2 {
                // Color: Cr, Cb, then four Y blocks, into 16×16.
                let mut blocks = [[0i16; 64]; 6];
                for (i, b) in blocks.iter_mut().enumerate() {
                    let quant = if i < 2 {
                        self.chroma_quant
                    } else {
                        self.luma_quant
                    };
                    if !self.block(&halves, &mut at, &quant, b) {
                        return;
                    }
                }
                let mut rgb = [[0u8; 3]; 256];
                for (n, (xx, yy)) in [(0, 0), (8, 0), (0, 8), (8, 8)].into_iter().enumerate() {
                    for y in 0..8 {
                        for x in 0..8 {
                            let c = ((x + xx) / 2) + ((y + yy) / 2) * 8;
                            let (cr, cb) = (blocks[0][c] as f32, blocks[1][c] as f32);
                            let luma = blocks[2 + n][x + y * 8] as f32;
                            let to = |v: f32| {
                                let v = (v.round() as i32).clamp(-128, 127);
                                (if signed { v } else { v ^ 0x80 }) as u8
                            };
                            rgb[(x + xx) + (y + yy) * 16] = [
                                to(luma + 1.402 * cr),
                                to(luma - 0.3437 * cb - 0.7143 * cr),
                                to(luma + 1.772 * cb),
                            ];
                        }
                    }
                }
                if depth == 2 {
                    pixels.extend(rgb.iter().flatten());
                } else {
                    for [r, g, b] in rgb {
                        let p =
                            (r as u16 >> 3) | (g as u16 >> 3) << 5 | (b as u16 >> 3) << 10 | bit15;
                        pixels.extend(p.to_le_bytes());
                    }
                }
            } else {
                // Gray: one Y block, 8×8, at 8 or 4 bits.
                let mut b = [0i16; 64];
                if !self.block(&halves, &mut at, &self.luma_quant.clone(), &mut b) {
                    return;
                }
                let y: Vec<u8> = b
                    .iter()
                    .map(|&v| {
                        let v = (v as i32).clamp(-128, 127);
                        (if signed { v } else { v ^ 0x80 }) as u8
                    })
                    .collect();
                if depth == 1 {
                    pixels.extend(y);
                } else {
                    pixels.extend(y.chunks(2).map(|p| (p[0] >> 4) | (p[1] >> 4) << 4));
                }
            }
            for w in pixels.chunks(4) {
                let mut word = [0; 4];
                word[..w.len()].copy_from_slice(w);
                self.output.push_back(u32::from_le_bytes(word));
            }
        }
    }

    /// One 8×8 block from its run-length codes, through the IDCT; false
    /// if the input ran out first.
    fn block(&self, halves: &[u16], at: &mut usize, quant: &[u8; 64], out: &mut [i16; 64]) -> bool {
        // Padding before a block.
        while *at < halves.len() && halves[*at] == 0xFE00 {
            *at += 1;
        }
        let Some(&first) = halves.get(*at) else {
            return false;
        };
        *at += 1;
        let mut coeffs = [0i32; 64];
        let q_scale = (first >> 10) as i32 & 0x3F;
        let ten = |n: u16| ((n << 6) as i16 >> 6) as i32;
        let mut k = 0usize;
        let mut val = ten(first) * quant[0] as i32;
        loop {
            if q_scale == 0 {
                val = ten(halves.get(*at - 1).copied().unwrap_or(0)) * 2;
            }
            val = val.clamp(-0x400, 0x3FF);
            if q_scale > 0 {
                coeffs[self.zagzig[k]] = val;
            } else {
                coeffs[k] = val;
            }
            let Some(&n) = halves.get(*at) else {
                return false;
            };
            *at += 1;
            k += (n >> 10) as usize + 1;
            if k > 63 {
                break;
            }
            val = (ten(n) * quant[k] as i32 * q_scale + 4) / 8;
        }
        self.idct(&coeffs, out);
        true
    }

    /// The inverse DCT, by the scale table the game gave, two passes.
    fn idct(&self, coeffs: &[i32; 64], out: &mut [i16; 64]) {
        let mut tmp = [0i64; 64];
        for x in 0..8 {
            for y in 0..8 {
                let sum: i64 = (0..8)
                    .map(|z| coeffs[y + z * 8] as i64 * (self.scale[x + z * 8] as i64 / 8))
                    .sum();
                tmp[x + y * 8] = (sum + 0xFFF) / 0x2000;
            }
        }
        for x in 0..8 {
            for y in 0..8 {
                let sum: i64 = (0..8)
                    .map(|z| tmp[y + z * 8] * (self.scale[x + z * 8] as i64 / 8))
                    .sum();
                out[x + y * 8] = ((sum + 0xFFF) / 0x2000).clamp(-0x8000, 0x7FFF) as i16;
            }
        }
    }
}

crate::state::fields!(Mdec {
    command,
    wanted,
    input,
    output,
    luma_quant,
    chroma_quant,
    scale,
    control
});

#[cfg(test)]
mod tests {
    use super::*;

    /// The scale table nearly every game sends: the DCT's cosines.
    fn standard_scale() -> Vec<u32> {
        let mut s = [0i16; 64];
        for (i, v) in s.iter_mut().enumerate() {
            let (row, col) = (i / 8, i % 8);
            let c = if row == 0 { (0.125f64).sqrt() } else { 0.5 };
            *v = (c
                * ((2 * col + 1) as f64 * row as f64 * std::f64::consts::PI / 16.0).cos()
                * 32768.0)
                .round()
                .clamp(-32768.0, 32767.0) as i16;
        }
        s.chunks(2)
            .map(|p| p[0] as u16 as u32 | (p[1] as u16 as u32) << 16)
            .collect()
    }

    #[test]
    fn a_flat_gray_block_comes_out_flat() {
        let mut m = Mdec::new();
        m.write(3 << 29);
        for w in standard_scale() {
            m.write(w);
        }
        m.write(2 << 29);
        for _ in 0..16 {
            m.write(0x0101_0101);
        }
        // A gray 8-bit block, signed: DC only, then the end code.
        let dc: u16 = (1 << 10) | 64; // q_scale 1, DC 64
        m.write(1 << 29 | 1 << 27 | 1 << 26 | 1);
        m.write(dc as u32 | 0xFE00 << 16);
        assert_eq!(m.output.len(), 16, "64 pixels, 4 a word");
        let first = m.output[0].to_le_bytes();
        assert!(first.iter().all(|&p| p == first[0]), "flat: {first:?}");
        assert!(m.output.iter().all(|w| *w == m.output[0]));
    }
}
