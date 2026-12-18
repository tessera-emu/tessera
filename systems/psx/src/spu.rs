//! The sound chip (SPU): 512 KB of sound RAM, 24 voices playing ADPCM
//! samples from it with their own pitch, volume and ADSR envelope, noise,
//! pitch modulation, and the CD's audio mixed in (psx-spx's "Sound
//! Processing Unit").
//!
//! One stereo sample every 768 CPU cycles (44.1 kHz). Reverb runs at
//! half that, in its work area at the top of sound RAM. Not yet: volume
//! sweeps (a sweeping volume plays at full), the capture buffers,
//! and Gaussian interpolation (linear here).

/// CPU cycles a sample.
pub const CYCLES_PER_SAMPLE: u32 = 768;
const RAM_SIZE: usize = 512 * 1024;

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
    /// The two samples before the block, for the filter and interpolation.
    old: [i32; 2],
    /// The last two samples played, for interpolation.
    previous: i16,
    flags: u8,
    phase: Phase,
    level: i32,
    /// Samples until the envelope's next step.
    wait: u32,
    /// The last output, for the next voice's pitch modulation.
    out: i32,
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
                // The mode bits, the IRQ flag, and the DMA request bits as
                // the transfer mode asks.
                (c & 0x3F) | (self.irq as u16) << 6 | (c & 0x20) << 2
            }
            _ => self.regs[i],
        }
    }

    pub fn write(&mut self, i: usize, value: u16) {
        self.regs[i] = value;
        match i {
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
                v.wait = 0;
            }
        }
    }

    // --- Running -----------------------------------------------------------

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
            let mut pitch = self.regs[base + 2] as i32;
            if n > 0 && pmon & 1 << n != 0 {
                pitch = (pitch * (previous_out + 0x8000)) >> 15;
            }
            let pitch = pitch.clamp(0, 0x4000) as u32;
            let v = self.voices[n];
            if v.phase == Phase::Off {
                previous_out = 0;
                self.voices[n].out = 0;
                continue;
            }
            let sample = if non & 1 << n != 0 {
                self.noise_level as i16 as i32
            } else {
                self.interpolate(n)
            };
            self.envelope(n);
            let out = (sample * self.voices[n].level) >> 15;
            self.voices[n].out = out;
            previous_out = out;
            let (l, r) = (
                (out * volume(self.regs[base])) >> 15,
                (out * volume(self.regs[base + 1])) >> 15,
            );
            left += l;
            right += r;
            if eon & 1 << n != 0 {
                wet_l += l;
                wet_r += r;
            }
            self.advance(n, pitch);
        }
        let c = self.control();
        // CD audio, with its own volume, when the CD input is on.
        if let Some((l, r)) = self.cd.pop_front()
            && c & 1 != 0
        {
            left += (l as i32 * self.regs[0xD8] as i16 as i32) >> 15;
            right += (r as i32 * self.regs[0xD9] as i16 as i32) >> 15;
        }
        self.reverb_turn = !self.reverb_turn;
        if self.reverb_turn {
            self.reverb_out =
                self.reverb(wet_l.clamp(-0x8000, 0x7FFF), wet_r.clamp(-0x8000, 0x7FFF));
        }
        left += self.reverb_out.0;
        right += self.reverb_out.1;
        let (mut l, mut r) = (
            (left * volume(self.regs[0xC0])) >> 15,
            (right * volume(self.regs[0xC1])) >> 15,
        );
        // Bit 15: on; bit 14: not muted.
        if c & 0xC000 != 0xC000 {
            (l, r) = (0, 0);
        }
        self.out.push(l.clamp(-0x8000, 0x7FFF) as f32 / 32768.0);
        self.out.push(r.clamp(-0x8000, 0x7FFF) as f32 / 32768.0);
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
        (
            mul(outs[0], volume(self.regs[0xC2])),
            mul(outs[1], volume(self.regs[0xC3])),
        )
    }

    /// The voice's sample now, between the last two (linear).
    fn interpolate(&self, n: usize) -> i32 {
        let v = &self.voices[n];
        let i = (v.counter >> 12) as usize;
        let frac = (v.counter & 0xFFF) as i32;
        let cur = v.samples[i.min(27)] as i32;
        let prev = if i == 0 {
            v.previous as i32
        } else {
            v.samples[i - 1] as i32
        };
        prev + (((cur - prev) * frac) >> 12)
    }

    /// Move a voice on by its pitch, into the next block when it's played
    /// this one's 28 samples.
    fn advance(&mut self, n: usize, pitch: u32) {
        self.voices[n].counter += pitch;
        while self.voices[n].counter >= 28 << 12 {
            self.voices[n].counter -= 28 << 12;
            let v = &mut self.voices[n];
            v.previous = v.samples[27];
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

    /// One step of the voice's ADSR envelope, as psx-spx gives it.
    fn envelope(&mut self, n: usize) {
        let (lo, hi) = (self.regs[n * 8 + 4], self.regs[n * 8 + 5]);
        let v = &mut self.voices[n];
        if v.wait > 0 {
            v.wait -= 1;
            return;
        }
        // (exponential, decreasing, shift, step)
        let (exp, dec, shift, step) = match v.phase {
            Phase::Attack => (
                lo & 0x8000 != 0,
                false,
                (lo >> 10) & 0x1F,
                7 - ((lo >> 8) & 3) as i32,
            ),
            Phase::Decay => (true, true, (lo >> 4) & 0xF, -8),
            Phase::Sustain => {
                let dec = hi & 0x4000 != 0;
                let s = ((hi >> 6) & 3) as i32;
                (
                    hi & 0x8000 != 0,
                    dec,
                    (hi >> 8) & 0x1F,
                    if dec { -8 + s } else { 7 - s },
                )
            }
            Phase::Release => (hi & 0x20 != 0, true, hi & 0x1F, -8),
            Phase::Off => return,
        };
        let shift = shift as i32;
        let mut cycles = 1u32 << (shift - 11).max(0);
        let mut delta = step << (11 - shift).max(0);
        if exp && !dec && v.level > 0x6000 {
            cycles *= 4;
        }
        if exp && dec {
            delta = (delta * v.level) >> 15;
        }
        v.wait = cycles - 1;
        v.level = (v.level + delta).clamp(0, 0x7FFF);
        let sustain = (((lo & 0xF) as i32) + 1) * 0x800;
        match v.phase {
            Phase::Attack if v.level >= 0x7FFF => v.phase = Phase::Decay,
            Phase::Decay if v.level <= sustain => v.phase = Phase::Sustain,
            Phase::Release if v.level == 0 => v.phase = Phase::Off,
            _ => {}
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

/// A volume register: fixed, bits 0-14 half the signed volume. A sweeping
/// one (bit 15) plays at full for now.
fn volume(reg: u16) -> i32 {
    if reg & 0x8000 != 0 {
        0x7FFF
    } else {
        ((reg << 1) as i16) as i32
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
    wait,
    out
});
// Not the samples made and waiting for the app.
crate::state::fields!(Spu {
    ram,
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
