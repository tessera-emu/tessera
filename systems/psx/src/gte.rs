//! The GTE (Geometry Transformation Engine), the PlayStation's
//! coprocessor 2: fixed-point matrix and vector math for 3D, perspective
//! division and lighting.
//!
//! Exact to the bit, as games depend on it: every accumulator is checked
//! for overflow at each step (44 bits for MAC1 to MAC3, 32 for MAC0), every
//! saturation sets its flag, and division uses the hardware's
//! Newton-Raphson table rather than a true divide. The hardware's quirks
//! are kept: `MVMVA`'s broken far-color translation, matrix 3's garbage,
//! IR3's flag in `RTPS` and `RTPT` going by the unshifted value, and the
//! registers that read back sign-extended. Described in psx-spx's "GTE"
//! chapters; checked against the ps1-tests GTE programs once the machine
//! runs (docs/systems/psx/plan.md).
//!
//! Registers are kept as the 64 words the CPU reads and writes, so a save
//! state is just them.

/// Flag bits (control register 31).
pub mod flag {
    pub const ERROR: u32 = 1 << 31;
    /// MAC1 to MAC3 over 43 bits, positive (n = 0..2): bit 30 - n.
    pub const MAC_POSITIVE: u32 = 1 << 30;
    /// MAC1 to MAC3 over 43 bits, negative: bit 27 - n.
    pub const MAC_NEGATIVE: u32 = 1 << 27;
    /// IR1 to IR3 saturated: bit 24 - n.
    pub const IR: u32 = 1 << 24;
    /// The color FIFO's R, G, B saturated: bit 21 - n.
    pub const COLOR: u32 = 1 << 21;
    pub const SZ3_OTZ: u32 = 1 << 18;
    pub const DIVIDE: u32 = 1 << 17;
    pub const MAC0_POSITIVE: u32 = 1 << 16;
    pub const MAC0_NEGATIVE: u32 = 1 << 15;
    pub const SX2: u32 = 1 << 14;
    pub const SY2: u32 = 1 << 13;
    pub const IR0: u32 = 1 << 12;
    /// The flags that make up ERROR.
    pub const ERRORS: u32 = 0x7F87_E000;
}

/// Data registers by number.
mod r {
    pub const RGBC: usize = 6;
    pub const OTZ: usize = 7;
    pub const IR0: usize = 8;
    pub const SXY0: usize = 12;
    pub const SXYP: usize = 15;
    pub const SZ0: usize = 16;
    pub const RGB0: usize = 20;
    pub const MAC0: usize = 24;
    pub const IRGB: usize = 28;
    pub const ORGB: usize = 29;
    pub const LZCS: usize = 30;
    pub const LZCR: usize = 31;
}

/// Control registers by number.
mod c {
    pub const ROTATION: usize = 0;
    pub const TRANSLATION: usize = 5;
    pub const LIGHT: usize = 8;
    pub const BACKGROUND: usize = 13;
    pub const COLOR: usize = 16;
    pub const FAR: usize = 21;
    pub const OFX: usize = 24;
    pub const OFY: usize = 25;
    pub const H: usize = 26;
    pub const DQA: usize = 27;
    pub const DQB: usize = 28;
    pub const ZSF3: usize = 29;
    pub const ZSF4: usize = 30;
    pub const FLAG: usize = 31;
}

/// The division's reciprocal table: 257 entries, as psx-spx gives them.
const UNR: [u8; 257] = {
    let mut t = [0u8; 257];
    let mut i = 0;
    while i < 257 {
        let v = (0x40000 / (i as i32 + 0x100) + 1) / 2 - 0x101;
        t[i] = if v > 0 { v as u8 } else { 0 };
        i += 1;
    }
    t
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Gte {
    /// Data registers 0 to 31.
    pub data: [u32; 32],
    /// Control registers 0 to 31.
    pub control: [u32; 32],
    /// PGXP: keep where corners are projected finer than whole pixels.
    /// Not the machine's: nothing the game sees depends on it, and save
    /// states leave it out.
    pub pgxp: bool,
    /// With PGXP, SXY0 to SXY2 finer, where the GTE projected them.
    pub fine: [Option<Fine>; 3],
    /// With PGXP, the corners projected in the last frames, by their SXY
    /// word: for those a game takes into the CPU's registers (`MFC2`) and
    /// stores from there, which RAM's shadow doesn't see. Each with the
    /// frame it was projected in, and whether another corner was projected
    /// to the same whole pixel in that frame, which makes it ambiguous.
    pub recent: Vec<(Fine, u32, bool)>,
    /// The frame now, for `recent`: the machine's vblanks.
    pub frame: u32,
}

/// `recent`'s size, as bits of a slot number. Spyro the Dragon projects
/// tens of thousands of corners in 8 frames: with 2^13 slots a third of
/// its textured triangles lost a corner to another landing in its slot
/// (and so its depth, for drawing in perspective); with 2^16 (1.3 MB, kept
/// only with PGXP on) 8%, most of those corners the GTE gave no finer
/// position.
const RECENT_BITS: u32 = 16;
const RECENT: usize = 1 << RECENT_BITS;
/// How many frames before the GPU is handed a corner it may have been
/// projected. Spyro the Dragon projects some of its scenery every few
/// frames: in its demo, 2 frames find about half its triangles' corners,
/// 8 nearly all (99%), as many as with no limit. Kept short so that 2D
/// drawn where an old corner was isn't moved.
const RECENT_FRAMES: u32 = 8;

/// A projected corner finer than the PlayStation's whole pixels (PGXP):
/// screen x and y in 1/65536 of a pixel, before the GPU's drawing offset,
/// and its depth (as SZ3) in 1/4096. `word` is the SXY it goes with, so a
/// register or word that has changed since is never taken for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Fine {
    pub word: u32,
    pub x: i32,
    pub y: i32,
    pub z: i32,
}


fn recent_slot(word: u32) -> usize {
    (word ^ word >> 15).wrapping_mul(0x9E37_79B1) as usize >> (32 - RECENT_BITS) & (RECENT - 1)
}

fn sext16(v: u32) -> u32 {
    v as u16 as i16 as i32 as u32
}

/// A command's fields.
#[derive(Clone, Copy)]
struct Command {
    /// The shift: 12 with the sf bit, else 0.
    shift: u32,
    /// IR results stop at 0 rather than -0x8000.
    lm: bool,
    /// MVMVA's matrix, vector and translation.
    mx: u32,
    v: u32,
    cv: u32,
}

/// Which matrix: rotation, light, color or the garbage one.
type Matrix = [[i64; 3]; 3];

impl Gte {
    pub fn new() -> Self {
        Self::default()
    }

    // --- Moves --------------------------------------------------------

    /// A data register as `MFC2` and `SWC2` read it.
    pub fn read_data(&self, reg: u32) -> u32 {
        let reg = reg as usize & 31;
        match reg {
            r::SXYP => self.data[r::SXY0 + 2],
            r::IRGB | r::ORGB => {
                let c = |i: usize| (self.data[r::IR0 + i] as i32 >> 7).clamp(0, 0x1F) as u32;
                c(1) | c(2) << 5 | c(3) << 10
            }
            _ => self.data[reg],
        }
    }

    /// `MTC2` and `LWC2`.
    pub fn write_data(&mut self, reg: u32, value: u32) {
        let reg = reg as usize & 31;
        match reg {
            1 | 3 | 5 | 8..=11 => self.data[reg] = sext16(value),
            7 | 16..=19 => self.data[reg] = value & 0xFFFF,
            r::SXYP => {
                self.data[r::SXY0] = self.data[r::SXY0 + 1];
                self.data[r::SXY0 + 1] = self.data[r::SXY0 + 2];
                self.data[r::SXY0 + 2] = value;
                self.fine = [self.fine[1], self.fine[2], None];
            }
            r::IRGB => {
                self.data[r::IRGB] = value & 0x7FFF;
                for i in 0..3 {
                    self.data[r::IR0 + 1 + i] = (value >> (5 * i) & 0x1F) << 7;
                }
            }
            r::ORGB | r::LZCR => {}
            r::LZCS => {
                self.data[r::LZCS] = value;
                let v = value as i32;
                self.data[r::LZCR] = if v < 0 { (!value).leading_zeros() } else { value.leading_zeros() };
            }
            _ => self.data[reg] = value,
        }
    }

    /// `CFC2`.
    pub fn read_control(&self, reg: u32) -> u32 {
        self.control[reg as usize & 31]
    }

    /// `CTC2`. The single 16-bit values read back sign-extended, H
    /// included though it's used unsigned.
    pub fn write_control(&mut self, reg: u32, value: u32) {
        let reg = reg as usize & 31;
        self.control[reg] = match reg {
            4 | 12 | 20 | c::H | c::DQA | c::ZSF3 | c::ZSF4 => sext16(value),
            c::FLAG => {
                let v = value & 0x7FFF_F000;
                v | if v & flag::ERRORS != 0 { flag::ERROR } else { 0 }
            }
            _ => value,
        };
    }

    // --- Pieces ---------------------------------------------------------

    fn ir(&self, i: usize) -> i64 {
        self.data[r::IR0 + i] as i32 as i64
    }

    fn mac(&self, i: usize) -> i64 {
        self.data[r::MAC0 + i] as i32 as i64
    }

    fn set_flag(&mut self, bit: u32) {
        self.control[c::FLAG] |= bit;
    }

    /// A 3x3 matrix of 16-bit values from five control registers.
    fn matrix_at(&self, at: usize) -> Matrix {
        let half = |i: usize| -> i64 {
            let w = self.control[at + i / 2];
            (if i.is_multiple_of(2) { w as i16 } else { (w >> 16) as i16 }) as i64
        };
        [[half(0), half(1), half(2)], [half(3), half(4), half(5)], [half(6), half(7), half(8)]]
    }

    fn matrix(&self, mx: u32) -> Matrix {
        match mx {
            0 => self.matrix_at(c::ROTATION),
            1 => self.matrix_at(c::LIGHT),
            2 => self.matrix_at(c::COLOR),
            // Garbage the hardware reads: the color code, IR0 and pieces
            // of the rotation matrix.
            _ => {
                let red = (self.data[r::RGBC] & 0xFF) as i64;
                let rt = self.matrix_at(c::ROTATION);
                let ir0 = self.ir(0);
                [[-(red << 4), red << 4, ir0], [rt[0][2]; 3], [rt[1][1]; 3]]
            }
        }
    }

    fn vector3(&self, at: usize) -> [i64; 3] {
        [0, 1, 2].map(|i| self.control[at + i] as i32 as i64)
    }

    /// Vertex `n` (0 to 2), or the IR registers as one (3).
    fn vertex(&self, n: u32) -> [i64; 3] {
        if n == 3 {
            return [self.ir(1), self.ir(2), self.ir(3)];
        }
        let xy = self.data[2 * n as usize];
        let z = self.data[2 * n as usize + 1];
        [xy as i16 as i64, (xy >> 16) as i16 as i64, z as i16 as i64]
    }

    fn rgbc(&self, i: usize) -> i64 {
        (self.data[r::RGBC] >> (8 * i) & 0xFF) as i64
    }

    /// Check MACn (1 to 3) against 44 bits, then wrap to them, as the
    /// hardware's accumulator does between additions.
    fn check44(&mut self, n: usize, v: i64) -> i64 {
        if v > 0x7FF_FFFF_FFFF {
            self.set_flag(flag::MAC_POSITIVE >> (n - 1));
        } else if v < -0x800_0000_0000 {
            self.set_flag(flag::MAC_NEGATIVE >> (n - 1));
        }
        v << 20 >> 20
    }

    /// MAC0's 32-bit check.
    fn check32(&mut self, v: i64) {
        if v > 0x7FFF_FFFF {
            self.set_flag(flag::MAC0_POSITIVE);
        } else if v < -0x8000_0000 {
            self.set_flag(flag::MAC0_NEGATIVE);
        }
    }

    /// Set MACn (1 to 3) from `v`, shifted.
    fn set_mac(&mut self, n: usize, v: i64, shift: u32) {
        let v = self.check44(n, v);
        self.data[r::MAC0 + n] = (v >> shift) as u32;
    }

    fn set_mac0(&mut self, v: i64) {
        self.check32(v);
        self.data[r::MAC0] = v as u32;
    }

    /// Set IRn (1 to 3) from `v`, saturated (from 0 with lm).
    fn set_ir(&mut self, n: usize, v: i64, lm: bool) {
        let min = if lm { 0 } else { -0x8000 };
        if v < min || v > 0x7FFF {
            self.set_flag(flag::IR >> (n - 1));
        }
        self.data[r::IR0 + n] = v.clamp(min, 0x7FFF) as i32 as u32;
    }

    fn set_ir0(&mut self, v: i64) {
        if !(0..=0x1000).contains(&v) {
            self.set_flag(flag::IR0);
        }
        self.data[r::IR0] = v.clamp(0, 0x1000) as u32;
    }

    /// IR1 to IR3 from MAC1 to MAC3.
    fn mac_to_ir(&mut self, lm: bool) {
        for n in 1..=3 {
            let m = self.mac(n);
            self.set_ir(n, m, lm);
        }
    }

    /// MAC = (T << 12 + M * V) >> shift, checked at each addition; then IR.
    fn transform(&mut self, m: &Matrix, v: [i64; 3], t: [i64; 3], cmd: Command) {
        for i in 0..3 {
            let mut acc = t[i] << 12;
            for j in 0..3 {
                acc = self.check44(i + 1, acc + m[i][j] * v[j]);
            }
            self.set_mac(i + 1, acc, cmd.shift);
        }
        self.mac_to_ir(cmd.lm);
    }

    /// Push onto the screen Z FIFO, saturated to 0..0xFFFF.
    fn push_sz(&mut self, v: i64) {
        if !(0..=0xFFFF).contains(&v) {
            self.set_flag(flag::SZ3_OTZ);
        }
        for i in 0..3 {
            self.data[r::SZ0 + i] = self.data[r::SZ0 + i + 1];
        }
        self.data[r::SZ0 + 3] = v.clamp(0, 0xFFFF) as u32;
    }

    /// Push onto the screen XY FIFO, each saturated to -0x400..0x3FF.
    fn push_sxy(&mut self, x: i64, y: i64) {
        if !(-0x400..=0x3FF).contains(&x) {
            self.set_flag(flag::SX2);
        }
        if !(-0x400..=0x3FF).contains(&y) {
            self.set_flag(flag::SY2);
        }
        let (x, y) = (x.clamp(-0x400, 0x3FF), y.clamp(-0x400, 0x3FF));
        self.data[r::SXY0] = self.data[r::SXY0 + 1];
        self.data[r::SXY0 + 1] = self.data[r::SXY0 + 2];
        self.data[r::SXY0 + 2] = (x as u16 as u32) | (y as u16 as u32) << 16;
        self.fine = [self.fine[1], self.fine[2], None];
    }

    /// PGXP on or off.
    pub fn set_pgxp(&mut self, on: bool) {
        self.pgxp = on;
        self.recent = if on { vec![(Fine::default(), 0, false); RECENT] } else { Vec::new() };
    }

    /// A corner projected in the last few frames that the GPU was handed
    /// as `word`, finer, if there's one (PGXP). Where two corners far
    /// apart in depth were projected to the same whole pixel in one frame
    /// (common in the distance), its place is kept but not its depth
    /// (`z` 0): the later's depth for both bent the other's texture when
    /// drawn in perspective (Spyro's walls), while its place is off by
    /// less than a pixel, and leaving it out opened seams.
    pub fn recent(&self, word: u32) -> Option<Fine> {
        let &(f, frame, ambiguous) = self.recent.get(recent_slot(word))?;
        let found = f.word == word && f.z != 0 && self.frame.wrapping_sub(frame) <= RECENT_FRAMES;
        found.then_some(if ambiguous { Fine { z: 0, ..f } } else { f })
    }

    /// The finer position of the corner `SWC2` or `MFC2` of `reg` reads,
    /// if PGXP has one for it.
    pub fn fine(&self, reg: u32) -> Option<Fine> {
        let i = match reg {
            12..=14 => reg as usize - 12,
            15 => 2,
            _ => return None,
        };
        self.fine[i].filter(|f| f.word == self.data[r::SXY0 + i])
    }

    /// The finer corner that `LWC2` or `MTC2` just put in `reg`, if it's a
    /// screen position and one is known (PGXP). Ape Escape projects its
    /// corners, keeps them in memory, and loads them back for `NCLIP` and
    /// to store them into its polygons from here.
    pub fn set_fine(&mut self, reg: u32, fine: Option<Fine>) {
        match reg {
            12..=14 => self.fine[reg as usize - 12] = fine,
            15 => self.fine[2] = fine,
            _ => {}
        }
    }

    /// The corner just pushed onto the screen XY FIFO, finer (PGXP): `acc`
    /// is MAC1 to MAC3 before the shift, which the GTE then cuts to whole
    /// IR values, a 17-bit quotient and whole pixels. Here it's divided as
    /// it is.
    fn fine_corner(&self, acc: [i64; 3], shift: u32) -> Option<Fine> {
        let word = self.data[r::SXY0 + 2];
        let z = acc[2] as f64 / 4096.0;
        if z < 1.0 {
            return None;
        }
        let k = (self.control[c::H] & 0xFFFF) as f64 / z;
        let ir = |v: i64| v as f64 / (1u64 << shift) as f64;
        let x = self.control[c::OFX] as i32 as f64 / 65536.0 + ir(acc[0]) * k;
        let y = self.control[c::OFY] as i32 as f64 / 65536.0 + ir(acc[1]) * k;
        // Saturation or a quotient too big leave the whole pixel far from
        // it: only corners near the PlayStation's are kept. How near
        // depends on the depth: the console cuts IR1, IR2 and SZ3 to whole
        // numbers before dividing, which moves a corner by up to H / z
        // pixels and by its distance from the center over z. Far away
        // that's a fraction of a pixel; close to the camera (z under H) it's
        // two or more, and those corners, the ones PGXP steadies most,
        // were being left out (Spyro's walls up close).
        let h = (self.control[c::H] & 0xFFFF) as f64;
        let (sx, sy) = (word as i16 as f64, (word >> 16) as i16 as f64);
        let (cx, cy) = (self.control[c::OFX] as i32 as f64 / 65536.0, self.control[c::OFY] as i32 as f64 / 65536.0);
        let (tx, ty) = (1.0 + (h + (x - cx).abs()) / z, 1.0 + (h + (y - cy).abs()) / z);
        if !(sx - tx..sx + 1.0 + tx).contains(&x) || !(sy - ty..sy + 1.0 + ty).contains(&y) {
            return None;
        }
        Some(Fine { word, x: (x * 65536.0) as i32, y: (y * 65536.0) as i32, z: acc[2].clamp(0, i32::MAX as i64) as i32 })
    }

    /// Push MAC1 to MAC3 / 16 onto the color FIFO, saturated to a byte,
    /// with RGBC's code.
    fn push_color(&mut self) {
        let mut rgb = self.data[r::RGBC] & 0xFF00_0000;
        for i in 0..3 {
            let v = self.mac(i + 1) >> 4;
            if !(0..=0xFF).contains(&v) {
                self.set_flag(flag::COLOR >> i);
            }
            rgb |= (v.clamp(0, 0xFF) as u32) << (8 * i);
        }
        self.data[r::RGB0] = self.data[r::RGB0 + 1];
        self.data[r::RGB0 + 1] = self.data[r::RGB0 + 2];
        self.data[r::RGB0 + 2] = rgb;
    }

    /// H / SZ3 as the hardware divides: 0x1FFFF and a flag when it
    /// overflows.
    fn divide(&mut self) -> i64 {
        let h = self.control[c::H] & 0xFFFF;
        let sz3 = self.data[r::SZ0 + 3] & 0xFFFF;
        if h >= sz3 * 2 {
            self.set_flag(flag::DIVIDE);
            return 0x1FFFF;
        }
        let z = (sz3 as u16).leading_zeros();
        let n = (h as u64) << z;
        let d = (sz3 as u64) << z;
        let u = UNR[((d - 0x7FC0) >> 7) as usize] as u64 + 0x101;
        let d = (0x200_0080 - d * u) >> 8;
        let d = (0x80 + d * u) >> 8;
        (((n * d + 0x8000) >> 16) as i64).min(0x1FFFF)
    }

    /// Perspective: vertex `n` rotated and translated, then projected onto
    /// the screen. Depth cueing after the last one.
    fn rtp(&mut self, n: u32, cmd: Command, last: bool) {
        let m = self.matrix(0);
        let v = self.vertex(n);
        let t = self.vector3(c::TRANSLATION);
        let mut z = 0;
        let mut accs = [0; 3];
        for i in 0..3 {
            let mut acc = t[i] << 12;
            for j in 0..3 {
                acc = self.check44(i + 1, acc + m[i][j] * v[j]);
            }
            accs[i] = acc;
            self.set_mac(i + 1, acc, cmd.shift);
            if i == 2 {
                z = acc;
            }
        }
        let (m1, m2) = (self.mac(1), self.mac(2));
        self.set_ir(1, m1, cmd.lm);
        self.set_ir(2, m2, cmd.lm);
        // IR3's flag goes by the value shifted by 12 whatever sf is, and
        // without lm.
        let shifted = z >> 12;
        if !(-0x8000..=0x7FFF).contains(&shifted) {
            self.set_flag(flag::IR >> 2);
        }
        let min = if cmd.lm { 0 } else { -0x8000 };
        self.data[r::IR0 + 3] = self.mac(3).clamp(min, 0x7FFF) as i32 as u32;

        self.push_sz(z >> 12);
        let q = self.divide();
        let ofx = self.control[c::OFX] as i32 as i64;
        let ofy = self.control[c::OFY] as i32 as i64;
        let sx = q * self.ir(1) + ofx;
        let sy = q * self.ir(2) + ofy;
        self.check32(sx);
        self.check32(sy);
        self.push_sxy(sx >> 16, sy >> 16);
        if self.pgxp {
            self.fine[2] = self.fine_corner(accs, cmd.shift);
            if let Some(f) = self.fine[2]
                && !self.recent.is_empty()
            {
                let slot = &mut self.recent[recent_slot(f.word)];
                // Depths within a sixteenth of each other bend a texture
                // too little to see; further apart they do.
                let far_apart = (slot.0.z - f.z).abs() > slot.0.z.min(f.z) / 16;
                let ambiguous = slot.1 == self.frame && slot.0.word == f.word && (slot.2 || far_apart);
                *slot = (f, self.frame, ambiguous);
            }
        }
        if last {
            let dqa = self.control[c::DQA] as i32 as i64;
            let dqb = self.control[c::DQB] as i32 as i64;
            let depth = q * dqa + dqb;
            self.set_mac0(depth);
            self.set_ir0(depth >> 12);
        }
    }

    /// MAC = MAC + (FC - MAC) * IR0, the depth-cue blend toward the far
    /// color, from the given starting MAC values.
    fn interpolate(&mut self, start: [i64; 3], cmd: Command) {
        let far = self.vector3(c::FAR);
        for i in 0..3 {
            self.set_mac(i + 1, (far[i] << 12) - start[i], cmd.shift);
        }
        self.mac_to_ir(false);
        let ir0 = self.ir(0);
        for (i, s) in start.into_iter().enumerate() {
            let v = self.ir(i + 1) * ir0 + s;
            self.set_mac(i + 1, v, cmd.shift);
        }
        self.mac_to_ir(cmd.lm);
    }

    /// The light and color matrices on vertex `n`: normal to light levels
    /// to a color, before the color is applied.
    fn light(&mut self, n: u32, cmd: Command) {
        let llm = self.matrix(1);
        let v = self.vertex(n);
        self.transform(&llm, v, [0; 3], cmd);
        self.background_color(cmd);
    }

    /// IR = (BK << 12 + LCM * IR) >> shift.
    fn background_color(&mut self, cmd: Command) {
        let lcm = self.matrix(2);
        let ir = self.vertex(3);
        let bk = self.vector3(c::BACKGROUND);
        self.transform(&lcm, ir, bk, cmd);
    }

    /// RGBC's color times IR, shifted left 4: the starting MAC values for
    /// `NCDS`, `CDP` and `DCPL`.
    fn color_times_ir(&self) -> [i64; 3] {
        [0, 1, 2].map(|i| (self.rgbc(i) << 4) * self.ir(i + 1))
    }

    /// MAC = color * IR << 4 >> shift, then IR: for `NCCS` and `CC`.
    fn apply_color(&mut self, cmd: Command) {
        let start = self.color_times_ir();
        for (i, v) in start.into_iter().enumerate() {
            self.set_mac(i + 1, v, cmd.shift);
        }
        self.mac_to_ir(cmd.lm);
    }

    // --- Commands -----------------------------------------------------

    /// How many cycles a command takes (psx-spx and DuckStation; Mednafen
    /// has AVSZ4 at 5). Unknown commands take none.
    pub fn command_cycles(op: u32) -> u32 {
        match op & 0x3F {
            0x01 => 15,
            0x06 => 8,
            0x0C => 6,
            0x10..=0x12 => 8,
            0x13 => 19,
            0x14 => 13,
            0x16 => 44,
            0x1B => 17,
            0x1C => 11,
            0x1E => 14,
            0x20 => 30,
            0x28 => 5,
            0x29 => 8,
            0x2A => 17,
            0x2D => 5,
            0x2E => 6,
            0x30 => 23,
            0x3D | 0x3E => 5,
            0x3F => 39,
            _ => 0,
        }
    }

    /// Run a command: the low 25 bits of a COP2 instruction.
    pub fn command(&mut self, op: u32) {
        let cmd = Command {
            shift: if op & 1 << 19 != 0 { 12 } else { 0 },
            lm: op & 1 << 10 != 0,
            mx: op >> 17 & 3,
            v: op >> 15 & 3,
            cv: op >> 13 & 3,
        };
        self.control[c::FLAG] = 0;
        match op & 0x3F {
            0x01 => self.rtp(0, cmd, true),
            0x06 => self.nclip(),
            0x0C => self.op(cmd),
            0x10 => {
                // DPCS: RGBC toward the far color.
                let start = [0, 1, 2].map(|i| self.rgbc(i) << 16);
                self.interpolate(start, cmd);
                self.push_color();
            }
            0x11 => {
                // INTPL: IR toward the far color.
                let start = [1, 2, 3].map(|i| self.ir(i) << 12);
                self.interpolate(start, cmd);
                self.push_color();
            }
            0x12 => self.mvmva(cmd),
            0x13 => self.ncd(0, cmd),
            0x14 => {
                // CDP
                self.background_color(cmd);
                let start = self.color_times_ir();
                self.interpolate(start, cmd);
                self.push_color();
            }
            0x16 => (0..3).for_each(|n| self.ncd(n, cmd)),
            0x1B => self.ncc(0, cmd),
            0x1C => {
                // CC
                self.background_color(cmd);
                self.apply_color(cmd);
                self.push_color();
            }
            0x1E => self.nc(0, cmd),
            0x20 => (0..3).for_each(|n| self.nc(n, cmd)),
            0x28 => {
                // SQR
                for i in 1..=3 {
                    let v = self.ir(i) * self.ir(i);
                    self.set_mac(i, v, cmd.shift);
                }
                self.mac_to_ir(cmd.lm);
            }
            0x29 => {
                // DCPL
                let start = self.color_times_ir();
                self.interpolate(start, cmd);
                self.push_color();
            }
            0x2A => {
                // DPCT: the oldest color in the FIFO, three times.
                for _ in 0..3 {
                    let rgb = self.data[r::RGB0];
                    let start = [0, 1, 2].map(|i| ((rgb >> (8 * i) & 0xFF) as i64) << 16);
                    self.interpolate(start, cmd);
                    self.push_color();
                }
            }
            0x2D => self.average_z(3),
            0x2E => self.average_z(4),
            0x30 => {
                self.rtp(0, cmd, false);
                self.rtp(1, cmd, false);
                self.rtp(2, cmd, true);
            }
            0x3D => {
                // GPF: IR * IR0.
                let ir0 = self.ir(0);
                for i in 1..=3 {
                    let v = self.ir(i) * ir0;
                    self.set_mac(i, v, cmd.shift);
                }
                self.mac_to_ir(cmd.lm);
                self.push_color();
            }
            0x3E => {
                // GPL: MAC + IR * IR0.
                let ir0 = self.ir(0);
                for i in 1..=3 {
                    let v = (self.mac(i) << cmd.shift) + self.ir(i) * ir0;
                    self.set_mac(i, v, cmd.shift);
                }
                self.mac_to_ir(cmd.lm);
                self.push_color();
            }
            0x3F => (0..3).for_each(|n| self.ncc(n, cmd)),
            // Others do nothing but clear the flags.
            _ => {}
        }
        if self.control[c::FLAG] & flag::ERRORS != 0 {
            self.control[c::FLAG] |= flag::ERROR;
        }
    }

    /// NCLIP: the screen triangle's winding, as twice its signed area.
    fn nclip(&mut self) {
        let p = |i: usize| {
            let w = self.data[r::SXY0 + i];
            (w as i16 as i64, (w >> 16) as i16 as i64)
        };
        let ((x0, y0), (x1, y1), (x2, y2)) = (p(0), p(1), p(2));
        let v = x0 * y1 + x1 * y2 + x2 * y0 - x0 * y2 - x1 * y0 - x2 * y1;
        self.set_mac0(v);
    }

    /// OP: the cross product of IR and the rotation matrix's diagonal.
    fn op(&mut self, cmd: Command) {
        let m = self.matrix(0);
        let d = [m[0][0], m[1][1], m[2][2]];
        let ir = [self.ir(1), self.ir(2), self.ir(3)];
        let v = [ir[2] * d[1] - ir[1] * d[2], ir[0] * d[2] - ir[2] * d[0], ir[1] * d[0] - ir[0] * d[1]];
        for (i, x) in v.into_iter().enumerate() {
            self.set_mac(i + 1, x, cmd.shift);
        }
        self.mac_to_ir(cmd.lm);
    }

    /// MVMVA: any matrix times any vector plus any translation.
    fn mvmva(&mut self, cmd: Command) {
        let m = self.matrix(cmd.mx);
        let v = self.vertex(cmd.v);
        let t = match cmd.cv {
            0 => self.vector3(c::TRANSLATION),
            1 => self.vector3(c::BACKGROUND),
            2 => self.vector3(c::FAR),
            _ => [0; 3],
        };
        if cmd.cv != 2 {
            return self.transform(&m, v, t, cmd);
        }
        // The far color as translation is broken: its sum with the first
        // column only sets flags, and the result leaves both out.
        for i in 0..3 {
            let first = self.check44(i + 1, (t[i] << 12) + m[i][0] * v[0]);
            self.set_ir(i + 1, first >> cmd.shift, false);
            let acc = self.check44(i + 1, m[i][1] * v[1]);
            let acc = self.check44(i + 1, acc + m[i][2] * v[2]);
            self.set_mac(i + 1, acc, cmd.shift);
        }
        self.mac_to_ir(cmd.lm);
    }

    /// NCS: a normal lit, as a color.
    fn nc(&mut self, n: u32, cmd: Command) {
        self.light(n, cmd);
        self.push_color();
    }

    /// NCCS: lit, times RGBC's color.
    fn ncc(&mut self, n: u32, cmd: Command) {
        self.light(n, cmd);
        self.apply_color(cmd);
        self.push_color();
    }

    /// NCDS: lit, times the color, depth cued.
    fn ncd(&mut self, n: u32, cmd: Command) {
        self.light(n, cmd);
        let start = self.color_times_ir();
        self.interpolate(start, cmd);
        self.push_color();
    }

    /// AVSZ3 and AVSZ4: the average Z for an ordering table.
    fn average_z(&mut self, count: usize) {
        let (scale, from) = if count == 3 { (c::ZSF3, 1) } else { (c::ZSF4, 0) };
        let sum: i64 = (from..4).map(|i| (self.data[r::SZ0 + i] & 0xFFFF) as i64).sum();
        let v = (self.control[scale] as i32 as i64) * sum;
        self.set_mac0(v);
        let otz = v >> 12;
        if !(0..=0xFFFF).contains(&otz) {
            self.set_flag(flag::SZ3_OTZ);
        }
        self.data[r::OTZ] = otz.clamp(0, 0xFFFF) as u32;
    }
}

crate::state::fields!(Gte { data, control });

#[cfg(test)]
mod tests {
    use super::*;

    const RTPS: u32 = 0x0018_0001; // sf, rtps
    const NCLIP: u32 = 0x0140_0006;

    fn identity(g: &mut Gte) {
        g.write_control(0, 0x1000);
        g.write_control(1, 0);
        g.write_control(2, 0x1000);
        g.write_control(3, 0);
        g.write_control(4, 0x1000);
    }

    #[test]
    fn the_division_table_is_the_hardwares() {
        assert_eq!(&UNR[..16], &[0xFF, 0xFD, 0xFB, 0xF9, 0xF7, 0xF5, 0xF3, 0xF1, 0xEF, 0xEE, 0xEC, 0xEA, 0xE8, 0xE6, 0xE4, 0xE3]);
        assert_eq!(UNR[256], 0);
    }

    #[test]
    fn a_point_projects_onto_the_screen() {
        let mut g = Gte::new();
        identity(&mut g);
        g.write_control(c::H as u32, 0x800);
        g.write_control(c::OFX as u32, 160 << 16);
        g.write_control(c::OFY as u32, 120 << 16);
        g.write_data(0, 0x0200_0100); // x 0x100, y 0x200
        g.write_data(1, 0x1000); // z
        g.command(RTPS);
        // Half the distance: H / Z = 0.5.
        assert_eq!(g.read_data(19), 0x1000, "SZ3");
        assert_eq!(g.read_data(14), ((120 + 0x100) << 16) | (160 + 0x80), "SXY2");
        assert_eq!(g.read_control(31), 0);
    }

    #[test]
    fn pgxp_keeps_where_a_corner_projects_finer() {
        let mut g = Gte::new();
        g.set_pgxp(true);
        identity(&mut g);
        g.write_control(c::H as u32, 0x800);
        g.write_control(c::OFX as u32, 160 << 16);
        g.write_control(c::OFY as u32, 120 << 16);
        g.write_data(0, 0x0201_0101); // x 0x101, y 0x201: half pixels
        g.write_data(1, 0x1000);
        g.command(RTPS);
        let word = g.read_data(14);
        let f = g.fine(14).expect("a finer corner");
        assert_eq!(f.word, word);
        assert_eq!((f.x, f.y), ((160 * 2 + 0x101) << 15, (120 * 2 + 0x201) << 15));
        assert_eq!(g.fine(15), Some(f), "SXYP reads SXY2");
        assert_eq!(g.recent(word), Some(f));
        // A corner the game writes itself has none.
        g.write_data(14, word + 1);
        assert_eq!(g.fine(14), None);
        // Nor without PGXP.
        let mut g = Gte::new();
        identity(&mut g);
        g.write_data(1, 0x1000);
        g.command(RTPS);
        assert_eq!(g.fine(14), None);
    }

    #[test]
    fn too_close_saturates_and_flags() {
        let mut g = Gte::new();
        identity(&mut g);
        g.write_control(c::H as u32, 0x1000);
        g.write_data(0, 0x0000_7000);
        g.write_data(1, 0x0010);
        g.command(RTPS);
        let f = g.read_control(31);
        assert!(f & flag::DIVIDE != 0, "{f:08x}");
        assert!(f & flag::SX2 != 0);
        assert!(f & flag::ERROR != 0);
        assert_eq!(g.read_data(14) as u16, 0x3FF);
    }

    #[test]
    fn nclip_says_which_way_a_triangle_winds() {
        let mut g = Gte::new();
        for (x, y) in [(0u32, 0u32), (10, 0), (0, 10)] {
            g.write_data(r::SXYP as u32, x | y << 16);
        }
        g.command(NCLIP);
        assert_eq!(g.read_data(24) as i32, 100);
    }

    #[test]
    fn registers_read_back_as_the_hardwares_do() {
        let mut g = Gte::new();
        g.write_data(9, 0xFFFF_8000);
        assert_eq!(g.read_data(9), 0xFFFF_8000, "IR1 sign-extended");
        g.write_data(r::IRGB as u32, 0x7FFF);
        assert_eq!(g.read_data(10), 0x1F << 7, "IRGB sets IR2");
        assert_eq!(g.read_data(r::ORGB as u32), 0x7FFF);
        g.write_data(r::LZCS as u32, 0xFFF0_0000);
        assert_eq!(g.read_data(r::LZCR as u32), 12);
        g.write_data(r::LZCS as u32, 1);
        assert_eq!(g.read_data(r::LZCR as u32), 31);
        g.write_control(c::H as u32, 0x8000);
        assert_eq!(g.read_control(c::H as u32), 0xFFFF_8000, "H reads sign-extended");
        g.write_control(31, 0xFFFF_FFFF);
        assert_eq!(g.read_control(31), 0xFFFF_F000);
    }

    #[test]
    fn colors_saturate_into_the_fifo() {
        let mut g = Gte::new();
        g.write_data(r::RGBC as u32, 0x2A00_0000);
        for i in 9..12 {
            g.write_data(i, 0x7FFF);
        }
        g.write_data(8, 0x1000);
        // GPF with sf: IR * IR0 >> 12, then / 16 into the FIFO.
        g.command(0x0019_003D);
        assert_eq!(g.read_data(22), 0x2AFF_FFFF);
        assert!(g.read_control(31) & (flag::COLOR | flag::COLOR >> 1 | flag::COLOR >> 2) == 0x0038_0000);
    }

    #[test]
    fn average_z_for_ordering_tables() {
        let mut g = Gte::new();
        for (i, z) in [0u32, 0x100, 0x200, 0x300].into_iter().enumerate() {
            g.write_data(16 + i as u32, z);
        }
        g.write_control(c::ZSF3 as u32, 0x555); // about 1/3 in 4.12
        g.command(0x2D);
        assert_eq!(g.read_data(7), (0x555 * 0x600) >> 12);
    }
}
