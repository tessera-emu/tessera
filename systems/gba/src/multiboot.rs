//! Multiboot for the machine's own BIOS: one cartridge's game sent down
//! the link cable to machines that have none.
//!
//! Both ends are here. A game calls `SWI 0x25` once it has found the
//! others and sent them its header, and the BIOS sends the rest; a
//! machine with no cartridge waits in its BIOS for all of that, and
//! starts what it was sent. Written from GBATEK's account of the
//! protocol ("BIOS Multi Boot"), with none of Nintendo's code, and
//! checked against the handheld's BIOS on the other end of the cable.
//!
//! The CPU does nothing meanwhile: this runs in its place, a transfer at
//! a time, writing the serial port's registers as the BIOS's code would.
//!
//! A game is taken in Multi-Player mode only. The call can also send in
//! Normal mode, but nothing answers it there: this cable carries Normal
//! mode one way, as the handheld's own does.

use tessera_core::{StateError, StateReader, StateWriter};
use tessera_cpu::arm7tdmi::{Access, ArmBus};

use crate::bus::Bus;

const SIOMULTI: u32 = 0x0400_0120;
const SIOCNT: u32 = 0x0400_0128;
const SEND: u32 = 0x0400_012A;
const RCNT: u32 = 0x0400_0134;
const BUSY: u16 = 0x80;
/// Where a game sent this way goes, and where it starts.
pub const RAM: u32 = 0x0200_0000;
pub const ENTRY: u32 = 0xC0;
/// The BIOS's pause between transfers: 36 microseconds.
const GAP: u64 = 604;
/// And before it sends the length: a sixteenth of a second.
const SIXTEENTH: u64 = 1 << 20;
/// How often it asks whether the others are ready for the checksum.
const PATIENCE: u32 = 4096;

// Sending: the length, the game, "ready?", "here it comes", the checksum.
const LENGTH: u8 = 0;
const GAME: u8 = 1;
const ASK: u8 = 2;
const GO: u8 = 3;
const SUM: u8 = 4;
// Taking: nothing yet, found, the header, the length, the game, asked,
// the checksum.
const QUIET: u8 = 10;
const FOUND: u8 = 11;
const HEADER: u8 = 12;
const SIZE: u8 = 13;
const TAKE: u8 = 14;
const ASKED: u8 = 15;
const CHECK: u8 = 16;

/// What a step came to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Done {
    Not,
    /// The call is over, and whether every machine has the game.
    Sent(bool),
    /// The game is in memory, and this is machine number so-and-so.
    Taken(u8),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Multiboot {
    phase: u8,
    /// Sending in Normal mode, and at 2 MHz.
    normal: bool,
    fast: bool,
    /// A transfer is under way.
    busy: bool,
    /// When the next one starts, and what it sends.
    at: u64,
    next: u32,
    /// Where in the game's file this is, where that ends, and where the
    /// sender reads it from.
    ptr: u32,
    end: u32,
    src: u32,
    /// The key, the checksum so far, and what's mixed into it last.
    key: u32,
    sum: u32,
    last: u32,
    /// Which machines the game is sent to: bits 1 to 3.
    clients: u8,
    tries: u32,
    /// A word in two halves: this is the low one, when `half` is set.
    low: u32,
    half: bool,
    /// The header's halfwords taken.
    count: u32,
    /// What the calling game goes back to.
    pub was: u32,
    pub after: u32,
}

impl Multiboot {
    /// `SWI 0x25`: send the game `param` describes, in `mode`. `None`
    /// when it describes none.
    pub fn send(bus: &mut Bus, param: u32, mode: u32, was: u32, after: u32) -> Option<Self> {
        let byte = |bus: &mut Bus, at: u32| bus.read8(param.wrapping_add(at), Access::N) as u32;
        let (src, end) = (bus.read32(param.wrapping_add(0x20), Access::N), bus.read32(param.wrapping_add(0x24), Access::N));
        let length = end.wrapping_sub(src).wrapping_add(15) & !15;
        if !(0x100..=0x3FF40).contains(&length) || mode > 2 {
            return None;
        }
        let normal = mode != 1;
        let data = [byte(bus, 0x19), byte(bus, 0x1A), byte(bus, 0x1B)];
        // In Normal mode the game says what's mixed in last; in
        // Multi-Player it's worked out from what the others answered.
        let hand = if normal { byte(bus, 0x14) } else { (0x11 + data[0] + data[1] + data[2]) & 0xFF };
        Some(Self {
            phase: LENGTH,
            normal,
            fast: mode == 2,
            at: bus.now + SIXTEENTH,
            next: length / 4 - 0x34,
            ptr: ENTRY,
            end: ENTRY + length,
            src,
            key: byte(bus, 0x1C) | data[0] << 8 | data[1] << 16 | data[2] << 24,
            sum: if normal { 0xC387 } else { 0xFFF8 },
            last: hand,
            clients: byte(bus, 0x1E) as u8 & 0xE,
            was,
            after,
            ..Self::default()
        })
    }

    /// A machine with no cartridge: listen for a game.
    pub fn take(bus: &mut Bus) -> Self {
        bus.write16(RCNT, 0, Access::N);
        bus.write16(SIOCNT, 0x2003, Access::N);
        bus.write16(SEND, 0, Access::N);
        Self { phase: QUIET, ..Self::default() }
    }

    pub fn step(&mut self, bus: &mut Bus) -> Done {
        let busy = bus.read16(SIOCNT, Access::N) & BUSY != 0;
        if self.phase >= QUIET {
            // The other end starts every transfer: this hears each end.
            if busy || !self.busy {
                self.busy = busy;
                bus.skip_toward(u64::MAX);
                return Done::Not;
            }
            self.busy = false;
            return self.took(bus);
        }
        if self.busy {
            if busy {
                bus.skip_toward(u64::MAX);
                return Done::Not;
            }
            self.busy = false;
            self.at = bus.now + GAP;
            let heard = if self.normal {
                [(bus.read32(SIOMULTI, Access::N) >> 16) as u16, 0xFFFF, 0xFFFF]
            } else {
                [2, 4, 6].map(|at| bus.read16(SIOMULTI + at, Access::N))
            };
            return self.heard(bus, heard);
        }
        if bus.now < self.at {
            bus.skip_toward(self.at);
            return Done::Not;
        }
        if self.normal {
            bus.write32(SIOMULTI, self.next, Access::N);
            bus.write16(SIOCNT, 0x1081 | (self.fast as u16) << 1, Access::N);
        } else {
            bus.write16(SEND, self.next as u16, Access::N);
            bus.write16(SIOCNT, 0x2083, Access::N);
        }
        self.busy = true;
        Done::Not
    }

    fn mix(&mut self, word: u32) {
        let poly = if self.normal { 0xC37B } else { 0xA517 };
        self.sum ^= word;
        for _ in 0..32 {
            let carry = self.sum & 1 != 0;
            self.sum >>= 1;
            if carry {
                self.sum ^= poly;
            }
        }
    }

    /// The key's next turn, and what a word at `ptr` is mixed with.
    fn turn(&mut self) -> u32 {
        self.key = self.key.wrapping_mul(0x6F64_6573).wrapping_add(1);
        let fixed: u32 = if self.normal { 0x4320_2F2F } else { 0x6465_646F };
        0xFE00_0000u32.wrapping_sub(self.ptr) ^ self.key ^ fixed
    }

    /// Whether every machine sent to answered `what`.
    fn all(&self, heard: [u16; 3], what: impl Fn(u16) -> bool) -> bool {
        (0..3).filter(|i| self.clients & (2 << i) != 0).all(|i| what(heard[i]))
    }

    /// The sender's next word of the game, or the end of it.
    fn fetch(&mut self, bus: &mut Bus) {
        if self.ptr >= self.end {
            (self.phase, self.next, self.tries) = (ASK, 0x65, 0);
            return;
        }
        let word = bus.read32(self.src.wrapping_add(self.ptr - ENTRY), Access::N);
        self.mix(word);
        self.low = word ^ self.turn();
        self.half = false;
        self.next = if self.normal { self.low } else { self.low & 0xFFFF };
    }

    /// The sender's transfer ended, and this is what the others said.
    fn heard(&mut self, bus: &mut Bus, heard: [u16; 3]) -> Done {
        match self.phase {
            LENGTH => {
                if !self.all(heard, |h| h >> 8 == 0x73) {
                    return Done::Sent(false);
                }
                for (i, h) in heard.into_iter().enumerate() {
                    let random = if self.clients & (2 << i) != 0 { h as u32 & 0xFF } else { 0xFF };
                    self.last |= random << (8 * (i + 1));
                }
                self.phase = GAME;
                self.fetch(bus);
            }
            GAME => {
                // Each answers with where the word goes.
                let at = (self.ptr + if self.half { 2 } else { 0 }) as u16;
                if !self.all(heard, |h| h == at) {
                    return Done::Sent(false);
                }
                if self.normal || self.half {
                    self.ptr += 4;
                    self.fetch(bus);
                } else {
                    self.half = true;
                    self.next = self.low >> 16;
                }
            }
            ASK => {
                if self.all(heard, |h| h == 0x75) {
                    (self.phase, self.next) = (GO, 0x66);
                } else if self.tries == PATIENCE {
                    return Done::Sent(false);
                }
                self.tries += 1;
            }
            GO => {
                self.mix(self.last);
                (self.phase, self.next) = (SUM, self.sum);
            }
            _ => {
                let sum = self.sum as u16;
                return Done::Sent(self.all(heard, |h| h == sum));
            }
        }
        Done::Not
    }

    /// A transfer the other end started is over.
    fn took(&mut self, bus: &mut Bus) -> Done {
        let got = bus.read16(SIOMULTI, Access::N);
        let id = (bus.read16(SIOCNT, Access::N) >> 4 & 3) as u8;
        let me = 1u16 << id;
        // What each of the others like this one answered, as all hear it.
        let bytes = |bus: &mut Bus| [2, 4, 6].map(|at| bus.read16(SIOMULTI + at, Access::N)).map(|h| if h >> 8 == 0x73 { h as u32 & 0xFF } else { 0xFF });
        // Neither is secret; they only have to differ from game to game.
        let random = (bus.now as u16 ^ (bus.now >> 9) as u16) & 0xFF;
        let reply = match self.phase {
            HEADER => {
                bus.write16(RAM + self.count * 2, got, Access::N);
                self.count += 1;
                if self.count == 0x60 {
                    self.phase = FOUND;
                }
                ((0x60 - self.count) as u16) << 8 | me
            }
            SIZE => {
                let random = bytes(bus);
                self.last |= random[0] << 8 | random[1] << 16 | random[2] << 24;
                self.end = ENTRY + (got as u32 + 0x34) * 4;
                (self.ptr, self.sum, self.half, self.phase) = (ENTRY, 0xFFF8, false, TAKE);
                self.ptr as u16
            }
            TAKE if !self.half => {
                (self.low, self.half) = (got as u32, true);
                (self.ptr + 2) as u16
            }
            TAKE => {
                let word = (self.low | (got as u32) << 16) ^ self.turn();
                self.mix(word);
                bus.write32(RAM + self.ptr, word, Access::N);
                (self.ptr, self.half) = (self.ptr + 4, false);
                // Where the next would go, even after the last.
                if self.ptr >= self.end {
                    self.phase = ASKED;
                }
                self.ptr as u16
            }
            ASKED if got == 0x66 => {
                self.mix(self.last);
                self.phase = CHECK;
                self.sum as u16
            }
            // "Ready?" It is: there's nothing to do but add it up.
            ASKED if got == 0x65 => 0x75,
            CHECK if got == self.sum as u16 => return Done::Taken(id),
            // Whatever else, the sender starts again from the top.
            _ => match got >> 8 {
                0x62 if self.phase == FOUND || got == 0x6200 => {
                    self.phase = FOUND;
                    0x7200 | me
                }
                0x61 if self.phase == FOUND => {
                    (self.phase, self.count) = (HEADER, 0);
                    0x6000 | me
                }
                0x63 if self.phase == FOUND => {
                    let data = bytes(bus);
                    self.key = got as u32 & 0xFF | data[0] << 8 | data[1] << 16 | data[2] << 24;
                    0x7300 | random
                }
                0x64 if self.phase == FOUND => {
                    (self.last, self.phase) = (got as u32 & 0xFF, SIZE);
                    0x7300 | random
                }
                _ => {
                    self.phase = QUIET;
                    0
                }
            },
        };
        bus.write16(SEND, reply, Access::N);
        Done::Not
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.u8(self.phase);
        for flag in [self.normal, self.fast, self.busy, self.half] {
            w.bool(flag);
        }
        w.u64(self.at);
        for word in [self.next, self.ptr, self.end, self.src, self.key, self.sum, self.last, self.tries, self.low, self.count, self.was, self.after] {
            w.u32(word);
        }
        w.u8(self.clients);
    }

    pub fn load(r: &mut StateReader) -> Result<Self, StateError> {
        let mut m = Self { phase: r.u8()?, normal: r.bool()?, fast: r.bool()?, busy: r.bool()?, half: r.bool()?, at: r.u64()?, ..Self::default() };
        for word in [&mut m.next, &mut m.ptr, &mut m.end, &mut m.src, &mut m.key, &mut m.sum, &mut m.last, &mut m.tries, &mut m.low, &mut m.count, &mut m.was, &mut m.after] {
            *word = r.u32()?;
        }
        m.clients = r.u8()?;
        Ok(m)
    }
}
