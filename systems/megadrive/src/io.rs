//! The three controller ports: seven lines each, which the console or what
//! is plugged in may drive, and what answers on them: pads, the adapters
//! that give a port four, the mouse and the light guns.

use tessera_core::{Button, InputState, StateError, StateReader, StateWriter};

/// Master clocks a six-button pad waits, after its select line last moved,
/// before it forgets how far through its answers it was: about 1.5 ms.
const PAD_TIMEOUT: u64 = 80_500;

/// The lines by their bits: a pad's select, and the two an adapter or a
/// mouse shakes hands on, the console's and its own.
const TH: u8 = 0x40;
const TR: u8 = 0x20;
const TL: u8 = 0x10;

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
    /// Sega's tap (the Team Player), with a pad for each who plays.
    Tap,
    /// Electronic Arts' 4 Way Play, which takes both ports: the four pads
    /// are read at the first, and the second says which.
    FourWay,
    FourWaySelect,
    Mouse,
    /// Sega's light gun.
    Menacer,
    /// Konami's.
    Justifier,
}

/// A pad, wherever it is plugged in.
#[derive(Clone, Copy, Default, Debug)]
pub struct Pad {
    six: bool,
    /// Whether there is one: a tap says which of its places are empty.
    present: bool,
    /// The buttons held, a bit each in [`Button`]'s order.
    held: u32,
    /// How many times the select line has risen since the pad last
    /// started over.
    rises: u8,
    /// When the select line last moved.
    moved: u64,
}

impl Pad {
    pub fn press(&mut self, input: Option<&InputState>) {
        self.present = input.is_some();
        let mut held = input.map_or(0, InputState::bits);
        // A pad can't be pushed two opposite ways at once.
        for both in [1 << Button::Up as u32 | 1 << Button::Down as u32, 1 << Button::Left as u32 | 1 << Button::Right as u32] {
            if held & both == both {
                held &= !both;
            }
        }
        self.held = held;
    }

    /// Four buttons as four lines, the first the highest; a held one is
    /// low.
    fn four(&self, buttons: [Button; 4]) -> u8 {
        buttons.into_iter().fold(0, |lines, b| lines << 1 | u8::from(self.held & (1 << b as u32) == 0))
    }

    fn ways(&self) -> u8 {
        self.four([Button::Right, Button::Left, Button::Down, Button::Up])
    }

    /// The six lines the pad drives, for where its select line stands.
    pub fn lines(&self, select: bool, clock: u64) -> u8 {
        let rises = if clock.saturating_sub(self.moved) > PAD_TIMEOUT { 0 } else { self.rises };
        // Start, A, C and B.
        let rest = self.four([Button::Start, Button::West, Button::East, Button::South]);
        if select {
            let second = (rest & 3) << 4;
            if self.six && rises == 3 {
                second | self.four([Button::Select, Button::L1, Button::North, Button::R1])
            } else {
                second | self.ways()
            }
        } else {
            let second = (rest & 0xC) << 2;
            match (self.six, rises) {
                // The third time low, the pad says what it is with four
                // lines low; the fourth, with four high.
                (true, 2) => second,
                (true, 3) => second | 0x0F,
                _ => second | self.ways() & 3,
            }
        }
    }

    /// The select line moved.
    fn select(&mut self, high: bool, clock: u64) {
        if clock.saturating_sub(self.moved) > PAD_TIMEOUT {
            self.rises = 0;
        }
        self.moved = clock;
        if high {
            self.rises = (self.rises + 1) & 3;
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.u8(self.rises);
        w.u64(self.moved);
    }

    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.rises = r.u8()? & 3;
        self.moved = r.u64()?;
        Ok(())
    }
}

/// One port: the console's registers for it and what is plugged in.
#[derive(Clone, Copy, Default)]
pub struct Port {
    device: Device,
    /// What the console wrote to the data register.
    data: u8,
    /// Which lines the console drives: a 1 is an output.
    control: u8,
    /// The serial registers: what is to send, what came, and the mode.
    serial: [u8; 3],
    /// The pads: the one, or an adapter's four.
    pub pads: [Pad; 4],
    /// How far through its answer a tap or a mouse is, or which pad of
    /// four is being read.
    step: u8,
    /// Reads for which the mouse is still busy.
    busy: u8,
    /// How far the mouse has gone since it was last asked, right and up,
    /// and what it is telling now.
    pub gone: (i32, i32),
    telling: (i16, i16),
    /// The mouse's or a gun's four buttons, high when held: for the mouse
    /// left, right, middle and Start; for a gun B, the trigger, C and
    /// Start.
    pub buttons: u8,
}

impl Port {
    pub fn new(device: Device) -> Port {
        // The send register starts as all ones.
        let mut port = Port { device, serial: [0xFF, 0, 0], ..Port::default() };
        for pad in &mut port.pads {
            pad.six = device != Device::ThreeButton;
        }
        port
    }

    pub fn device(&self) -> Device {
        self.device
    }

    /// Something else is plugged in while a game runs: what the console
    /// has set the port to stays.
    pub fn swap(&mut self, device: Device) {
        self.device = device;
        self.step = 0;
    }

    /// The lines as what is plugged in sees them: high unless the console
    /// drives them low.
    fn driven(&self) -> u8 {
        self.data | !self.control
    }

    /// What a tap has on its four lines at each step.
    fn tap(&self) -> u8 {
        match self.step {
            0 => 0x3,
            1 => 0xF,
            2 | 3 => 0x0,
            n @ 4..=7 => match self.pads[n as usize - 4] {
                Pad { present: false, .. } => 0xF,
                pad => u8::from(pad.six),
            },
            n => {
                let mut n = n - 8;
                for pad in self.pads.iter().filter(|p| p.present) {
                    match n {
                        0 => return pad.ways(),
                        1 => return pad.four([Button::Start, Button::West, Button::East, Button::South]),
                        2 if pad.six => return pad.four([Button::Select, Button::L1, Button::North, Button::R1]),
                        _ => n -= 2 + u8::from(pad.six),
                    }
                }
                0xF
            }
        }
    }

    fn mouse(&self) -> u8 {
        let (x, y) = self.telling;
        (match self.step {
            0 => 0x0,
            1 => 0xB,
            2 | 3 => 0xF,
            4 => i16::from(x < 0) | i16::from(y < 0) << 1,
            5 => i16::from(self.buttons),
            6 => x >> 4,
            7 => x,
            8 => y >> 4,
            _ => y,
        }) as u8
            & 0xF
    }

    /// The data register as the console reads it: its own bits where it
    /// drives a line, and the device's elsewhere.
    pub fn read(&mut self, clock: u64) -> u8 {
        let driven = self.driven();
        // The line that answers follows the console's.
        let answer = if driven & TR != 0 { TL } else { 0 };
        let lines = match self.device {
            Device::Nothing | Device::FourWaySelect => 0x7F,
            Device::ThreeButton | Device::SixButton => self.pads[0].lines(driven & TH != 0, clock) | TH,
            Device::Tap => self.tap() | answer | TR | TH,
            // How a game finds it.
            Device::FourWay if self.step & 4 != 0 => 0x7C,
            Device::FourWay => self.pads[self.step as usize & 3].lines(driven & TH != 0, clock) | TH,
            Device::Mouse => {
                let answer = if self.busy > 0 { answer ^ TL } else { answer };
                self.busy = self.busy.saturating_sub(1);
                self.mouse() | answer | TR | TH
            }
            Device::Menacer => self.buttons | TH,
            // What it is, while the console holds TH high.
            Device::Justifier if self.data & self.control & TH != 0 => 0x30,
            // The trigger and Start, low when held; the second gun, which
            // there isn't, holds neither.
            Device::Justifier => 0x70 | if driven & TR == 0 { !(self.buttons >> 1 & 1 | self.buttons >> 2 & 2) & 3 } else { 3 },
        };
        (self.data & (self.control | 0x80)) | (lines & !self.control & 0x7F)
    }

    /// Whether a gun here is looking for the beam.
    pub fn aims(&self) -> bool {
        // The Justifier's second gun has the turn while TR is high.
        self.control & 0x80 != 0
            && match self.device {
                Device::Menacer => true,
                Device::Justifier => self.driven() & (TH | TR) == TH,
                _ => false,
            }
    }

    /// The console writes the data register. True when the select line
    /// fell and the game has asked for that to be seen (bit 7 of the control
    /// register), which latches the video chip's counters.
    pub fn write(&mut self, value: u8, clock: u64) -> bool {
        let before = self.driven();
        self.data = value;
        self.moved(before, clock)
    }

    pub fn control(&self) -> u8 {
        self.control
    }

    pub fn set_control(&mut self, value: u8, clock: u64) -> bool {
        let before = self.driven();
        self.control = value;
        self.moved(before, clock)
    }

    fn moved(&mut self, before: u8, clock: u64) -> bool {
        let now = self.driven();
        let changed = before ^ now;
        match self.device {
            Device::ThreeButton | Device::SixButton if changed & TH != 0 => self.pads[0].select(now & TH != 0, clock),
            Device::FourWay if changed & TH != 0 => self.pads[self.step as usize & 3].select(now & TH != 0, clock),
            Device::Tap if now & TH != 0 => self.step = 0,
            Device::Tap if changed & (TH | TR) != 0 => self.step = (self.step + 1).min(20),
            Device::Mouse if changed & TH != 0 => {
                self.step = u8::from(now & TH == 0);
                if self.step == 1 {
                    self.telling = (self.gone.0 as i16, self.gone.1 as i16);
                }
            }
            Device::Mouse if changed & TR != 0 => {
                if (1..9).contains(&self.step) {
                    self.step += 1;
                    // Told, and so done with. *Panic!* only asks who is
                    // there, and hangs up, before it asks in earnest.
                    if self.step == 6 {
                        self.gone.0 -= i32::from(self.telling.0);
                        self.gone.1 -= i32::from(self.telling.1);
                    }
                }
                self.busy = 2;
            }
            _ => {}
        }
        self.control & 0x80 != 0 && changed & before & TH != 0
    }

    /// Which of four pads the second port has just asked the first for, or
    /// for its name.
    pub fn four_way(&self) -> Option<u8> {
        let lines = self.driven();
        (self.device == Device::FourWaySelect && lines & 3 == 0).then_some(lines >> 4 & 7)
    }

    pub fn choose(&mut self, pad: u8) {
        self.step = pad;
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
        for pad in &self.pads {
            pad.save_state(w);
        }
        w.u8(self.step);
        w.u8(self.busy);
        w.u32(self.gone.0 as u32);
        w.u32(self.gone.1 as u32);
        w.u16(self.telling.0 as u16);
        w.u16(self.telling.1 as u16);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.data = r.u8()?;
        self.control = r.u8()?;
        r.bytes_into(&mut self.serial)?;
        for pad in &mut self.pads {
            pad.load_state(r)?;
        }
        self.step = r.u8()?.min(20);
        self.busy = r.u8()?;
        self.gone = (r.u32()? as i32, r.u32()? as i32);
        self.telling = (r.u16()? as i16, r.u16()? as i16);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_port_that_asked_reports_its_select_line() {
        for (control, seen) in [(0x40, false), (0xC0, true)] {
            let mut port = Port::new(Device::SixButton);
            port.write(0x40, 0);
            port.set_control(control, 0);
            assert!(!port.write(0x40, 0));
            assert_eq!(port.write(0, 0), seen);
        }
    }

    fn held(buttons: &[Button]) -> InputState {
        InputState::from_bits(buttons.iter().fold(0, |bits, &b| bits | 1 << b as u32))
    }

    fn holding(device: Device, buttons: &[Button]) -> Port {
        let mut port = Port::new(device);
        port.pads[0].press(Some(&held(buttons)));
        port.set_control(0x40, 0);
        port
    }

    #[test]
    fn an_empty_port_reads_high() {
        let mut port = Port::new(Device::Nothing);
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

    #[test]
    fn opposite_ways_cancel() {
        let mut port = holding(Device::ThreeButton, &[Button::Up, Button::Down, Button::Left]);
        port.write(0x40, 0);
        assert_eq!(port.read(0) & 0xF, 0b1011);
    }

    /// Everything a tap or a mouse has to say, by the handshake.
    fn converse(port: &mut Port, steps: usize) -> Vec<u8> {
        port.write(TH | TR, 0);
        port.set_control(TH | TR, 0);
        let mut said = vec![port.read(0) & 0xF];
        let mut lines = TR;
        for _ in 0..steps {
            port.write(lines, 0);
            // The answering line comes to match.
            let read = (0..4).map(|_| port.read(0)).find(|r| (r & TL != 0) == (lines & TR != 0)).unwrap();
            said.push(read & 0xF);
            lines ^= TR;
        }
        said
    }

    #[test]
    fn a_tap_gives_each_pad_in_turn() {
        let mut port = Port::new(Device::Tap);
        port.pads[0].press(Some(&held(&[Button::Up])));
        port.pads[2].press(Some(&held(&[Button::South, Button::R1])));
        let said = converse(&mut port, 14);
        assert_eq!(said, [3, 0xF, 0, 0, 1, 0xF, 1, 0xF, 0xE, 0xF, 0xF, 0xF, 0xE, 0xE, 0xF]);
        // Asked again, it starts over.
        assert_eq!(converse(&mut port, 1), [3, 0xF]);
    }

    #[test]
    fn a_four_way_reads_the_pad_it_is_told_to() {
        let mut first = Port::new(Device::FourWay);
        let mut second = Port::new(Device::FourWaySelect);
        first.set_control(0x40, 0);
        first.write(0x40, 0);
        first.pads[2].press(Some(&held(&[Button::Left])));
        second.set_control(0x7F, 0);
        second.write(0x7C, 0);
        first.choose(second.four_way().unwrap());
        assert_eq!(first.read(0) & 3, 0, "its name");
        second.write(0x2C, 0);
        first.choose(second.four_way().unwrap());
        assert_eq!(first.read(0) & 0xF, 0b1011);
        second.write(0x2F, 0);
        assert_eq!(second.four_way(), None);
    }

    #[test]
    fn a_mouse_says_how_far_it_went() {
        let mut port = Port::new(Device::Mouse);
        port.gone = (-3, 255);
        port.buttons = 1;
        assert_eq!(converse(&mut port, 9), [0, 0xB, 0xF, 0xF, 1, 1, 0xF, 0xD, 0xF, 0xF]);
        assert_eq!(port.gone, (0, 0), "told once");
        // One that only asks who is there, reading once, finds it ready
        // and leaves it with what it had to tell.
        port.gone = (5, 0);
        assert_eq!(converse(&mut port, 1), [0, 0xB]);
        port.write(TH | TR, 0);
        port.write(TR, 0);
        assert_eq!(port.read(0) & TL, TL);
        assert_eq!(port.gone, (5, 0));
    }

    #[test]
    fn a_justifier_takes_turns_with_one_that_isnt_there() {
        let mut port = Port::new(Device::Justifier);
        port.buttons = 0b1010;
        // It says what it is, then is given TH to answer on, as Lethal
        // Enforcers does it.
        port.set_control(0x40, 0);
        port.write(TH, 0);
        assert_eq!(port.read(0), 0x70);
        port.write(0, 0);
        port.set_control(0xB0, 0);
        assert!(port.aims());
        assert_eq!(port.read(0) & 3, 0);
        port.buttons = 0;
        assert_eq!(port.read(0) & 3, 3);
        port.buttons = 0b1010;
        port.write(TR, 0);
        assert_eq!(port.read(0) & 3, 3);
        assert!(!port.aims());
    }
}
