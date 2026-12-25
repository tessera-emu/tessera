//! The serial port: the link cable's end of a machine.
//!
//! Two registers pick what the port is (`RCNT` and `SIOCNT`). The two the
//! link cable uses are here: Multi-Player, where up to four machines each
//! send sixteen bits in turn and all hear all, and Normal, where one
//! machine clocks eight or thirty-two bits out to the next. The others
//! (UART, the pins one by one, and JOY Bus for the GameCube) keep what is
//! written and do nothing.
//!
//! A machine by itself is a machine with no cable in: its lines are pulled
//! high, so what it receives is all ones, and in Multi-Player it hears
//! only itself. What joins machines is [`crate::link`]: a machine says a
//! transfer has started ([`Serial::started`]) and the cable brings each
//! one what it receives ([`Bus::serial_receive`]).
//!
//! The registers' bits and the time a transfer takes follow mGBA's
//! `src/gba/sio.c`, © 2013-2024 Jeffrey Pfau, MPL-2.0:
//! <https://github.com/mgba-emu/mgba>.

use super::{Bus, Event};

const MULTI: usize = 0x120;
const SIOCNT: u32 = 0x128;
const SEND: usize = 0x12A;
const RCNT: u32 = 0x134;

/// `SIOCNT`: a transfer is under way, and an interrupt is wanted at its end.
const BUSY: u16 = 0x80;
const IRQ: u16 = 0x4000;
/// In Normal mode: this machine gives the clock, at 2 MHz in place of
/// 256 kHz; the other's data line; and this one's.
const INTERNAL: u16 = 1;
const FAST: u16 = 2;
const SI: u16 = 4;
const SO: u16 = 8;
/// In Multi-Player: not the first machine; all are ready; which machine
/// this is, known once a transfer has been made.
const CHILD: u16 = 4;
const READY: u16 = 8;
const ID: u16 = 0x30;

const SERIAL_IRQ: u32 = 7;

/// Cycles a Multi-Player transfer takes, by speed (9600, 38400, 57600 and
/// 115200 bits a second) and by how many other machines are on the cable.
const MULTI_CYCLES: [[u64; 4]; 4] =
    [[31976, 63427, 94884, 125829], [8378, 16241, 24104, 31457], [5750, 10998, 16241, 20972], [3140, 5755, 8376, 10486]];

/// Cycles from the write that starts a transfer to its first bit: the
/// mGBA suite's serial timings come out this much over the bits alone, at
/// every speed and in every mode.
const START: u64 = 6;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Normal8,
    Normal32,
    Multi,
    Uart,
    Pins,
    Joy,
}

/// The cable's side of the port.
#[derive(Clone, Copy)]
pub struct Serial {
    /// Which machine on the cable this is, the first being 0, and how many
    /// there are: one is no cable.
    pub id: u8,
    pub machines: u8,
    /// Every machine is in Multi-Player mode, and the data line of the
    /// machine before this one: the cable keeps them.
    pub ready: bool,
    pub si: bool,
    /// Something the cable should know about was written.
    pub changed: bool,
    /// This machine started a transfer then, which the cable is to carry.
    pub started: Option<u64>,
    /// A transfer is under way, and what it brings: a halfword from each
    /// machine, or the low and high halves of what Normal mode receives.
    active: bool,
    incoming: [u16; 4],
}

impl Serial {
    pub fn new() -> Self {
        Self { id: 0, machines: 1, ready: true, si: true, changed: false, started: None, active: false, incoming: [0xFFFF; 4] }
    }
}

impl Bus {
    fn serial_reg(&self, reg: u32) -> u16 {
        self.stored(reg)
    }

    fn set_serial_reg(&mut self, reg: u32, value: u16) {
        self.io[reg as usize..reg as usize + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn mode_of(rcnt: u16, cnt: u16) -> Mode {
        match (rcnt >> 14, cnt >> 12 & 3) {
            (2, _) => Mode::Pins,
            (3, _) => Mode::Joy,
            (_, 0) => Mode::Normal8,
            (_, 1) => Mode::Normal32,
            (_, 2) => Mode::Multi,
            _ => Mode::Uart,
        }
    }

    pub fn serial_mode(&self) -> Mode {
        Self::mode_of(self.serial_reg(RCNT), self.serial_reg(SIOCNT))
    }

    /// `SIOCNT` and `RCNT` as they read: the cable's bits are the cable's.
    pub(super) fn serial_read(&self, reg: u32) -> u16 {
        let s = &self.serial;
        let cnt = self.serial_reg(SIOCNT);
        let mode = self.serial_mode();
        let child = s.id != 0 || s.machines < 2;
        let si = self.adapter.as_ref().map_or(s.si, |a| a.si);
        let rcnt = self.serial_reg(RCNT);
        // Which bits each mode keeps, and how the pins read with nothing
        // driving them, are as the mGBA suite found them on a handheld.
        match (reg, mode) {
            (SIOCNT, Mode::Multi) => (cnt & !(CHILD | READY) | if child { CHILD } else { 0 } | if s.ready { READY } else { 0 }) & 0x7FFF,
            (SIOCNT, Mode::Normal8 | Mode::Normal32) => (cnt & !SI | if si { SI } else { 0 }) & 0x7F8F,
            // UART: nothing has come in, and there's room to send.
            (SIOCNT, Mode::Uart) => cnt & 0x7F8F | 0x20,
            (SIOCNT, _) => cnt & 0x7F8F,
            // The pins: the clock is low while a transfer runs, the data
            // line says all are ready, and the first machine's input is
            // low: with no cable it's high, as a later machine's is.
            (_, Mode::Multi) => {
                let pins = (cnt & BUSY == 0) as u16 | (s.ready as u16) << 1 | (child as u16) << 2 | 8;
                rcnt & !0xF | pins
            }
            // The clock rests high, and the output is as `SIOCNT` has it.
            (_, Mode::Normal8 | Mode::Normal32) => rcnt & !0xF | 1 | (si as u16) << 2 | cnt & SO,
            (_, Mode::Uart) => rcnt | 0xF,
            (_, Mode::Joy) => rcnt & !0xF | 0xC,
            _ => rcnt,
        }
    }

    /// A write to one of the port's other registers: whether it's kept,
    /// and what of it. The words that come in can't be written, and the
    /// 32 bits to send only in the mode that sends them.
    pub(super) fn serial_keeps(&self, reg: u32, whole: u16) -> Option<u16> {
        let mode = self.serial_mode();
        match reg {
            0x120 | 0x122 if mode != Mode::Normal32 => None,
            0x124 | 0x126 => None,
            0x12A if mode == Mode::Uart => None,
            // JOY Bus: one bit of its control, and neither of its words.
            0x140 => Some(whole & 0x40),
            0x150..=0x156 => None,
            _ => Some(whole),
        }
    }

    /// A write to `SIOCNT` or `RCNT`: `whole` is the register with the
    /// written bytes in.
    pub(super) fn serial_write(&mut self, reg: u32, whole: u16) {
        let before = self.serial_mode();
        if reg == RCNT {
            let old = self.serial_reg(RCNT);
            // Which mode it is, and the pins' directions and interrupt:
            // the pins themselves only as plain pins.
            let pins = Self::mode_of(whole, self.serial_reg(SIOCNT)) == Mode::Pins;
            let new = if pins { whole & 0xC1FF } else { old & 0xF | whole & 0xC1F0 };
            self.set_serial_reg(RCNT, new);
            self.adapter_pins(new);
            self.serial.changed |= self.serial_mode() != before;
            return;
        }
        let mut old = self.serial_reg(SIOCNT);
        if (old ^ whole) & 0x3000 != 0 {
            // Another mode starts with nothing of the last one's.
            old = whole & 0x3000;
        }
        let mode = Self::mode_of(self.serial_reg(RCNT), whole);
        let new = match mode {
            // Which machine this is and whether there was an error aren't
            // the game's to write, and a transfer can't be called off.
            Mode::Multi => whole & 0xFF83 | old & (ID | 0x40 | BUSY),
            _ => whole,
        };
        let starts = new & BUSY != 0 && old & BUSY == 0;
        // A Wireless Adapter is all there is on the port.
        if self.adapter.is_some() && mode == Mode::Normal32 {
            self.set_serial_reg(SIOCNT, new);
            // The start bit starts one whenever it's written and none is
            // under way: the login sets it before it takes the clock.
            let starts = new & BUSY != 0 && !self.serial.active;
            self.adapter_wrote(new, new & SO != 0 && old & SO == 0, starts);
            return;
        }
        let alone = self.serial.machines < 2;
        let new = match mode {
            // Only the first machine starts one.
            Mode::Multi if starts && self.serial.id != 0 => new & !BUSY,
            Mode::Multi if starts && alone => {
                let heard = [self.stored(SEND as u32), 0xFFFF, 0xFFFF, 0xFFFF];
                self.set_serial_reg(SIOCNT, new);
                self.serial_receive(START + MULTI_CYCLES[(new & 3) as usize][0], heard);
                new
            }
            Mode::Normal8 | Mode::Normal32 if starts && new & INTERNAL != 0 && alone => {
                self.set_serial_reg(SIOCNT, new);
                self.serial_receive(Self::normal_cycles(new), [0xFFFF; 4]);
                new
            }
            Mode::Multi | Mode::Normal8 | Mode::Normal32 if starts && (mode == Mode::Multi || new & INTERNAL != 0) => {
                self.serial.started = Some(self.now);
                new
            }
            _ => new,
        };
        self.set_serial_reg(SIOCNT, new);
        self.serial.changed |= mode != before || (old ^ new) & (SO | BUSY | INTERNAL) != 0;
    }

    /// Cycles a Normal transfer takes at the clock `cnt` asks for.
    fn normal_cycles(cnt: u16) -> u64 {
        let bits = if cnt & 0x1000 != 0 { 32 } else { 8 };
        START + bits * if cnt & FAST != 0 { 8 } else { 64 }
    }

    /// Cycles the transfer this machine started takes, with `others` more
    /// machines on the cable.
    pub fn serial_cycles(&self, others: usize) -> u64 {
        let cnt = self.serial_reg(SIOCNT);
        match self.serial_mode() {
            Mode::Multi => START + MULTI_CYCLES[(cnt & 3) as usize][others.min(3)],
            _ => Self::normal_cycles(cnt),
        }
    }

    /// What this machine has to send: a halfword in Multi-Player, the low
    /// and high halves of up to thirty-two bits in Normal mode.
    pub fn serial_sends(&self) -> [u16; 2] {
        match self.serial_mode() {
            Mode::Normal8 => [self.io[SEND] as u16 | 0xFF00, 0xFFFF],
            Mode::Normal32 => [self.stored(MULTI as u32), self.stored(MULTI as u32 + 2)],
            _ => [self.stored(SEND as u32), 0xFFFF],
        }
    }

    /// In Normal mode with a transfer asked for, waiting for another
    /// machine's clock.
    pub fn serial_waits(&self) -> bool {
        let cnt = self.serial_reg(SIOCNT);
        matches!(self.serial_mode(), Mode::Normal8 | Mode::Normal32) && cnt & (BUSY | INTERNAL) == BUSY && !self.serial.active
    }

    /// A transfer is on its way in.
    pub(super) fn serial_under_way(&self) -> bool {
        self.serial.active
    }

    /// This machine's data line in Normal mode, for the next one's `SI`.
    pub fn serial_so(&self) -> bool {
        self.serial_reg(SIOCNT) & SO != 0 || !matches!(self.serial_mode(), Mode::Normal8 | Mode::Normal32)
    }

    /// A transfer brings `data` in `cycles` from now.
    pub fn serial_receive(&mut self, cycles: u64, data: [u16; 4]) {
        if self.serial_mode() == Mode::Multi {
            let cnt = self.serial_reg(SIOCNT) | BUSY;
            self.set_serial_reg(SIOCNT, cnt);
        }
        self.serial.incoming = data;
        self.serial.active = true;
        self.add(self.now + cycles.max(1), Event::Serial);
    }

    /// The transfer under way ends.
    pub(super) fn serial_done(&mut self, at: u64) {
        if !std::mem::take(&mut self.serial.active) {
            return;
        }
        let data = self.serial.incoming;
        let mut cnt = self.serial_reg(SIOCNT) & !BUSY;
        match self.serial_mode() {
            Mode::Multi => {
                for (i, v) in data.into_iter().enumerate() {
                    self.io[MULTI + i * 2..MULTI + i * 2 + 2].copy_from_slice(&v.to_le_bytes());
                }
                cnt = cnt & !ID | (self.serial.id as u16) << 4;
            }
            Mode::Normal8 => self.io[SEND] = data[0] as u8,
            Mode::Normal32 => {
                self.io[MULTI..MULTI + 2].copy_from_slice(&data[0].to_le_bytes());
                self.io[MULTI + 2..MULTI + 4].copy_from_slice(&data[1].to_le_bytes());
            }
            // The game left the mode with a transfer on its way: lost.
            _ => return,
        }
        self.set_serial_reg(SIOCNT, cnt);
        self.serial.changed = true;
        if cnt & IRQ != 0 {
            self.raise_at(at, SERIAL_IRQ);
        }
    }

    pub(super) fn save_serial(&self, w: &mut tessera_core::StateWriter) {
        w.bool(self.serial.active);
        for v in self.serial.incoming {
            w.u16(v);
        }
    }

    pub(super) fn load_serial(&mut self, r: &mut tessera_core::StateReader) -> Result<(), tessera_core::StateError> {
        self.serial.active = r.bool()?;
        for v in &mut self.serial.incoming {
            *v = r.u16()?;
        }
        // The cable looks at everything again.
        self.serial.started = None;
        self.serial.changed = true;
        Ok(())
    }
}
