//! The three controller ports: seven lines each, which the console or what
//! is plugged in may drive, and the pads that answer on them.

use tessera_core::{Button, InputState, StateError, StateReader, StateWriter};

/// Master clocks a six-button pad waits, after its select line last moved,
/// before it forgets how far through its answers it was: about 1.5 ms.
const PAD_TIMEOUT: u64 = 80_500;

/// What is plugged into a port.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Device {
    /// Nothing: every line reads high.
    #[default]
    Nothing,
    /// The pad the console came with: A, B, C and Start.
    ThreeButton,
    /// The later pad, with X, Y, Z and Mode.
    SixButton,
}

/// One port: the console's registers for it and the pad's own memory.
#[derive(Clone, Copy, Default)]
pub struct Port {
    pub device: Device,
    /// What the console wrote to the data register.
    data: u8,
    /// Which lines the console drives: a 1 is an output.
    control: u8,
    /// The serial registers: what is to send, what came, and the mode.
    serial: [u8; 3],
    /// The buttons held, a bit each in [`Button`]'s order.
    held: u32,
    /// How many times the select line has risen since the pad last
    /// started over.
    rises: u8,
    /// When the select line last moved.
    moved: u64,
}

impl Port {
    pub fn new(device: Device) -> Port {
        // The send register starts as all ones.
        Port { device, serial: [0xFF, 0, 0], ..Port::default() }
    }

    pub fn press(&mut self, input: &InputState) {
        self.held = input.bits();
    }

    fn down(&self, b: Button) -> u8 {
        u8::from(self.held & (1 << b as u32) == 0)
    }

    /// The select line as the pad sees it: high unless the console drives
    /// it low.
    fn select(&self) -> bool {
        self.control & 0x40 == 0 || self.data & 0x40 != 0
    }

    /// The six lines the pad drives, for where its select line stands.
    fn pad(&self, clock: u64) -> u8 {
        let up_down = self.down(Button::Up) | self.down(Button::Down) << 1;
        let all_four = up_down | self.down(Button::Left) << 2 | self.down(Button::Right) << 3;
        let rises = if clock.saturating_sub(self.moved) > PAD_TIMEOUT { 0 } else { self.rises };
        let six = self.device == Device::SixButton;
        if self.select() {
            let second = self.down(Button::South) << 4 | self.down(Button::East) << 5;
            if six && rises == 3 {
                second | self.down(Button::R1) | self.down(Button::North) << 1 | self.down(Button::L1) << 2 | self.down(Button::Select) << 3
            } else {
                second | all_four
            }
        } else {
            let second = self.down(Button::West) << 4 | self.down(Button::Start) << 5;
            match (six, rises) {
                // The third time low, the pad says what it is with four
                // lines low; the fourth, with four high.
                (true, 2) => second,
                (true, 3) => second | 0x0F,
                _ => second | up_down,
            }
        }
    }

    /// The data register as the console reads it: its own bits where it
    /// drives a line, and the device's elsewhere.
    pub fn read(&self, clock: u64) -> u8 {
        let lines = match self.device {
            Device::Nothing => 0x7F,
            _ => self.pad(clock) | 0x40,
        };
        (self.data & (self.control | 0x80)) | (lines & !self.control & 0x7F)
    }

    /// The console writes the data register. True when the select line
    /// fell, which is what a light gun's latch watches.
    pub fn write(&mut self, value: u8, clock: u64) -> bool {
        let before = self.select();
        self.data = value;
        self.moved_to(before, clock)
    }

    pub fn control(&self) -> u8 {
        self.control
    }

    pub fn set_control(&mut self, value: u8, clock: u64) -> bool {
        let before = self.select();
        self.control = value;
        self.moved_to(before, clock)
    }

    fn moved_to(&mut self, before: bool, clock: u64) -> bool {
        let now = self.select();
        if now == before {
            return false;
        }
        if clock.saturating_sub(self.moved) > PAD_TIMEOUT {
            self.rises = 0;
        }
        self.moved = clock;
        if now {
            self.rises = (self.rises + 1) & 3;
        }
        !now
    }

    pub fn serial(&self, which: usize) -> u8 {
        self.serial[which]
    }

    pub fn set_serial(&mut self, which: usize, value: u8) {
        // What came in can't be written, and the mode's low three bits are
        // the port's to say.
        match which {
            0 => self.serial[0] = value,
            2 => self.serial[2] = value & 0xF8,
            _ => {}
        }
    }

    /// The reset button: the registers go back, the pad keeps its place.
    pub fn reset(&mut self) {
        self.data = 0;
        self.control = 0;
        self.serial = [0xFF, 0, 0];
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u8(self.data);
        w.u8(self.control);
        w.bytes(&self.serial);
        w.u8(self.rises);
        w.u64(self.moved);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.data = r.u8()?;
        self.control = r.u8()?;
        r.bytes_into(&mut self.serial)?;
        self.rises = r.u8()? & 3;
        self.moved = r.u64()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holding(device: Device, buttons: &[Button]) -> Port {
        let mut port = Port::new(device);
        port.held = buttons.iter().fold(0, |bits, &b| bits | 1 << b as u32);
        port.set_control(0x40, 0);
        port
    }

    #[test]
    fn an_empty_port_reads_high() {
        let port = Port::new(Device::Nothing);
        assert_eq!(port.read(0), 0x7F);
    }

    #[test]
    fn a_three_button_pad_answers_in_two_halves() {
        let mut port = holding(Device::ThreeButton, &[Button::Up, Button::East, Button::West, Button::Start]);
        port.write(0x40, 10);
        // Select high: C, B, right, left, down, up; a held button is low.
        assert_eq!(port.read(10), 0x40 | 0b01_1110);
        port.write(0x00, 20);
        // Select low: Start, A, two lines low, down, up.
        assert_eq!(port.read(20), 0b00_0010);
    }

    #[test]
    fn a_six_button_pad_gives_the_rest_on_the_third_rise() {
        let mut port = holding(Device::SixButton, &[Button::L1, Button::Select]);
        let mut clock = 100;
        let mut pulse = |port: &mut Port| {
            port.write(0x00, clock);
            let low = port.read(clock);
            port.write(0x40, clock + 50);
            clock += 100;
            (low, port.read(clock - 50))
        };
        // Setting the port up has already taken the select line low and
        // high once.
        port.write(0x40, 0);
        assert_eq!(pulse(&mut port), (0x33, 0x7F));
        // The third low names the pad; the high after it holds Mode, X, Y, Z.
        assert_eq!(pulse(&mut port), (0x30, 0x40 | 0x30 | 0b0011));
        // Left alone for a while, it starts over.
        assert_eq!(port.read(clock + PAD_TIMEOUT + 1), 0x7F);
    }

    #[test]
    fn a_line_the_console_drives_reads_as_written() {
        let mut port = Port::new(Device::ThreeButton);
        port.set_control(0x7F, 0);
        port.write(0x25, 0);
        assert_eq!(port.read(0), 0x25);
    }
}
