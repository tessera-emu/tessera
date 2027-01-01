//! The speech chip, OKI's MSM5205, with 64 KB of its own. Its memory moves
//! four bits at a time, in slots that run whatever the program does: for the
//! processor, for bytes straight from the drive, and for the sound.
//!
//! After Geargrafx's (GPL-3.0-or-later, Ignacio Sanchez), by its author's
//! measurements of a console.

use super::drive::Drive;
use crate::CLOCK;
use crate::state::{Done, Io};

/// Four bits play at 32,087.5 a second at the fastest, in 18 slots each.
const SLOTS: u8 = 18;
/// Clocks in a slot, in 65,536ths.
const SLOT: u64 = (CLOCK * 65_536.0 / (32_087.5 * SLOTS as f64) + 0.5) as u64;

/// Clocks from the processor's access to the memory's.
const READS: u64 = 9;
const READ_ENDS: u64 = 7;
const WRITES: u64 = 26;
/// Slots without a byte from the drive, after which a single copy is over.
const IDLE: u8 = 14;

const POINTER: u32 = 0x1_FFFF;
const LENGTH: u32 = 0x3_FFFF;

/// The control register.
const WRITE_STAYS: u8 = 0x01;
const WRITE_LOADS: u8 = 0x02;
const READ_STAYS: u8 = 0x04;
const READ_LOADS: u8 = 0x08;
const LENGTH_LOADS: u8 = 0x10;
const PLAYS: u8 = 0x20;
const STOPS: u8 = 0x40;
const RESETS: u8 = 0x80;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Read {
    Idle,
    High,
    Low,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Write {
    Idle,
    Program,
    Drive,
}

#[derive(Clone)]
pub struct Adpcm {
    pub ram: Box<[u8]>,
    /// The next slot, in 65,536ths of a clock.
    slot: u64,

    read: Read,
    read_at: u64,
    read_byte: u8,
    write: Write,
    write_at: u64,
    write_byte: u8,

    address: u16,
    /// Counted in four bits.
    from: u32,
    to: u32,
    left: u32,
    control: u8,
    copies: u8,
    idle: u8,
    rate: u8,
    /// Less than half is left, and nothing was.
    pub half: bool,
    pub end: bool,

    playing: bool,
    running: bool,
    stopped: u8,
    prescaler: u8,
    divider: u8,
    sample: i32,
    step: u8,
}

/// The change for each step and its four bits.
const CHANGES: [[i32; 8]; 49] = {
    /// 16 times 1.1 to the step, rounded down.
    const STEPS: [i32; 49] = [
        16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118,
        130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658,
        724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552,
    ];
    let mut table = [[0; 8]; 49];
    let mut i = 0;
    while i < 49 {
        let mut n = 0;
        while n < 8 {
            let s = STEPS[i];
            table[i][n] = s / 8
                + (n as i32 & 1) * (s / 4)
                + (n as i32 >> 1 & 1) * (s / 2)
                + (n as i32 >> 2 & 1) * s;
            n += 1;
        }
        i += 1;
    }
    table
};

impl Adpcm {
    pub fn new(now: u64) -> Adpcm {
        Adpcm {
            ram: vec![0; 0x1_0000].into(),
            slot: (now << 16) + SLOT,
            read: Read::Idle,
            read_at: 0,
            read_byte: 0,
            write: Write::Idle,
            write_at: 0,
            write_byte: 0,
            address: 0,
            from: 0,
            to: 0,
            left: 0,
            control: 0,
            copies: 0,
            idle: 0,
            rate: 0,
            half: false,
            end: false,
            playing: false,
            running: false,
            stopped: 2,
            prescaler: 0,
            divider: SLOTS,
            sample: 2048,
            step: 0,
        }
    }

    /// The clock the next slot is at.
    #[inline]
    pub fn due(&self) -> u64 {
        (self.slot + 0xFFFF) >> 16
    }

    /// The sound, from the middle.
    pub fn sound(&self) -> f32 {
        (self.sample - 2048) as f32 / 2048.0
    }

    // ----- the ports -----------------------------------------------------------

    pub fn read(&mut self, port: u32, now: u64) -> u8 {
        match port {
            0x0A => {
                if self.read == Read::Idle || self.read == Read::End && now >= self.read_at {
                    self.read = Read::High;
                    self.read_at = now + READS;
                }
                self.read_byte
            }
            0x0B => self.copies,
            0x0C => {
                let reads = match self.read {
                    Read::Idle => false,
                    Read::High | Read::Low => true,
                    Read::End => now + 2 < self.read_at,
                };
                u8::from(self.end)
                    | u8::from(self.write != Write::Idle) << 2
                    | u8::from(self.playing) << 3
                    | u8::from(reads) << 7
            }
            0x0D => self.control,
            0x0E => self.rate,
            _ => 0,
        }
    }

    /// `test` is the fader's top bit, which has the pointers step digit by
    /// digit.
    pub fn write(&mut self, port: u32, v: u8, now: u64, test: bool) {
        match port {
            0x08 => self.address = self.address & 0xFF00 | u16::from(v),
            0x09 => self.address = self.address & 0xFF | u16::from(v) << 8,
            0x0A => {
                self.write = Write::Program;
                self.write_at = now + WRITES;
                self.write_byte = v;
            }
            0x0B => {
                self.copies = v;
                self.idle = 0;
            }
            0x0D => self.set_control(v, test),
            0x0E => self.rate = v,
            _ => {}
        }
    }

    fn loaded(&self) -> u32 {
        u32::from(self.address) << 1
    }

    fn set_control(&mut self, v: u8, test: bool) {
        let was = std::mem::replace(&mut self.control, v);
        if v & RESETS != 0 {
            self.address = 0;
            self.sample = 2048;
            self.step = 0;
            return self.clear();
        }
        let let_go = was & !v;
        if let_go & WRITE_STAYS != 0 {
            self.to = if v & WRITE_LOADS != 0 {
                self.loaded()
            } else {
                next(self.to, test)
            };
        }
        if let_go & READ_STAYS != 0 {
            if was & READ_LOADS != 0 {
                self.from = self.loaded();
            }
            if v & READ_LOADS == 0 {
                self.from = next(self.from, test);
            }
        }
        if (v | was) & LENGTH_LOADS != 0 {
            self.left = self.loaded();
            self.end = false;
        }
    }

    fn clear(&mut self) {
        self.from = 0;
        self.to = 0;
        self.left = 0;
        self.end = false;
        self.half = false;
    }

    // ----- the memory ----------------------------------------------------------

    /// One slot goes by.
    pub fn step(&mut self, drive: &mut Drive, test: bool) {
        let t = self.due();
        self.slot += SLOT;
        match self.read {
            Read::High if t >= self.read_at => {
                self.read_byte = self.read_byte & 0x0F | self.take(test) << 4;
                self.read = Read::Low;
            }
            Read::Low => {
                self.read_byte = self.read_byte & 0xF0 | self.take(test);
                self.read = Read::End;
                self.read_at = t + READ_ENDS;
            }
            Read::End if t >= self.read_at => self.read = Read::Idle,
            _ => {}
        }
        match self.write {
            Write::Program if t < self.write_at => {}
            Write::Program | Write::Drive => {
                if self.write == Write::Program {
                    self.put(self.write_byte >> 4, test);
                }
                self.put(self.write_byte & 0x0F, test);
                self.write = Write::Idle;
            }
            Write::Idle if self.copies & 3 == 0 => {}
            Write::Idle if drive.offers() => {
                self.idle = 0;
                self.write_byte = drive.take_now(t);
                self.put(self.write_byte >> 4, test);
                self.write = Write::Drive;
            }
            Write::Idle if self.copies & 1 != 0 => {
                self.idle += 1;
                if self.idle >= IDLE {
                    self.copies &= !1;
                }
            }
            Write::Idle => {}
        }
        self.prescaler += 1;
        if self.prescaler < 16 - (self.rate & 15) {
            return;
        }
        self.prescaler = 0;
        self.divider -= 1;
        if self.divider == SLOTS / 2 && self.stopped >= 2 {
            self.playing = false;
        }
        if self.divider == 0 {
            self.divider = SLOTS;
            self.period(test);
        }
    }

    /// Time for the next four bits of sound.
    fn period(&mut self, test: bool) {
        let run = self.control & PLAYS != 0 && !(self.control & STOPS != 0 && self.end);
        if !run {
            self.stopped = (self.stopped + 1).min(2);
        } else {
            self.stopped = 0;
            if self.running {
                let bits = self.take(test);
                if self.control & RESETS == 0 {
                    self.decode(bits);
                }
            } else if !self.playing {
                self.playing = true;
                self.sample = 2048;
                self.step = 0;
            }
        }
        self.running = run;
    }

    fn decode(&mut self, bits: u8) {
        let size = usize::from(bits & 7);
        let change = CHANGES[usize::from(self.step)][size];
        self.sample = (self.sample + if bits & 8 != 0 { -change } else { change }) & 0xFFF;
        let step = i32::from(self.step) + [-1, -1, -1, -1, 2, 4, 6, 8][size];
        self.step = step.clamp(0, 48) as u8;
    }

    fn count(&mut self, written: bool) {
        if self.control & RESETS != 0 {
            return self.clear();
        }
        if self.control & LENGTH_LOADS != 0 {
            self.left = self.loaded();
        }
        self.half = self.left < 0x1_0000;
        if self.control & LENGTH_LOADS != 0 {
            return;
        }
        let end = self.end;
        self.end |= self.left == 0;
        if written {
            self.left = (self.left + 1) & LENGTH;
        } else if !end {
            self.left = self.left.wrapping_sub(1) & LENGTH;
        }
    }

    fn take(&mut self, test: bool) -> u8 {
        let byte = self.ram[self.from as usize >> 1];
        let v = if self.from & 1 == 0 {
            byte >> 4
        } else {
            byte & 15
        };
        if self.control & READ_STAYS == 0 {
            self.from = if self.control & READ_LOADS != 0 {
                self.loaded()
            } else {
                next(self.from, test)
            };
        }
        self.count(false);
        v
    }

    fn put(&mut self, v: u8, test: bool) {
        let byte = &mut self.ram[self.to as usize >> 1];
        *byte = if self.to & 1 == 0 {
            *byte & 0x0F | v << 4
        } else {
            *byte & 0xF0 | v
        };
        if self.control & WRITE_STAYS == 0 {
            self.to = if self.control & WRITE_LOADS != 0 {
                self.loaded()
            } else {
                next(self.to, test)
            };
        }
        self.count(true);
    }

    pub fn fields(&mut self, io: &mut Io, t: u64) -> Done {
        io.bytes(&mut self.ram)?;
        io.u64(&mut self.slot)?;
        io.one_of(
            &mut self.read,
            &[Read::Idle, Read::High, Read::Low, Read::End],
        )?;
        io.one_of(
            &mut self.write,
            &[Write::Idle, Write::Program, Write::Drive],
        )?;
        for v in [&mut self.read_at, &mut self.write_at] {
            io.u64(v)?;
            *v = (*v).min(t + 64);
        }
        io.u16(&mut self.address)?;
        for v in [&mut self.from, &mut self.to, &mut self.left] {
            io.u32(v)?;
        }
        for v in [
            &mut self.read_byte,
            &mut self.write_byte,
            &mut self.control,
            &mut self.copies,
            &mut self.idle,
            &mut self.rate,
            &mut self.stopped,
            &mut self.prescaler,
            &mut self.divider,
            &mut self.step,
        ] {
            io.u8(v)?;
        }
        for v in [
            &mut self.half,
            &mut self.end,
            &mut self.playing,
            &mut self.running,
        ] {
            io.bool(v)?;
        }
        io.i32(&mut self.sample)?;
        if io.loads() {
            self.slot = self.slot.clamp(t << 16, (t << 16) + SLOT);
            self.from &= POINTER;
            self.to &= POINTER;
            self.left &= LENGTH;
            self.idle = self.idle.min(IDLE);
            self.stopped = self.stopped.min(2);
            self.prescaler = self.prescaler.min(16);
            self.divider = self.divider.clamp(1, SLOTS);
            self.step = self.step.min(48);
            self.sample &= 0xFFF;
        }
        Ok(())
    }
}

/// The next four bits' place. The chip's test mode counts each digit of the
/// address by itself.
fn next(at: u32, test: bool) -> u32 {
    if !test {
        return (at + 1) & POINTER;
    }
    let address = at >> 1;
    let digit = |i: u32| (((address >> i) + 1) & 15) << i;
    (digit(0) | digit(4) | digit(8) | digit(12)) << 1 | (at ^ 1) & 1
}
