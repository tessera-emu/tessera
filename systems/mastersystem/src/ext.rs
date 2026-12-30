//! The Game Gear's EXT socket: seven lines a game reads and drives as it
//! likes, two of which can carry bytes by themselves, and an interrupt
//! from either. The Gear-to-Gear cable joins two of them.
//!
//! From MAME's `sega_md_ioport.cpp` (BSD-3-Clause), for how the ports and
//! the interrupt behave.

use tessera_core::{StateError, StateReader, StateWriter};

// The cable crosses lines 0 and 1 with 2 and 3, and 4 with 5: Sonic Drift
// 2 holds 2 and 3 and looks at the others, and Columns the first two.

/// Lines 4 and 5 send and receive the bytes.
const SENDS: u8 = 0x10;
const RECEIVES: u8 = 0x20;
/// The line that can interrupt.
const CALLS: u8 = 0x40;

/// Port $05: a byte is waiting to go, one has come, and it came wrong.
const FULL: u8 = 1;
const READY: u8 = 2;
const WRONG: u8 = 4;
const INTERRUPTS: u8 = 8;

#[derive(Default)]
pub(crate) struct Ext {
    /// There's a console at the other end.
    pub linked: bool,
    /// Ports $01 to $05: the lines, which are listened to rather than
    /// driven (and, in the top bit, that line 6 doesn't interrupt), the
    /// byte to send, the one that came, and how.
    lines: u8,
    listens: u8,
    to_send: u8,
    came: u8,
    how: u8,
    /// What the other console holds the lines at.
    others: u8,
    /// The byte going out, and when it has gone.
    sending: Option<(u8, u64)>,
    /// One that has gone, for the other console, and at which speed.
    pub sent: Option<(u8, u8)>,
    /// Line 6 has interrupted; and whether the processor's line is down,
    /// and has just gone.
    called: bool,
    down: bool,
    fell: bool,
}

impl Ext {
    pub fn new(linked: bool) -> Ext {
        Ext {
            linked,
            lines: 0x7F,
            listens: 0xFF,
            came: 0xFF,
            others: 0x7F,
            ..Ext::default()
        }
    }

    /// Clocks a byte takes, with the bits before and after it.
    fn byte_time(&self) -> u64 {
        let bits = [4800, 2400, 1200, 300][usize::from(self.how >> 6)];
        crate::CLOCK as u64 * 10 / bits
    }

    /// The lines as they are: held by this console, or by the other.
    fn levels(&self) -> u8 {
        (self.lines & !self.listens | self.others & self.listens) & 0x7F
    }

    /// The lines as the other console sees them down the cable.
    pub fn crossed(&self) -> u8 {
        let mut out = self.lines | self.listens;
        if self.how & SENDS != 0 {
            out |= SENDS;
        }
        out & CALLS
            | (out & 3) << 2
            | (out >> 2) & 3
            | (out & SENDS) << 1
            | (out & RECEIVES) >> 1
    }

    pub fn read(&mut self, port: u8) -> u8 {
        match port {
            1 => {
                // The two that carry bytes read as at rest.
                let carry = self.how & (SENDS | RECEIVES) & self.listens;
                self.levels() | carry | self.lines & 0x80
            }
            2 => self.listens,
            3 => self.to_send,
            4 => {
                self.how &= !(READY | WRONG);
                self.settle();
                self.came
            }
            _ => self.how,
        }
    }

    pub fn write(&mut self, port: u8, value: u8, time: u64) {
        match port {
            1 => self.lines = value,
            2 => {
                let was = std::mem::replace(&mut self.listens, value);
                if value & 0x80 != 0 {
                    self.called = false;
                } else if was & 0x80 != 0 && self.levels() & CALLS == 0 {
                    self.called = true;
                }
            }
            3 => {
                self.to_send = value;
                if self.sending.is_some() {
                    self.how |= FULL;
                } else {
                    self.sending = Some((value, time + self.byte_time()));
                }
            }
            5 => self.how = value & 0xF8 | self.how & 7,
            _ => {}
        }
        self.settle();
    }

    /// The other console's lines, down the cable.
    pub fn hear(&mut self, others: u8) {
        if others == self.others {
            return;
        }
        let fell = self.others & !others & CALLS != 0;
        self.others = others;
        if fell && self.listens & (CALLS | 0x80) == CALLS {
            self.called = true;
            self.settle();
        }
    }

    /// A byte from the other console, sent at the speed of its port $05.
    pub fn receive(&mut self, value: u8, speed: u8) {
        if self.how & RECEIVES == 0 {
            return;
        }
        if self.how & READY != 0 || (speed ^ self.how) & 0xC0 != 0 {
            self.how |= WRONG;
        }
        self.how |= READY;
        self.came = value;
        self.settle();
    }

    fn settle(&mut self) {
        let down = self.called || self.how & (INTERRUPTS | READY) == INTERRUPTS | READY;
        self.fell |= down && !self.down;
        self.down = down;
    }

    /// Time has gone by: whether the processor is interrupted.
    #[inline]
    pub fn interrupt(&mut self, time: u64) -> bool {
        if let Some((value, until)) = self.sending
            && time >= until
        {
            if self.linked && self.how & SENDS != 0 {
                self.sent = Some((value, self.how));
            }
            self.sending = (self.how & FULL != 0).then(|| (self.to_send, until + self.byte_time()));
            self.how &= !FULL;
        }
        std::mem::take(&mut self.fell)
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&[
            0,
            self.lines,
            self.listens,
            self.to_send,
            self.came,
            self.how,
        ]);
        w.u8(self.others);
        w.bool(self.sending.is_some());
        let (value, until) = self.sending.unwrap_or_default();
        w.u8(value);
        w.u64(until);
        w.bool(self.called);
        w.bool(self.down);
    }

    pub fn load_state(&mut self, r: &mut StateReader, version: u16) -> Result<(), StateError> {
        let mut ports = [0; 6];
        r.bytes_into(&mut ports)?;
        let [_, lines, listens, to_send, came, how] = ports;
        *self = Ext {
            lines,
            listens,
            to_send,
            came,
            how,
            ..Ext::new(self.linked)
        };
        if version > 1 {
            self.others = r.u8()?;
            let sending = r.bool()?;
            let byte = (r.u8()?, r.u64()?);
            self.sending = sending.then_some(byte);
            self.called = r.bool()?;
            self.down = r.bool()?;
        }
        Ok(())
    }
}
