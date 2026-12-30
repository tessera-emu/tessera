//! The SH7604: the SH-2 with what shares its chip. The 32X and the Saturn
//! each have two of them.
//!
//! The top three bits of an address say which way it goes: through the
//! cache, past it, to the cache itself or to the chip's own registers. The
//! system sees the other 29 ([`System`]).
//!
//! Here are the cache (4 KB, or 2 KB and 2 KB of memory), the two DMA
//! channels, the divider, both timers, the serial line and the interrupts
//! they raise. Not here: the user break controller, for debuggers, and the
//! refresh timer, whose registers only hold what's written; the standby
//! modes; the watchdog's reset; the timer's outside clock and its input
//! capture; and DMA in one bus cycle, which needs a device wired for it. No
//! 32X software is known to use any of these.
//!
//! After jgenesis (GPL-3.0), ares (ISC) and Mednafen (GPL-2.0 or later):
//! where they differ, or a game is known to need something, the comment
//! says so. No test ROM has run on it yet, so what the three have wrong is
//! wrong here.

use tessera_core::{StateError, StateReader, StateWriter};

use crate::sh2::{Bus, Cpu};

/// What the chip is wired to. Addresses have 29 bits, and an access is
/// always to a multiple of its size.
pub trait System {
    fn read8(&mut self, addr: u32) -> u8;
    fn read16(&mut self, addr: u32) -> u16;
    fn read32(&mut self, addr: u32) -> u32;
    fn write8(&mut self, addr: u32, value: u8);
    fn write16(&mut self, addr: u32, value: u16);
    fn write32(&mut self, addr: u32, value: u32);
    /// The 16 bytes at `addr`, for the cache.
    fn read_line(&mut self, addr: u32) -> [u32; 4] {
        [0, 4, 8, 12].map(|i| self.read32(addr + i))
    }
    /// The clock cycles its accesses took beyond one each since this was
    /// last asked.
    fn waits(&mut self) -> u32;
    /// The interrupt level on the pins, 0 for none.
    fn interrupt(&mut self) -> u8;
    /// Whether a device asks DMA channel `channel` for a transfer.
    fn dma_request(&mut self, _channel: usize) -> bool {
        false
    }
    /// The channel made one.
    fn dma_done(&mut self, _channel: usize) {}
    /// A byte left on the serial line.
    fn serial_out(&mut self, _byte: u8) {}
}

const ENTRIES: usize = 64;
/// A tag's lowest bit: the line holds something.
const VALID: u32 = 1;

/// Of the cache's lines with one number, the one used last. Another use of
/// it changes nothing, so whoever finds it here needn't look further. It's
/// laid out for `tessera-jit`'s blocks to do so.
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct Last {
    /// Its address's bits 31-10, or [`NO_LINE`].
    pub tag: u32,
    /// Where in the cache's data it is.
    pub at: u32,
    /// A number given to it when its bytes were compared with a block's,
    /// which it has until anything about it changes; 0 for none.
    pub mark: u32,
    pub unused: u32,
}

const NO_LINE: Last = Last { tag: u32::MAX, at: 0, mark: 0, unused: 0 };

/// Four ways of 64 lines of 16 bytes.
#[derive(Debug, Clone)]
struct Cache {
    data: Box<[u8; 4096]>,
    /// By way and line: the address's bits 28-10, and [`VALID`].
    tags: Box<[u32; 4 * ENTRIES]>,
    /// By line, a bit for each two ways: which was used later.
    used: [u8; ENTRIES],
    /// CCR, without the bit that empties the cache.
    control: u8,
    /// By line; not part of a saved state.
    last: Box<[Last; ENTRIES]>,
    marks: u32,
    /// The program wrote one tag in two ways, which only a full search
    /// gets right.
    double: bool,
}

const CACHE_ON: u8 = 1;
const KEEP_CODE: u8 = 2;
const KEEP_DATA: u8 = 4;
const TWO_WAYS: u8 = 8;

impl Cache {
    fn new() -> Self {
        Cache { data: Box::new([0; 4096]), tags: Box::new([0; 4 * ENTRIES]), used: [0; ENTRIES], control: 0, last: Box::new([NO_LINE; ENTRIES]), marks: 0, double: false }
    }

    fn on(&self) -> bool {
        self.control & CACHE_ON != 0
    }

    /// Where in `data` the line with `addr` is, if it's there. All four
    /// ways are looked at even when two are memory: a program empties the
    /// cache first.
    #[inline]
    fn find(&mut self, addr: u32) -> Option<usize> {
        let line = (addr >> 4) as usize % ENTRIES;
        let last = &self.last[line];
        if last.tag == addr >> 10 {
            return Some(last.at as usize);
        }
        let tag = addr & 0x1FFF_FC00 | VALID;
        let way = (0..4).rev().find(|w| self.tags[w * ENTRIES + line] == tag)?;
        self.touch(way, line);
        Some((way * ENTRIES + line) * 16)
    }

    fn touch(&mut self, way: usize, line: usize) {
        // Bits 5 to 0: 1 after 0, 2 after 0, 3 after 0, 2 after 1, 3 after
        // 1, 3 after 2.
        let (keep, set) = [(0b000111, 0), (0b111001, 0b100000), (0b111110, 0b010100), (0b111111, 0b001011)][way];
        self.used[line] = self.used[line] & keep | set;
        let at = way * ENTRIES + line;
        self.last[line] = if self.double { NO_LINE } else { Last { tag: self.tags[at] >> 10, at: at as u32 * 16, ..NO_LINE } };
    }

    /// The bytes at this place in `data` are about to change.
    #[inline]
    fn unmark(&mut self, at: usize) {
        self.last[at >> 4 & (ENTRIES - 1)].mark = 0;
    }

    /// Put a line in place of the one used longest ago, and say where.
    fn fill(&mut self, addr: u32, bytes: [u32; 4]) -> usize {
        let line = (addr >> 4) as usize % ENTRIES;
        let used = self.used[line];
        let way = if self.control & TWO_WAYS != 0 {
            if used & 1 != 0 { 2 } else { 3 }
        } else if used & 0b111000 == 0b111000 {
            0
        } else if used & 0b100110 == 0b000110 {
            1
        } else if used & 0b010101 == 0b000001 {
            2
        } else {
            3
        };
        self.tags[way * ENTRIES + line] = addr & 0x1FFF_FC00 | VALID;
        self.touch(way, line);
        let at = (way * ENTRIES + line) * 16;
        for (i, v) in bytes.into_iter().enumerate() {
            self.data[at + i * 4..at + i * 4 + 4].copy_from_slice(&v.to_be_bytes());
        }
        at
    }

    fn write_control(&mut self, v: u8) {
        self.control = v & 0xCF;
        if v & 0x10 != 0 {
            self.tags.fill(0);
            self.used.fill(0);
            self.last.fill(NO_LINE);
            self.double = false;
        }
    }

    /// Forget one line, in whichever way it is.
    fn purge(&mut self, addr: u32) {
        let line = (addr >> 4) as usize % ENTRIES;
        self.last[line] = NO_LINE;
        for way in 0..4 {
            let tag = &mut self.tags[way * ENTRIES + line];
            if *tag & !VALID == addr & 0x1FFF_FC00 {
                *tag = 0;
            }
        }
    }

    /// The tags, read and written as memory, in the way CCR names.
    fn read_tag(&self, addr: u32) -> u32 {
        let line = (addr >> 4) as usize % ENTRIES;
        let tag = self.tags[(self.control >> 6) as usize * ENTRIES + line];
        tag & !VALID | u32::from(self.used[line]) << 4 | (tag & VALID) << 2
    }

    fn write_tag(&mut self, addr: u32, value: u32) {
        let line = (addr >> 4) as usize % ENTRIES;
        self.tags[(self.control >> 6) as usize * ENTRIES + line] = addr & 0x1FFF_FC00 | addr >> 2 & VALID;
        self.used[line] = (value >> 4 & 0x3F) as u8;
        self.last[line] = NO_LINE;
        self.double |= self.doubled(line);
    }

    /// Whether two ways say they hold the same line.
    fn doubled(&self, line: usize) -> bool {
        let tag = |way: usize| self.tags[way * ENTRIES + line];
        (0..4).any(|a| (0..a).any(|b| tag(a) == tag(b) && tag(a) & VALID != 0))
    }

    fn get<const N: usize>(&self, at: usize) -> [u8; N] {
        self.data[at..at + N].try_into().unwrap()
    }
}

/// The registers, by the low nine bits of their address (from $FFFFFE00).
mod reg {
    pub const SCR: usize = 0x02;
    pub const TDR: usize = 0x03;
    pub const SSR: usize = 0x04;
    pub const RDR: usize = 0x05;
    pub const TIER: usize = 0x10;
    pub const FTCSR: usize = 0x11;
    pub const TCR: usize = 0x16;
    pub const TOCR: usize = 0x17;
    pub const IPRB: usize = 0x60;
    pub const WTCSR: usize = 0x80;
    pub const RSTCSR: usize = 0x83;
    pub const IPRA: usize = 0xE2;
    pub const DVSR: usize = 0x100;
    pub const DVDNT: usize = 0x104;
    pub const DVCR: usize = 0x10B;
    pub const DVDNTH: usize = 0x110;
    pub const DVDNTL: usize = 0x114;
    /// The first DMA channel's; the second's are 16 on.
    pub const SAR: usize = 0x180;
    pub const DAR: usize = 0x184;
    pub const DMA_COUNT: usize = 0x188;
    pub const CHCR: usize = 0x18C;
    pub const DMAOR: usize = 0x1B3;
    pub const BCR1: usize = 0x1E2;
}

// SSR's flags.
const TDRE: u8 = 0x80;
const RDRF: u8 = 0x40;
const ORER: u8 = 0x20;
const TEND: u8 = 0x04;

/// The longest the timers are left alone.
const REST: u64 = 1 << 20;

#[derive(Debug, Clone)]
struct Chip {
    cache: Cache,
    /// The two instructions fetched last, and where from; an odd address
    /// for none.
    fetched: (u32, u32),
    /// Every register that only holds what's written, and most others.
    regs: Box<[u8; 0x200]>,
    /// Clock cycles since the reset, up to this instruction, and those it
    /// spent waiting for the divider.
    clock: u64,
    stalled: u32,
    /// When the timers were last moved on, and when they have to be next.
    synced: u64,
    due: u64,
    /// The interrupt asked for here: its level and vector.
    request: (u8, u8),
    divider_free: u64,
    /// The free-running timer: its count, what it's compared with, the
    /// clock cycles toward the next count and the byte a 16-bit access
    /// keeps between its halves.
    frc: u16,
    ocr: [u16; 2],
    frc_rest: u64,
    half: u8,
    /// The watchdog timer's, and the first bytes of writes to it, which
    /// say what the second is for.
    wtcnt: u8,
    wdt_rest: u64,
    wdt_key: [u8; 2],
    /// The byte going out, and when it's gone.
    sending: Option<(u8, u64)>,
    sent: Option<u8>,
    /// A channel is on, and which one had the last turn.
    dma_on: bool,
    dma_last: usize,
    /// The DMA gave the processor a turn.
    dma_yielded: bool,
    /// Something in here was written or asked for the time since
    /// [`Sh7604::watch`].
    changed: bool,
}

impl Chip {
    fn new(second: bool) -> Self {
        let mut regs = Box::new([0; 0x200]);
        for (at, v) in [(0x01, 0xFF), (reg::TDR, 0xFF), (reg::SSR, TDRE | TEND), (reg::TIER, 1), (reg::TOCR, 0xE0), (reg::WTCSR, 0x18), (reg::RSTCSR, 0x1F)] {
            regs[at] = v;
        }
        // The bus controller's.
        regs[reg::BCR1] = 0x03 | (second as u8) << 7;
        for (at, v) in [(0x1E3, 0xF0), (0x1E7, 0xFC), (0x1EA, 0xAA), (0x1EB, 0xFF)] {
            regs[at] = v;
        }
        Chip {
            cache: Cache::new(),
            fetched: (1, 0),
            regs,
            clock: 0,
            stalled: 0,
            synced: 0,
            due: REST,
            request: (0, 0),
            divider_free: 0,
            frc: 0,
            ocr: [0xFFFF; 2],
            frc_rest: 0,
            half: 0,
            wtcnt: 0,
            wdt_rest: 0,
            wdt_key: [0; 2],
            sending: None,
            sent: None,
            dma_on: false,
            dma_last: 1,
            dma_yielded: false,
            changed: false,
        }
    }

    fn long(&self, at: usize) -> u32 {
        u32::from_be_bytes(self.regs[at..at + 4].try_into().unwrap())
    }

    fn set_long(&mut self, at: usize, v: u32) {
        self.regs[at..at + 4].copy_from_slice(&v.to_be_bytes());
    }

    /// How far the watchdog timer's clock is divided, as a shift.
    fn wdt_shift(&self) -> u32 {
        [1, 6, 7, 8, 9, 10, 12, 13][self.regs[reg::WTCSR] as usize & 7]
    }

    /// The free-running timer's; none when its clock comes from outside.
    fn frt_shift(&self) -> Option<u32> {
        [Some(3), Some(5), Some(7), None][self.regs[reg::TCR] as usize & 3]
    }

    /// Counts until the timer next comes to a value that means something:
    /// one it's compared with, or 0.
    fn counts_to_event(&self) -> u64 {
        let to = |v: u16| u64::from(v.wrapping_sub(self.frc).wrapping_sub(1)) + 1;
        to(self.ocr[0]).min(to(self.ocr[1])).min(to(0))
    }

    /// Move the timers and the serial line on to now.
    fn sync(&mut self) {
        let passed = self.clock - self.synced;
        self.synced = self.clock;
        if let Some(shift) = self.frt_shift() {
            self.frc_rest += passed;
            let mut counts = self.frc_rest >> shift;
            self.frc_rest &= (1 << shift) - 1;
            while counts > 0 {
                let some = counts.min(self.counts_to_event());
                counts -= some;
                self.frc = self.frc.wrapping_add(some as u16);
                let flags = &mut self.regs[reg::FTCSR];
                if self.frc == 0 {
                    *flags |= 2;
                }
                if self.frc == self.ocr[0] {
                    *flags |= 8;
                    // It starts over there and then, as ares and Mednafen
                    // have it.
                    if *flags & 1 != 0 {
                        self.frc = 0;
                    }
                }
                if self.frc == self.ocr[1] {
                    *flags |= 4;
                }
            }
        }
        let control = self.regs[reg::WTCSR];
        if control & 0x20 != 0 {
            self.wdt_rest += passed;
            let counts = self.wdt_rest >> self.wdt_shift();
            self.wdt_rest &= (1 << self.wdt_shift()) - 1;
            let count = u64::from(self.wtcnt) + counts;
            self.wtcnt = count as u8;
            if count > 0xFF {
                // As a timer it says so here, as a watchdog there.
                let at = if control & 0x40 == 0 { reg::WTCSR } else { reg::RSTCSR };
                self.regs[at] |= 0x80;
            }
        }
        if let Some((byte, _)) = self.sending.filter(|s| s.1 <= self.clock) {
            self.sent = Some(byte);
            self.sending = None;
            self.regs[reg::SSR] |= TEND;
            self.send();
        }
    }

    /// Start on the byte in TDR, if there is one and the line is free.
    fn send(&mut self) {
        if self.sending.is_some() || self.regs[reg::SCR] & 0x20 == 0 || self.regs[reg::SSR] & TDRE != 0 {
            return;
        }
        let mode = self.regs[0];
        let bit = (u64::from(self.regs[1]) + 1) << (2 * (mode & 3));
        // Eight bits with their clock, or a start bit, seven or eight,
        // parity and one or two stop bits, at an eighth of the speed.
        let time = if mode & 0x80 != 0 {
            8 * 4 * bit
        } else {
            let bits = 10 - u64::from(mode >> 6 & 1) + u64::from(mode >> 5 & 1) + u64::from(mode >> 3 & 1);
            bits * 32 * bit
        };
        self.sending = Some((self.regs[reg::TDR], self.clock + time));
        self.regs[reg::SSR] = self.regs[reg::SSR] & !TEND | TDRE;
    }

    /// Work out what's asked of the processor, and when to look again:
    /// after anything here changed.
    fn refresh(&mut self) {
        let r = &self.regs;
        let (ipra, iprb) = (r[reg::IPRA], r[reg::IPRB]);
        // A channel asks for as long as it says it's done, as Mednafen has
        // it; jgenesis stops when it's switched off too.
        let done = |at: usize| r[at + 3] & 6 == 6;
        let (scr, ssr) = (r[reg::SCR], r[reg::SSR]);
        let timer = r[reg::TIER] & r[reg::FTCSR];
        // In the order they go when their levels are the same.
        let all = [
            (r[reg::DVCR] & 3 == 3, ipra >> 4, r[0x10F]),
            (done(reg::CHCR), ipra & 15, r[0x1A3]),
            (done(reg::CHCR + 16), ipra & 15, r[0x1AB]),
            (r[reg::WTCSR] & 0xC0 == 0x80, r[0xE3] >> 4, r[0xE4]),
            (scr & 0x40 != 0 && ssr & 0x38 != 0, iprb >> 4, r[0x62]),
            (scr & 0x40 != 0 && ssr & RDRF != 0, iprb >> 4, r[0x63]),
            (scr & 0x80 != 0 && ssr & TDRE != 0, iprb >> 4, r[0x64]),
            (scr & 0x04 != 0 && ssr & TEND != 0, iprb >> 4, r[0x65]),
            (timer & 0x80 != 0, iprb & 15, r[0x66]),
            (timer & 0x0C != 0, iprb & 15, r[0x67]),
            (timer & 0x02 != 0, iprb & 15, r[0x68]),
        ];
        let mut best = (0, 0);
        for (asked, level, vector) in all {
            if asked && level > best.0 {
                best = (level, vector & 0x7F);
            }
        }
        self.request = best;

        let mut due = self.synced + REST;
        if let Some(shift) = self.frt_shift().filter(|_| self.regs[reg::TIER] & 0x0E != 0) {
            due = due.min(self.synced + (self.counts_to_event() << shift) - self.frc_rest);
        }
        if self.regs[reg::WTCSR] & 0x20 != 0 {
            due = due.min(self.synced + ((0x100 - u64::from(self.wtcnt)) << self.wdt_shift()) - self.wdt_rest);
        }
        if let Some((_, at)) = self.sending {
            due = due.min(at);
        }
        self.due = due;
    }

    /// The register at `at`; the divider's answer to $18 and $1C as to $10
    /// and $14 (*Virtua Fighter* reads them there, says jgenesis).
    fn place(&mut self, addr: u32) -> Option<usize> {
        let at = addr.checked_sub(0xFFFF_FE00)? as usize;
        if !(0x100..0x120).contains(&at) {
            return Some(at);
        }
        // It holds the processor up until it's done.
        let now = self.clock + u64::from(self.stalled);
        self.changed |= self.divider_free > now;
        self.stalled += self.divider_free.saturating_sub(now) as u32;
        Some(if at >= 0x118 { at - 8 } else { at })
    }

    fn read_reg<const N: usize>(&mut self, addr: u32) -> [u8; N] {
        let Some(at) = self.place(addr) else { return [0; N] };
        // The timers', which change by themselves and not only when
        // they're due.
        if matches!(at, 0x10..0x20 | 0x80..0x88) || at + N > 0x10 && at < 0x10 {
            self.changed = true;
            self.sync();
        }
        std::array::from_fn(|i| match at + i {
            0x12 => {
                self.half = self.frc as u8;
                (self.frc >> 8) as u8
            }
            0x13 => self.half,
            i @ (0x14 | 0x15) => self.ocr[(self.regs[reg::TOCR] >> 4 & 1) as usize].to_be_bytes()[i & 1],
            0x81 => self.wtcnt,
            0x92 | 0x93 => self.cache.control,
            i => self.regs[i],
        })
    }

    fn write_reg(&mut self, addr: u32, bytes: &[u8]) {
        let Some(at) = self.place(addr) else { return };
        // The break controller's do nothing here, and *After Burner* keeps
        // numbers in them.
        if (0x140..0x180).contains(&at) {
            self.regs[at..at + bytes.len()].copy_from_slice(bytes);
            return;
        }
        self.changed = true;
        self.sync();
        for (i, &v) in bytes.iter().enumerate() {
            self.write_reg8(at + i, v);
        }
        self.dma_on = self.regs[reg::DMAOR] & 7 == 1 && (0..2).any(|c| self.regs[reg::CHCR + 3 + c * 16] & 3 == 1);
        self.refresh();
    }

    fn write_reg8(&mut self, at: usize, v: u8) {
        let old = self.regs[at];
        // A flag is only ever cleared.
        let flags = |of: u8| v & !of | old & v & of;
        match at {
            reg::SCR => {
                self.regs[at] = v;
                if v & 0x20 == 0 {
                    self.regs[reg::SSR] |= TDRE;
                }
            }
            reg::SSR => {
                self.regs[at] = flags(0xF8) & 0xF9 | old & 0x06;
                self.send();
            }
            reg::RDR | 0x18 | 0x19 | 0x61 | 0x69 => {}
            reg::TIER => self.regs[at] = v & 0x8E | 1,
            reg::FTCSR => self.regs[at] = flags(0x8E) & 0x8F,
            0x12 | 0x14 => self.half = v,
            0x13 => self.frc = u16::from_be_bytes([self.half, v]),
            0x15 => self.ocr[(self.regs[reg::TOCR] >> 4 & 1) as usize] = u16::from_be_bytes([self.half, v]),
            reg::TCR => {
                self.regs[at] = v & 0x83;
                self.frc_rest = 0;
            }
            reg::TOCR => self.regs[at] = v & 0x13 | 0xE0,
            0x62..=0x68 | 0xE4 | 0xE5 => self.regs[at] = v & 0x7F,
            0x71 | 0x72 => self.regs[at] = v & 3,
            0x80 | 0x82 => self.wdt_key[at >> 1 & 1] = v,
            0x81 => match self.wdt_key[0] {
                0x5A => self.wtcnt = v,
                0xA5 => {
                    let old = self.regs[reg::WTCSR];
                    self.regs[reg::WTCSR] = v & 0x67 | old & v & 0x80 | 0x18;
                    if v & 0x20 == 0 {
                        self.wtcnt = 0;
                        self.wdt_rest = 0;
                    }
                }
                _ => {}
            },
            reg::RSTCSR => match self.wdt_key[1] {
                0x5A => self.regs[at] = old & 0x80 | v & 0x60 | 0x1F,
                0xA5 => self.regs[at] = old & (v | 0x7F),
                _ => {}
            },
            0x92 | 0x93 => self.cache.write_control(v),
            0xE0 | 0xE1 => self.regs[at] = v & 1,
            0xE3 => self.regs[at] = v & 0xF0,
            0x108..=0x10A | 0x10C..=0x10E => {}
            reg::DVCR => self.regs[at] = v & 3,
            0x107 => {
                self.regs[at] = v;
                let dividend = self.long(reg::DVDNT) as i32;
                self.divide(i64::from(dividend), true);
            }
            0x117 => {
                self.regs[at] = v;
                self.divide((u64::from(self.long(reg::DVDNTH)) << 32 | u64::from(self.long(reg::DVDNTL))) as i64, false);
            }
            // The top byte of a count, and all but the low half of the two
            // channels' control and of what's below: nothing there.
            0x188 | 0x198 | 0x18C | 0x18D | 0x19C | 0x19D | 0x1A0..=0x1A2 | 0x1A8..=0x1AA | 0x1B0..=0x1B2 => {}
            0x18F | 0x19F => self.regs[at] = flags(2),
            reg::DMAOR => self.regs[at] = flags(6) & 0x0F,
            // The bus controller's have a word to open them, which isn't
            // kept.
            0x1E0..=0x1FF if at & 2 == 0 => {}
            reg::BCR1 => self.regs[at] = v & 0x1F | old & 0x80,
            _ => self.regs[at] = v,
        }
    }

    /// Divide by DVSR; `short` for a dividend of 32 bits, whose quotient
    /// always fits. The limits and what's left on passing them are
    /// Mednafen's.
    fn divide(&mut self, dividend: i64, short: bool) {
        let divisor = i64::from(self.long(reg::DVSR) as i32);
        let limit = i32::MAX as u64;
        let fits = |q: &i64| short || q.unsigned_abs() <= limit || (*q == 1 << 31 && divisor < 0 && dividend % divisor == 0);
        let whole = if divisor == 0 { None } else { dividend.checked_div(divisor).filter(fits) };
        let (quotient, rest, time) = match whole {
            Some(q) => (q as u32, (dividend % divisor) as u32, 39),
            None => {
                // It stops after three steps.
                let neg = divisor < 0;
                let mut left = dividend as u64;
                let mut q = dividend < 0;
                for _ in 0..3 {
                    let by = (divisor as u64) << 32;
                    left = if q == neg { left.wrapping_sub(by) } else { left.wrapping_add(by) };
                    q = left >> 63 != 0;
                    left = left << 1 | (q == neg) as u64;
                }
                self.regs[reg::DVCR] |= 1;
                // Without the interrupt, the largest there is instead.
                let q = match self.regs[reg::DVCR] & 2 {
                    0 => 0x7FFF_FFFF + u32::from((dividend < 0) != neg),
                    _ => left as u32,
                };
                (q, (left >> 32) as u32, 6)
            }
        };
        self.set_long(reg::DVDNTH, rest);
        self.set_long(reg::DVDNTL, quotient);
        self.set_long(reg::DVDNT, quotient);
        self.divider_free = self.clock + u64::from(self.stalled) + time;
    }

    /// A channel is on and has been asked for a transfer.
    fn dma_ready(&self, sys: &mut impl System, c: usize) -> bool {
        let control = self.long(reg::CHCR + c * 16);
        let asked = match self.regs[0x71 + c] {
            _ if control & 0x200 != 0 => true,
            1 => self.regs[reg::SSR] & RDRF != 0,
            2 => self.regs[reg::SSR] & TDRE != 0,
            _ => sys.dma_request(c),
        };
        control & 3 == 1 && asked
    }

    /// Make one of the DMA's transfers if it's time for one, and return
    /// the cycles it took. `Err` for an address that doesn't fit its unit.
    fn transfer<S: System>(&mut self, sys: &mut S) -> Option<Result<u32, ()>> {
        // Channel 0 goes first, or whichever didn't last.
        let first = if self.regs[reg::DMAOR] & 8 != 0 { self.dma_last ^ 1 } else { 0 };
        let c = [first, first ^ 1].into_iter().find(|&c| self.dma_ready(sys, c))?;
        let base = c * 16;
        let control = self.long(reg::CHCR + base);
        // Without a burst the processor has every other turn.
        if control & 0x10 == 0 && !std::mem::replace(&mut self.dma_yielded, false) {
            self.dma_yielded = true;
            return None;
        }
        self.dma_last = c;
        let (mut from, mut to) = (self.long(reg::SAR + base), self.long(reg::DAR + base));
        let mut count = self.long(reg::DMA_COUNT + base);
        let unit = control >> 10 & 3;
        let size = [1, 2, 4, 4][unit as usize];
        if (from | to) & (size - 1) != 0 {
            self.regs[reg::DMAOR] |= 4;
            self.dma_on = false;
            return Some(Err(()));
        }
        let moved = |addr: u32, way: u32| match way & 3 {
            1 => addr.wrapping_add(size),
            2 => addr.wrapping_sub(size),
            _ => addr,
        };
        let mut cycles = 0;
        // 16 bytes go as four longs, from one address up whatever is set,
        // and each counts.
        for _ in 0..if unit == 3 { 4 } else { 1 } {
            let mut inside = Inside { chip: self, sys: &mut *sys };
            match size {
                1 => {
                    let v = inside.read8(from | PAST_CACHE);
                    inside.write8(to | PAST_CACHE, v);
                }
                2 => {
                    let v = inside.read16(from | PAST_CACHE);
                    inside.write16(to | PAST_CACHE, v);
                }
                _ => {
                    let v = inside.read32(from | PAST_CACHE);
                    inside.write32(to | PAST_CACHE, v);
                }
            }
            cycles += 2;
            from = if unit == 3 { from.wrapping_add(4) } else { moved(from, control >> 12) };
            to = moved(to, control >> 14);
            count = count.wrapping_sub(1) & 0xFF_FFFF;
            if count == 0 {
                self.regs[reg::CHCR + 3 + base] |= 2;
                break;
            }
        }
        self.set_long(reg::SAR + base, from);
        self.set_long(reg::DAR + base, to);
        self.set_long(reg::DMA_COUNT + base, count);
        // The serial line's flag goes with the byte.
        match self.regs[0x71 + c] {
            1 if control & 0x200 == 0 => self.regs[reg::SSR] &= !RDRF,
            2 if control & 0x200 == 0 => {
                self.regs[reg::SSR] &= !TDRE;
                self.send();
            }
            _ => {}
        }
        self.dma_on = (0..2).any(|c| self.regs[reg::CHCR + 3 + c * 16] & 3 == 1);
        self.refresh();
        sys.dma_done(c);
        Some(Ok(cycles))
    }
}

/// Of an address's top three bits, the one that has it go past the cache.
/// The DMA sees no cache; the registers, all ones, stay where they are.
const PAST_CACHE: u32 = 1 << 29;
const OUTSIDE: u32 = (1 << 29) - 1;

/// The processor's side of the chip.
struct Inside<'a, S> {
    chip: &'a mut Chip,
    sys: &'a mut S,
}

impl<S: System> Inside<'_, S> {
    /// Where the cache has `addr`, reading it in unless `keep` says not to.
    #[inline(always)]
    fn cached(&mut self, addr: u32, keep: u8) -> Option<usize> {
        let cache = &mut self.chip.cache;
        if !cache.on() {
            return None;
        }
        if let Some(at) = cache.find(addr) {
            return Some(at + (addr & 15) as usize);
        }
        if cache.control & keep != 0 {
            return None;
        }
        let line = self.sys.read_line(addr & OUTSIDE & !15);
        Some(cache.fill(addr, line) + (addr & 15) as usize)
    }

    fn read_long(&mut self, addr: u32, keep: u8) -> u32 {
        match addr >> 29 {
            0 => match self.cached(addr, keep) {
                Some(at) => u32::from_be_bytes(self.chip.cache.get(at)),
                None => self.sys.read32(addr),
            },
            1 => self.sys.read32(addr & OUTSIDE),
            // Reads do it too: *FIFA Soccer 96* counts on that, says
            // jgenesis.
            2 => {
                self.chip.changed = true;
                self.chip.cache.purge(addr);
                0
            }
            3 => self.chip.cache.read_tag(addr),
            6 => u32::from_be_bytes(self.chip.cache.get(addr as usize & 0xFFF)),
            7 => u32::from_be_bytes(self.chip.read_reg(addr)),
            _ => 0,
        }
    }
}

impl<S: System> Bus for Inside<'_, S> {
    /// Two instructions are read at a time.
    #[inline(always)]
    fn fetch(&mut self, addr: u32) -> u16 {
        let second = addr & 2 != 0;
        if !second || self.chip.fetched.0 != addr & !3 {
            self.chip.fetched = (addr & !3, self.read_long(addr & !3, KEEP_CODE));
        }
        let both = self.chip.fetched.1;
        if second { both as u16 } else { (both >> 16) as u16 }
    }

    #[inline]
    fn read8(&mut self, addr: u32) -> u8 {
        match addr >> 29 {
            0 => match self.cached(addr, KEEP_DATA) {
                Some(at) => self.chip.cache.data[at],
                None => self.sys.read8(addr),
            },
            1 => self.sys.read8(addr & OUTSIDE),
            6 => self.chip.cache.data[addr as usize & 0xFFF],
            7 => self.chip.read_reg::<1>(addr)[0],
            _ => self.read_long(addr & !3, KEEP_DATA).to_be_bytes()[addr as usize & 3],
        }
    }

    #[inline]
    fn read16(&mut self, addr: u32) -> u16 {
        match addr >> 29 {
            0 => match self.cached(addr, KEEP_DATA) {
                Some(at) => u16::from_be_bytes(self.chip.cache.get(at)),
                None => self.sys.read16(addr),
            },
            1 => self.sys.read16(addr & OUTSIDE),
            6 => u16::from_be_bytes(self.chip.cache.get(addr as usize & 0xFFF)),
            7 => u16::from_be_bytes(self.chip.read_reg(addr)),
            _ => (self.read_long(addr & !3, KEEP_DATA) >> (16 - (addr & 2) * 8)) as u16,
        }
    }

    #[inline]
    fn read32(&mut self, addr: u32) -> u32 {
        self.read_long(addr, KEEP_DATA)
    }

    #[inline]
    fn write8(&mut self, addr: u32, value: u8) {
        if !self.write_inside(addr, &[value]) {
            self.sys.write8(addr & OUTSIDE, value);
        }
    }

    #[inline]
    fn write16(&mut self, addr: u32, value: u16) {
        if !self.write_inside(addr, &value.to_be_bytes()) {
            self.sys.write16(addr & OUTSIDE, value);
        }
    }

    #[inline]
    fn write32(&mut self, addr: u32, value: u32) {
        if addr >> 29 == 3 {
            self.chip.changed = true;
            self.chip.cache.write_tag(addr, value);
        } else if !self.write_inside(addr, &value.to_be_bytes()) {
            self.sys.write32(addr & OUTSIDE, value);
        }
    }

    fn read8_locked(&mut self, addr: u32) -> u8 {
        match addr >> 29 {
            0 => self.sys.read8(addr),
            _ => self.read8(addr),
        }
    }
}

impl<S> Inside<'_, S> {
    /// Write what's on the chip, and say whether that was all. A write to
    /// memory goes there whether or not the cache has the line, and only
    /// changes a line that's there. *WWF Raw* and *Pitfall* write where
    /// there is no memory and read it back from the cache, says jgenesis.
    #[inline(always)]
    fn write_inside(&mut self, addr: u32, bytes: &[u8]) -> bool {
        match addr >> 29 {
            0 => {
                if self.chip.cache.on()
                    && let Some(at) = self.chip.cache.find(addr)
                {
                    let at = at + (addr & 15) as usize;
                    self.chip.cache.unmark(at);
                    self.chip.cache.data[at..at + bytes.len()].copy_from_slice(bytes);
                }
                return false;
            }
            1 => return false,
            2 => {
                self.chip.changed = true;
                self.chip.cache.purge(addr);
            }
            6 => {
                self.chip.changed = true;
                let at = addr as usize & 0xFFF;
                self.chip.cache.unmark(at);
                self.chip.cache.data[at..at + bytes.len()].copy_from_slice(bytes);
            }
            7 => self.chip.write_reg(addr, bytes),
            _ => {}
        }
        true
    }
}

/// The whole chip.
#[derive(Debug, Clone)]
pub struct Sh7604 {
    pub cpu: Cpu,
    chip: Chip,
}

impl Sh7604 {
    /// `second` for the one of a pair that is wired to give way on their
    /// bus, which it can read in a register. [`Sh7604::reset`] starts it.
    pub fn new(second: bool) -> Self {
        Sh7604 { cpu: Cpu::default(), chip: Chip::new(second) }
    }

    /// Everything as after power came on, but for the general registers.
    pub fn reset(&mut self, sys: &mut impl System) {
        self.chip = Chip::new(self.chip.regs[reg::BCR1] & 0x80 != 0);
        self.cpu.reset(&mut Inside { chip: &mut self.chip, sys });
        // How long it takes isn't known.
        sys.waits();
    }

    /// Take an interrupt, make a DMA's transfer or run an instruction, and
    /// return the clock cycles it took.
    #[inline]
    pub fn step(&mut self, sys: &mut impl System) -> u32 {
        let cycles = self.act(sys) + sys.waits() + std::mem::take(&mut self.chip.stalled);
        self.chip.clock += u64::from(cycles);
        self.look(sys);
        cycles
    }

    /// Move the timers on if it's time to.
    #[inline(always)]
    fn look(&mut self, sys: &mut impl System) {
        if self.chip.clock >= self.chip.due {
            self.chip.sync();
            self.chip.refresh();
            if let Some(byte) = self.chip.sent.take() {
                sys.serial_out(byte);
            }
        }
    }

    #[inline(always)]
    fn act(&mut self, sys: &mut impl System) -> u32 {
        if self.chip.dma_on
            && let Some(done) = self.chip.transfer(sys)
        {
            return done.unwrap_or_else(|()| {
                self.cpu.dma_address_error();
                1
            });
        }
        let (outside, own) = (sys.interrupt(), self.chip.request);
        let mut inside = Inside { chip: &mut self.chip, sys };
        if outside.max(own.0) != 0 && self.cpu.accepts(outside.max(own.0)) {
            // The pins go first, and their vectors are two levels each.
            let (level, vector) = if outside >= own.0 { (outside, 64 + outside / 2) } else { own };
            return self.cpu.interrupt(&mut inside, level, vector);
        }
        self.cpu.step(&mut inside)
    }

    /// Write to its registers as its own program would, before that
    /// starts: a boot ROM's work for a machine without one.
    pub fn write(&mut self, sys: &mut impl System, addr: u32, bytes: &[u8]) {
        Inside { chip: &mut self.chip, sys }.write_inside(addr, bytes);
    }

    /// A byte came in on the serial line.
    pub fn serial_in(&mut self, byte: u8) {
        if self.chip.regs[reg::SCR] & 0x10 == 0 {
            return;
        }
        if self.chip.regs[reg::SSR] & RDRF != 0 {
            self.chip.regs[reg::SSR] |= ORER;
        } else {
            self.chip.regs[reg::RDR] = byte;
            self.chip.regs[reg::SSR] |= RDRF;
        }
        self.chip.refresh();
    }

    // ----- for whoever skips a loop that only waits ---------------------------

    /// Take note of what changes in here from now on.
    pub fn watch(&mut self) {
        self.chip.changed = false;
    }

    /// Something did, apart from the cache's lines, or depends on when it's
    /// read.
    pub fn changed(&self) -> bool {
        self.chip.changed
    }

    /// Which way of each of the cache's lines was used later.
    pub fn lines_used(&self) -> &[u8] {
        &self.chip.cache.used
    }

    /// The two instructions fetched last, and where from.
    pub fn fetched(&self) -> (u32, u32) {
        self.chip.fetched
    }

    /// The cycles to go until something may happen in here, if the
    /// processor only waits: none if there is an interrupt to take or a
    /// transfer to make.
    pub fn rest(&self, sys: &mut impl System) -> u64 {
        let asked = u32::from(sys.interrupt().max(self.chip.request.0));
        if asked > self.cpu.sr >> 4 & 15 || self.chip.dma_on && (0..2).any(|c| self.chip.dma_ready(sys, c)) {
            return 0;
        }
        self.chip.due - self.chip.clock
    }

    /// So many cycles on, fewer than [`Sh7604::rest`], the processor is
    /// like this.
    pub fn pass(&mut self, cpu: &Cpu, fetched: (u32, u32), cycles: u64) {
        self.cpu.clone_from(cpu);
        self.chip.fetched = fetched;
        self.chip.clock += cycles;
    }

    // ----- for the recompiler (`tessera_jit::sh2`) ----------------------------

    /// Whether the next instruction is an ordinary one through the cache.
    pub fn plain(&self) -> bool {
        let c = &self.cpu;
        self.chip.cache.on() && !self.chip.cache.double && c.pc >> 29 == 0 && c.pc & 1 == 0 && !(c.delay || c.asleep) && c.fault == 0
    }

    /// The cache's data and [`Last`] lines, which stay where they are.
    pub fn cache(&mut self) -> (*mut u8, *mut Last) {
        (self.chip.cache.data.as_mut_ptr(), self.chip.cache.last.as_mut_ptr())
    }

    /// The long the cache has at `addr`, without using it.
    pub fn peek(&self, addr: u32) -> Option<u32> {
        let cache = &self.chip.cache;
        let line = (addr >> 4) as usize % ENTRIES;
        let way = (0..4).rev().find(|w| cache.tags[w * ENTRIES + line] == addr & 0x1FFF_FC00 | VALID)?;
        Some(u32::from_be_bytes(cache.get((way * ENTRIES + line) * 16 + (addr & 12) as usize)))
    }

    /// Use the line at `addr` as a fetch does, if the cache has it: its
    /// bytes and its mark.
    pub fn use_line(&mut self, addr: u32) -> Option<(u128, u32)> {
        let cache = &mut self.chip.cache;
        let at = cache.find(addr)?;
        let last = &mut cache.last[(addr >> 4) as usize % ENTRIES];
        if last.mark == 0 {
            cache.marks = (cache.marks + 1) % (u32::MAX - 1);
            last.mark = cache.marks + 1;
        }
        Some((u128::from_be_bytes(cache.data[at..at + 16].try_into().unwrap()), last.mark))
    }

    /// So many cycles on, with these two instructions fetched last, and
    /// then what [`Sh7604::step`] does after one.
    pub fn ran(&mut self, sys: &mut impl System, fetched: (u32, u32), cycles: u64) {
        self.chip.fetched = fetched;
        self.chip.clock += cycles;
        self.look(sys);
    }

    /// Read `size` bytes of memory as an instruction does.
    pub fn load(&mut self, sys: &mut impl System, addr: u32, size: usize) -> u32 {
        let mut inside = Inside { chip: &mut self.chip, sys };
        match size {
            1 => inside.read8(addr).into(),
            2 => inside.read16(addr).into(),
            _ => inside.read32(addr),
        }
    }

    /// Write them.
    pub fn store(&mut self, sys: &mut impl System, addr: u32, size: usize, value: u32) {
        let mut inside = Inside { chip: &mut self.chip, sys };
        match size {
            1 => inside.write8(addr, value as u8),
            2 => inside.write16(addr, value as u16),
            _ => inside.write32(addr, value),
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.section(*b"SH76", 1);
        self.cpu.save_state(w);
        // The timers are moved on only when they're looked at, which must
        // not show.
        let mut c = self.chip.clone();
        c.sync();
        w.bytes(&c.cache.data[..]);
        for &tag in c.cache.tags.iter() {
            w.u32(tag);
        }
        w.bytes(&c.cache.used);
        w.u8(c.cache.control);
        w.u32(c.fetched.0);
        w.u32(c.fetched.1);
        w.bytes(&c.regs[..]);
        for v in [c.clock, c.synced, c.divider_free, c.frc_rest, c.wdt_rest] {
            w.u64(v);
        }
        for v in [c.frc, c.ocr[0], c.ocr[1]] {
            w.u16(v);
        }
        for v in [c.half, c.wtcnt, c.wdt_key[0], c.wdt_key[1], c.dma_last as u8] {
            w.u8(v);
        }
        let (byte, at) = c.sending.unwrap_or_default();
        w.bool(c.sending.is_some());
        w.u8(byte);
        w.u64(at);
        w.bool(c.dma_on);
        w.bool(c.dma_yielded);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.section(*b"SH76")?;
        self.cpu.load_state(r)?;
        let c = &mut self.chip;
        r.bytes_into(&mut c.cache.data[..])?;
        for tag in c.cache.tags.iter_mut() {
            *tag = r.u32()?;
        }
        r.bytes_into(&mut c.cache.used)?;
        c.cache.control = r.u8()?;
        c.cache.last.fill(NO_LINE);
        c.cache.double = (0..ENTRIES).any(|line| c.cache.doubled(line));
        c.fetched = (r.u32()?, r.u32()?);
        r.bytes_into(&mut c.regs[..])?;
        for v in [&mut c.clock, &mut c.synced, &mut c.divider_free, &mut c.frc_rest, &mut c.wdt_rest] {
            *v = r.u64()?;
        }
        c.frc = r.u16()?;
        c.ocr = [r.u16()?, r.u16()?];
        c.half = r.u8()?;
        c.wtcnt = r.u8()?;
        c.wdt_key = [r.u8()?, r.u8()?];
        c.dma_last = (r.u8()? & 1) as usize;
        let sending = r.bool()?;
        let byte = (r.u8()?, r.u64()?);
        c.sending = sending.then_some(byte);
        c.dma_on = r.bool()?;
        c.dma_yielded = r.bool()?;
        c.stalled = 0;
        c.sent = None;
        // A state's times are the chip's own, so none can be ahead of now.
        c.synced = c.synced.min(c.clock);
        c.refresh();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1 MB of memory, all the way up, with a wait on every access.
    struct Board {
        ram: Vec<u8>,
        waits: u32,
        lines: u32,
        level: u8,
        asks: [u32; 2],
        out: Vec<u8>,
    }

    impl System for Board {
        fn read8(&mut self, addr: u32) -> u8 {
            self.waits += 1;
            self.ram[addr as usize & 0xF_FFFF]
        }
        fn read16(&mut self, addr: u32) -> u16 {
            self.waits += 1;
            let at = addr as usize & 0xF_FFFF;
            u16::from_be_bytes(self.ram[at..at + 2].try_into().unwrap())
        }
        fn read32(&mut self, addr: u32) -> u32 {
            self.waits += 1;
            let at = addr as usize & 0xF_FFFF;
            u32::from_be_bytes(self.ram[at..at + 4].try_into().unwrap())
        }
        fn write8(&mut self, addr: u32, value: u8) {
            self.ram[addr as usize & 0xF_FFFF] = value;
        }
        fn write16(&mut self, addr: u32, value: u16) {
            let at = addr as usize & 0xF_FFFF;
            self.ram[at..at + 2].copy_from_slice(&value.to_be_bytes());
        }
        fn write32(&mut self, addr: u32, value: u32) {
            let at = addr as usize & 0xF_FFFF;
            self.ram[at..at + 4].copy_from_slice(&value.to_be_bytes());
        }
        fn read_line(&mut self, addr: u32) -> [u32; 4] {
            assert_eq!(addr & 15, 0);
            self.lines += 1;
            [0, 4, 8, 12].map(|i| self.read32(addr + i))
        }
        fn waits(&mut self) -> u32 {
            std::mem::take(&mut self.waits)
        }
        fn interrupt(&mut self) -> u8 {
            self.level
        }
        fn dma_request(&mut self, channel: usize) -> bool {
            self.asks[channel] > 0
        }
        fn dma_done(&mut self, channel: usize) {
            self.asks[channel] = self.asks[channel].saturating_sub(1);
        }
        fn serial_out(&mut self, byte: u8) {
            self.out.push(byte);
        }
    }

    /// A chip in a loop of NOPs at 0x1000 with every interrupt let in, and
    /// vector v's routine, a loop too, at 0x2000 + 16v.
    fn start() -> (Sh7604, Board) {
        let mut b = Board { ram: vec![0; 0x10_0000], waits: 0, lines: 0, level: 0, asks: [0; 2], out: Vec::new() };
        for v in 0..256 {
            b.write32(v * 4, 0x2000 + v * 16);
        }
        b.write32(0, 0x1000);
        b.write32(4, 0x8000);
        // NOP, BRA to it, NOP
        for at in std::iter::once(0x1000).chain((0..256).map(|v| 0x2000 + v * 16)) {
            for (i, op) in [0x0009, 0xAFFD, 0x0009].into_iter().enumerate() {
                b.write16(at + i as u32 * 2, op);
            }
        }
        let mut sh = Sh7604::new(false);
        sh.reset(&mut b);
        sh.cpu.sr = 0;
        (sh, b)
    }

    fn inside<'a>(sh: &'a mut Sh7604, b: &'a mut Board) -> Inside<'a, Board> {
        Inside { chip: &mut sh.chip, sys: b }
    }

    fn put(sh: &mut Sh7604, b: &mut Board, writes: &[(u32, u32)]) {
        for &(addr, v) in writes {
            inside(sh, b).write32(addr, v);
        }
    }

    /// Which vector's routine it's in after `cycles` more.
    fn after(sh: &mut Sh7604, b: &mut Board, cycles: u64) -> Option<u32> {
        let until = sh.chip.clock + cycles;
        while sh.chip.clock < until {
            sh.step(b);
        }
        (sh.cpu.pc >= 0x2000).then(|| (sh.cpu.pc - 0x2000) / 16)
    }

    #[test]
    fn the_cache_keeps_the_four_lines_used_last() {
        let (mut sh, mut b) = start();
        // Five addresses that share a line.
        for i in 0..5 {
            b.write32(0x1_0000 + i * 0x400, 100 + i);
        }
        let mut m = inside(&mut sh, &mut b);
        m.write8(0xFFFF_FE92, 0x11);
        assert_eq!(m.read8(0xFFFF_FE92), 1);
        for i in 0..4 {
            assert_eq!(m.read32(0x1_0000 + i * 0x400), 100 + i);
        }
        assert_eq!((m.read32(0x1_0000), m.sys.lines), (100, 4));
        // The fifth takes the place of the second, which is now the oldest.
        m.read32(0x1_1000);
        m.read32(0x1_0000);
        assert_eq!(m.sys.lines, 5);
        m.read32(0x1_0400);
        assert_eq!(m.sys.lines, 6);

        // A write goes to memory and to the line, but brings none in.
        m.write16(0x1_0402, 0xABCD);
        m.write8(0x1_4000, 7);
        assert_eq!((m.sys.ram[0x1_0402], m.sys.ram[0x1_4000], m.sys.lines), (0xAB, 7, 6));
        assert_eq!((m.read32(0x1_0400), m.read8(0x1_0403)), (0xABCD, 0xCD));
        // What another writes isn't seen but past the cache, until the
        // line is purged.
        m.sys.write32(0x1_0400, 55);
        assert_eq!((m.read32(0x1_0400), m.read32(0x2001_0400)), (0xABCD, 55));
        assert_eq!(m.read8_locked(0x1_0403), 55);
        m.write32(0x4001_0400, 0);
        assert_eq!((m.read32(0x1_0400), m.sys.lines), (55, 7));
        // Data can be kept from replacing anything, and then isn't cached.
        m.write8(0xFFFF_FE92, 0x15);
        m.read32(0x1_0000);
        assert_eq!((m.read32(0x1_0000), m.sys.lines), (100, 7));
    }

    #[test]
    fn half_the_cache_as_memory() {
        let (mut sh, mut b) = start();
        let mut m = inside(&mut sh, &mut b);
        m.write8(0xFFFF_FE92, 0x19);
        for at in (0..0x800).step_by(4) {
            m.write32(0xC000_0000 + at, at);
        }
        for at in (0..0x4000).step_by(16) {
            m.read32(0x1_0000 + at);
        }
        assert!((0..0x800).step_by(4).all(|at| m.read32(0xC000_0000 + at) == at));
        assert_eq!((m.read16(0xC000_0126), m.read8(0xC000_0127)), (0x0124, 0x24));
        // Its tags, in the way the control register names.
        m.read32(0x1_2340);
        let tags = [0xC9, 0x89].map(|control| {
            m.write8(0xFFFF_FE92, control);
            m.read32(0x6000_0340) & 0x1FFF_FC04
        });
        assert!(tags.contains(&0x1_2004), "{tags:X?}");
        m.write32(0x6005_6344, 0x3F0);
        assert_eq!(m.read32(0x6000_0340), 0x5_6000 | 0x3F0 | 4);
    }

    #[test]
    fn running_from_the_cache_costs_one_read() {
        let (mut sh, mut b) = start();
        inside(&mut sh, &mut b).write8(0xFFFF_FE92, 1);
        after(&mut sh, &mut b, 100);
        assert_eq!(b.lines, 1);
        // Two instructions a read, without it.
        let (mut sh, mut b) = start();
        assert_eq!([1, 2, 3, 4].map(|_| sh.step(&mut b)), [2, 2, 2, 2]);
    }

    #[test]
    fn dividing() {
        let (mut sh, mut b) = start();
        let mut m = inside(&mut sh, &mut b);
        // By 32 bits: DVSR, DVDNT.
        m.write32(0xFFFF_FF00, -7i32 as u32);
        m.write32(0xFFFF_FF04, 100);
        assert_eq!((m.read32(0xFFFF_FF04) as i32, m.read32(0xFFFF_FF10) as i32), (-14, 2));
        // The first of them waited for it, and the second no more.
        assert_eq!(m.chip.stalled, 39);
        // 64 bits by 32, read back at the other addresses.
        m.write32(0xFFFF_FF00, 0x1_0000);
        m.write32(0xFFFF_FF10, 0x12);
        m.write32(0xFFFF_FF14, 0x3456_789A);
        assert_eq!((m.read32(0xFFFF_FF1C), m.read32(0xFFFF_FF18), m.read32(0xFFFF_FF08)), (0x12_3456, 0x789A, 0));
        // Too large, and by nothing.
        for (high, low, by, want) in [(0x1_0000, 0, 1, 0x7FFF_FFFF), (0x8000_0000, 0, -1i32 as u32, 0x7FFF_FFFF), (0x8000_0000, 0, 1, 0x8000_0000), (0, 5, 0, 0x7FFF_FFFF), (0xFFFF_FFFF, 5, 0, 0x8000_0000u32)] {
            m.write32(0xFFFF_FF08, 0);
            m.write32(0xFFFF_FF00, by);
            m.write32(0xFFFF_FF10, high);
            m.write32(0xFFFF_FF14, low);
            assert_eq!((m.read32(0xFFFF_FF14), m.read32(0xFFFF_FF08)), (want, 1), "{high:X} {by:X}");
        }
        // The one that is too large by nothing but its sign.
        for (high, low, by, rest) in [(0xFFFF_FFFF, 0x8000_0000, -1i32 as u32, 0), (0xFFFF_FFFF, 0, 2, 0xFFFF_FFFC)] {
            m.write32(0xFFFF_FF08, 0);
            m.write32(0xFFFF_FF00, by);
            m.write32(0xFFFF_FF10, high);
            m.write32(0xFFFF_FF14, low);
            assert_eq!((m.read32(0xFFFF_FF14), m.read32(0xFFFF_FF10), m.read32(0xFFFF_FF08)), (0x8000_0000, rest, (by == 2) as u32), "{by:X}");
        }
        m.write32(0xFFFF_FF08, 0);
        m.write32(0xFFFF_FF00, -1i32 as u32);
        m.write32(0xFFFF_FF04, 0x8000_0000);
        assert_eq!((m.read32(0xFFFF_FF04), m.read32(0xFFFF_FF10), m.read32(0xFFFF_FF08)), (0x8000_0000, 0, 0));
        // It can ask for an interrupt then: level 5, vector 100.
        put(&mut sh, &mut b, &[(0xFFFF_FF08, 2), (0xFFFF_FF0C, 100), (0xFFFF_FF00, 0)]);
        inside(&mut sh, &mut b).write16(0xFFFF_FEE2, 0x5000);
        assert_eq!(after(&mut sh, &mut b, 50), None);
        put(&mut sh, &mut b, &[(0xFFFF_FF04, 1)]);
        assert_eq!((after(&mut sh, &mut b, 50), sh.cpu.sr), (Some(100), 0x50));
    }

    #[test]
    fn dma_all_at_once_and_a_turn_at_a_time() {
        for (control, count) in [(0x5210u32, 64), (0x5610, 32), (0x5A10, 16), (0x5E10, 16), (0x5A00, 16)] {
            let (mut sh, mut b) = start();
            for i in 0..64 {
                b.ram[0x3_0000 + i] = i as u8 + 1;
            }
            // SAR, DAR, TCR, the vector, CHCR, DMAOR
            put(&mut sh, &mut b, &[(0xFFFF_FF80, 0x3_0000), (0xFFFF_FF84, 0x4_0000), (0xFFFF_FF88, count), (0xFFFF_FFA0, 72), (0xFFFF_FF8C, control | 5), (0xFFFF_FFB0, 1)]);
            inside(&mut sh, &mut b).write16(0xFFFF_FEE2, 0x0300);
            sh.step(&mut b);
            sh.step(&mut b);
            // The processor stands still for a burst.
            assert_eq!(sh.cpu.pc == 0x1000, control & 0x10 != 0, "{control:X}");
            assert_eq!(after(&mut sh, &mut b, 400), Some(72), "{control:X}");
            assert_eq!(b.ram[0x4_0000..0x4_0041], [&b.ram[0x3_0000..0x3_0040], &[0]].concat());
            let mut m = inside(&mut sh, &mut b);
            assert_eq!([0xFFFF_FF80, 0xFFFF_FF84, 0xFFFF_FF88, 0xFFFF_FF8C].map(|a| m.read32(a)), [0x3_0040, 0x4_0040, 0, control | 7]);
            // Its flag is cleared by a write, and never set by one.
            m.write32(0xFFFF_FF8C, control | 4);
            m.write32(0xFFFF_FF8C, control | 6);
            assert_eq!((m.read32(0xFFFF_FF8C), m.chip.request), (control | 4, (0, 0)));
        }
    }

    #[test]
    fn dma_when_a_device_asks() {
        let (mut sh, mut b) = start();
        for i in 0..8 {
            b.write16(0x3_0000 + i * 2, 0x100 + i as u16);
        }
        // Channel 1, words, to one address.
        put(&mut sh, &mut b, &[(0xFFFF_FF90, 0x3_0000), (0xFFFF_FF94, 0x4_0000), (0xFFFF_FF98, 8), (0xFFFF_FF9C, 0x1401), (0xFFFF_FFB0, 1)]);
        after(&mut sh, &mut b, 100);
        assert_eq!(b.read16(0x4_0000), 0);
        b.asks[1] = 3;
        after(&mut sh, &mut b, 100);
        assert_eq!((b.read16(0x4_0000), inside(&mut sh, &mut b).read32(0xFFFF_FF98)), (0x102, 5));
        // An odd address for a word is an error of its own.
        put(&mut sh, &mut b, &[(0xFFFF_FF94, 0x4_0001)]);
        b.asks[1] = 1;
        assert_eq!(after(&mut sh, &mut b, 40), Some(10));
        assert_eq!(inside(&mut sh, &mut b).read32(0xFFFF_FFB0), 5);
    }

    #[test]
    fn the_free_running_timer() {
        let (mut sh, mut b) = start();
        let mut m = inside(&mut sh, &mut b);
        // Compare with 100 and start over there, ask at level 4, vector 80;
        // a count is 32 cycles.
        m.write16(0xFFFF_FE60, 0x0400);
        m.write16(0xFFFF_FE66, 80);
        m.write8(0xFFFF_FE16, 1);
        m.write16(0xFFFF_FE14, 100);
        m.write8(0xFFFF_FE17, 0x10);
        m.write16(0xFFFF_FE14, 0x1234);
        m.write8(0xFFFF_FE17, 0);
        assert_eq!((m.read16(0xFFFF_FE14), m.read8(0xFFFF_FE17)), (100, 0xE0));
        m.write8(0xFFFF_FE11, 1);
        m.write16(0xFFFF_FE12, 0);
        m.write8(0xFFFF_FE10, 8);
        assert_eq!(after(&mut sh, &mut b, 50 * 32), None);
        assert_eq!(inside(&mut sh, &mut b).read16(0xFFFF_FE12), 50);
        assert_eq!(after(&mut sh, &mut b, 50 * 32 - 8), None);
        assert_eq!(after(&mut sh, &mut b, 24), Some(80));
        let mut m = inside(&mut sh, &mut b);
        assert_eq!((m.read8(0xFFFF_FE11), m.read16(0xFFFF_FE12)), (9, 0));
        m.write8(0xFFFF_FE11, 1);
        assert_eq!(m.chip.request, (0, 0));
        // And once more, exactly a hundred counts on.
        sh.cpu.jump(0x1000);
        sh.cpu.sr = 0;
        assert_eq!(after(&mut sh, &mut b, 99 * 32 - 40), None);
        assert_eq!(after(&mut sh, &mut b, 80), Some(80));
        // Over the top, looked at only later: both flags.
        let mut m = inside(&mut sh, &mut b);
        m.write8(0xFFFF_FE10, 0);
        m.write8(0xFFFF_FE11, 0);
        m.write16(0xFFFF_FE12, 0xFFF0);
        after(&mut sh, &mut b, 0x20 * 32);
        let mut m = inside(&mut sh, &mut b);
        assert_eq!((m.read8(0xFFFF_FE11), m.read16(0xFFFF_FE12)), (2, 0x10));
    }

    #[test]
    fn the_watchdog_as_a_timer() {
        let (mut sh, mut b) = start();
        let mut m = inside(&mut sh, &mut b);
        // Level 7, vector 90; from 0xF0, a count each 64 cycles.
        m.write16(0xFFFF_FEE2, 0x0070);
        m.write16(0xFFFF_FEE4, 90 << 8);
        m.write16(0xFFFF_FE80, 0xA521);
        m.write16(0xFFFF_FE80, 0x5AF0);
        m.write16(0xFFFF_FE80, 0x1200);
        assert_eq!(after(&mut sh, &mut b, 15 * 64), None);
        assert_eq!(inside(&mut sh, &mut b).read16(0xFFFF_FE80), 0x39FF);
        assert_eq!(after(&mut sh, &mut b, 80), Some(90));
        let mut m = inside(&mut sh, &mut b);
        assert_eq!(m.read16(0xFFFF_FE80), 0xB900);
        m.write16(0xFFFF_FE80, 0xA521);
        assert_eq!((m.read8(0xFFFF_FE80), m.chip.request), (0x39, (0, 0)));
        // Off, it stands at nothing.
        m.write16(0xFFFF_FE80, 0x5A44);
        m.write16(0xFFFF_FE80, 0xA501);
        assert_eq!(m.read8(0xFFFF_FE81), 0);
    }

    #[test]
    fn a_byte_down_the_serial_line() {
        let (mut sh, mut b) = start();
        let mut m = inside(&mut sh, &mut b);
        // With a clock, the shortest bit (4 cycles); send and receive.
        m.write16(0xFFFF_FE00, 0x8000);
        m.write8(0xFFFF_FE02, 0x70);
        m.write16(0xFFFF_FE60, 0x2000);
        m.write16(0xFFFF_FE62, 95);
        assert_eq!(m.read8(0xFFFF_FE04), 0x84);
        m.write8(0xFFFF_FE03, 0x5A);
        m.write8(0xFFFF_FE04, 0);
        // It's on its way, and there's room for another.
        assert_eq!(m.read8(0xFFFF_FE04), 0x80);
        m.write8(0xFFFF_FE03, 0xA5);
        m.write8(0xFFFF_FE04, 0);
        after(&mut sh, &mut b, 40);
        assert_eq!(b.out, [0x5A]);
        after(&mut sh, &mut b, 40);
        assert_eq!(b.out, [0x5A, 0xA5]);
        assert_eq!(inside(&mut sh, &mut b).read8(0xFFFF_FE04), 0x84);
        sh.serial_in(0x77);
        assert_eq!(after(&mut sh, &mut b, 20), Some(95));
        assert_eq!(inside(&mut sh, &mut b).read16(0xFFFF_FE04), 0xC477);
        // One more before that's read is lost.
        sh.serial_in(0x78);
        assert_eq!(inside(&mut sh, &mut b).read16(0xFFFF_FE04), 0xE477);
    }

    #[test]
    fn the_pins_go_before_the_chips_own() {
        let (mut sh, mut b) = start();
        // The divider asks at 8, and so do the pins.
        put(&mut sh, &mut b, &[(0xFFFF_FF0C, 100), (0xFFFF_FF08, 3)]);
        inside(&mut sh, &mut b).write16(0xFFFF_FEE2, 0x8000);
        b.level = 8;
        sh.step(&mut b);
        assert_eq!((sh.cpu.pc, sh.cpu.sr), (0x2000 + 68 * 16, 0x80));
        // 12 gets in over it, and 8 doesn't.
        after(&mut sh, &mut b, 20);
        assert_eq!(sh.cpu.sr, 0x80);
        b.level = 12;
        assert_eq!(after(&mut sh, &mut b, 20), Some(70));
    }

    #[test]
    fn a_state_goes_on_the_same() {
        let (mut sh, mut b) = start();
        let mut m = inside(&mut sh, &mut b);
        m.write8(0xFFFF_FE92, 1);
        m.write16(0xFFFF_FE60, 0x0400);
        m.write16(0xFFFF_FE66, 80);
        m.write16(0xFFFF_FE14, 700);
        m.write8(0xFFFF_FE10, 8);
        put(&mut sh, &mut b, &[(0xFFFF_FF80, 0x1000), (0xFFFF_FF84, 0x4_0000), (0xFFFF_FF88, 900), (0xFFFF_FF8C, 0x5A01), (0xFFFF_FFB0, 1)]);
        after(&mut sh, &mut b, 500);
        let state = |sh: &Sh7604| {
            let mut w = StateWriter::new();
            sh.save_state(&mut w);
            w.into_bytes()
        };
        let kept = state(&sh);
        let ram = b.ram.clone();
        assert_eq!(after(&mut sh, &mut b, 9000), Some(80));
        let mut other = Sh7604::new(true);
        other.load_state(&mut StateReader::new(&kept)).unwrap();
        let mut b2 = Board { ram, waits: 0, lines: 0, level: 0, asks: [0; 2], out: Vec::new() };
        after(&mut other, &mut b2, 9000);
        assert_eq!((state(&other), b2.ram), (state(&sh), b.ram));
    }

    #[test]
    fn the_second_of_a_pair_knows_it() {
        for second in [false, true] {
            let (_, mut b) = start();
            let mut sh = Sh7604::new(second);
            sh.reset(&mut b);
            put(&mut sh, &mut b, &[(0xFFFF_FFE0, 0xA55A_00A8)]);
            assert_eq!(inside(&mut sh, &mut b).read32(0xFFFF_FFE0), (second as u32) << 15 | 0xA8);
        }
    }
}
