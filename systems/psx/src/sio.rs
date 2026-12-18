//! The controller and memory card port (SIO0): a byte goes out, a byte
//! comes back, and the device acknowledges each one it wants the next of
//! with interrupt 7 (psx-spx's "Controllers and Memory Cards").
//!
//! Port 1 has a digital pad and both ports a memory card slot. The pad
//! answers as a SCPH-1080 does; a card reads, writes and gives its ID as
//! Sony's 128 KB cards do.
//!
//! Not yet: analog pads (DualShock), rumble, the multitap, and the cards'
//! exact timing.

use tessera_core::{Button, InputState};

pub const CARD_SIZE: usize = 128 * 1024;

/// CPU cycles from a byte's end to the device's acknowledge.
const PAD_ACK: u32 = 338;
const CARD_ACK: u32 = 170;

/// The pad's 16 buttons as it sends them, a bit each, 0 while pressed.
const PAD_BITS: [(Button, u16); 14] = [
    (Button::Select, 0),
    (Button::Start, 3),
    (Button::Up, 4),
    (Button::Right, 5),
    (Button::Down, 6),
    (Button::Left, 7),
    (Button::L2, 8),
    (Button::R2, 9),
    (Button::L1, 10),
    (Button::R1, 11),
    (Button::North, 12),
    (Button::East, 13),
    (Button::South, 14),
    (Button::West, 15),
];

/// Who's answering, and how far into its exchange.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Device {
    /// Waiting for the first byte, which picks a pad (0x01) or a card (0x81).
    Idle,
    /// Nothing answers until the port is deselected.
    Gone,
    Pad(u8),
    /// A card command (`R`, `W` or `S`), the step, and the sector.
    Card {
        cmd: u8,
        step: u16,
        sector: u16,
        checksum: u8,
        last: u8,
    },
}

pub struct Sio {
    /// Port 1's pad: the buttons, 0 while pressed.
    pub pad: u16,
    pub cards: [Option<Vec<u8>>; 2],
    /// Bit 3 of each card's flag: set until the first write.
    card_fresh: [bool; 2],
    mode: u16,
    ctrl: u16,
    baud: u16,
    rx: Option<u8>,
    /// A byte on the way: cycles left, what comes back, whether it's
    /// acknowledged.
    transfer: Option<(u32, u8, bool)>,
    /// Cycles to the acknowledge.
    ack_wait: Option<u32>,
    pub irq: bool,
    device: Device,
}

impl Default for Sio {
    fn default() -> Self {
        Self::new()
    }
}

impl Sio {
    pub fn new() -> Self {
        Self {
            pad: 0xFFFF,
            cards: [None, None],
            card_fresh: [true; 2],
            mode: 0,
            ctrl: 0,
            baud: 0,
            rx: None,
            transfer: None,
            ack_wait: None,
            irq: false,
            device: Device::Idle,
        }
    }

    /// Port 1's pad from a frame's input.
    pub fn set_input(&mut self, input: &InputState) {
        self.pad = PAD_BITS.iter().fold(0xFFFF, |pad, &(b, bit)| {
            if input.is_pressed(b) {
                pad & !(1 << bit)
            } else {
                pad
            }
        });
    }

    /// A blank card in `slot` (0 or 1), as a new one comes unformatted.
    pub fn insert_card(&mut self, slot: usize, data: Option<&[u8]>) {
        let mut card = vec![0u8; CARD_SIZE];
        if let Some(d) = data {
            let n = d.len().min(CARD_SIZE);
            card[..n].copy_from_slice(&d[..n]);
        }
        self.cards[slot] = Some(card);
        self.card_fresh[slot] = true;
    }

    // --- Registers ---------------------------------------------------------

    /// A register's 16 bits, at `reg`'s offset from 0x1F801040.
    pub fn read(&mut self, reg: u32) -> u16 {
        match reg {
            0x0 => self.rx.take().map_or(0xFF, u16::from),
            0x4 => {
                1 | (self.rx.is_some() as u16) << 1
                    | (self.transfer.is_none() as u16) << 2
                    | (self.irq as u16) << 9
            }
            0x8 => self.mode,
            0xA => self.ctrl,
            0xE => self.baud,
            _ => 0,
        }
    }

    pub fn write(&mut self, reg: u32, value: u16) {
        match reg {
            0x0 => self.send(value as u8),
            0x8 => self.mode = value,
            0xA => {
                if value & 1 << 6 != 0 {
                    // Reset.
                    *self = Self {
                        pad: self.pad,
                        cards: std::mem::take(&mut self.cards),
                        card_fresh: self.card_fresh,
                        ..Self::new()
                    };
                    return;
                }
                if value & 1 << 4 != 0 {
                    self.irq = false;
                }
                self.ctrl = value & !(1 << 4 | 1 << 6);
                // Deselecting ends the exchange.
                if value & 2 == 0 {
                    self.device = Device::Idle;
                    self.ack_wait = None;
                }
            }
            0xE => self.baud = value,
            _ => {}
        }
    }

    /// Let `cycles` pass; whether interrupt 7 is raised.
    pub fn tick(&mut self, cycles: u32) -> bool {
        if let Some((left, byte, ack)) = &mut self.transfer {
            if *left > cycles {
                *left -= cycles;
            } else {
                self.rx = Some(*byte);
                if *ack {
                    self.ack_wait = Some(if matches!(self.device, Device::Card { .. }) {
                        CARD_ACK
                    } else {
                        PAD_ACK
                    });
                }
                self.transfer = None;
            }
            return false;
        }
        if let Some(left) = &mut self.ack_wait {
            if *left > cycles {
                *left -= cycles;
            } else {
                self.ack_wait = None;
                if self.ctrl & 1 << 12 != 0 && !self.irq {
                    self.irq = true;
                    return true;
                }
            }
        }
        false
    }

    // --- Inside ------------------------------------------------------------

    fn send(&mut self, byte: u8) {
        let selected = self.ctrl & 3 == 3;
        let (reply, ack) = if selected {
            self.exchange(byte)
        } else {
            (0xFF, false)
        };
        // Eight bits at the baud rate.
        let factor = [1, 1, 16, 64][self.mode as usize & 3];
        let time = (self.baud as u32 * factor).max(1) * 8;
        self.transfer = Some((time, reply, ack));
    }

    /// The byte the selected device sends back, and whether it wants more.
    fn exchange(&mut self, byte: u8) -> (u8, bool) {
        let port = (self.ctrl >> 13 & 1) as usize;
        match self.device {
            Device::Idle => match byte {
                0x01 if port == 0 => {
                    self.device = Device::Pad(0);
                    (0xFF, true)
                }
                0x81 if self.cards[port].is_some() => {
                    self.device = Device::Card {
                        cmd: 0,
                        step: 0,
                        sector: 0,
                        checksum: 0,
                        last: 0,
                    };
                    (0xFF, true)
                }
                _ => {
                    self.device = Device::Gone;
                    (0xFF, false)
                }
            },
            Device::Gone => (0xFF, false),
            Device::Pad(step) => {
                self.device = Device::Pad(step + 1);
                match step {
                    // A digital pad: ID 0x5A41, then the buttons.
                    0 if byte == 0x42 => (0x41, true),
                    0 => {
                        self.device = Device::Gone;
                        (0xFF, false)
                    }
                    1 => (0x5A, true),
                    2 => (self.pad as u8, true),
                    3 => {
                        self.device = Device::Gone;
                        ((self.pad >> 8) as u8, false)
                    }
                    _ => (0xFF, false),
                }
            }
            Device::Card { .. } => self.card(port, byte),
        }
    }

    fn card(&mut self, port: usize, byte: u8) -> (u8, bool) {
        let Device::Card {
            mut cmd,
            mut step,
            mut sector,
            mut checksum,
            mut last,
        } = self.device
        else {
            unreachable!()
        };
        let flag = (self.card_fresh[port] as u8) << 3;
        let card = self.cards[port].as_mut().unwrap();
        let mut done = false;
        let reply = if step == 0 {
            cmd = byte;
            if !matches!(cmd, b'R' | b'W' | b'S') {
                self.device = Device::Gone;
                return (flag, false);
            }
            flag
        } else {
            match (cmd, step) {
                (_, 1) => 0x5A,
                (_, 2) => 0x5D,
                (b'S', 3) => 0x5C,
                (b'S', 4) => 0x5D,
                (b'S', 5) => 0x04,
                (b'S', 6) => 0x00,
                (b'S', 7) => 0x00,
                (b'S', _) => {
                    done = true;
                    0x80
                }
                // The sector's number, high byte then low; the card echoes
                // the byte before.
                (_, 3) => {
                    sector = (byte as u16) << 8;
                    checksum = byte;
                    0
                }
                (_, 4) => {
                    sector |= byte as u16;
                    checksum ^= byte;
                    last
                }
                (b'R', 5) => 0x5C,
                (b'R', 6) => 0x5D,
                (b'R', 7) => (sector >> 8) as u8,
                (b'R', 8) => sector as u8,
                (b'R', 9..=136) => {
                    let b = if sector < 1024 {
                        card[sector as usize * 128 + (step - 9) as usize]
                    } else {
                        0
                    };
                    checksum ^= b;
                    b
                }
                (b'R', 137) => checksum,
                (b'R', _) => {
                    done = true;
                    b'G'
                }
                (b'W', 5..=132) => {
                    if sector < 1024 {
                        card[sector as usize * 128 + (step - 5) as usize] = byte;
                    }
                    checksum ^= byte;
                    last
                }
                (b'W', 133) => {
                    // The checksum the host sent, checked at the end.
                    checksum ^= byte;
                    last
                }
                (b'W', 134) => 0x5C,
                (b'W', 135) => 0x5D,
                (b'W', _) => {
                    done = true;
                    self.card_fresh[port] = false;
                    if sector >= 1024 {
                        0xFF
                    } else if checksum != 0 {
                        b'N'
                    } else {
                        b'G'
                    }
                }
                _ => 0xFF,
            }
        };
        last = byte;
        step += 1;
        self.device = if done {
            Device::Gone
        } else {
            Device::Card {
                cmd,
                step,
                sector,
                checksum,
                last,
            }
        };
        (reply, !done)
    }
}

impl crate::state::Field for Device {
    fn put(&self, w: &mut tessera_core::StateWriter) {
        let (tag, f) = match *self {
            Device::Idle => (0, [0; 6]),
            Device::Gone => (1, [0; 6]),
            Device::Pad(step) => (2, [step as u16, 0, 0, 0, 0, 0]),
            Device::Card {
                cmd,
                step,
                sector,
                checksum,
                last,
            } => (
                3,
                [cmd as u16, step, sector, checksum as u16, last as u16, 0],
            ),
        };
        w.u8(tag);
        f.iter().for_each(|&x| w.u16(x));
    }
    fn take(&mut self, r: &mut tessera_core::StateReader) -> Result<(), tessera_core::StateError> {
        let tag = r.u8()?;
        let mut f = [0u16; 6];
        for x in &mut f {
            *x = r.u16()?;
        }
        *self = match tag {
            0 => Device::Idle,
            1 => Device::Gone,
            2 => Device::Pad(f[0] as u8),
            _ => Device::Card {
                cmd: f[0] as u8,
                step: f[1],
                sector: f[2],
                checksum: f[3] as u8,
                last: f[4] as u8,
            },
        };
        Ok(())
    }
}
// Not the pad's buttons: they're the player's, frame by frame.
crate::state::fields!(Sio {
    cards,
    card_fresh,
    mode,
    ctrl,
    baud,
    rx,
    transfer,
    ack_wait,
    irq,
    device
});

#[cfg(test)]
mod tests {
    use super::*;

    /// Send `bytes` to port 1 with it selected; what came back.
    fn talk(sio: &mut Sio, bytes: &[u8]) -> Vec<u8> {
        sio.write(0xE, 0x88);
        sio.write(0xA, 0x1003);
        bytes
            .iter()
            .map(|&b| {
                sio.write(0x0, b as u16);
                while sio.transfer.is_some() || sio.ack_wait.is_some() {
                    sio.tick(100);
                }
                sio.write(0xA, 0x1013); // acknowledge
                sio.read(0x0) as u8
            })
            .collect()
    }

    #[test]
    fn the_pad_sends_its_buttons() {
        let mut sio = Sio::new();
        let mut input = InputState::default();
        input.set(Button::South, true);
        sio.set_input(&input);
        assert_eq!(
            talk(&mut sio, &[0x01, 0x42, 0, 0, 0]),
            [0xFF, 0x41, 0x5A, 0xFF, 0xBF]
        );
    }

    #[test]
    fn a_card_keeps_what_was_written() {
        let mut sio = Sio::new();
        sio.insert_card(0, None);
        let data: Vec<u8> = (0..128).map(|i| i as u8).collect();
        let sum = data.iter().fold(0x01, |c, b| c ^ b); // the sector number's bytes, then the data
        let mut write = vec![0x81, b'W', 0, 0, 0x00, 0x01];
        write.extend(&data);
        write.extend([sum, 0, 0, 0]);
        let reply = talk(&mut sio, &write);
        assert_eq!(*reply.last().unwrap(), b'G');
        sio.write(0xA, 0);
        let mut read = vec![0x81, b'R', 0, 0, 0x00, 0x01, 0, 0, 0, 0];
        read.extend([0; 130]);
        let reply = talk(&mut sio, &read);
        assert_eq!(&reply[10..138], &data[..]);
        assert_eq!(reply[138], sum);
        assert_eq!(reply[139], b'G');
    }
}
