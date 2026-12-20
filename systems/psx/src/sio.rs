//! The controller and memory card port (SIO0): a byte goes out, a byte
//! comes back, and the device acknowledges each one it wants the next of
//! with interrupt 7 (psx-spx's "Controllers and Memory Cards").
//!
//! Port 1 has a DualShock (SCPH-1200), port 2 another while a second
//! player plays, and both ports a memory card slot. A pad starts digital,
//! as a SCPH-1080 answers, and goes analog when the game asks it to
//! through its config mode; a card reads, writes and gives its ID as
//! Sony's 128 KB cards do.
//!
//! The player turns the sticks on and off with the Analog button, unless
//! the game locked the mode.
//!
//! Its two motors run as the game sets them, once it has said which bytes
//! drive them (config command 0x4D).
//!
//! Not yet: the multitap, and the cards' exact timing.

use tessera_core::{Button, InputState};

pub const CARD_SIZE: usize = 128 * 1024;

/// CPU cycles from a byte's end to the device's acknowledge.
const PAD_ACK: u32 = 338;
const CARD_ACK: u32 = 170;

/// The pad's 16 buttons as it sends them, a bit each, 0 while pressed.
const PAD_BITS: [(Button, u16); 16] = [
    (Button::Select, 0),
    (Button::L3, 1),
    (Button::R3, 2),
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
    /// The pad: the step, the command, and the byte sent after the
    /// command's `0x5A` (config commands' parameter).
    Pad { step: u8, cmd: u8, param: u8 },
    /// A card command (`R`, `W` or `S`), the step, and the sector.
    Card {
        cmd: u8,
        step: u16,
        sector: u16,
        checksum: u8,
        last: u8,
    },
}

/// A DualShock.
#[derive(Clone)]
pub struct Pad {
    /// The buttons, 0 while pressed.
    pub buttons: u16,
    /// The sticks as the pad sends them: right X and Y, left X and Y,
    /// 0x80 centered, 0 up or left.
    sticks: [u8; 4],
    /// The pad sends its sticks (ID 0x73), not only buttons (0x41).
    pub analog: bool,
    /// The game locked the mode: the Analog button does nothing.
    locked: bool,
    /// The Analog button was down last frame.
    analog_held: bool,
    /// The pad is in config mode (ID 0xF3), taking the commands that set
    /// it up.
    config: bool,
    /// Which of a read's six bytes drives a motor: 0 the small one (on or
    /// off), 1 the large one (its speed), else none (0xFF).
    rumble_map: [u8; 6],
    /// The motors as last set: the small one on, the large one's speed.
    pub small_motor: bool,
    pub large_motor: u8,
}

impl Pad {
    fn new() -> Self {
        Self {
            buttons: 0xFFFF,
            sticks: [0x80; 4],
            analog: false,
            locked: false,
            analog_held: false,
            config: false,
            rumble_map: [0xFF; 6],
            small_motor: false,
            large_motor: 0,
        }
    }

    /// The pad from a frame's input.
    pub fn set_input(&mut self, input: &InputState) {
        self.buttons = PAD_BITS.iter().fold(0xFFFF, |pad, &(b, bit)| {
            if input.is_pressed(b) {
                pad & !(1 << bit)
            } else {
                pad
            }
        });
        let held = input.is_pressed(Button::Analog);
        if held && !self.analog_held && !self.locked {
            self.analog = !self.analog;
        }
        self.analog_held = held;
        let axis = |v: f32| ((v.clamp(-1.0, 1.0) + 1.0) * 127.5).round() as u8;
        let (l, r) = (input.left_stick, input.right_stick);
        self.sticks = [axis(r.0), axis(r.1), axis(l.0), axis(l.1)];
    }

    /// What the pad sends after `0x5A` for `cmd`, and how many bytes.
    fn reply(&self, cmd: u8, param: u8) -> ([u8; 6], usize) {
        // A digital pad has no L3 or R3.
        let pad = if self.analog || self.config { self.buttons } else { self.buttons | 6 };
        let [r_x, r_y, l_x, l_y] = self.sticks;
        let buttons = [pad as u8, (pad >> 8) as u8, r_x, r_y, l_x, l_y];
        if !self.config {
            return (buttons, if self.analog { 6 } else { 2 });
        }
        let reply = match (cmd, param) {
            (0x42 | 0x43, _) => buttons,
            // The pad's type and whether its Analog LED is lit.
            (0x45, _) => [1, 2, self.analog as u8, 2, 1, 0],
            (0x46, 0) => [0, 0, 1, 2, 0, 0x0A],
            (0x46, 1) => [0, 0, 1, 1, 1, 0x14],
            (0x47, _) => [0, 0, 2, 0, 1, 0],
            (0x4C, 0) => [0, 0, 0, 4, 0, 0],
            (0x4C, 1) => [0, 0, 0, 7, 0, 0],
            // The motors' mapping as it was; the bytes sent replace it.
            (0x4D, _) => self.rumble_map,
            _ => [0; 6],
        };
        (reply, 6)
    }
}

pub struct Sio {
    /// Each port's pad; port 2's answers only while it's plugged in.
    pub pads: [Pad; 2],
    pub plugged: [bool; 2],
    /// A pad plugged in starts analog (the `analog` setting).
    pub start_analog: bool,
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
            pads: [Pad::new(), Pad::new()],
            plugged: [true, false],
            start_analog: false,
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
        self.pads[0].set_input(input);
    }

    /// Each player's pad from their input: port 1's, and port 2's if there
    /// is a second player. A pad plugged into port 2 starts as a new one.
    pub fn set_inputs(&mut self, inputs: &[InputState]) {
        self.pads[0].set_input(inputs.first().unwrap_or(&InputState::default()));
        let second = inputs.get(1);
        if second.is_some() && !self.plugged[1] {
            self.pads[1] = Pad { analog: self.start_analog, ..Pad::new() };
        }
        self.plugged[1] = second.is_some();
        if let Some(input) = second {
            self.pads[1].set_input(input);
        }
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
            0x4 => self.status(),
            0x8 => self.mode,
            0xA => self.ctrl,
            0xE => self.baud,
            _ => 0,
        }
    }

    /// JOY_STAT, which only the port's events change.
    pub fn status(&self) -> u16 {
        1 | (self.rx.is_some() as u16) << 1 | (self.transfer.is_none() as u16) << 2 | (self.irq as u16) << 9
    }

    pub fn write(&mut self, reg: u32, value: u16) {
        match reg {
            0x0 => self.send(value as u8),
            0x8 => self.mode = value,
            0xA => {
                if value & 1 << 6 != 0 {
                    // Reset: the port's registers. The pad and the cards
                    // keep their own state (games reset between reads).
                    *self = Self {
                        pads: self.pads.clone(),
                        plugged: self.plugged,
                        start_analog: self.start_analog,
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

    /// Cycles until [`Sio::tick`] next does something: a byte arriving,
    /// or its acknowledgment.
    pub fn next_event(&self) -> u32 {
        match (self.transfer, self.ack_wait) {
            (Some((left, ..)), _) | (None, Some(left)) => left,
            _ => u32::MAX,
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
                0x01 if self.plugged[port] => {
                    self.device = Device::Pad { step: 0, cmd: 0, param: 0 };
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
            Device::Pad { step, cmd, param } => self.pad_byte(port, step, cmd, param, byte),
            Device::Card { .. } => self.card(port, byte),
        }
    }

    /// The pad's answer to `byte`, at `step` bytes after the `0x01`: its ID
    /// (0x41 digital, 0x73 analog, 0xF3 in config mode), `0x5A`, then the
    /// command's reply. Config mode's own commands (0x44 to 0x4D) are
    /// taken only there, and take effect at the exchange's end.
    fn pad_byte(&mut self, port: usize, step: u8, cmd: u8, param: u8, byte: u8) -> (u8, bool) {
        let (cmd, param) = match step {
            0 => (byte, 0),
            2 => (cmd, byte),
            _ => (cmd, param),
        };
        let pad = &mut self.pads[port];
        // Set mode's second byte: 3 locks the Analog button, else frees it.
        if step == 3 && cmd == 0x44 && pad.config {
            pad.locked = byte == 3;
        }
        self.device = Device::Pad { step: step + 1, cmd, param };
        match step {
            0 if byte == 0x42 || byte == 0x43 || (pad.config && (0x40..=0x4F).contains(&byte)) => {
                (if pad.config { 0xF3 } else if pad.analog { 0x73 } else { 0x41 }, true)
            }
            0 => {
                self.device = Device::Gone;
                (0xFF, false)
            }
            1 => (0x5A, true),
            _ => {
                let (reply, len) = pad.reply(cmd, param);
                let i = step as usize - 2;
                if i < 6 {
                    match cmd {
                        0x42 => match pad.rumble_map[i] {
                            0 => pad.small_motor = byte & 1 != 0,
                            1 => pad.large_motor = byte,
                            _ => {}
                        },
                        0x4D if pad.config => pad.rumble_map[i] = byte,
                        _ => {}
                    }
                }
                let last = i + 1 >= len;
                if last {
                    self.device = Device::Gone;
                    match cmd {
                        0x43 if param < 2 => pad.config = param == 1,
                        0x44 if pad.config && param < 2 => pad.analog = param == 1,
                        _ => {}
                    }
                }
                (reply.get(i).copied().unwrap_or(0xFF), !last)
            }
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
            Device::Pad { step, cmd, param } => (2, [step as u16, cmd as u16, param as u16, 0, 0, 0]),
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
            2 => Device::Pad {
                step: f[0] as u8,
                cmd: f[1] as u8,
                param: f[2] as u8,
            },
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
// Not the pad's buttons or sticks: they're the player's, frame by frame.
crate::state::fields!(Pad { analog, locked, analog_held, config, rumble_map, small_motor, large_motor });
crate::state::fields!(Sio {
    pads,
    plugged,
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
        talk_to(sio, 0, bytes)
    }

    /// The same to `port` (0 or 1, bit 13 of the control register).
    fn talk_to(sio: &mut Sio, port: u16, bytes: &[u8]) -> Vec<u8> {
        let select = 0x1003 | port << 13;
        sio.write(0xE, 0x88);
        sio.write(0xA, select);
        bytes
            .iter()
            .map(|&b| {
                sio.write(0x0, b as u16);
                while sio.transfer.is_some() || sio.ack_wait.is_some() {
                    sio.tick(100);
                }
                sio.write(0xA, select | 0x10); // acknowledge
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
    fn port_2_has_a_pad_while_a_second_player_plays() {
        let mut sio = Sio::new();
        let read = [0x01, 0x42, 0, 0, 0];
        assert_eq!(talk_to(&mut sio, 1, &read), [0xFF; 5], "nothing plugged in");
        sio.write(0xA, 0);
        let mut theirs = InputState::default();
        theirs.set(Button::Start, true);
        sio.set_inputs(&[InputState::default(), theirs]);
        assert_eq!(talk_to(&mut sio, 1, &read), [0xFF, 0x41, 0x5A, 0xF7, 0xFF]);
        sio.write(0xA, 0);
        assert_eq!(talk_to(&mut sio, 0, &read)[3], 0xFF, "port 1's player pressed nothing");
        sio.write(0xA, 0);
        sio.set_inputs(&[InputState::default()]);
        assert_eq!(talk_to(&mut sio, 1, &read), [0xFF; 5], "unplugged again");
    }

    #[test]
    fn the_game_turns_the_pad_analog_and_reads_the_sticks() {
        let mut sio = Sio::new();
        let mut input = InputState::default();
        input.left_stick = (1.0, -1.0);
        input.set(Button::L3, true);
        sio.set_input(&input);
        let mut exchange = |bytes: &[u8]| {
            let reply = talk(&mut sio, bytes);
            sio.write(0xA, 0);
            reply
        };
        // Config mode, analog on, config mode off: then ID 0x73 and the
        // sticks (right centered; left pushed right and up), L3 down.
        assert_eq!(exchange(&[0x01, 0x43, 0, 1, 0])[1], 0x41);
        assert_eq!(exchange(&[0x01, 0x44, 0, 1, 3, 0, 0, 0, 0])[1], 0xF3);
        assert_eq!(exchange(&[0x01, 0x45, 0, 0, 0, 0, 0, 0, 0])[3..6], [1, 2, 1]);
        exchange(&[0x01, 0x43, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            exchange(&[0x01, 0x42, 0, 0, 0, 0, 0, 0, 0]),
            [0xFF, 0x73, 0x5A, 0xFD, 0xFF, 0x80, 0x80, 0xFF, 0x00]
        );
    }

    #[test]
    fn the_analog_button_toggles_unless_the_game_locked_it() {
        let mut sio = Sio::new();
        let press = |sio: &mut Sio, on: bool| {
            let mut input = InputState::default();
            input.set(Button::Analog, on);
            sio.set_input(&input);
        };
        press(&mut sio, true);
        press(&mut sio, true);
        assert!(sio.pads[0].analog, "a press turns it on, holding doesn't flip it back");
        press(&mut sio, false);
        for bytes in [[0x01, 0x43, 0, 1, 0, 0, 0, 0, 0], [0x01, 0x44, 0, 0, 3, 0, 0, 0, 0]] {
            talk(&mut sio, &bytes);
            sio.write(0xA, 0);
        }
        assert!(!sio.pads[0].analog && sio.pads[0].locked);
        press(&mut sio, true);
        assert!(!sio.pads[0].analog, "locked digital");
    }

    #[test]
    fn resetting_the_port_leaves_the_pad_in_its_mode() {
        // libpad resets the port between exchanges (007: The World Is Not
        // Enough), and the pad's config mode is the pad's, not the port's.
        let mut sio = Sio::new();
        talk(&mut sio, &[0x01, 0x43, 0, 1, 0]);
        sio.write(0xA, 0x40);
        assert_eq!(talk(&mut sio, &[0x01, 0x45, 0])[1], 0xF3);
    }

    #[test]
    fn the_motors_run_once_mapped() {
        let mut sio = Sio::new();
        let exchange = |sio: &mut Sio, bytes: &[u8]| {
            talk(sio, bytes);
            sio.write(0xA, 0);
        };
        // Unmapped, a read's bytes move nothing.
        exchange(&mut sio, &[0x01, 0x42, 0, 1, 0xFF]);
        // Config mode; small motor on byte 0, large on byte 1; out again.
        exchange(&mut sio, &[0x01, 0x43, 0, 1, 0]);
        exchange(&mut sio, &[0x01, 0x4D, 0, 0, 1, 0xFF, 0xFF, 0xFF, 0xFF]);
        exchange(&mut sio, &[0x01, 0x43, 0, 0, 0, 0, 0, 0, 0]);
        assert!(!sio.pads[0].small_motor && sio.pads[0].large_motor == 0);
        exchange(&mut sio, &[0x01, 0x42, 0, 1, 0xC0]);
        assert!(sio.pads[0].small_motor);
        assert_eq!(sio.pads[0].large_motor, 0xC0);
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
