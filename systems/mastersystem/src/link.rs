//! Two Game Gears joined by the Gear-to-Gear cable, run as one system.
//!
//! They take turns an instruction at a time, the one behind going first,
//! as two Game Boys do in `tessera-gb`, and the pictures go side by side.
//! A byte crosses whole when its last bit would have.

use tessera_core::{
    BiosFile, CheatFormat, Framebuffer, InputState, MemoryRegion, SettingDef, StateError,
    StateReader, StateWriter, System, SystemInfo,
};

use crate::{CLOCKS_PER_LINE, Console};

const STATE_TAG: [u8; 4] = *b"GGLK";
const STATE_VERSION: u16 = 1;
const CLOCKS_PER_FRAME: u64 = CLOCKS_PER_LINE as u64 * 262;

/// How far behind the first the second comes on, in clocks. Two real ones
/// are never in step, and games that settle who's who by which spoke first
/// (Mortal Kombat II) wait for good if they are.
const BEHIND: [u64; 2] = [0, 23_456];

pub struct Linked {
    machines: [Console; 2],
    /// Clocks each ran past the end of the last frame.
    over: [u64; 2],
    frame: Framebuffer,
    /// The second's sound, to throw away.
    unheard: Vec<f32>,
}

impl Linked {
    pub fn new(mut first: Console, mut second: Console) -> Self {
        first.wires.ext.linked = true;
        second.wires.ext.linked = true;
        let mut pair = Self {
            machines: [first, second],
            over: BEHIND,
            frame: Framebuffer::new(0, 0),
            unheard: Vec::new(),
        };
        pair.draw(0);
        pair.draw(1);
        pair
    }

    /// Put machine `i`'s picture in the frame.
    fn draw(&mut self, i: usize) {
        let [a, b] = [0, 1].map(|i| {
            let f = self.machines[i].framebuffer();
            (f.width, f.height)
        });
        let (width, height) = (a.0 + b.0, a.1.max(b.1));
        if (self.frame.width, self.frame.height) != (width, height) {
            self.frame = Framebuffer::new(width, height);
        }
        let from = self.machines[i].framebuffer();
        let x = if i == 0 { 0 } else { a.0 };
        let (row, out_row) = (from.width as usize * 4, width as usize * 4);
        for (y, line) in from.pixels.chunks_exact(row).enumerate() {
            let at = y * out_row + x as usize * 4;
            self.frame.pixels[at..at + row].copy_from_slice(line);
        }
    }
}

impl System for Linked {
    fn info(&self) -> SystemInfo {
        self.machines[0].info()
    }

    fn run_frame(&mut self, input: &InputState) {
        self.run_frame_with(&[Some(*input)]);
    }

    /// A frame's time for both. Their screens needn't be in step, so each
    /// picture goes up as that screen finishes it.
    fn run_frame_with(&mut self, inputs: &[Option<InputState>]) {
        let mut end = [0; 2];
        for (i, m) in self.machines.iter_mut().enumerate() {
            end[i] = m.wires.time + CLOCKS_PER_FRAME - self.over[i];
            m.begin(&[inputs.get(i).copied().flatten()]);
        }
        loop {
            // How far each has to go; the one with further is behind.
            let left = [0, 1].map(|i| end[i].saturating_sub(self.machines[i].wires.time));
            let i = usize::from(left[1] > left[0]);
            if left[i] == 0 {
                break;
            }
            let [a, b] = &mut self.machines;
            let (this, other) = if i == 0 { (a, b) } else { (b, a) };
            this.step();
            other.wires.ext.hear(this.wires.ext.crossed());
            if let Some((value, speed)) = this.wires.ext.sent.take() {
                other.wires.ext.receive(value, speed);
            }
            if std::mem::take(&mut this.wires.frame) {
                self.draw(i);
            }
        }
        self.over = [0, 1].map(|i| self.machines[i].wires.time - end[i]);
    }

    fn framebuffer(&self) -> &Framebuffer {
        &self.frame
    }

    /// The first's only: two games' music at once is a muddle.
    fn drain_audio(&mut self, out: &mut Vec<f32>) {
        self.machines[0].drain_audio(out);
        self.machines[1].drain_audio(&mut self.unheard);
        self.unheard.clear();
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.section(STATE_TAG, STATE_VERSION);
        for (m, over) in self.machines.iter().zip(self.over) {
            w.u64(over);
            let mut one = StateWriter::new();
            m.save_state(&mut one);
            w.blob(&one.into_bytes());
        }
    }

    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let version = r.section(STATE_TAG)?;
        if version != STATE_VERSION {
            return Err(StateError::UnsupportedVersion {
                section: STATE_TAG,
                version,
            });
        }
        for (m, over) in self.machines.iter_mut().zip(&mut self.over) {
            *over = r.u64()?.min(CLOCKS_PER_FRAME);
            m.load_state(&mut StateReader::new(r.blob()?))?;
        }
        Ok(())
    }

    fn reset(&mut self) {
        self.machines.iter_mut().for_each(System::reset);
        self.over = BEHIND;
    }

    fn diagnostics(&self) -> Vec<String> {
        self.machines.iter().flat_map(System::diagnostics).collect()
    }

    fn machine(&self, i: usize) -> Option<&dyn System> {
        self.machines.get(i).map(|m| m as &dyn System)
    }

    fn machine_mut(&mut self, i: usize) -> Option<&mut dyn System> {
        self.machines.get_mut(i).map(|m| m as &mut dyn System)
    }

    // What follows is the first machine's.

    fn memory_regions(&self) -> Vec<MemoryRegion> {
        self.machines[0].memory_regions()
    }

    fn read_memory(&self, region: &str, offset: usize, buf: &mut [u8]) -> bool {
        self.machines[0].read_memory(region, offset, buf)
    }

    fn write_memory(&mut self, region: &str, offset: usize, data: &[u8]) -> bool {
        self.machines[0].write_memory(region, offset, data)
    }

    fn settings(&self) -> &'static [SettingDef] {
        self.machines[0].settings()
    }

    fn apply_setting(&mut self, key: &str, value: &str) -> Result<(), String> {
        self.machines[0].apply_setting(key, value)
    }

    fn bios_files(&self) -> &'static [BiosFile] {
        self.machines[0].bios_files()
    }

    fn load_bios(&mut self, file_name: &str, data: &[u8]) -> Result<(), String> {
        self.machines[0].load_bios(file_name, data)
    }

    fn cheat_formats(&self) -> &'static [CheatFormat] {
        self.machines[0].cheat_formats()
    }

    fn check_cheat(&self, code: &str) -> Result<(), String> {
        self.machines[0].check_cheat(code)
    }

    fn set_cheats(&mut self, codes: &[String]) -> Result<(), String> {
        self.machines[0].set_cheats(codes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tessera_core::Button;

    /// A game that sends the byte at $C000 whenever it can, and has the
    /// interrupt put what comes at $C001, counting at $C002. It also holds
    /// lines 0 to 3 at $C003 and shows how they are at $C004.
    fn game(drives: bool) -> Console {
        let mut rom = vec![0u8; 0x8000];
        rom[0x7FF0..0x7FF8].copy_from_slice(b"TMR SEGA");
        rom[0x7FFF] = 0x70;
        let direction = if drives { 0xF0 } else { 0xFF };
        // LD SP,$DFF0; the directions; send, receive and interrupt.
        let code = [
            0x31, 0xF0, 0xDF, 0x3E, direction, 0xD3, 0x02, 0x3E, 0x38, 0xD3, 0x05,
            // IN A,($05); RRCA; JR C,+5; LD A,($C000); OUT ($03),A
            0xDB, 0x05, 0x0F, 0x38, 0x05, 0x3A, 0x00, 0xC0, 0xD3, 0x03,
            // LD A,($C003); OUT ($01),A; IN A,($01); LD ($C004),A; back
            0x3A, 0x03, 0xC0, 0xD3, 0x01, 0xDB, 0x01, 0x32, 0x04, 0xC0, 0x18, 0xEA,
        ];
        rom[0x100..0x100 + code.len()].copy_from_slice(&code);
        rom[..3].copy_from_slice(&[0xC3, 0x00, 0x01]);
        // PUSH AF; IN A,($04); LD ($C001),A; LD A,($C002); INC A; and back.
        let interrupt = [
            0xF5, 0xDB, 0x04, 0x32, 0x01, 0xC0, 0x3A, 0x02, 0xC0, 0x3C, 0x32, 0x02, 0xC0, 0xF1,
            0xED, 0x45,
        ];
        rom[0x66..0x66 + interrupt.len()].copy_from_slice(&interrupt);
        Console::new(&rom, 0, true).unwrap()
    }

    fn at(pair: &Linked, i: usize, offset: usize) -> u8 {
        let mut value = [0];
        pair.machines[i].read_memory("wram", offset, &mut value);
        value[0]
    }

    fn set(pair: &mut Linked, i: usize, offset: usize, value: u8) {
        pair.machines[i].write_memory("wram", offset, &[value]);
    }

    fn state(pair: &Linked) -> Vec<u8> {
        let mut w = StateWriter::new();
        pair.save_state(&mut w);
        w.into_bytes()
    }

    #[test]
    fn bytes_and_lines_cross() {
        let mut pair = Linked::new(game(true), game(false));
        for (x, y) in [(0x12, 0xC5), (0xFF, 0x00), (0x01, 0x80)] {
            set(&mut pair, 0, 0, x);
            set(&mut pair, 1, 0, y);
            set(&mut pair, 0, 3, x);
            (0..3).for_each(|_| pair.run_frame(&InputState::default()));
            assert_eq!((at(&pair, 0, 1), at(&pair, 1, 1)), (y, x));
            let crossed = (x & 3) << 2 | x >> 2 & 3;
            assert_eq!(at(&pair, 1, 4) & 0xF, crossed, "the lines it holds");
        }
        // 480 bytes a second at the fastest: eight a frame.
        let before = at(&pair, 1, 2);
        (0..10).for_each(|_| pair.run_frame(&InputState::default()));
        assert!((78..=82).contains(&at(&pair, 1, 2).wrapping_sub(before)));
    }

    #[test]
    fn nothing_comes_with_no_cable() {
        let mut alone = game(false);
        alone.write_memory("wram", 1, &[0x33]);
        (0..3).for_each(|_| alone.run_frame(&InputState::default()));
        let mut got = [0; 4];
        alone.read_memory("wram", 1, &mut got);
        assert_eq!((got[0], got[1], got[3] & 0x7F), (0x33, 0, 0x7F));
    }

    #[test]
    fn line_6_falling_interrupts_and_crosses_straight() {
        let mut pair = Linked::new(game(false), game(false));
        let [a, b] = &mut pair.machines;
        a.wires.ext.write(5, 0, 0);
        b.wires.ext.write(5, 0, 0);
        b.wires.ext.write(2, 0x7F, 0);
        // The first holds line 6 up, 4 down and 5 up; then 6 down.
        a.wires.ext.write(2, 0x8F, 0);
        for (lines, interrupts) in [(0x60, false), (0x20, true), (0x60, false), (0x20, false)] {
            a.wires.ext.write(1, lines, 0);
            b.wires.ext.hear(a.wires.ext.crossed());
            assert_eq!(b.wires.ext.interrupt(0), interrupts, "{lines:02X}");
            assert_eq!(b.wires.ext.read(1) & 0x30, 0x10, "4 and 5 change places");
        }
        // Once, until it's switched off and on again.
        a.wires.ext.write(1, 0x60, 0);
        b.wires.ext.hear(a.wires.ext.crossed());
        b.wires.ext.write(2, 0xFF, 0);
        b.wires.ext.write(2, 0x7F, 0);
        a.wires.ext.write(1, 0x20, 0);
        b.wires.ext.hear(a.wires.ext.crossed());
        assert!(b.wires.ext.interrupt(0));
    }

    #[test]
    fn a_state_holds_both() {
        let mut pair = Linked::new(game(true), game(false));
        assert_eq!(
            (pair.framebuffer().width, pair.framebuffer().height),
            (320, 144)
        );
        set(&mut pair, 0, 0, 0x3C);
        set(&mut pair, 1, 0, 0xA5);
        let mut right = InputState::default();
        right.set(Button::Start, true);
        (0..7).for_each(|_| pair.run_frame_with(&[None, Some(right)]));
        let saved = state(&pair);
        let on = |pair: &mut Linked| {
            (0..20).for_each(|_| pair.run_frame(&InputState::default()));
            state(pair)
        };
        let expected = on(&mut pair);
        let mut other = Linked::new(game(true), game(false));
        other.load_state(&mut StateReader::new(&saved)).unwrap();
        assert!(on(&mut other) == expected, "runs on the same");
    }
}
