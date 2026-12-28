//! The SPC7110, in three of Hudson's games: the first megabyte of the
//! ROM is the program, and the rest is data the chip reaches for the
//! console. It unpacks graphics from there a tile at a time, reads from
//! there through a pointer that steps as the game sets it, multiplies and
//! divides, and chooses which megabytes of the data the console sees as
//! ROM. Tengai Makyou Zero has Epson's clock beside it.
//!
//! After bsnes's (`sfc/coprocessor/spc7110`, GPL-3.0-or-later), whose
//! unpacking is neviksti's as talarubi made it faster.

use tessera_core::{StateError, StateReader, StateWriter};

use crate::cart::Cart;
use crate::rtc::EpsonRtc;

const PROGRAM: usize = 0x10_0000;
/// A file this long has the program, five megabytes of data and a
/// megabyte more for banks `$40` to `$4F`: a translation's.
const EXPANDED: usize = 0x70_0000;

/// The console's clocks each of the chip's jobs takes before its answer
/// is there.
const UNPACK_WAIT: u32 = 20;
const MULTIPLY_WAIT: u32 = 30;
const DIVIDE_WAIT: u32 = 40;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Job {
    None,
    Unpack,
    Multiply,
    Divide,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Spc7110 {
    /// How much of the ROM after the program is data.
    data_len: usize,
    /// The unpacker: `$4801` to `$480C`.
    table: u32,
    index: u8,
    skip: u16,
    stride: u8,
    counter: u16,
    settings: u8,
    status: u8,
    unpack_pending: bool,
    mode: u8,
    from: u32,
    tile_at: u8,
    tile: [u8; 32],
    unpacker: Unpacker,
    /// The data port: `$4810` to `$481A`.
    port: u8,
    offset: u32,
    adjust: u16,
    step: u16,
    port_mode: u8,
    /// The arithmetic: `$4820` to `$482F`.
    dividend: u32,
    multiplier: u16,
    divisor: u16,
    result: u32,
    remainder: u16,
    signed: bool,
    busy: u8,
    multiply_pending: bool,
    divide_pending: bool,
    /// The wiring: `$4830` to `$4834`.
    banks: [u8; 4],
    wiring: u8,
    /// What the chip is doing, and for how much longer.
    job: Job,
    wait: u32,
    pub rtc: Option<EpsonRtc>,
}

impl Spc7110 {
    pub fn new(rom_len: usize, rtc: Option<EpsonRtc>) -> Self {
        let data_len = if rom_len == EXPANDED { 0x50_0000 } else { rom_len.saturating_sub(PROGRAM) };
        Self {
            data_len,
            table: 0,
            index: 0,
            skip: 0,
            stride: 0,
            counter: 0,
            settings: 0,
            status: 0,
            unpack_pending: false,
            mode: 0,
            from: 0,
            tile_at: 0,
            tile: [0; 32],
            unpacker: Unpacker::default(),
            port: 0,
            offset: 0,
            adjust: 0,
            step: 0,
            port_mode: 0,
            dividend: 0,
            multiplier: 0,
            divisor: 0,
            result: 0,
            remainder: 0,
            signed: false,
            busy: 0,
            multiply_pending: false,
            divide_pending: false,
            banks: [0, 0, 1, 2],
            wiring: 0,
            job: Job::None,
            wait: 0,
            rtc,
        }
    }

    pub fn power(&mut self) {
        let mut rtc = self.rtc.take();
        if let Some(rtc) = &mut rtc {
            rtc.power();
        }
        let data_len = self.data_len;
        *self = Self::new(0, rtc);
        self.data_len = data_len;
    }

    /// Whether anything is under way, which the console's time must be
    /// given to before the chip is looked at.
    pub fn working(&self) -> bool {
        self.job != Job::None || self.unpack_pending || self.multiply_pending || self.divide_pending
    }

    pub fn run(&mut self, clocks: u64, rom: &[u8]) {
        if let Some(rtc) = &mut self.rtc {
            rtc.run(clocks);
        }
        let mut left = clocks.min(u32::MAX as u64) as u32;
        loop {
            if self.job == Job::None {
                (self.job, self.wait) = if std::mem::take(&mut self.unpack_pending) {
                    // The fourth way of packing isn't one.
                    if self.mode == 3 {
                        continue;
                    }
                    (Job::Unpack, UNPACK_WAIT)
                } else if std::mem::take(&mut self.multiply_pending) {
                    (Job::Multiply, MULTIPLY_WAIT)
                } else if std::mem::take(&mut self.divide_pending) {
                    (Job::Divide, DIVIDE_WAIT)
                } else {
                    return;
                };
            }
            // The work is done as the chip goes on past its wait, not as
            // it reaches it: asked at that very tick, it still has the
            // answer before.
            if left <= self.wait {
                self.wait -= left;
                return;
            }
            left -= self.wait;
            self.wait = 0;
            match std::mem::replace(&mut self.job, Job::None) {
                Job::Unpack => self.begin(rom),
                Job::Multiply => self.multiply(),
                Job::Divide => self.divide(),
                Job::None => {}
            }
        }
    }

    /// A byte of the data ROM, which the wiring register says the size of.
    fn data(&self, rom: &[u8], addr: u32) -> u8 {
        let size = self.wiring & 3;
        if size != 3 && addr & 0x40_0000 != 0 || self.data_len == 0 {
            return 0;
        }
        let at = addr as usize & ((0x10_0000 << size) - 1);
        rom.get(PROGRAM + Cart::mirror(at, self.data_len)).copied().unwrap_or(0)
    }

    fn program(rom: &[u8], at: usize) -> u8 {
        rom.get(at & (PROGRAM - 1)).copied().unwrap_or(0)
    }

    /// The ROM as the console sees it: four megabytes, each a megabyte
    /// of the data the game chose, the first always the program.
    fn rom(&self, rom: &[u8], addr: u32) -> u8 {
        let (quarter, within) = ((addr >> 20) as usize & 3, addr & 0x0F_FFFF);
        match quarter {
            0 => Self::program(rom, within as usize),
            // A second megabyte of program, in a cartridge that has one:
            // none does, and it reads the first again.
            1 if self.wiring & 4 != 0 => Self::program(rom, within as usize),
            _ => self.data(rom, within | (self.banks[quarter] as u32 & 7) << 20),
        }
    }

    // The unpacker.

    fn find(&mut self, rom: &[u8]) {
        let at = self.table + ((self.index as u32) << 2);
        self.mode = self.data(rom, at) & 3;
        self.from = (self.data(rom, at + 1) as u32) << 16 | (self.data(rom, at + 2) as u32) << 8 | self.data(rom, at + 3) as u32;
        self.from &= 0x7F_FFFF;
    }

    fn begin(&mut self, rom: &[u8]) {
        let mut unpacker = std::mem::take(&mut self.unpacker);
        unpacker.start(self, rom, self.mode, self.from);
        unpacker.decode(self, rom);
        let skip = if self.settings & 2 != 0 { self.skip } else { 0 };
        for _ in 0..skip {
            unpacker.decode(self, rom);
        }
        self.unpacker = unpacker;
        self.status |= 0x80;
        self.tile_at = 0;
    }

    fn unpacked(&mut self, rom: &[u8]) -> u8 {
        if self.status & 0x80 == 0 {
            return 0;
        }
        let mut unpacker = std::mem::take(&mut self.unpacker);
        if self.tile_at == 0 {
            for row in 0..8 {
                let word = unpacker.result.to_le_bytes();
                match unpacker.bpp {
                    1 => self.tile[row] = word[0],
                    2 => self.tile[row * 2..row * 2 + 2].copy_from_slice(&word[..2]),
                    _ => {
                        self.tile[row * 2..row * 2 + 2].copy_from_slice(&word[..2]);
                        self.tile[row * 2 + 16..row * 2 + 18].copy_from_slice(&word[2..]);
                    }
                }
                let rows = if self.settings & 1 != 0 { self.stride } else { 1 };
                for _ in 0..rows {
                    unpacker.decode(self, rom);
                }
            }
        }
        let byte = self.tile[self.tile_at as usize];
        self.tile_at = (self.tile_at + 1) & (8 * unpacker.bpp as u8 - 1);
        self.unpacker = unpacker;
        byte
    }

    // The data port.

    fn port_adjust(&self) -> u32 {
        if self.port_mode & 8 != 0 { self.adjust as i16 as u32 } else { self.adjust as u32 }
    }

    fn set_offset(&mut self, offset: u32) {
        self.offset = offset & 0x7F_FFFF;
    }

    fn port_read(&mut self, rom: &[u8]) {
        let adjust = if self.port_mode & 2 != 0 { self.port_adjust() } else { 0 };
        self.port = self.data(rom, self.offset.wrapping_add(adjust));
    }

    fn port_step(&mut self, rom: &[u8]) {
        let step = match (self.port_mode & 1 != 0, self.port_mode & 4 != 0) {
            (false, _) => 1,
            (true, false) => self.step as u32,
            (true, true) => self.step as i16 as u32,
        };
        if self.port_mode & 16 == 0 {
            self.set_offset(self.offset.wrapping_add(step));
        } else {
            self.adjust = self.port_adjust().wrapping_add(step) as u16;
        }
        self.port_read(rom);
    }

    /// The offset moved on by the adjustment, when the way that is set
    /// to happen is `way`: a write to `$4814`, to `$4815`, or a read of
    /// `$481A`.
    fn port_jump(&mut self, rom: &[u8], way: u8) {
        if self.port_mode >> 5 != way {
            return;
        }
        self.set_offset(self.offset.wrapping_add(self.port_adjust()));
        self.port_read(rom);
    }

    // The arithmetic.

    fn multiply(&mut self) {
        let (a, b) = (self.multiplier, self.dividend as u16);
        self.result = if self.signed { (a as i16 as i32).wrapping_mul(b as i16 as i32) as u32 } else { a as u32 * b as u32 };
        self.busy &= 0x7F;
    }

    fn divide(&mut self) {
        if self.signed {
            let (dividend, divisor) = (self.dividend as i32, self.divisor as i16 as i32);
            (self.result, self.remainder) = if divisor != 0 {
                (dividend.wrapping_div(divisor) as u32, dividend.wrapping_rem(divisor) as u16)
            } else {
                (0, dividend as u16)
            };
        } else {
            let (dividend, divisor) = (self.dividend, self.divisor as u32);
            (self.result, self.remainder) = match dividend.checked_div(divisor) {
                Some(quotient) => (quotient, (dividend % divisor) as u16),
                None => (0, dividend as u16),
            };
        }
        self.busy &= 0x7F;
    }

    /// Which register an address is, if it is one: all of banks `$50`
    /// and `$58` are the unpacker's port and the register after it.
    fn register(addr: u32) -> Option<u16> {
        let (bank, a) = ((addr >> 16) as u8, addr as u16);
        match (bank, a) {
            (0x50, _) => Some(0x4800),
            (0x58, _) => Some(0x4808),
            (0x00..=0x3F | 0x80..=0xBF, 0x4800..=0x483F) => Some(a),
            _ => None,
        }
    }

    fn kept(ram: &[u8], addr: u32) -> Option<usize> {
        (!ram.is_empty()).then(|| ((addr as usize >> 16) << 13 | addr as usize & 0x1FFF) % ram.len())
    }

    /// The console's read, if the address is the cartridge's.
    pub fn read(&mut self, addr: u32, rom: &[u8], ram: &[u8], mdr: u8) -> Option<u8> {
        if let Some(register) = Self::register(addr) {
            return Some(self.read_register(register, rom, mdr));
        }
        let (bank, a) = ((addr >> 16) as u8, addr as u16);
        match (bank, a) {
            (0x00..=0x3F | 0x80..=0xBF, 0x4840..=0x4842) => self.rtc.as_mut().map(|rtc| rtc.read(a, mdr)),
            (0x00..=0x3F | 0x80..=0xBF, 0x6000..=0x7FFF) => {
                Some(if self.banks[0] & 0x80 != 0 { Self::kept(ram, addr).map_or(0, |at| ram[at]) } else { 0 })
            }
            (0x00..=0x3F | 0x80..=0xBF, 0x8000..=0xFFFF) | (0xC0..=0xFF, _) => Some(self.rom(rom, addr & 0x3F_FFFF)),
            (0x40..=0x4F, _) if self.data_len == 0x50_0000 && rom.len() == EXPANDED => Some(rom[0x60_0000 + (addr as usize & 0x0F_FFFF)]),
            _ => None,
        }
    }

    /// The console's write: whether the cartridge took it.
    pub fn write(&mut self, addr: u32, value: u8, rom: &[u8], ram: &mut [u8]) -> bool {
        if let Some(register) = Self::register(addr) {
            self.write_register(register, value, rom);
            return true;
        }
        let (bank, a) = ((addr >> 16) as u8, addr as u16);
        match (bank, a) {
            (0x00..=0x3F | 0x80..=0xBF, 0x4840..=0x4842) => match &mut self.rtc {
                Some(rtc) => rtc.write(a, value),
                None => return false,
            },
            (0x00..=0x3F | 0x80..=0xBF, 0x6000..=0x7FFF) => {
                if self.banks[0] & 0x80 != 0
                    && let Some(at) = Self::kept(ram, addr)
                {
                    ram[at] = value;
                }
            }
            _ => return false,
        }
        true
    }

    fn read_register(&mut self, register: u16, rom: &[u8], mdr: u8) -> u8 {
        let byte = |v: u32, n: u32| (v >> (n * 8)) as u8;
        match register {
            0x4800 => {
                self.counter = self.counter.wrapping_sub(1);
                self.unpacked(rom)
            }
            0x4801..=0x4803 => byte(self.table, register as u32 - 0x4801),
            0x4804 => self.index,
            0x4805 => self.skip as u8,
            0x4806 => (self.skip >> 8) as u8,
            0x4807 => self.stride,
            0x4808 => 0,
            0x4809 => self.counter as u8,
            0x480A => (self.counter >> 8) as u8,
            0x480B => self.settings,
            0x480C => self.status,
            0x4810 => {
                let was = self.port;
                self.port_step(rom);
                was
            }
            0x4811..=0x4813 => byte(self.offset, register as u32 - 0x4811),
            0x4814 => self.adjust as u8,
            0x4815 => (self.adjust >> 8) as u8,
            0x4816 => self.step as u8,
            0x4817 => (self.step >> 8) as u8,
            0x4818 => self.port_mode,
            0x481A => {
                self.port_jump(rom, 3);
                0
            }
            0x4820..=0x4823 => byte(self.dividend, register as u32 - 0x4820),
            0x4824 => self.multiplier as u8,
            0x4825 => (self.multiplier >> 8) as u8,
            0x4826 => self.divisor as u8,
            0x4827 => (self.divisor >> 8) as u8,
            0x4828..=0x482B => byte(self.result, register as u32 - 0x4828),
            0x482C => self.remainder as u8,
            0x482D => (self.remainder >> 8) as u8,
            0x482E => self.signed as u8,
            0x482F => self.busy,
            0x4830..=0x4833 => self.banks[register as usize - 0x4830],
            0x4834 => self.wiring,
            _ => mdr,
        }
    }

    fn write_register(&mut self, register: u16, value: u8, rom: &[u8]) {
        let set = |v: &mut u32, n: u32, value: u8| *v = *v & !(0xFF << (n * 8)) | (value as u32) << (n * 8);
        let (low, high) = (|v: &mut u16, value: u8| *v = *v & 0xFF00 | value as u16, |v: &mut u16, value: u8| *v = *v & 0x00FF | (value as u16) << 8);
        match register {
            0x4801 | 0x4802 => set(&mut self.table, register as u32 - 0x4801, value),
            0x4803 => set(&mut self.table, 2, value & 0x7F),
            0x4804 => {
                self.index = value;
                self.find(rom);
            }
            0x4805 => low(&mut self.skip, value),
            0x4806 => {
                high(&mut self.skip, value);
                self.status &= 0x7F;
                self.unpack_pending = true;
            }
            0x4807 => self.stride = value,
            0x4809 => low(&mut self.counter, value),
            0x480A => high(&mut self.counter, value),
            0x480B => self.settings = value & 3,
            0x4811 | 0x4812 => set(&mut self.offset, register as u32 - 0x4811, value),
            0x4813 => {
                set(&mut self.offset, 2, value & 0x7F);
                self.port_read(rom);
            }
            0x4814 => {
                low(&mut self.adjust, value);
                self.port_jump(rom, 1);
            }
            0x4815 => {
                high(&mut self.adjust, value);
                if self.port_mode & 2 != 0 {
                    self.port_read(rom);
                }
                self.port_jump(rom, 2);
            }
            0x4816 => low(&mut self.step, value),
            0x4817 => high(&mut self.step, value),
            0x4818 => {
                self.port_mode = value & 0x7F;
                self.port_read(rom);
            }
            0x4820..=0x4823 => set(&mut self.dividend, register as u32 - 0x4820, value),
            0x4824 => low(&mut self.multiplier, value),
            0x4825 => {
                high(&mut self.multiplier, value);
                self.busy |= 0x81;
                self.multiply_pending = true;
            }
            0x4826 => low(&mut self.divisor, value),
            0x4827 => {
                high(&mut self.divisor, value);
                self.busy |= 0x80;
                self.divide_pending = true;
            }
            0x482E => self.signed = value & 1 != 0,
            0x4830 => self.banks[0] = value & 0x87,
            0x4831..=0x4833 => self.banks[register as usize - 0x4830] = value & 7,
            0x4834 => self.wiring = value & 7,
            _ => {}
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u32(self.table);
        w.u8(self.index);
        w.u16(self.skip);
        w.u8(self.stride);
        w.u16(self.counter);
        w.u8(self.settings);
        w.u8(self.status);
        w.bool(self.unpack_pending);
        w.u8(self.mode);
        w.u32(self.from);
        w.u8(self.tile_at);
        w.bytes(&self.tile);
        let u = &self.unpacker;
        for c in u.context.iter().flatten() {
            w.u8(c.0);
            w.bool(c.1);
        }
        w.u8(u.bpp as u8);
        w.u32(u.offset);
        w.u8(u.bits as u8);
        w.u16(u.range);
        w.u16(u.input);
        w.u8(u.output);
        w.u64(u.pixels);
        w.u64(u.colormap);
        w.u32(u.result);
        w.u8(self.port);
        w.u32(self.offset);
        w.u16(self.adjust);
        w.u16(self.step);
        w.u8(self.port_mode);
        w.u32(self.dividend);
        w.u16(self.multiplier);
        w.u16(self.divisor);
        w.u32(self.result);
        w.u16(self.remainder);
        w.bool(self.signed);
        w.u8(self.busy);
        w.bool(self.multiply_pending);
        w.bool(self.divide_pending);
        w.bytes(&self.banks);
        w.u8(self.wiring);
        w.u8(self.job as u8);
        w.u32(self.wait);
        if let Some(rtc) = &self.rtc {
            rtc.save_state(w);
        }
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.table = r.u32()?;
        self.index = r.u8()?;
        self.skip = r.u16()?;
        self.stride = r.u8()?;
        self.counter = r.u16()?;
        self.settings = r.u8()?;
        self.status = r.u8()?;
        self.unpack_pending = r.bool()?;
        self.mode = r.u8()? & 3;
        self.from = r.u32()?;
        self.tile_at = r.u8()? & 31;
        r.bytes_into(&mut self.tile)?;
        let u = &mut self.unpacker;
        for c in u.context.iter_mut().flatten() {
            *c = (r.u8()?.min(EVOLUTION.len() as u8 - 1), r.bool()?);
        }
        u.bpp = match r.u8()? {
            bpp @ (1 | 2 | 4) => bpp as u32,
            _ => return Err(StateError::UnexpectedEof),
        };
        u.offset = r.u32()?;
        u.bits = r.u8()? as u32;
        u.range = r.u16()?;
        u.input = r.u16()?;
        u.output = r.u8()?;
        u.pixels = r.u64()?;
        u.colormap = r.u64()?;
        u.result = r.u32()?;
        self.port = r.u8()?;
        self.offset = r.u32()?;
        self.adjust = r.u16()?;
        self.step = r.u16()?;
        self.port_mode = r.u8()?;
        self.dividend = r.u32()?;
        self.multiplier = r.u16()?;
        self.divisor = r.u16()?;
        self.result = r.u32()?;
        self.remainder = r.u16()?;
        self.signed = r.bool()?;
        self.busy = r.u8()?;
        self.multiply_pending = r.bool()?;
        self.divide_pending = r.bool()?;
        r.bytes_into(&mut self.banks)?;
        self.wiring = r.u8()?;
        self.job = match r.u8()? {
            0 => Job::None,
            1 => Job::Unpack,
            2 => Job::Multiply,
            3 => Job::Divide,
            _ => return Err(StateError::UnexpectedEof),
        };
        self.wait = r.u32()?;
        if let Some(rtc) = &mut self.rtc {
            rtc.load_state(r)?;
        }
        Ok(())
    }
}

/// How sure the unpacker is of a bit, and where it goes from there when
/// the likelier bit comes and when the other does.
const EVOLUTION: [(u8, [u8; 2]); 53] = [
    (0x5A, [1, 1]),
    (0x25, [2, 6]),
    (0x11, [3, 8]),
    (0x08, [4, 10]),
    (0x03, [5, 12]),
    (0x01, [5, 15]),
    (0x5A, [7, 7]),
    (0x3F, [8, 19]),
    (0x2C, [9, 21]),
    (0x20, [10, 22]),
    (0x17, [11, 23]),
    (0x11, [12, 25]),
    (0x0C, [13, 26]),
    (0x09, [14, 28]),
    (0x07, [15, 29]),
    (0x05, [16, 31]),
    (0x04, [17, 32]),
    (0x03, [18, 34]),
    (0x02, [5, 35]),
    (0x5A, [20, 20]),
    (0x48, [21, 39]),
    (0x3A, [22, 40]),
    (0x2E, [23, 42]),
    (0x26, [24, 44]),
    (0x1F, [25, 45]),
    (0x19, [26, 46]),
    (0x15, [27, 25]),
    (0x11, [28, 26]),
    (0x0E, [29, 26]),
    (0x0B, [30, 27]),
    (0x09, [31, 28]),
    (0x08, [32, 29]),
    (0x07, [33, 30]),
    (0x05, [34, 31]),
    (0x04, [35, 33]),
    (0x04, [36, 33]),
    (0x03, [37, 34]),
    (0x02, [38, 35]),
    (0x02, [5, 36]),
    (0x58, [40, 39]),
    (0x4D, [41, 47]),
    (0x43, [42, 48]),
    (0x3B, [43, 49]),
    (0x34, [44, 50]),
    (0x2E, [45, 51]),
    (0x29, [46, 44]),
    (0x25, [24, 45]),
    (0x56, [48, 47]),
    (0x4F, [49, 47]),
    (0x47, [50, 48]),
    (0x41, [51, 49]),
    (0x3C, [52, 50]),
    (0x37, [43, 51]),
];

const MAX: u16 = 0xFF;
const HALF: u8 = 0x55;

/// The unpacker: an arithmetic decoder that reads the data ROM and gives
/// eight pixels a call, of one, two or four bits each.
#[derive(Clone, PartialEq, Debug)]
struct Unpacker {
    /// For each of what came before: the state, and whether the likelier
    /// bit is a one.
    context: [[(u8, bool); 15]; 5],
    bpp: u32,
    offset: u32,
    bits: u32,
    range: u16,
    input: u16,
    output: u8,
    pixels: u64,
    /// The colors, most lately used first.
    colormap: u64,
    /// Eight pixels, their bits apart in planes as the console has them.
    result: u32,
}

impl Default for Unpacker {
    fn default() -> Self {
        Self { context: [[(0, false); 15]; 5], bpp: 1, offset: 0, bits: 8, range: MAX + 1, input: 0, output: 0, pixels: 0, colormap: 0xFEDC_BA98_7654_3210, result: 0 }
    }
}

impl Unpacker {
    fn read(&mut self, chip: &Spc7110, rom: &[u8]) -> u8 {
        let byte = chip.data(rom, self.offset);
        self.offset = self.offset.wrapping_add(1);
        byte
    }

    fn start(&mut self, chip: &Spc7110, rom: &[u8], mode: u8, origin: u32) {
        *self = Self { bpp: 1 << mode, offset: origin, ..Self::default() };
        self.input = (self.read(chip, rom) as u16) << 8;
        self.input |= self.read(chip, rom) as u16;
    }

    /// Pixels packed one after another, taken apart: the odd bits in the
    /// lower half and the even bits in the upper.
    fn apart(data: u64, bits: u32) -> u32 {
        let mut data = data & ((1u64 << bits) - 1);
        data = 0x5555_5555_5555_5555 & (data << bits | data >> 1);
        data = 0x3333_3333_3333_3333 & (data | data >> 1);
        data = 0x0F0F_0F0F_0F0F_0F0F & (data | data >> 2);
        data = 0x00FF_00FF_00FF_00FF & (data | data >> 4);
        data = 0x0000_FFFF_0000_FFFF & (data | data >> 8);
        (data | data >> 16) as u32
    }

    /// The list with one color moved to its front.
    fn to_front(list: u64, color: u64) -> u64 {
        let mut mask = !15u64;
        for n in (0..64).step_by(4) {
            if list >> n & 15 == color {
                return (list & mask).wrapping_add(list << 4 & !mask).wrapping_add(color);
            }
            mask <<= 4;
        }
        list
    }

    fn decode(&mut self, chip: &Spc7110, rom: &[u8]) {
        let bpp = self.bpp;
        for pixel in 0..8u32 {
            let mut map = self.colormap;
            let mut diff = 0;
            if bpp > 1 {
                // The pixel to the left, the one above, and the one
                // above and to the left.
                let (pa, pb, pc) = if bpp == 2 {
                    (self.pixels >> 2 & 3, self.pixels >> 14 & 3, self.pixels >> 16 & 3)
                } else {
                    (self.pixels & 15, self.pixels >> 28 & 15, self.pixels >> 32 & 15)
                };
                if pa != pb || pb != pc {
                    let matched = pa ^ pb ^ pc;
                    diff = 4;
                    if matched ^ pc == 0 {
                        diff = 3;
                    }
                    if matched ^ pb == 0 {
                        diff = 2;
                    }
                    if matched ^ pa == 0 {
                        diff = 1;
                    }
                }
                self.colormap = Self::to_front(self.colormap, pa);
                map = Self::to_front(map, pc);
                map = Self::to_front(map, pb);
                map = Self::to_front(map, pa);
            }
            for plane in 0..bpp {
                let bit = if bpp > 1 { 1u32 << plane } else { 1 << (pixel & 3) };
                let history = (bit - 1) & self.output as u32;
                let mut set = 0;
                if bpp == 1 {
                    set = (pixel >= 4) as usize;
                }
                if bpp == 2 {
                    set = diff;
                }
                if plane >= 2 && history <= 1 {
                    set = diff;
                }
                let at = (bit + history - 1) as usize;
                let (state, swap) = self.context[set][at];
                let (probability, next) = EVOLUTION[state as usize];
                let lps_offset = (self.range.wrapping_sub(probability as u16)) as u8 as u16;
                // Only the top byte is looked at.
                let symbol = self.input >= lps_offset << 8;
                self.output = self.output << 1 | (symbol ^ swap) as u8;
                if !symbol {
                    self.range = lps_offset;
                } else {
                    self.range = self.range.wrapping_sub(lps_offset);
                    self.input = self.input.wrapping_sub(lps_offset << 8);
                }
                while self.range <= MAX / 2 {
                    self.context[set][at].0 = next[symbol as usize];
                    self.range <<= 1;
                    self.input <<= 1;
                    self.bits -= 1;
                    if self.bits == 0 {
                        self.bits = 8;
                        self.input = self.input.wrapping_add(self.read(chip, rom) as u16);
                    }
                }
                if symbol && probability > HALF {
                    self.context[set][at].1 ^= true;
                }
            }
            let mut index = self.output as u64 & ((1 << bpp) - 1);
            if bpp == 1 {
                index ^= self.pixels >> 15 & 1;
            }
            self.pixels = self.pixels << bpp | (map >> (4 * index) & 15);
        }
        self.result = match bpp {
            1 => self.pixels as u32,
            2 => Self::apart(self.pixels, 16),
            _ => Self::apart(Self::apart(self.pixels, 32) as u64, 32),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program of a megabyte and `megabytes` of data, each byte of
    /// which says where it is.
    fn rom(megabytes: usize) -> Vec<u8> {
        let mut rom = vec![0x11; PROGRAM];
        rom.extend((0..megabytes * 0x10_0000).map(|at| (at >> 20) as u8 * 0x10 + (at as u8 & 0x0F)));
        rom
    }

    fn chip(rom: &[u8]) -> Spc7110 {
        Spc7110::new(rom.len(), None)
    }

    #[test]
    fn the_console_sees_the_megabytes_the_game_chose() {
        let rom = rom(4);
        let (mut c, mut ram) = (chip(&rom), vec![0u8; 0x2000]);
        let read = |c: &mut Spc7110, addr: u32| c.read(addr, &rom, &[], 0x99);
        // The wiring starts at a megabyte of data: the rest is asked for.
        assert_eq!(read(&mut c, 0xE0_0005), Some(0x05));
        assert!(c.write(0x00_4834, 2, &rom, &mut ram));
        // The program, then data megabytes 0, 1 and 2, high or low.
        assert_eq!((read(&mut c, 0xC0_0005), read(&mut c, 0xD0_0005), read(&mut c, 0xE0_0005), read(&mut c, 0xF0_0005)), (Some(0x11), Some(0x05), Some(0x15), Some(0x25)));
        assert_eq!((read(&mut c, 0x00_8005), read(&mut c, 0xA0_8005)), (Some(0x11), Some(0x15)));
        assert!(c.write(0x00_4833, 3, &rom, &mut ram));
        assert_eq!((read(&mut c, 0xF0_0007), read(&mut c, 0x00_4833), read(&mut c, 0x00_483F)), (Some(0x37), Some(3), Some(0x99)));
        assert_eq!(read(&mut c, 0x40_0000), None, "nothing in these banks without the seventh megabyte");
        // The save memory answers once it is switched on.
        assert!(c.write(0x00_6123, 0x5A, &rom, &mut ram));
        assert_eq!(c.read(0x80_6123, &rom, &ram, 0), Some(0));
        c.write(0x00_4830, 0x80, &rom, &mut ram);
        c.write(0x00_6123, 0x5A, &rom, &mut ram);
        assert_eq!(c.read(0x80_6123, &rom, &ram, 0), Some(0x5A));
    }

    #[test]
    fn the_data_port_steps_as_it_is_set() {
        let rom = rom(1);
        let (mut c, mut ram) = (chip(&rom), Vec::new());
        let mut set = |c: &mut Spc7110, register: u32, value: u8| assert!(c.write(register, value, &rom, &mut ram));
        // From byte $000102, a byte at a time.
        set(&mut c, 0x4811, 0x02);
        set(&mut c, 0x4812, 0x01);
        set(&mut c, 0x4813, 0x00);
        let port = |c: &mut Spc7110| c.read(0x00_4810, &rom, &[], 0).unwrap();
        assert_eq!([port(&mut c), port(&mut c), port(&mut c)], [2, 3, 4]);
        // Three at a time, backward: the step is a signed number.
        set(&mut c, 0x4816, 0xFD);
        set(&mut c, 0x4817, 0xFF);
        set(&mut c, 0x4818, 0x05);
        assert_eq!([port(&mut c), port(&mut c), port(&mut c)], [5, 2, 15]);
        assert_eq!(c.read(0x00_4811, &rom, &[], 0), Some(0xFC));
        // The adjustment is added for the read alone, then stepped in
        // place of the offset.
        set(&mut c, 0x4811, 0x00);
        set(&mut c, 0x4814, 0x08);
        set(&mut c, 0x4815, 0x00);
        set(&mut c, 0x4818, 0x12);
        assert_eq!([port(&mut c), port(&mut c)], [8, 9]);
        assert_eq!((c.read(0x00_4811, &rom, &[], 0), c.read(0x00_4814, &rom, &[], 0)), (Some(0), Some(10)));
        // A read of $481A adds the adjustment to the offset for good.
        set(&mut c, 0x4818, 0x60);
        assert_eq!(c.read(0x00_481A, &rom, &[], 0), Some(0));
        assert_eq!(c.read(0x00_4811, &rom, &[], 0), Some(10));
    }

    #[test]
    fn the_arithmetic_takes_its_time() {
        let rom = rom(1);
        let (mut c, mut ram) = (chip(&rom), Vec::new());
        let mut set = |c: &mut Spc7110, register: u32, value: u8| assert!(c.write(register, value, &rom, &mut ram));
        let get = |c: &mut Spc7110, register: u32| c.read(register, &rom, &[], 0).unwrap();
        // -2 times 3, signed.
        set(&mut c, 0x482E, 1);
        set(&mut c, 0x4820, 0xFE);
        set(&mut c, 0x4821, 0xFF);
        set(&mut c, 0x4824, 3);
        set(&mut c, 0x4825, 0);
        assert!(c.working());
        c.run(30, &rom);
        assert_eq!(get(&mut c, 0x482F), 0x81, "not yet");
        c.run(1, &rom);
        assert_eq!((get(&mut c, 0x482F), get(&mut c, 0x4828), get(&mut c, 0x482B)), (0x01, 0xFA, 0xFF));
        assert!(!c.working());
        // 100,000 by 7, unsigned; and by nothing.
        set(&mut c, 0x482E, 0);
        for (n, byte) in 100_000u32.to_le_bytes().into_iter().enumerate() {
            set(&mut c, 0x4820 + n as u32, byte);
        }
        set(&mut c, 0x4826, 7);
        set(&mut c, 0x4827, 0);
        c.run(41, &rom);
        let quotient = u32::from_le_bytes([0x4828, 0x4829, 0x482A, 0x482B].map(|r| get(&mut c, r)));
        assert_eq!((quotient, get(&mut c, 0x482C)), (14_285, 5));
        set(&mut c, 0x4826, 0);
        set(&mut c, 0x4827, 0);
        c.run(41, &rom);
        assert_eq!((get(&mut c, 0x4828), get(&mut c, 0x482C), get(&mut c, 0x482D)), (0, 0xA0, 0x86));
    }

    #[test]
    fn nothing_but_zeros_unpacks_to_the_first_color() {
        // A table entry at the data's start: one bit a pixel, from byte 8.
        let mut rom = rom(1);
        rom[PROGRAM..PROGRAM + 0x100].fill(0);
        rom[PROGRAM + 3] = 8;
        let (mut c, mut ram) = (chip(&rom), Vec::new());
        let mut set = |c: &mut Spc7110, register: u32, value: u8| assert!(c.write(register, value, &rom, &mut ram));
        set(&mut c, 0x4804, 0);
        set(&mut c, 0x4809, 4);
        set(&mut c, 0x4806, 0);
        assert_eq!(c.read(0x50_1234, &rom, &[], 0), Some(0), "nothing until the chip is ready");
        c.run(21, &rom);
        assert_eq!(c.read(0x00_480C, &rom, &[], 0), Some(0x80));
        // Every bit comes as the likelier one, which is a zero.
        let tile: Vec<u8> = (0..8).map(|_| c.read(0x50_0000, &rom, &[], 0).unwrap()).collect();
        assert_eq!(tile, [0; 8]);
        assert_eq!(c.read(0x00_4809, &rom, &[], 0), Some(4u8.wrapping_sub(9)), "the counter goes down with each read");
        // A state taken part way goes on the same.
        let mut w = StateWriter::new();
        c.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut other = chip(&rom);
        other.load_state(&mut StateReader::new(&bytes)).unwrap();
        assert_eq!(other, c);
    }

    #[test]
    fn pixels_are_taken_apart_into_planes() {
        // Eight two-bit pixels, 3 2 1 0 3 2 1 0: the low bits make one
        // plane and the high bits the other.
        let packed = 0b11_10_01_00_11_10_01_00u64;
        assert_eq!(Unpacker::apart(packed, 16), 0b1010_1010_1100_1100);
        // The color in the third place comes to the front.
        assert_eq!(Unpacker::to_front(0xFEDC_BA98_7654_3210, 2), 0xFEDC_BA98_7654_3102);
    }
}
