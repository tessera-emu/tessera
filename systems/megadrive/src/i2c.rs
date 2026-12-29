//! A serial memory on two wires (I2C): the EEPROM some cartridges save to.
//!
//! The game drives a clock line, and the data line is pulled low by
//! either end. A byte is eight clocks, the highest bit first, and a ninth
//! on which the one receiving it answers with a low. The smallest chip
//! (128 bytes) is told its address straight away; the others are named
//! first, and then given one byte of address or, the 8 KB one, two.

use tessera_core::{StateError, StateReader, StateWriter};

/// What the chip takes the byte on the wires for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
enum Phase {
    /// Nothing, until the game starts again.
    Idle,
    /// The first byte: which chip, and whether to read or write.
    Name,
    /// The address's upper byte, on a chip with two.
    High,
    Low,
    Write,
    Read,
}

impl Phase {
    const ALL: [Phase; 6] = [Phase::Idle, Phase::Name, Phase::High, Phase::Low, Phase::Write, Phase::Read];
}

#[derive(Clone)]
pub struct I2c {
    memory: Vec<u8>,
    /// The lines as the game drives them.
    clock: bool,
    sent: bool,
    /// The data line as the chip leaves it: false when it pulls it low.
    out: bool,
    phase: Phase,
    byte: u8,
    /// Clocks into the byte, the ninth being the answer.
    count: u8,
    addr: u16,
    /// The game answered the last byte, and so wants the next.
    more: bool,
}

impl I2c {
    /// A chip of `size` bytes, a power of two.
    pub fn new(size: usize) -> I2c {
        I2c { memory: vec![0xFF; size], clock: true, sent: true, out: true, phase: Phase::Idle, byte: 0, count: 0, addr: 0, more: false }
    }

    /// The power goes on: what it holds stays.
    pub fn power(&mut self) {
        let memory = std::mem::take(&mut self.memory);
        *self = I2c { memory, ..I2c::new(0) };
    }

    pub fn memory(&self) -> &[u8] {
        &self.memory
    }

    pub fn memory_mut(&mut self) -> &mut [u8] {
        &mut self.memory
    }

    pub fn clock(&self) -> bool {
        self.clock
    }

    /// The data line as the game last drove it.
    pub fn sent(&self) -> bool {
        self.sent
    }

    /// The data line as it reads.
    pub fn data(&self) -> bool {
        self.sent && self.out
    }

    /// The game sets its two lines.
    pub fn set(&mut self, clock: bool, data: bool) {
        match (self.clock, clock) {
            // The data line moves while the clock is high: a start when it
            // falls, a stop when it rises.
            (true, true) if data != self.sent => {
                self.phase = if data { Phase::Idle } else { Phase::Name };
                self.out = true;
                self.count = 0;
            }
            (false, true) => self.rise(data),
            (true, false) => self.fall(),
            _ => {}
        }
        self.clock = clock;
        self.sent = data;
    }

    fn rise(&mut self, data: bool) {
        if self.count >= 8 {
            // Whichever end is to answer pulls the line low.
            self.more = !(data && self.out);
            self.count = 9;
            return;
        }
        if self.phase != Phase::Read {
            self.byte = self.byte << 1 | u8::from(data);
        }
        self.count += 1;
    }

    fn fall(&mut self) {
        match (self.phase, self.count) {
            (Phase::Idle, _) => {}
            (Phase::Read, 0..8) => self.out = self.byte >> (7 - self.count) & 1 != 0,
            (Phase::Read, 8) => self.out = true,
            (Phase::Read, _) if !self.more => {
                self.phase = Phase::Idle;
                self.out = true;
            }
            (_, 0..8) => {}
            (_, 8) => self.take(),
            (phase, _) => {
                self.count = 0;
                self.out = true;
                if phase == Phase::Read {
                    self.give();
                }
            }
        }
    }

    /// The next byte goes out, its first bit now.
    fn give(&mut self) {
        self.byte = self.memory[self.addr as usize];
        self.addr = self.next();
        self.out = self.byte & 0x80 != 0;
    }

    /// The address after this one. A real chip goes round inside a page of
    /// a few bytes while it is written; no game counts on that.
    fn next(&self) -> u16 {
        (self.addr + 1) & self.mask()
    }

    fn mask(&self) -> u16 {
        (self.memory.len() - 1) as u16
    }

    /// Eight bits have come in: do as they say, and answer.
    fn take(&mut self) {
        let byte = self.byte;
        let two = self.memory.len() > 2048;
        self.out = false;
        self.phase = match self.phase {
            Phase::Name => {
                let read = byte & 1 != 0;
                if self.memory.len() <= 128 {
                    self.addr = u16::from(byte >> 1) & self.mask();
                } else if byte >> 4 != 0b1010 {
                    self.out = true;
                    self.phase = Phase::Idle;
                    return;
                } else if !two {
                    // The chip's name has the address's top bits in it.
                    self.addr = (self.addr & 0xFF | u16::from(byte >> 1 & 7) << 8) & self.mask();
                }
                match (read, self.memory.len()) {
                    // The answer is given first, and then the first byte.
                    (true, _) => Phase::Read,
                    (_, ..=128) => Phase::Write,
                    _ if two => Phase::High,
                    _ => Phase::Low,
                }
            }
            Phase::High => {
                self.addr = (u16::from(byte) << 8 | self.addr & 0xFF) & self.mask();
                Phase::Low
            }
            Phase::Low => {
                self.addr = (self.addr & 0xFF00 | u16::from(byte)) & self.mask();
                Phase::Write
            }
            Phase::Write => {
                self.memory[self.addr as usize] = byte;
                self.addr = self.next();
                Phase::Write
            }
            phase => phase,
        };
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&self.memory);
        for line in [self.clock, self.sent, self.out, self.more] {
            w.bool(line);
        }
        w.u8(self.phase as u8);
        w.u8(self.byte);
        w.u8(self.count);
        w.u16(self.addr);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes_into(&mut self.memory)?;
        for line in [&mut self.clock, &mut self.sent, &mut self.out, &mut self.more] {
            *line = r.bool()?;
        }
        self.phase = Phase::ALL.get(r.u8()? as usize).copied().unwrap_or(Phase::Idle);
        self.byte = r.u8()?;
        self.count = r.u8()?.min(9);
        self.addr = r.u16()? & self.mask();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(c: &mut I2c) {
        c.set(false, true);
        c.set(true, true);
        c.set(true, false);
        c.set(false, false);
    }

    fn stop(c: &mut I2c) {
        c.set(false, false);
        c.set(true, false);
        c.set(true, true);
    }

    /// Whether the chip answered.
    fn send(c: &mut I2c, byte: u8) -> bool {
        for bit in (0..8).rev() {
            let data = byte >> bit & 1 != 0;
            c.set(false, data);
            c.set(true, data);
        }
        c.set(false, true);
        c.set(true, true);
        let answered = !c.data();
        c.set(false, true);
        answered
    }

    fn receive(c: &mut I2c, more: bool) -> u8 {
        let mut byte = 0;
        for _ in 0..8 {
            c.set(true, true);
            byte = byte << 1 | u8::from(c.data());
            c.set(false, true);
        }
        c.set(false, !more);
        c.set(true, !more);
        c.set(false, !more);
        c.set(false, true);
        byte
    }

    #[test]
    fn each_size_keeps_what_it_is_given() {
        for (size, at) in [(128, 0x35), (256, 0x91), (512, 0x1A5), (1024, 0x3FE), (2048, 0x712), (8192, 0x1234)] {
            let mut c = I2c::new(size);
            let name = |read: u8| 0xA0 | if size <= 2048 { (at >> 8) as u8 } else { 0 } << 1 | read;
            let locate = |c: &mut I2c| {
                start(c);
                if size == 128 {
                    return send(c, (at as u8) << 1);
                }
                send(c, name(0)) && (size <= 2048 || send(c, (at >> 8) as u8)) && send(c, at as u8)
            };
            assert!(locate(&mut c), "{size}");
            assert!(send(&mut c, 0xC5) && send(&mut c, 0x3A), "{size}");
            stop(&mut c);
            assert_eq!(c.memory()[at..at + 2], [0xC5, 0x3A], "{size}");
            if size > 128 {
                assert!(locate(&mut c), "{size}");
            }
            start(&mut c);
            assert!(send(&mut c, if size == 128 { (at as u8) << 1 | 1 } else { name(1) }), "{size}");
            assert_eq!((receive(&mut c, true), receive(&mut c, false)), (0xC5, 0x3A), "{size}");
            stop(&mut c);
            assert!(c.data());
        }
    }

    #[test]
    fn another_chips_name_isnt_answered() {
        let mut c = I2c::new(256);
        start(&mut c);
        assert!(!send(&mut c, 0x60));
        assert!(!send(&mut c, 0x00));
    }
}
