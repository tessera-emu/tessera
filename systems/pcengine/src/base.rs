//! The Memory Base 128, a box between the console and its controllers that
//! some CD games save to, and a few don't start without. NEC sold it, and
//! Koei its twin, the Save-kun. Programs speak to it a bit at a time by the
//! controllers' two lines.
//!
//! After Geargrafx's (GPL-3.0-or-later, Ignacio Sanchez), with the bits that
//! end a transfer as in [Vincent Cruz's notes](https://github.com/BlockoS/mb128).

use crate::state::{Done, Io};

pub const SIZE: usize = 0x2_0000;

/// The bits that wake it up.
const KNOCK: u8 = 0xA8;
/// What it says to that.
const THERE: u8 = 4;

/// What the next bit is for.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Next {
    Sleeps,
    Hello,
    Hello2,
    /// 1 to read, 0 to write.
    Command,
    /// Ten bits of the address, from its eighth up.
    Address,
    /// Twenty, of how many bits follow.
    Length,
    Read,
    Write,
    /// The bits that end it: three after a read, and five after a write.
    Ends,
}

const NEXTS: [Next; 9] = [
    Next::Sleeps,
    Next::Hello,
    Next::Hello2,
    Next::Command,
    Next::Address,
    Next::Length,
    Next::Read,
    Next::Write,
    Next::Ends,
];

#[derive(Clone)]
pub struct MemoryBase {
    /// Empty until something is written.
    pub ram: Vec<u8>,
    next: Next,
    heard: u8,
    line: bool,
    reads: bool,
    /// Bits so far, of an address, a length or an ending.
    count: u32,
    /// In bits.
    at: u32,
    left: u32,
    says: u8,
}

impl MemoryBase {
    pub fn new() -> MemoryBase {
        MemoryBase {
            ram: Vec::new(),
            next: Next::Sleeps,
            heard: 0xFF,
            line: false,
            reads: false,
            count: 0,
            at: 0,
            left: 0,
            says: 0,
        }
    }

    /// What the program reads in place of a controller, while it's spoken to.
    /// The controllers are back after the first bit that ends a transfer.
    /// Super Mahjong Taikai wants a 0 with that one, and then reads them: it
    /// stops for good if every button seems down.
    pub fn read(&self) -> Option<u8> {
        let over = match self.next {
            Next::Sleeps => true,
            Next::Ends => self.count > 1,
            _ => false,
        };
        (!over).then_some(self.says)
    }

    /// The program sets the lines: a bit counts as the second one rises.
    pub fn write(&mut self, v: u8) {
        let rises = v & 2 != 0 && !self.line;
        self.line = v & 2 != 0;
        if rises {
            self.bit(v & 1 != 0);
        }
    }

    fn go(&mut self, next: Next) {
        self.next = next;
        self.count = 0;
    }

    fn bit(&mut self, bit: bool) {
        self.count += 1;
        let first = self.count - 1;
        let says = match self.next {
            Next::Sleeps => {
                self.heard = self.heard >> 1 | u8::from(bit) << 7;
                if self.heard == KNOCK {
                    self.go(Next::Hello);
                }
                return;
            }
            Next::Hello | Next::Hello2 => {
                let hello = self.next == Next::Hello;
                self.go(if hello { Next::Hello2 } else { Next::Command });
                if bit { THERE } else { 0 }
            }
            Next::Command => {
                self.reads = bit;
                self.at = 0;
                self.go(Next::Address);
                0
            }
            Next::Address => {
                self.at |= u32::from(bit) << (first + 10);
                if self.count == 10 {
                    self.left = 0;
                    self.go(Next::Length);
                }
                0
            }
            Next::Length => {
                self.left |= u32::from(bit) << first;
                if self.count == 20 {
                    self.go(match (self.reads, self.left) {
                        (true, 0) => Next::Ends,
                        (true, _) => Next::Read,
                        (false, 0) => Next::Ends,
                        (false, _) => Next::Write,
                    });
                }
                0
            }
            Next::Read | Next::Write => {
                let (at, mask) = ((self.at >> 3) as usize % SIZE, 1 << (self.at & 7));
                self.at += 1;
                self.left -= 1;
                let reads = self.reads;
                if self.left == 0 {
                    self.go(Next::Ends);
                }
                if reads {
                    u8::from(self.ram.get(at).is_some_and(|b| b & mask != 0))
                } else {
                    self.ram.resize(SIZE, 0);
                    self.ram[at] = self.ram[at] & !mask | if bit { mask } else { 0 };
                    0
                }
            }
            Next::Ends => {
                if self.count == if self.reads { 3 } else { 5 } {
                    self.go(Next::Sleeps);
                }
                0
            }
        };
        self.says = says;
    }

    pub fn fields(&mut self, io: &mut Io) -> Done {
        let mut used = !self.ram.is_empty();
        io.bool(&mut used)?;
        if used {
            self.ram.resize(SIZE, 0);
            io.bytes(&mut self.ram)?;
        } else {
            self.ram.clear();
        }
        io.one_of(&mut self.next, &NEXTS)?;
        io.u8(&mut self.heard)?;
        io.bool(&mut self.line)?;
        io.bool(&mut self.reads)?;
        io.u32(&mut self.count)?;
        io.u32(&mut self.at)?;
        io.u32(&mut self.left)?;
        io.u8(&mut self.says)?;
        self.count = self.count.min(19);
        self.at &= 0xF_FFFF;
        self.left = self.left.clamp(1, 0xF_FFFF);
        self.says &= 15;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Send bits, the lowest first, and hear what it says after each.
    fn send(base: &mut MemoryBase, v: u32, bits: u32) -> Vec<Option<u8>> {
        (0..bits)
            .map(|i| {
                let bit = (v >> i & 1) as u8;
                base.write(bit);
                base.write(bit | 2);
                base.read()
            })
            .collect()
    }

    fn start(base: &mut MemoryBase, reads: bool, block: u32, bits: u32) {
        assert_eq!(send(base, KNOCK.into(), 8)[6], None);
        assert_eq!(send(base, 1, 2), [Some(4), Some(0)]);
        send(base, reads.into(), 1);
        send(base, block, 10);
        send(base, bits, 20);
    }

    #[test]
    fn what_is_written_is_read_back() {
        let mut base = MemoryBase::new();
        start(&mut base, false, 0x3FF, 32);
        send(&mut base, 0xCAFE_1234, 32);
        let closing = [Some(0), None, None, None, None];
        assert_eq!(send(&mut base, 0, 5), closing);
        assert_eq!(base.ram[0x3FF * 128..][..4], [0x34, 0x12, 0xFE, 0xCA]);
        start(&mut base, true, 0x3FF, 32);
        let said = send(&mut base, 0, 32).into_iter().rev();
        let said = said.fold(0, |v, b| v << 1 | u32::from(b.unwrap()));
        assert_eq!(said, 0xCAFE_1234);
        // The controllers are back before it's quite done.
        assert_eq!(send(&mut base, 0, 3), closing[..3]);
        start(&mut base, true, 0, 8);
    }
}
