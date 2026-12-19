//! The sound chip (SPU): 512 KB of sound RAM, 24 voices playing ADPCM
//! samples from it with their own pitch, volume and ADSR envelope, noise,
//! pitch modulation, and the CD's audio mixed in (psx-spx's "Sound
//! Processing Unit").
//!
//! One stereo sample every 768 CPU cycles (44.1 kHz). Voices are
//! interpolated through Sony's Gaussian table from their last four
//! samples; volumes sweep on the envelope unit ADSR uses; the CD's audio
//! and voices 1 and 3 are captured to the first 4 KB of sound RAM. Reverb
//! runs at half the rate, in its work area at the top of sound RAM.

/// CPU cycles a sample.
pub const CYCLES_PER_SAMPLE: u32 = 768;
const RAM_SIZE: usize = 512 * 1024;

/// The interpolation table, psx-spx's (each four entries a sample uses
/// sum to 7F7Fh..7F81h, as it says).
#[rustfmt::skip]
const GAUSS: [i16; 512] = [
    -1, -1, -1, -1, -1, -1, -1, -1,
    -1, -1, -1, -1, -1, -1, -1, -1,
    0, 0, 0, 0, 0, 0, 0, 1,
    1, 1, 1, 2, 2, 2, 3, 3,
    3, 4, 4, 5, 5, 6, 7, 7,
    8, 9, 9, 10, 11, 12, 13, 14,
    15, 16, 17, 18, 19, 21, 22, 24,
    25, 27, 28, 30, 32, 33, 35, 37,
    39, 41, 44, 46, 48, 51, 53, 56,
    58, 61, 64, 67, 70, 73, 77, 80,
    84, 87, 91, 95, 99, 103, 107, 111,
    116, 120, 125, 130, 135, 140, 145, 150,
    156, 161, 167, 173, 179, 186, 192, 199,
    205, 212, 219, 227, 234, 242, 250, 257,
    266, 274, 283, 291, 300, 309, 319, 328,
    338, 348, 358, 369, 379, 390, 401, 412,
    424, 436, 448, 460, 473, 485, 498, 512,
    525, 539, 553, 567, 582, 597, 612, 627,
    643, 659, 675, 692, 708, 726, 743, 761,
    779, 797, 816, 835, 854, 874, 894, 914,
    935, 956, 977, 999, 1020, 1043, 1066, 1089,
    1112, 1136, 1160, 1184, 1209, 1234, 1260, 1286,
    1312, 1339, 1366, 1394, 1422, 1450, 1479, 1508,
    1537, 1567, 1598, 1628, 1660, 1691, 1723, 1756,
    1789, 1822, 1856, 1890, 1924, 1959, 1995, 2031,
    2067, 2104, 2141, 2179, 2217, 2256, 2295, 2334,
    2374, 2415, 2456, 2497, 2539, 2582, 2624, 2668,
    2712, 2756, 2801, 2846, 2892, 2938, 2985, 3032,
    3079, 3128, 3176, 3225, 3275, 3325, 3376, 3427,
    3479, 3531, 3584, 3637, 3691, 3745, 3799, 3855,
    3910, 3967, 4023, 4081, 4138, 4197, 4255, 4315,
    4374, 4435, 4495, 4557, 4619, 4681, 4744, 4807,
    4871, 4935, 5000, 5065, 5131, 5197, 5264, 5332,
    5399, 5468, 5536, 5606, 5676, 5746, 5817, 5888,
    5959, 6032, 6104, 6177, 6251, 6325, 6400, 6475,
    6550, 6626, 6702, 6779, 6856, 6934, 7012, 7091,
    7170, 7249, 7329, 7409, 7490, 7571, 7653, 7735,
    7817, 7900, 7983, 8066, 8150, 8234, 8319, 8404,
    8489, 8575, 8661, 8748, 8834, 8922, 9009, 9097,
    9185, 9273, 9362, 9451, 9541, 9630, 9720, 9811,
    9901, 9992, 10083, 10174, 10266, 10358, 10450, 10542,
    10635, 10727, 10820, 10913, 11007, 11100, 11194, 11288,
    11382, 11476, 11571, 11665, 11760, 11855, 11950, 12045,
    12140, 12236, 12331, 12427, 12522, 12618, 12714, 12809,
    12905, 13001, 13097, 13193, 13289, 13385, 13481, 13577,
    13673, 13769, 13865, 13961, 14056, 14152, 14248, 14343,
    14439, 14534, 14630, 14725, 14820, 14915, 15010, 15104,
    15199, 15293, 15387, 15481, 15575, 15669, 15762, 15855,
    15948, 16041, 16133, 16226, 16317, 16409, 16500, 16592,
    16682, 16773, 16863, 16953, 17042, 17131, 17220, 17308,
    17396, 17484, 17571, 17658, 17744, 17830, 17916, 18001,
    18086, 18170, 18254, 18337, 18420, 18502, 18584, 18665,
    18746, 18826, 18905, 18985, 19063, 19141, 19219, 19295,
    19372, 19447, 19522, 19597, 19671, 19744, 19816, 19888,
    19959, 20030, 20100, 20169, 20238, 20306, 20373, 20439,
    20505, 20570, 20634, 20698, 20760, 20822, 20884, 20944,
    21004, 21063, 21121, 21178, 21235, 21290, 21345, 21399,
    21452, 21505, 21556, 21607, 21657, 21706, 21754, 21801,
    21848, 21893, 21938, 21982, 22025, 22066, 22107, 22148,
    22187, 22225, 22262, 22299, 22334, 22369, 22402, 22435,
    22467, 22498, 22527, 22556, 22584, 22611, 22637, 22662,
    22686, 22709, 22731, 22752, 22772, 22791, 22809, 22826,
    22842, 22857, 22872, 22885, 22897, 22908, 22918, 22927,
    22935, 22942, 22948, 22953, 22957, 22960, 22962, 22963,
];

/// ADPCM prediction filters.
const POS: [i32; 5] = [0, 60, 115, 98, 122];
const NEG: [i32; 5] = [0, 0, -52, -55, -60];

#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Phase {
    Attack,
    Decay,
    Sustain,
    Release,
    #[default]
    Off,
}

#[derive(Debug, Clone, Copy, Default)]
struct Voice {
    /// The address of the block being played, in bytes.
    address: usize,
    repeat: usize,
    /// Position within the block's 28 samples, 12 bits of fraction.
    counter: u32,
    samples: [i16; 28],
    /// The two samples before the block, for the filter.
    old: [i32; 2],
    /// The last three samples of the block before, for interpolation.
    previous: [i16; 3],
    flags: u8,
    phase: Phase,
    level: i32,
    /// The envelope's step counter (see [`envelope_tick`]).
    env_counter: u32,
    /// The last output, for the next voice's pitch modulation.
    out: i32,
    /// Left and right volume, as they sweep.
    volume: [Sweep; 2],
}

/// A volume register's current level: fixed, or sweeping on the envelope
/// unit (bit 15).
#[derive(Debug, Clone, Copy, Default)]
struct Sweep {
    level: i32,
    counter: u32,
}

impl Sweep {
    /// The register written: a fixed volume (bits 0-14, half the level)
    /// applies at once; a sweep starts from where the level is.
    fn set(&mut self, reg: u16) {
        self.counter = 0;
        if reg & 0x8000 == 0 {
            self.level = ((reg << 1) as i16) as i32;
        }
    }

    /// One sample's step of a sweep: bit 14 exponential, 13 decreasing, 12
    /// negative, 6-0 the rate.
    fn tick(&mut self, reg: u16) {
        if reg & 0x8000 != 0 {
            let (exp, dec, neg) = (reg & 0x4000 != 0, reg & 0x2000 != 0, reg & 0x1000 != 0);
            self.level = envelope_tick(self.level, &mut self.counter, (reg & 0x7F) as u32, 0x7F, dec, exp, neg);
        }
    }
}

/// One 44.1 kHz tick of the envelope unit ADSR and volume sweeps share
/// (psx-spx's "Envelope Operation"). `rate` is shift × 4 + step: the step
/// (+7..+4 up, -8..-5 down) is scaled up by shifts under 11, and the
/// counter's increment down by those over, the level moving each time it
/// reaches 0x8000. A rate of all the ones in `mask` never moves. An
/// exponential rise slows above 0x6000; an exponential fall is in
/// proportion to the level.
fn envelope_tick(level: i32, counter: &mut u32, rate: u32, mask: u32, dec: bool, exp: bool, neg: bool) -> i32 {
    let shift = rate >> 2;
    let base = 7 - (rate & 3) as i32;
    let mut step = if dec ^ neg || dec && exp { !base } else { base };
    step <<= 11u32.saturating_sub(shift);
    let mut inc = 0x8000u32 >> shift.saturating_sub(11);
    if rate & mask != mask {
        inc = inc.max(1);
    }
    if exp && !dec && level > 0x6000 {
        match shift {
            0..10 => step >>= 2,
            10 => {
                step >>= 1;
                inc >>= 1;
            }
            _ => inc >>= 2,
        }
    } else if exp && dec {
        step = (step * level) >> 15;
    }
    *counter += inc;
    if *counter & 0x8000 == 0 {
        return level;
    }
    *counter = 0;
    let level = level + step;
    if !dec {
        level.clamp(-0x8000, 0x7FFF)
    } else if neg {
        level.clamp(-0x8000, 0)
    } else {
        level.clamp(0, 0x7FFF)
    }
}

pub struct Spu {
    pub ram: Box<[u8]>,
    /// Every register as last written, in 16-bit halves from 0x1F801C00.
    regs: Box<[u16; 512]>,
    voices: [Voice; 24],
    /// Voices that reached a block with the end flag since key on.
    endx: u32,
    transfer_address: usize,
    irq: bool,
    noise_level: u16,
    noise_timer: i32,
    /// Cycles toward the next sample.
    cycles: u32,
    /// Samples made, interleaved stereo.
    pub out: Vec<f32>,
    /// The CD's audio, interleaved stereo, waiting to be mixed in.
    pub cd: std::collections::VecDeque<(i16, i16)>,
    /// Reverb: where in its work area it is, in bytes; whether this sample
    /// is the one of two it runs on; its last output.
    reverb_at: usize,
    reverb_turn: bool,
    reverb_out: (i32, i32),
    /// Main volume left and right, as they sweep.
    main: [Sweep; 2],
    /// Where in the capture buffers the next sample goes, in bytes.
    capture_at: usize,
}

impl Default for Spu {
    fn default() -> Self {
        Self::new()
    }
}

impl Spu {
    pub fn new() -> Self {
        Self {
            ram: vec![0; RAM_SIZE].into_boxed_slice(),
            regs: Box::new([0; 512]),
            voices: [Voice::default(); 24],
            endx: 0,
            transfer_address: 0,
            irq: false,
            noise_level: 1,
            noise_timer: 0,
            cycles: 0,
            out: Vec::new(),
            cd: Default::default(),
            reverb_at: 0,
            reverb_turn: false,
            reverb_out: (0, 0),
            main: Default::default(),
            capture_at: 0,
        }
    }

    fn control(&self) -> u16 {
        self.regs[0xD5]
    }

    // --- Registers ---------------------------------------------------------

    /// The 16-bit register `i` halves from 0x1F801C00.
    pub fn read(&self, i: usize) -> u16 {
        match i {
            // A voice's current envelope level.
            _ if i < 0xC0 && i % 8 == 6 => self.voices[i / 8].level as u16,
            0xCE => self.endx as u16,
            0xCF => (self.endx >> 16) as u16,
            0xD7 => {
                let c = self.control();
                // The mode bits, the IRQ flag, the DMA request bits as the
                // transfer mode asks, and the capture buffers' half when
                // transfers are set up for it.
                let half = self.capture_at >= 0x200 && self.regs[0xD6] & 0xC != 0;
                (c & 0x3F) | (self.irq as u16) << 6 | (c & 0x20) << 2 | (half as u16) << 11
            }
            // Main and each voice's volumes where they've swept to.
            0xDC | 0xDD => self.main[i - 0xDC].level as u16,
            0x100..0x130 => self.voices[(i - 0x100) / 2].volume[i & 1].level as u16,
            _ => self.regs[i],
        }
    }

    pub fn write(&mut self, i: usize, value: u16) {
        self.regs[i] = value;
        match i {
            _ if i < 0xC0 && i % 8 < 2 => self.voices[i / 8].volume[i % 8].set(value),
            0xC0 | 0xC1 => self.main[i - 0xC0].set(value),
            0xC4 => self.key_on(value as u32),
            0xC5 => self.key_on((value as u32) << 16),
            0xC6 => self.key_off(value as u32),
            0xC7 => self.key_off((value as u32) << 16),
            0xD3 => self.transfer_address = value as usize * 8,
            0xD4 => self.push(value),
            0xD5 if value & 1 << 6 == 0 => self.irq = false,
            _ => {}
        }
    }

    /// A halfword into sound RAM at the transfer address, through the FIFO
    /// (written at once here).
    fn push(&mut self, value: u16) {
        let at = self.transfer_address;
        self.check_irq(at);
        self.ram[at] = value as u8;
        self.ram[at + 1] = (value >> 8) as u8;
        self.transfer_address = (at + 2) & (RAM_SIZE - 1);
    }

    /// DMA from RAM.
    pub fn dma_write(&mut self, word: u32) {
        self.push(word as u16);
        self.push((word >> 16) as u16);
    }

    /// DMA to RAM.
    pub fn dma_read(&mut self) -> u32 {
        let at = self.transfer_address;
        let w = u32::from_le_bytes([0, 1, 2, 3].map(|i| self.ram[(at + i) & (RAM_SIZE - 1)]));
        self.transfer_address = (at + 4) & (RAM_SIZE - 1);
        w
    }

    /// The SPU interrupt: up when sound RAM at its address is touched.
    fn check_irq(&mut self, at: usize) {
        if self.control() & 1 << 6 != 0 && at & !7 == self.regs[0xD2] as usize * 8 {
            self.irq = true;
        }
    }

    fn key_on(&mut self, bits: u32) {
        for n in 0..24 {
            if bits & 1 << n != 0 {
                let start = self.regs[n * 8 + 3] as usize * 8;
                self.voices[n] = Voice {
                    address: start,
                    repeat: start,
                    phase: Phase::Attack,
                    volume: self.voices[n].volume,
                    ..Voice::default()
                };
                self.decode(n);
                self.endx &= !(1 << n);
            }
        }
    }

    fn key_off(&mut self, bits: u32) {
        for (n, v) in self.voices.iter_mut().enumerate() {
            if bits & 1 << n != 0 && v.phase != Phase::Off {
                v.phase = Phase::Release;
                v.env_counter = 0;
            }
        }
    }

    // --- Running -----------------------------------------------------------

    /// Cycles until the SPU could raise its interrupt: at its next sample,
    /// when it's on and not up already. (Its other work, the CPU sees only
    /// by asking.)
    pub fn next_event(&self) -> u32 {
        if self.control() & 1 << 6 != 0 && !self.irq { CYCLES_PER_SAMPLE - self.cycles } else { u32::MAX }
    }

    /// Let `cycles` pass, making a sample every [`CYCLES_PER_SAMPLE`];
    /// whether the SPU's interrupt went up.
    pub fn tick(&mut self, cycles: u32) -> bool {
        let before = self.irq;
        self.cycles += cycles;
        while self.cycles >= CYCLES_PER_SAMPLE {
            self.cycles -= CYCLES_PER_SAMPLE;
            self.sample();
        }
        self.irq && !before
    }

    fn sample(&mut self) {
        self.step_noise();
        let (mut left, mut right) = (0i32, 0i32);
        let pmon = self.regs[0xC8] as u32 | (self.regs[0xC9] as u32) << 16;
        let non = self.regs[0xCA] as u32 | (self.regs[0xCB] as u32) << 16;
        let eon = self.regs[0xCC] as u32 | (self.regs[0xCD] as u32) << 16;
        let (mut wet_l, mut wet_r) = (0i32, 0i32);
        let mut previous_out = 0;
        for n in 0..24 {
            let base = n * 8;
            // psx-spx's pitch counter: modulation takes the pitch as signed
            // (a glitch above 7FFFh) and keeps the low 16 bits.
            let mut pitch = self.regs[base + 2] as u32;
            if n > 0 && pmon & 1 << n != 0 {
                pitch = ((pitch as i16 as i32 * (previous_out + 0x8000)) >> 15) as u32 & 0xFFFF;
            }
            let pitch = pitch.min(0x4000);
            let v = self.voices[n];
            if v.phase == Phase::Off {
                previous_out = 0;
                self.voices[n].out = 0;
                if n == 1 || n == 3 {
                    self.capture(2 + n / 2, 0);
                }
                continue;
            }
            let sample = if non & 1 << n != 0 {
                self.noise_level as i16 as i32
            } else {
                self.interpolate(n)
            };
            let out = (sample * v.level) >> 15;
            self.envelope(n);
            self.voices[n].out = out;
            previous_out = out;
            // Voices 1 and 3 after their envelope, to the capture buffers.
            if n == 1 || n == 3 {
                self.capture(2 + n / 2, out);
            }
            let (l, r) = ((out * v.volume[0].level) >> 15, (out * v.volume[1].level) >> 15);
            for (side, sweep) in self.voices[n].volume.iter_mut().enumerate() {
                sweep.tick(self.regs[base + side]);
            }
            left += l;
            right += r;
            if eon & 1 << n != 0 {
                wet_l += l;
                wet_r += r;
            }
            self.advance(n, pitch);
        }
        let c = self.control();
        // CD audio: captured always, then with its own volume when the CD
        // input is on, and into reverb when its reverb bit is.
        let (cd_l, cd_r) = self.cd.pop_front().unwrap_or_default();
        self.capture(0, cd_l as i32);
        self.capture(1, cd_r as i32);
        self.capture_at = (self.capture_at + 2) & 0x3FF;
        if c & 1 != 0 {
            let l = (cd_l as i32 * self.regs[0xD8] as i16 as i32) >> 15;
            let r = (cd_r as i32 * self.regs[0xD9] as i16 as i32) >> 15;
            left += l;
            right += r;
            if c & 4 != 0 {
                wet_l += l;
                wet_r += r;
            }
        }
        self.reverb_turn = !self.reverb_turn;
        if self.reverb_turn {
            self.reverb_out =
                self.reverb(wet_l.clamp(-0x8000, 0x7FFF), wet_r.clamp(-0x8000, 0x7FFF));
        }
        left += self.reverb_out.0;
        right += self.reverb_out.1;
        let (mut l, mut r) = ((left * self.main[0].level) >> 15, (right * self.main[1].level) >> 15);
        for side in 0..2 {
            self.main[side].tick(self.regs[0xC0 + side]);
        }
        // Bit 15: on; bit 14: not muted.
        if c & 0xC000 != 0xC000 {
            (l, r) = (0, 0);
        }
        self.out.push(l.clamp(-0x8000, 0x7FFF) as f32 / 32768.0);
        self.out.push(r.clamp(-0x8000, 0x7FFF) as f32 / 32768.0);
    }

    /// Capture buffer `which` (CD left and right, voices 1 and 3, 1 KB
    /// each): a sample where all four are. Writes there raise the
    /// interrupt only when transfers are set up for it (1F801DACh bits 2-3).
    fn capture(&mut self, which: usize, value: i32) {
        let at = which * 0x400 + self.capture_at;
        let b = (value.clamp(-0x8000, 0x7FFF) as i16).to_le_bytes();
        self.ram[at] = b[0];
        self.ram[at + 1] = b[1];
        if self.regs[0xD6] & 0xC != 0 {
            self.check_irq(at);
        }
    }

    /// One step of reverb, at 22.05 kHz: psx-spx's algorithm, registers
    /// 0x1F801DC0 on and the work area from mBASE to the end of sound RAM.
    /// Its buffer is written only while reverb is on (SPUCNT bit 7).
    fn reverb(&mut self, in_l: i32, in_r: i32) -> (i32, i32) {
        let regs: [u16; 32] = self.regs[0xE0..0x100].try_into().unwrap();
        let r = |i: usize| regs[i];
        let v = |i: usize| r(i) as i16 as i32;
        let base = self.regs[0xD1] as usize * 8;
        let span = (RAM_SIZE - base).max(2);
        let at = self.reverb_at.max(base);
        // A buffer address from here: `off` in 8-byte units, `back`
        // halfwords before, wrapped in the work area.
        let addr =
            |off: usize, back: usize| base + (at - base + off * 8 + span * 2 - back * 2) % span;
        let get = |s: &Self, a: usize| i16::from_le_bytes([s.ram[a], s.ram[a + 1]]) as i32;
        let on = self.control() & 0x80 != 0;
        let put = |s: &mut Self, a: usize, value: i32| {
            if on {
                let b = (value.clamp(-0x8000, 0x7FFF) as i16).to_le_bytes();
                s.ram[a] = b[0];
                s.ram[a + 1] = b[1];
            }
        };
        let mul = |a: i32, b: i32| (a * b) >> 15;
        let (d_apf1, d_apf2) = (r(0) as usize, r(1) as usize);
        let (iir, comb, wall, apf1, apf2) = (v(2), [v(3), v(4), v(5), v(6)], v(7), v(8), v(9));
        let lin = mul(in_l, v(30));
        let rin = mul(in_r, v(31));
        // Same side, then different side reflections.
        for (m, d, input) in [(10, 16, lin), (11, 17, rin), (18, 25, lin), (19, 24, rin)] {
            let (m, d) = (r(m) as usize, r(d) as usize);
            let prev = get(self, addr(m, 1));
            let value = mul(input + mul(get(self, addr(d, 0)), wall) - prev, iir) + prev;
            put(self, addr(m, 0), value);
        }
        // Early echo: four combs.
        let comb_l = [12, 14, 20, 22]
            .iter()
            .zip(comb)
            .map(|(&m, c)| mul(c, get(self, addr(r(m) as usize, 0))))
            .sum::<i32>();
        let comb_r = [13, 15, 21, 23]
            .iter()
            .zip(comb)
            .map(|(&m, c)| mul(c, get(self, addr(r(m) as usize, 0))))
            .sum::<i32>();
        // Late reverb: two all-pass filters.
        let mut outs = [comb_l, comb_r];
        for (side, out) in outs.iter_mut().enumerate() {
            for (m, d, vol) in [(26 + side, d_apf1, apf1), (28 + side, d_apf2, apf2)] {
                let m = r(m) as usize;
                let delayed = get(self, addr(m.wrapping_sub(d) & 0xFFFF, 0));
                let x = (*out - mul(vol, delayed)).clamp(-0x8000, 0x7FFF);
                put(self, addr(m, 0), x);
                *out = mul(x, vol) + delayed;
            }
        }
        self.reverb_at = base + (at - base + 2) % span;
        // The output volumes are plain signed 16-bit, not halved.
        (
            mul(outs[0], self.regs[0xC2] as i16 as i32),
            mul(outs[1], self.regs[0xC3] as i16 as i32),
        )
    }

    /// The voice's sample now: psx-spx's 4-point Gaussian interpolation of
    /// the newest four, bits 4-11 of the counter picking the curve.
    fn interpolate(&self, n: usize) -> i32 {
        let v = &self.voices[n];
        let s = ((v.counter >> 12) as usize).min(27);
        let i = ((v.counter >> 4) & 0xFF) as usize;
        let back = |k: usize| if s >= k { v.samples[s - k] } else { v.previous[3 + s - k] } as i32;
        let g = |k: usize| GAUSS[k] as i32;
        ((g(0xFF - i) * back(3)) >> 15)
            + ((g(0x1FF - i) * back(2)) >> 15)
            + ((g(0x100 + i) * back(1)) >> 15)
            + ((g(i) * back(0)) >> 15)
    }

    /// Move a voice on by its pitch, into the next block when it's played
    /// this one's 28 samples.
    fn advance(&mut self, n: usize, pitch: u32) {
        self.voices[n].counter += pitch;
        while self.voices[n].counter >= 28 << 12 {
            self.voices[n].counter -= 28 << 12;
            let v = &mut self.voices[n];
            v.previous = [v.samples[25], v.samples[26], v.samples[27]];
            let flags = v.flags;
            if flags & 1 != 0 {
                // The block ends a loop: on to the repeat address, or stop.
                self.endx |= 1 << n;
                v.address = v.repeat;
                if flags & 2 == 0 {
                    v.phase = Phase::Off;
                    v.level = 0;
                }
            } else {
                v.address = (v.address + 16) & (RAM_SIZE - 1);
            }
            self.decode(n);
        }
    }

    /// Decode the voice's block: 28 four-bit samples after a header.
    fn decode(&mut self, n: usize) {
        let at = self.voices[n].address;
        self.check_irq(at);
        let header = self.ram[at];
        let flags = self.ram[at + 1];
        let shift = (header & 0xF).min(12);
        let filter = ((header >> 4) & 7).min(4) as usize;
        let v = &mut self.voices[n];
        v.flags = flags;
        if flags & 4 != 0 {
            v.repeat = at;
        }
        for i in 0..28 {
            let byte = self.ram[at + 2 + i / 2];
            let nibble = if i % 2 == 0 { byte & 0xF } else { byte >> 4 };
            let raw = ((nibble as i16) << 12 >> shift) as i32;
            let s = (raw + ((v.old[0] * POS[filter] + v.old[1] * NEG[filter] + 32) >> 6))
                .clamp(-0x8000, 0x7FFF);
            v.old[1] = v.old[0];
            v.old[0] = s;
            v.samples[i] = s as i16;
        }
    }

    /// One step of the voice's ADSR envelope, on the envelope unit: attack
    /// and sustain take a shift and a step, decay and release a shift with
    /// the step -8; decay is exponential, the rest as their mode bits say.
    fn envelope(&mut self, n: usize) {
        let (lo, hi) = (self.regs[n * 8 + 4], self.regs[n * 8 + 5]);
        let v = &mut self.voices[n];
        // (rate, the rate that never moves, decreasing, exponential)
        let (rate, mask, dec, exp) = match v.phase {
            Phase::Attack => ((lo >> 8) & 0x7F, 0x7F, false, lo & 0x8000 != 0),
            Phase::Decay => (((lo >> 4) & 0xF) << 2, 0x7C, true, true),
            Phase::Sustain => ((hi >> 6) & 0x7F, 0x7F, hi & 0x4000 != 0, hi & 0x8000 != 0),
            Phase::Release => ((hi & 0x1F) << 2, 0x7C, true, hi & 0x20 != 0),
            Phase::Off => return,
        };
        v.level = envelope_tick(v.level, &mut v.env_counter, rate as u32, mask, dec, exp, false);
        let sustain = (((lo & 0xF) as i32) + 1) * 0x800;
        let next = match v.phase {
            Phase::Attack if v.level >= 0x7FFF => Phase::Decay,
            Phase::Decay if v.level <= sustain => Phase::Sustain,
            Phase::Release if v.level == 0 => Phase::Off,
            phase => phase,
        };
        if next != v.phase {
            v.phase = next;
            v.env_counter = 0;
        }
    }

    fn step_noise(&mut self) {
        let c = self.control();
        let (shift, step) = ((c >> 10) & 0xF, ((c >> 8) & 3) as i32 + 4);
        self.noise_timer -= step;
        let l = self.noise_level;
        let parity = ((l >> 15) ^ (l >> 12) ^ (l >> 11) ^ (l >> 10) ^ 1) & 1;
        if self.noise_timer < 0 {
            self.noise_level = l << 1 | parity;
            self.noise_timer += 0x20000 >> shift;
            if self.noise_timer < 0 {
                self.noise_timer += 0x20000 >> shift;
            }
        }
    }
}


impl crate::state::Field for Phase {
    fn put(&self, w: &mut tessera_core::StateWriter) {
        w.u8(*self as u8);
    }
    fn take(&mut self, r: &mut tessera_core::StateReader) -> Result<(), tessera_core::StateError> {
        *self = [
            Phase::Attack,
            Phase::Decay,
            Phase::Sustain,
            Phase::Release,
            Phase::Off,
        ][(r.u8()? as usize).min(4)];
        Ok(())
    }
}
crate::state::fields!(Voice {
    address,
    repeat,
    counter,
    samples,
    old,
    previous,
    flags,
    phase,
    level,
    env_counter,
    out,
    volume
});
crate::state::fields!(Sweep { level, counter });
// Not the samples made and waiting for the app.
crate::state::fields!(Spu {
    regs,
    voices,
    endx,
    transfer_address,
    irq,
    noise_level,
    noise_timer,
    cycles,
    cd,
    reverb_at,
    reverb_turn,
    reverb_out,
    main,
    capture_at,
});

#[cfg(test)]
mod tests {
    use super::*;

    /// A block of ADPCM: shift 0, no filter, these samples' top nibbles.
    fn block(spu: &mut Spu, at: usize, flags: u8, nibbles: u8) {
        spu.ram[at] = 0;
        spu.ram[at + 1] = flags;
        spu.ram[at + 2..at + 16].fill(nibbles);
    }

    #[test]
    fn a_keyed_voice_plays_its_samples_and_stops_at_the_end() {
        let mut spu = Spu::new();
        // One block that ends without repeating: 0x1 nibbles are 0x1000.
        block(&mut spu, 0x1000, 1, 0x11);
        spu.write(0xD5, 0xC000);
        spu.write(0xC0, 0x3FFF);
        spu.write(0xC1, 0x3FFF);
        spu.write(0, 0x3FFF);
        spu.write(1, 0x3FFF);
        spu.write(2, 0x1000); // 44.1 kHz
        spu.write(3, 0x1000 / 8);
        spu.write(4, 0x0000); // fastest linear attack
        spu.write(5, 0x0000);
        spu.write(0xC4, 1);
        spu.tick(CYCLES_PER_SAMPLE * 20);
        assert!(spu.out.iter().any(|&s| s > 0.0), "it makes sound");
        spu.tick(CYCLES_PER_SAMPLE * 20);
        assert_eq!(spu.read(0xCE) & 1, 1, "ENDX says it ended");
        assert_eq!(spu.voices[0].phase, Phase::Off);
    }

    #[test]
    fn gaussian_interpolation_weighs_the_last_four_samples() {
        let mut spu = Spu::new();
        let v = &mut spu.voices[0];
        // At the start of a sample's curve, the one two back weighs most
        // (59B3h), then the ones either side (12C7h, 1307h), the newest -1.
        v.samples[0] = 0x4000;
        v.counter = 2 << 12;
        assert_eq!(spu.interpolate(0), (0x59B3 * 0x4000) >> 15);
        // A steady level comes out at 7F80h/8000h of itself, the samples
        // before the block included.
        let v = &mut spu.voices[0];
        v.previous = [0x1000; 3];
        v.samples = [0x1000; 28];
        for counter in [0, 1 << 12 | 0x7F0, 27 << 12 | 0xFF0] {
            spu.voices[0].counter = counter;
            assert!((0xFEC..=0xFF0).contains(&spu.interpolate(0)), "{counter:x}");
        }
    }

    #[test]
    fn volumes_sweep_up_and_down_on_the_envelope_unit() {
        let mut spu = Spu::new();
        spu.write(0xC0, 0); // main left, fixed at 0
        spu.write(0xC0, 0x8000); // linear up, fastest: +7 << 11 a sample
        spu.tick(CYCLES_PER_SAMPLE);
        assert_eq!(spu.read(0xDC), 7 << 11);
        spu.tick(CYCLES_PER_SAMPLE * 3);
        assert_eq!(spu.read(0xDC), 0x7FFF, "up to full, and stays");
        spu.write(0xC0, 0xA000 | 11 << 2); // linear down, -8 a sample
        spu.tick(CYCLES_PER_SAMPLE * 10);
        assert_eq!(spu.read(0xDC), 0x7FFF - 80);
        spu.write(0xC0, 0xE000); // exponential down, fastest
        spu.tick(CYCLES_PER_SAMPLE * 200);
        assert_eq!(spu.read(0xDC), 0, "down to nothing");
        spu.write(0xC1, 0x2000); // main right, fixed at 4000h
        spu.write(0xC1, 0x807F); // a rate of all ones: never moves
        spu.tick(CYCLES_PER_SAMPLE * 100);
        assert_eq!(spu.read(0xDD), 0x4000);
    }

    #[test]
    fn the_cd_audio_is_captured_to_the_first_kilobytes() {
        let mut spu = Spu::new();
        spu.cd.extend([(0x1234, -2), (5, 6)]);
        spu.tick(CYCLES_PER_SAMPLE * 2);
        assert_eq!(&spu.ram[..4], &[0x34, 0x12, 5, 0]);
        assert_eq!(&spu.ram[0x400..0x404], &[0xFE, 0xFF, 6, 0]);
        // Even with the CD input off, and with the IRQ there only when
        // transfers are set up for it.
        assert!(!spu.irq);
        spu.write(0xD2, 0); // IRQ address 0
        spu.write(0xD5, 0x0040); // IRQ on
        spu.tick(CYCLES_PER_SAMPLE * 0x200);
        assert!(!spu.irq);
        spu.write(0xD6, 0x0004);
        spu.tick(CYCLES_PER_SAMPLE * 0x200);
        assert!(spu.irq);
    }

    #[test]
    fn reverb_writes_its_work_area_only_while_on() {
        let mut spu = Spu::new();
        spu.write(0xD1, 0xF000); // work area from 0x78000
        spu.write(0xE0 + 2, 0x4000); // vIIR
        spu.write(0xE0 + 30, 0x4000); // vLIN
        spu.write(0xE0 + 31, 0x4000); // vRIN
        spu.reverb(0x4000, 0x4000);
        assert!(spu.ram[0x78000..].iter().all(|&b| b == 0), "off: untouched");
        spu.write(0xD5, 0xC080);
        spu.reverb(0x4000, 0x4000);
        assert!(spu.ram[0x78000..].iter().any(|&b| b != 0), "on: written");
        assert!(
            spu.ram[..0x78000].iter().all(|&b| b == 0),
            "nothing outside it"
        );
    }
}
