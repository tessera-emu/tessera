//! Two Game Boys joined by a link cable, run as one system: trades,
//! battles and two-player games on one device.
//!
//! They take turns an instruction at a time, the one behind going first,
//! so neither is ever more than an instruction (24 clocks) from the other;
//! a bit takes 512 on the cable, or 16 on the Color's fast clock. It's
//! always the same order, so a pair is as deterministic as one.
//!
//! Each has its own cartridge, buttons, settings and save: see
//! [`System::machine`]. The pictures go side by side in one frame, with
//! nothing between them: 320 across is exactly 4× on a 720p screen and 6×
//! at 1080p.

use tessera_core::{
    BiosFile, CheatFormat, Framebuffer, InputState, MemoryRegion, SettingDef, StateError,
    StateReader, StateWriter, System, SystemInfo,
};

use crate::{CYCLES_PER_FRAME, GameBoy};

const STATE_TAG: [u8; 4] = *b"GBLK";
const STATE_VERSION: u16 = 1;

pub struct Linked {
    machines: [GameBoy; 2],
    /// Clocks each ran past the end of the last frame.
    over: [u64; 2],
    frame: Framebuffer,
    /// The second's sound, to throw away.
    unheard: Vec<f32>,
}

impl Linked {
    pub fn new(mut first: GameBoy, mut second: GameBoy) -> Self {
        first.mem.linked = true;
        second.mem.linked = true;
        let mut pair = Self {
            machines: [first, second],
            over: [0; 2],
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
            // One has turned a Super Game Boy border on or off.
            self.frame = Framebuffer::new(width, height);
            self.frame
                .pixels
                .as_chunks_mut::<4>()
                .0
                .fill([0, 0, 0, 0xFF]);
            self.copy(1 - i);
        }
        self.copy(i);
    }

    fn copy(&mut self, i: usize) {
        let x = if i == 0 {
            0
        } else {
            self.machines[0].framebuffer().width
        };
        let from = self.machines[i].framebuffer();
        let top = (self.frame.height - from.height) / 2;
        let (row, out_row) = (from.width as usize * 4, self.frame.width as usize * 4);
        for (y, line) in from.pixels.chunks_exact(row).enumerate() {
            let at = (top as usize + y) * out_row + x as usize * 4;
            self.frame.pixels[at..at + row].copy_from_slice(line);
        }
    }

    /// Carry the bits machine `i` clocked out since it last ran, and bring
    /// back the other's.
    fn exchange(&mut self, i: usize) {
        let [a, b] = &mut self.machines;
        let (clocking, other) = if i == 0 { (a, b) } else { (b, a) };
        while clocking.mem.link_edges > 0 {
            clocking.mem.link_edges -= 1;
            let (out, back) = (clocking.mem.link_out(), other.mem.link_answer());
            clocking.mem.link_shift(back);
            other.mem.link_clocked(out);
        }
    }
}

impl System for Linked {
    fn info(&self) -> SystemInfo {
        self.machines[0].info()
    }

    fn uses_left_stick(&self) -> bool {
        self.machines[0].uses_left_stick()
    }

    fn run_frame(&mut self, input: &InputState) {
        self.run_frame_with(&[Some(*input)]);
    }

    /// A frame's time for both. Their screens needn't be in step, so each
    /// picture goes up as that screen finishes it.
    fn run_frame_with(&mut self, inputs: &[Option<InputState>]) {
        let mut end = [0; 2];
        for (i, m) in self.machines.iter_mut().enumerate() {
            end[i] = m.cycles() + CYCLES_PER_FRAME - self.over[i];
            m.begin_frame(&inputs.get(i).copied().flatten().unwrap_or_default());
        }
        let mut drawn = [false; 2];
        loop {
            // How far each has to go; the one with further is behind.
            let left = [0, 1].map(|i| end[i].saturating_sub(self.machines[i].cycles()));
            let i = usize::from(left[1] > left[0]);
            if left[i] == 0 {
                break;
            }
            let m = &mut self.machines[i];
            m.step();
            if m.mem.ppu.take_frame_ready() {
                m.draw_frame(m.mem.ppu.lcd_on());
                self.draw(i);
                drawn[i] = true;
            }
            if self.machines[i].mem.link_edges > 0 {
                self.exchange(i);
            }
        }
        for i in 0..2 {
            self.over[i] = self.machines[i].cycles() - end[i];
            // A screen that's off draws nothing; show that.
            if !drawn[i] && !self.machines[i].mem.ppu.lcd_on() {
                self.machines[i].draw_frame(false);
                self.draw(i);
            }
            self.machines[i].end_frame();
        }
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
        self.load(r, false)
    }

    fn load_state_as_saved(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.load(r, true)
    }

    fn reset(&mut self) {
        for m in &mut self.machines {
            m.reset();
            m.mem.linked = true;
        }
        self.over = [0; 2];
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

    // What follows is the first machine's. `apply_setting` and `load_bios`
    // can power it off and on, which unplugs the cable.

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
        let result = self.machines[0].apply_setting(key, value);
        self.machines[0].mem.linked = true;
        result
    }

    fn bios_files(&self) -> &'static [BiosFile] {
        self.machines[0].bios_files()
    }

    fn load_bios(&mut self, file_name: &str, data: &[u8]) -> Result<(), String> {
        let result = self.machines[0].load_bios(file_name, data);
        self.machines[0].mem.linked = true;
        result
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

    fn rumble(&self) -> f32 {
        self.machines[0].rumble()
    }
}

impl Linked {
    fn load(&mut self, r: &mut StateReader, as_saved: bool) -> Result<(), StateError> {
        let version = r.section(STATE_TAG)?;
        if version != STATE_VERSION {
            return Err(StateError::UnsupportedVersion {
                section: STATE_TAG,
                version,
            });
        }
        for i in 0..2 {
            self.over[i] = r.u64()?.min(CYCLES_PER_FRAME);
            let mut one = StateReader::new(r.blob()?);
            let m = &mut self.machines[i];
            if as_saved {
                m.load_state_as_saved(&mut one)?
            } else {
                m.load_state(&mut one)?
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Cartridge;
    use tessera_core::{Bus, Button};

    /// A game that sends what it has and shows what it gets, forever. The
    /// byte to send is at 0xC000 and the last one received goes to 0xC001;
    /// `sc` is 0x81 to give the clock or 0x80 to wait for it.
    ///
    /// ```text
    /// 0150: LD A,(0xC000) ; LDH (0x01),A ; LD A,sc ; LDH (0x02),A
    /// 0159: LDH A,(0x02) ; AND 0x80 ; JR NZ,-6
    /// 015F: LDH A,(0x01) ; LD (0xC001),A ; LD HL,0xC002 ; INC (HL)
    /// 0168: (with the clock) wait a little ; JR back
    /// ```
    fn game(sc: u8) -> GameBoy {
        let mut rom = vec![0u8; 0x8000];
        rom[0x100..0x104].copy_from_slice(&[0x00, 0xC3, 0x50, 0x01]);
        let mut code = vec![0xFA, 0x00, 0xC0, 0xE0, 0x01, 0x3E, sc, 0xE0, 0x02];
        code.extend([0xF0, 0x02, 0xE6, 0x80, 0x20, 0xFA]);
        code.extend([0xF0, 0x01, 0xEA, 0x01, 0xC0, 0x21, 0x02, 0xC0, 0x34]);
        if sc & 1 != 0 {
            // LD B,0 ; DEC B ; JR NZ,-3: time for the other to get ready.
            code.extend([0x06, 0x00, 0x05, 0x20, 0xFD]);
        }
        let back = -(code.len() as i32 + 2);
        code.extend([0x18, back as i8 as u8]);
        rom[0x150..0x150 + code.len()].copy_from_slice(&code);
        GameBoy::new(Some(Cartridge::from_bytes(rom).unwrap()))
    }

    fn set(pair: &mut Linked, i: usize, v: u8) {
        pair.machines[i].mem.write8(0xC000, v);
    }

    fn got(pair: &Linked, i: usize) -> u8 {
        pair.machines[i].mem.peek8(0xC001)
    }

    #[test]
    fn bytes_go_both_ways() {
        for (a, b) in [(0x81, 0x80), (0x80, 0x81)] {
            let mut pair = Linked::new(game(a), game(b));
            for (x, y) in [(0x12, 0xC5), (0xFF, 0x00), (0x01, 0x80)] {
                set(&mut pair, 0, x);
                set(&mut pair, 1, y);
                for _ in 0..3 {
                    pair.run_frame(&InputState::default());
                }
                assert_eq!((got(&pair, 0), got(&pair, 1)), (y, x));
            }
            let count = |i: usize| pair.machines[i].mem.peek8(0xC002);
            assert_eq!(count(0), count(1), "a byte each time");
        }
    }

    #[test]
    fn without_an_answer_the_clock_still_runs() {
        // The other isn't listening: zeros, where an empty socket gives ones.
        let mut idle = GameBoy::new(None);
        idle.mem.write8(0xFF02, 0);
        let mut pair = Linked::new(game(0x81), idle);
        set(&mut pair, 0, 0x55);
        pair.run_frame(&InputState::default());
        assert_eq!(got(&pair, 0), 0x00);
        // Both waiting for a clock: neither gets anything.
        let mut pair = Linked::new(game(0x80), game(0x80));
        // The count of bytes received, which nothing has cleared yet.
        for m in &mut pair.machines {
            m.mem.write8(0xC002, 0);
        }
        pair.run_frame(&InputState::default());
        assert_eq!([0, 1].map(|i| pair.machines[i].mem.peek8(0xC002)), [0, 0]);
    }

    #[test]
    fn each_has_its_own_buttons_picture_and_time() {
        let mut pair = Linked::new(game(0x81), game(0x80));
        assert_eq!(
            (pair.framebuffer().width, pair.framebuffer().height),
            (320, 144)
        );
        let mut right = InputState::default();
        right.set(Button::Start, true);
        for _ in 0..100 {
            pair.run_frame_with(&[None, Some(right)]);
        }
        assert_eq!(
            [0, 1].map(|i| pair.machines[i].mem.joypad),
            [0, GameBoy::joypad_bits(&right)]
        );
        let ran = [0, 1].map(|i| pair.machines[i].cycles());
        for r in ran {
            assert!(r.abs_diff(100 * CYCLES_PER_FRAME) < 100, "{ran:?}");
        }
        let mut sound = Vec::new();
        pair.drain_audio(&mut sound);
        // 100 frames at 48 kHz, in stereo.
        assert!(sound.len().abs_diff(160_740) < 200, "{}", sound.len());
    }

    #[test]
    fn a_state_holds_both() {
        let mut pair = Linked::new(game(0x81), game(0x80));
        set(&mut pair, 0, 0x3C);
        set(&mut pair, 1, 0xA5);
        for _ in 0..7 {
            pair.run_frame(&InputState::default());
        }
        let mut w = StateWriter::new();
        pair.save_state(&mut w);
        let state = w.into_bytes();
        let run = |pair: &mut Linked| {
            (0..20).for_each(|_| pair.run_frame(&InputState::default()));
            let mut w = StateWriter::new();
            pair.save_state(&mut w);
            w.into_bytes()
        };
        let on = run(&mut pair);
        let mut other = Linked::new(game(0x81), game(0x80));
        other.load_state(&mut StateReader::new(&state)).unwrap();
        assert!(run(&mut other) == on, "runs on the same");
        // One machine's own state goes on alone.
        let mut w = StateWriter::new();
        pair.machine(1).unwrap().save_state(&mut w);
        let mut alone = game(0x80);
        alone
            .load_state(&mut StateReader::new(&w.into_bytes()))
            .unwrap();
        assert_eq!(alone.mem.peek8(0xC001), 0x3C);
    }
}
