//! The S-DD1, in Star Ocean and Street Fighter Alpha 2: a chip that hands
//! the console pictures unpacked from the ROM as a transfer reads them,
//! and lets a ROM bigger than the console can reach be seen a megabyte at
//! a time.
//!
//! After bsnes's (`sfc/coprocessor/sdd1`, GPL-3.0-or-later), whose
//! unpacking is Andreas Naive's, given to the public domain.

use tessera_core::{StateError, StateReader, StateWriter};

use crate::cart::Cart;

#[derive(Clone)]
pub struct Sdd1 {
    /// $4800 and $4801: the transfer channels the chip may unpack for,
    /// and those it is to unpack for next.
    allowed: u8,
    armed: u8,
    /// $4804 to $4807: the megabyte of ROM in each quarter of banks
    /// $C0 to $FF.
    mmc: [u8; 4],
    /// What the console last wrote for each channel's address and count:
    /// the chip listens to the console's own registers.
    dma_addr: [u32; 8],
    dma_size: [u16; 8],
    /// Whether a stream has been started.
    ready: bool,
    stream: Stream,
}

impl Default for Sdd1 {
    fn default() -> Self {
        Self { allowed: 0, armed: 0, mmc: [0, 1, 2, 3], dma_addr: [0; 8], dma_size: [0; 8], ready: false, stream: Stream::default() }
    }
}

impl Sdd1 {
    pub fn power(&mut self) {
        *self = Self::default();
    }

    /// $4800 to $480F, as the console reads them: `None` where there is
    /// no register, and the board gives the ROM's byte at that number.
    pub fn read_io(&self, addr: u16) -> Option<u8> {
        match addr & 0xF {
            0x0 => Some(self.allowed),
            0x1 => Some(self.armed),
            n @ 0x4..=0x7 => Some(self.mmc[n as usize - 4]),
            _ => None,
        }
    }

    pub fn write_io(&mut self, addr: u16, value: u8) {
        match addr & 0xF {
            0x0 => self.allowed = value,
            0x1 => self.armed = value,
            n @ 0x4..=0x7 => self.mmc[n as usize - 4] = value & 0x8F,
            _ => {}
        }
    }

    /// The console wrote one of its transfer registers, $43x0 to $43xF.
    pub fn dma_write(&mut self, addr: u16, value: u8) {
        let c = (addr as usize >> 4) & 7;
        let value32 = value as u32;
        match addr & 0xF {
            0x2 => self.dma_addr[c] = self.dma_addr[c] & 0xFF_FF00 | value32,
            0x3 => self.dma_addr[c] = self.dma_addr[c] & 0xFF_00FF | value32 << 8,
            0x4 => self.dma_addr[c] = self.dma_addr[c] & 0x00_FFFF | value32 << 16,
            0x5 => self.dma_size[c] = self.dma_size[c] & 0xFF00 | value as u16,
            0x6 => self.dma_size[c] = self.dma_size[c] & 0x00FF | (value as u16) << 8,
            _ => {}
        }
    }

    /// Where in the ROM an address in banks $C0 to $FF is.
    fn far(&self, addr: u32) -> usize {
        ((self.mmc[(addr as usize >> 20) & 3] as usize & 0xF) << 20) | (addr as usize & 0xF_FFFF)
    }

    /// Where in the ROM one of the cartridge's addresses is, if it is in
    /// the ROM at all.
    pub fn place(&self, bank: u8, addr: u16) -> Option<usize> {
        if bank >= 0xC0 {
            return Some(self.far((bank as u32) << 16 | addr as u32));
        }
        if bank & 0x40 != 0 || addr < 0x8000 {
            return None;
        }
        // The upper half megabyte of either side can show the first one
        // again instead.
        let mut bank = bank;
        if bank & 0x20 != 0 && self.mmc[if bank & 0x80 == 0 { 1 } else { 3 }] & 0x80 != 0 {
            bank &= !0x20;
        }
        Some((bank as usize & 0x3F) << 15 | addr as usize & 0x7FFF)
    }

    /// The console's read in banks $C0 to $FF: the ROM's byte, or the
    /// next unpacked one if this is a transfer the chip was told to
    /// unpack for.
    pub fn read_far(&mut self, addr: u32, rom: &[u8]) -> u8 {
        if self.allowed & self.armed != 0 {
            for c in 0..8 {
                let bit = 1 << c;
                // The transfer keeps its address still, so the address
                // tells which channel is reading.
                if self.allowed & self.armed & bit != 0 && addr == self.dma_addr[c] {
                    if !self.ready {
                        self.stream = Stream::new(self, addr, rom);
                        self.ready = true;
                    }
                    let mut stream = std::mem::take(&mut self.stream);
                    let value = stream.next(self, rom);
                    self.stream = stream;
                    self.dma_size[c] = self.dma_size[c].wrapping_sub(1);
                    if self.dma_size[c] == 0 {
                        self.ready = false;
                        self.armed &= !bit;
                    }
                    return value;
                }
            }
        }
        byte(rom, self.far(addr))
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u8(self.allowed);
        w.u8(self.armed);
        w.blob(&self.mmc);
        for c in 0..8 {
            w.u32(self.dma_addr[c]);
            w.u16(self.dma_size[c]);
        }
        w.bool(self.ready);
        let s = &self.stream;
        w.u32(s.offset);
        w.u8(s.bit_count);
        w.blob(&s.run);
        w.u8(s.last);
        w.blob(&s.status);
        w.blob(&s.likely);
        w.u8(s.planes);
        w.u8(s.context);
        w.u8(s.bit_number);
        w.u8(s.plane);
        for bits in s.before {
            w.u16(bits);
        }
        w.blob(&[s.r0, s.r1, s.r2]);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        fn take<const N: usize>(r: &mut StateReader) -> Result<[u8; N], StateError> {
            r.blob()?.try_into().map_err(|_| StateError::UnexpectedEof)
        }
        self.allowed = r.u8()?;
        self.armed = r.u8()?;
        self.mmc = take(r)?;
        for c in 0..8 {
            self.dma_addr[c] = r.u32()?;
            self.dma_size[c] = r.u16()?;
        }
        self.ready = r.bool()?;
        let s = &mut self.stream;
        s.offset = r.u32()?;
        s.bit_count = r.u8()?;
        s.run = take(r)?;
        s.last = r.u8()?;
        s.status = take(r)?;
        s.likely = take(r)?;
        s.planes = r.u8()?;
        s.context = r.u8()?;
        s.bit_number = r.u8()?;
        s.plane = r.u8()?;
        for bits in &mut s.before {
            *bits = r.u16()?;
        }
        [s.r0, s.r1, s.r2] = take(r)?;
        Ok(())
    }
}

fn byte(rom: &[u8], at: usize) -> u8 {
    rom[Cart::mirror(at, rom.len())]
}

/// A picture being unpacked. Its bits come out of eight run-length
/// decoders of different lengths; which one the next bit is asked of,
/// and whether the bit is turned over, goes by how the bits around it
/// in the picture came out.
#[derive(Clone, Default)]
struct Stream {
    /// Where in the packed bytes the reading is, in the console's own
    /// address, and at which bit.
    offset: u32,
    bit_count: u8,
    /// Each decoder's run: how many more of the likely bit, and bit `n`
    /// of `last` for whether the unlikely one ends it.
    run: [u8; 8],
    last: u8,
    /// For each of 32 surroundings, how sure the guess is and which bit
    /// is the likely one.
    status: [u8; 32],
    likely: [u8; 32],
    /// The header's two settings: how the picture's planes are laid out,
    /// and which earlier bits count as the surroundings.
    planes: u8,
    context: u8,
    bit_number: u8,
    plane: u8,
    /// The bits each plane has had so far.
    before: [u16; 8],
    r0: u8,
    r1: u8,
    r2: u8,
}

/// The run a code word stands for, when it ends with the unlikely bit.
#[rustfmt::skip]
const RUN: [u8; 256] = [
    0x00, 0x00, 0x01, 0x00, 0x03, 0x01, 0x02, 0x00, 0x07, 0x03, 0x05, 0x01, 0x06, 0x02, 0x04, 0x00,
    0x0f, 0x07, 0x0b, 0x03, 0x0d, 0x05, 0x09, 0x01, 0x0e, 0x06, 0x0a, 0x02, 0x0c, 0x04, 0x08, 0x00,
    0x1f, 0x0f, 0x17, 0x07, 0x1b, 0x0b, 0x13, 0x03, 0x1d, 0x0d, 0x15, 0x05, 0x19, 0x09, 0x11, 0x01,
    0x1e, 0x0e, 0x16, 0x06, 0x1a, 0x0a, 0x12, 0x02, 0x1c, 0x0c, 0x14, 0x04, 0x18, 0x08, 0x10, 0x00,
    0x3f, 0x1f, 0x2f, 0x0f, 0x37, 0x17, 0x27, 0x07, 0x3b, 0x1b, 0x2b, 0x0b, 0x33, 0x13, 0x23, 0x03,
    0x3d, 0x1d, 0x2d, 0x0d, 0x35, 0x15, 0x25, 0x05, 0x39, 0x19, 0x29, 0x09, 0x31, 0x11, 0x21, 0x01,
    0x3e, 0x1e, 0x2e, 0x0e, 0x36, 0x16, 0x26, 0x06, 0x3a, 0x1a, 0x2a, 0x0a, 0x32, 0x12, 0x22, 0x02,
    0x3c, 0x1c, 0x2c, 0x0c, 0x34, 0x14, 0x24, 0x04, 0x38, 0x18, 0x28, 0x08, 0x30, 0x10, 0x20, 0x00,
    0x7f, 0x3f, 0x5f, 0x1f, 0x6f, 0x2f, 0x4f, 0x0f, 0x77, 0x37, 0x57, 0x17, 0x67, 0x27, 0x47, 0x07,
    0x7b, 0x3b, 0x5b, 0x1b, 0x6b, 0x2b, 0x4b, 0x0b, 0x73, 0x33, 0x53, 0x13, 0x63, 0x23, 0x43, 0x03,
    0x7d, 0x3d, 0x5d, 0x1d, 0x6d, 0x2d, 0x4d, 0x0d, 0x75, 0x35, 0x55, 0x15, 0x65, 0x25, 0x45, 0x05,
    0x79, 0x39, 0x59, 0x19, 0x69, 0x29, 0x49, 0x09, 0x71, 0x31, 0x51, 0x11, 0x61, 0x21, 0x41, 0x01,
    0x7e, 0x3e, 0x5e, 0x1e, 0x6e, 0x2e, 0x4e, 0x0e, 0x76, 0x36, 0x56, 0x16, 0x66, 0x26, 0x46, 0x06,
    0x7a, 0x3a, 0x5a, 0x1a, 0x6a, 0x2a, 0x4a, 0x0a, 0x72, 0x32, 0x52, 0x12, 0x62, 0x22, 0x42, 0x02,
    0x7c, 0x3c, 0x5c, 0x1c, 0x6c, 0x2c, 0x4c, 0x0c, 0x74, 0x34, 0x54, 0x14, 0x64, 0x24, 0x44, 0x04,
    0x78, 0x38, 0x58, 0x18, 0x68, 0x28, 0x48, 0x08, 0x70, 0x30, 0x50, 0x10, 0x60, 0x20, 0x40, 0x00,
];

/// How a guess changes: the decoder to ask in this state, and the state
/// after a run that ended with the likely bit and with the unlikely one.
#[rustfmt::skip]
const EVOLUTION: [(u8, u8, u8); 33] = [
    (0, 25, 25), (0, 2, 1), (0, 3, 1), (0, 4, 2), (0, 5, 3), (1, 6, 4), (1, 7, 5), (1, 8, 6),
    (1, 9, 7), (2, 10, 8), (2, 11, 9), (2, 12, 10), (2, 13, 11), (3, 14, 12), (3, 15, 13), (3, 16, 14),
    (3, 17, 15), (4, 18, 16), (4, 19, 17), (5, 20, 18), (5, 21, 19), (6, 22, 20), (6, 23, 21), (7, 24, 22),
    (7, 24, 23), (0, 26, 1), (1, 27, 2), (2, 28, 4), (3, 29, 8), (4, 30, 12), (5, 31, 16), (6, 32, 18),
    (7, 24, 22),
];

impl Stream {
    fn new(chip: &Sdd1, addr: u32, rom: &[u8]) -> Self {
        let head = byte(rom, chip.far(addr));
        let planes = head & 0xC0;
        Self {
            offset: addr,
            bit_count: 4,
            planes,
            context: head & 0x30,
            plane: match planes {
                0x00 => 1,
                0x40 => 7,
                0x80 => 3,
                _ => 0,
            },
            r0: 1,
            ..Self::default()
        }
    }

    /// The next code word, for a decoder whose words are `length` bits
    /// past the first.
    fn code_word(&mut self, length: u8, chip: &Sdd1, rom: &[u8]) -> u8 {
        let mut word = byte(rom, chip.far(self.offset)) << self.bit_count;
        self.bit_count += 1;
        if word & 0x80 != 0 {
            word |= (byte(rom, chip.far(self.offset + 1)) as u16 >> (9 - self.bit_count)) as u8;
            self.bit_count += length;
        }
        if self.bit_count & 8 != 0 {
            self.offset += 1;
            self.bit_count &= 7;
        }
        word
    }

    /// One bit of decoder `n`'s run, and whether the run ended with it.
    fn run_bit(&mut self, n: u8, chip: &Sdd1, rom: &[u8]) -> (u8, bool) {
        let (i, flag) = (n as usize, 1 << n);
        if self.run[i] == 0 && self.last & flag == 0 {
            let word = self.code_word(n, chip, rom);
            if word & 0x80 != 0 {
                self.last |= flag;
                self.run[i] = RUN[(word >> (n ^ 7)) as usize];
            } else {
                self.run[i] = 1 << n;
            }
        }
        let bit = if self.run[i] != 0 {
            self.run[i] -= 1;
            0
        } else {
            self.last &= !flag;
            1
        };
        (bit, self.run[i] == 0 && self.last & flag == 0)
    }

    /// The next bit, for these surroundings.
    fn guessed_bit(&mut self, context: usize, chip: &Sdd1, rom: &[u8]) -> u8 {
        let (status, likely) = (self.status[context], self.likely[context]);
        let (decoder, if_likely, if_not) = EVOLUTION[status as usize];
        let (bit, ended) = self.run_bit(decoder, chip, rom);
        if ended {
            if bit != 0 {
                if status & 0xFE == 0 {
                    self.likely[context] ^= 1;
                }
                self.status[context] = if_not;
            } else {
                self.status[context] = if_likely;
            }
        }
        bit ^ likely
    }

    /// The picture's next bit.
    fn bit(&mut self, chip: &Sdd1, rom: &[u8]) -> bool {
        match self.planes {
            0x00 => self.plane ^= 1,
            0x40 => {
                self.plane ^= 1;
                if self.bit_number & 0x7F == 0 {
                    self.plane = (self.plane + 2) & 7;
                }
            }
            0x80 => {
                self.plane ^= 1;
                if self.bit_number & 0x7F == 0 {
                    self.plane ^= 2;
                }
            }
            _ => self.plane = self.bit_number & 7,
        }
        let before = self.before[self.plane as usize];
        let near = match self.context {
            0x00 => (before & 0x01C0) >> 5 | before & 1,
            0x10 => (before & 0x0180) >> 5 | before & 1,
            0x20 => (before & 0x00C0) >> 5 | before & 1,
            _ => (before & 0x0180) >> 5 | before & 3,
        };
        let context = (self.plane as usize & 1) << 4 | near as usize;
        let bit = self.guessed_bit(context, chip, rom);
        self.before[self.plane as usize] = before << 1 | bit as u16;
        self.bit_number = self.bit_number.wrapping_add(1);
        bit != 0
    }

    /// The picture's next byte.
    fn next(&mut self, chip: &Sdd1, rom: &[u8]) -> u8 {
        if self.planes == 0xC0 {
            self.r1 = 0;
            for n in 0..8 {
                if self.bit(chip, rom) {
                    self.r1 |= 1 << n;
                }
            }
            return self.r1;
        }
        // Two planes are unpacked at once, a byte of each: the second is
        // kept for the next asking.
        if self.r0 == 0 {
            self.r0 = 0xFF;
            return self.r2;
        }
        (self.r1, self.r2) = (0, 0);
        for n in (0..8).rev() {
            if self.bit(chip, rom) {
                self.r1 |= 1 << n;
            }
            if self.bit(chip, rom) {
                self.r2 |= 1 << n;
            }
        }
        self.r0 = 0;
        self.r1
    }
}
