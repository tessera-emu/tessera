//! Two to four machines joined by a link cable, run as one system:
//! trades, battles and multi-player games on one device.
//!
//! They take turns an instruction at a time, the one furthest behind
//! going first, so none is ever more than an instruction from the others:
//! the shortest transfer takes 64 clocks, and a Multi-Player one
//! thousands. It's always the same order, so linked machines are as
//! deterministic as one.
//!
//! The first machine is the one at the cable's small plug: the parent in
//! Multi-Player mode, and the one whose bits reach the second in Normal
//! mode. Each has its own cartridge, buttons, settings and save: see
//! [`System::machine`]. Two pictures go side by side and three or four in
//! a grid of two by two, with nothing between them.

use tessera_core::{
    BiosFile, CheatFormat, Framebuffer, InputState, MemoryRegion, SettingDef, StateError, StateReader, StateWriter, System, SystemInfo,
};

use crate::bus::serial::Mode;
use crate::{CYCLES_PER_FRAME, Gba, ppu};

const STATE_TAG: [u8; 4] = *b"GALK";
const STATE_VERSION: u16 = 1;

/// The most machines a cable joins.
pub const MOST: usize = 4;

const WIDTH: usize = ppu::WIDTH;
const HEIGHT: usize = ppu::HEIGHT;

pub struct Linked {
    machines: Vec<Gba>,
    /// Clocks each ran past the end of the last frame.
    over: Vec<u64>,
    frame: Framebuffer,
    /// The others' sound, to throw away.
    unheard: Vec<f32>,
}

impl Linked {
    /// Join two to four machines, the first the parent.
    ///
    /// # Panics
    /// With fewer than two or more than four.
    pub fn new(machines: Vec<Gba>) -> Self {
        assert!((2..=MOST).contains(&machines.len()), "a cable joins two to four machines");
        let count = machines.len();
        let (across, down) = if count == 2 { (2, 1) } else { (2, 2) };
        let mut frame = Framebuffer::new((WIDTH * across) as u32, (HEIGHT * down) as u32);
        frame.pixels.as_chunks_mut::<4>().0.fill([0, 0, 0, 0xFF]);
        let mut linked = Self { over: vec![0; count], machines, frame, unheard: Vec::new() };
        linked.plug_in();
        for i in 0..count {
            linked.draw(i);
        }
        linked
    }

    pub fn machines(&self) -> usize {
        self.machines.len()
    }

    /// Tell each machine where on the cable it is.
    fn plug_in(&mut self) {
        let count = self.machines.len() as u8;
        for (i, m) in self.machines.iter_mut().enumerate() {
            m.bus.serial.id = i as u8;
            m.bus.serial.machines = count;
        }
        self.look();
    }

    /// What each machine sees of the others: whether all are in
    /// Multi-Player mode, and the data line of the one before it.
    fn look(&mut self) {
        let ready = self.machines.iter().all(|m| m.bus.serial_mode() == Mode::Multi);
        let mut line = true;
        for m in &mut self.machines {
            let s = &mut m.bus.serial;
            s.ready = ready;
            s.si = line;
            s.changed = false;
            line = m.bus.serial_so();
        }
    }

    /// Carry the transfer machine `i` started at `since`.
    fn carry(&mut self, i: usize, since: u64) {
        let mode = self.machines[i].bus.serial_mode();
        let cycles = self.machines[i].bus.serial_cycles(self.machines.len() - 1);
        let gone = self.machines[i].bus.now.saturating_sub(since);
        let sends: Vec<[u16; 2]> = self.machines.iter().map(|m| m.bus.serial_sends()).collect();
        let modes: Vec<Mode> = self.machines.iter().map(|m| m.bus.serial_mode()).collect();
        if mode == Mode::Multi {
            // Each machine in the mode sends its halfword, and all of them
            // hear all of it; one that isn't leaves the line high.
            let mut heard = [0xFFFF; 4];
            for (k, slot) in heard.iter_mut().enumerate().take(self.machines.len()) {
                if modes[k] == Mode::Multi {
                    *slot = sends[k][0];
                }
            }
            for (k, m) in self.machines.iter_mut().enumerate() {
                if modes[k] == Mode::Multi {
                    m.bus.serial_receive(if k == i { cycles.saturating_sub(gone) } else { cycles }, heard);
                }
            }
            return;
        }
        // Normal: bits go down the cable one way, each machine hearing
        // the one before it. The first hears nothing: its line is high.
        for k in 0..self.machines.len() {
            let waits = k != i && modes[k] == mode && self.machines[k].bus.serial_waits();
            if k != i && !waits {
                continue;
            }
            let from = k.checked_sub(1).filter(|&p| modes[p] == mode).map_or([0xFFFF; 2], |p| sends[p]);
            let delay = if k == i { cycles.saturating_sub(gone) } else { cycles };
            self.machines[k].bus.serial_receive(delay, [from[0], from[1], 0xFFFF, 0xFFFF]);
        }
    }

    /// Put machine `i`'s picture in its place in the frame.
    fn draw(&mut self, i: usize) {
        let from = self.machines[i].framebuffer();
        let (left, top) = ((i % 2) * WIDTH, (i / 2) * HEIGHT);
        let out_row = self.frame.width as usize * 4;
        for (y, line) in from.pixels.as_chunks::<{ WIDTH * 4 }>().0.iter().enumerate() {
            let at = (top + y) * out_row + left * 4;
            self.frame.pixels[at..at + WIDTH * 4].copy_from_slice(line);
        }
    }

    fn load(&mut self, r: &mut StateReader, as_saved: bool) -> Result<(), StateError> {
        let version = r.section(STATE_TAG)?;
        if version != STATE_VERSION {
            return Err(StateError::UnsupportedVersion { section: STATE_TAG, version });
        }
        for i in 0..self.machines.len() {
            self.over[i] = r.u64()?.min(CYCLES_PER_FRAME);
            let mut one = StateReader::new(r.blob()?);
            let m = &mut self.machines[i];
            if as_saved { m.load_state_as_saved(&mut one)? } else { m.load_state(&mut one)? }
        }
        self.plug_in();
        for i in 0..self.machines.len() {
            self.draw(i);
        }
        Ok(())
    }
}

impl System for Linked {
    fn info(&self) -> SystemInfo {
        self.machines[0].info()
    }

    fn run_frame(&mut self, input: &InputState) {
        self.run_frame_with(&[Some(*input)]);
    }

    /// A frame's time for all. Their screens needn't be in step, so each
    /// picture goes up as that screen finishes it.
    fn run_frame_with(&mut self, inputs: &[Option<InputState>]) {
        let count = self.machines.len();
        let mut end = vec![0; count];
        for (i, m) in self.machines.iter_mut().enumerate() {
            end[i] = m.bus.now + CYCLES_PER_FRAME - self.over[i];
            m.begin_frame(&inputs.get(i).copied().flatten().unwrap_or_default());
        }
        loop {
            // The one with furthest to go is behind: it goes.
            let (i, left) = (0..count).map(|i| (i, end[i].saturating_sub(self.machines[i].bus.now))).max_by_key(|&(i, left)| (left, count - i)).unwrap();
            if left == 0 {
                break;
            }
            let m = &mut self.machines[i];
            m.step();
            if m.bus.frame_done {
                m.end_frame();
                self.draw(i);
            }
            if let Some(since) = self.machines[i].bus.serial.started.take() {
                self.carry(i, since);
            }
            if self.machines[i].bus.serial.changed {
                self.look();
            }
        }
        for i in 0..count {
            self.over[i] = self.machines[i].bus.now - end[i];
        }
    }

    fn framebuffer(&self) -> &Framebuffer {
        &self.frame
    }

    /// The first's only: several games' music at once is a muddle.
    fn drain_audio(&mut self, out: &mut Vec<f32>) {
        let (first, rest) = self.machines.split_first_mut().expect("two or more");
        first.drain_audio(out);
        for m in rest {
            m.drain_audio(&mut self.unheard);
            self.unheard.clear();
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.section(STATE_TAG, STATE_VERSION);
        for (m, over) in self.machines.iter().zip(&self.over) {
            w.u64(*over);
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
        }
        self.over.fill(0);
        self.plug_in();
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

    fn check_cheat_lines(&self, lines: &[&str]) -> Result<(), String> {
        self.machines[0].check_cheat_lines(lines)
    }

    fn set_cheats(&mut self, codes: &[String]) -> Result<(), String> {
        self.machines[0].set_cheats(codes)
    }

    fn set_cheat_groups(&mut self, cheats: &[Vec<String>]) -> Result<(), String> {
        self.machines[0].set_cheat_groups(cheats)
    }

    fn rumble(&self) -> f32 {
        self.machines[0].rumble()
    }

    fn game_frames(&self) -> Option<u64> {
        self.machines[0].game_frames()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tessera_cpu::arm7tdmi::{Access, ArmBus};

    const SIOCNT: u32 = 0x0400_0128;
    const SEND: u32 = 0x0400_012A;
    const MULTI: u32 = 0x0400_0120;
    const RCNT: u32 = 0x0400_0134;
    const IF: u32 = 0x0400_0202;

    /// Machines whose games do nothing: the test is the game.
    fn machines(count: usize) -> Linked {
        // B to itself.
        let rom: Vec<u8> = 0xEAFF_FFFEu32.to_le_bytes().into_iter().chain([0; 0x1FC]).collect();
        Linked::new((0..count).map(|_| Gba::new(rom.clone())).collect())
    }

    fn write(l: &mut Linked, i: usize, addr: u32, value: u16) {
        l.machines[i].bus.write16(addr, value, Access::N);
        if let Some(since) = l.machines[i].bus.serial.started.take() {
            l.carry(i, since);
        }
        l.look();
    }

    fn read(l: &mut Linked, i: usize, addr: u32) -> u16 {
        l.machines[i].bus.read16(addr, Access::N)
    }

    fn multi(l: &mut Linked) {
        for i in 0..l.machines() {
            write(l, i, RCNT, 0);
            write(l, i, SIOCNT, 0x6003);
            write(l, i, SEND, 0x1110 * (i as u16 + 1));
        }
    }

    #[test]
    fn every_machine_hears_every_other_in_multi_player() {
        for count in 2..=4 {
            let mut l = machines(count);
            write(&mut l, 0, RCNT, 0);
            write(&mut l, 0, SIOCNT, 0x6003);
            assert_eq!(read(&mut l, 0, SIOCNT) & 0xC, 0, "the parent, and not all are ready");
            multi(&mut l);
            for i in 0..count {
                let expect = if i == 0 { 0x8 } else { 0xC };
                assert_eq!(read(&mut l, i, SIOCNT) & 0xC, expect, "machine {i} of {count}");
            }
            // A child can't start one; the parent can.
            write(&mut l, 1, SIOCNT, 0x6083);
            assert_eq!(read(&mut l, 1, SIOCNT) & 0x80, 0);
            write(&mut l, 0, SIOCNT, 0x6083);
            for i in 0..count {
                assert_eq!(read(&mut l, i, SIOCNT) & 0x80, 0x80, "machine {i} is busy");
            }
            l.run_frame(&InputState::default());
            let mut expect = [0xFFFF; 4];
            for (i, slot) in expect.iter_mut().enumerate().take(count) {
                *slot = 0x1110 * (i as u16 + 1);
            }
            for i in 0..count {
                let heard = [0, 2, 4, 6].map(|at| read(&mut l, i, MULTI + at));
                assert_eq!(heard, expect, "machine {i} of {count}");
                assert_eq!(read(&mut l, i, SIOCNT) & 0xB0, (i as u16) << 4, "done, and it knows which it is");
                assert_eq!(read(&mut l, i, IF) & 0x80, 0x80, "and was told");
            }
        }
    }

    #[test]
    fn a_machine_out_of_the_mode_leaves_its_place_high() {
        let mut l = machines(3);
        multi(&mut l);
        write(&mut l, 2, RCNT, 0x8000);
        assert_eq!(read(&mut l, 0, SIOCNT) & 8, 0, "not all ready");
        write(&mut l, 0, SIOCNT, 0x6083);
        l.run_frame(&InputState::default());
        let heard = [0, 2, 4, 6].map(|at| read(&mut l, 1, MULTI + at));
        assert_eq!(heard, [0x1110, 0x2220, 0xFFFF, 0xFFFF]);
    }

    #[test]
    fn normal_mode_sends_one_way_down_the_cable() {
        let mut l = machines(2);
        // The second waits for the clock; the first gives it.
        for i in 0..2 {
            write(&mut l, i, RCNT, 0);
            write(&mut l, i, SIOCNT, 0x5008);
            write(&mut l, i, MULTI, 0x1234 + i as u16);
            write(&mut l, i, MULTI + 2, 0xABCD + i as u16);
        }
        assert_eq!(read(&mut l, 1, SIOCNT) & 4, 4, "the first's line shows on the second");
        write(&mut l, 0, SIOCNT, 0x5001);
        assert_eq!(read(&mut l, 1, SIOCNT) & 4, 0);
        write(&mut l, 1, SIOCNT, 0x5080);
        write(&mut l, 0, SIOCNT, 0x5081);
        l.run_frame(&InputState::default());
        assert_eq!([read(&mut l, 1, MULTI), read(&mut l, 1, MULTI + 2)], [0x1234, 0xABCD]);
        assert_eq!([read(&mut l, 0, MULTI), read(&mut l, 0, MULTI + 2)], [0xFFFF, 0xFFFF], "nothing comes back");
        for i in 0..2 {
            assert_eq!(read(&mut l, i, SIOCNT) & 0x80, 0, "machine {i} is done");
            assert_eq!(read(&mut l, i, IF) & 0x80, 0x80);
        }
        // A byte, with nobody waiting for it: only the sender finishes.
        for i in 0..2 {
            write(&mut l, i, SIOCNT, 0x0000);
            write(&mut l, i, SEND, 0x55 + i as u16);
        }
        write(&mut l, 0, SIOCNT, 0x0081);
        l.run_frame(&InputState::default());
        assert_eq!(read(&mut l, 0, SIOCNT) & 0x80, 0);
        assert_eq!(read(&mut l, 1, SEND) & 0xFF, 0x56, "the second wasn't listening");
        assert_eq!(read(&mut l, 0, SEND) & 0xFF, 0xFF);
    }

    #[test]
    fn a_machine_by_itself_hears_itself_and_a_high_line() {
        let rom: Vec<u8> = 0xEAFF_FFFEu32.to_le_bytes().into_iter().chain([0; 0x1FC]).collect();
        let mut gba = Gba::new(rom);
        let b = &mut gba.bus;
        b.write16(RCNT, 0, Access::N);
        b.write16(SIOCNT, 0x6000, Access::N);
        assert_eq!(b.read16(SIOCNT, Access::N) & 0xC, 0xC, "no cable reads as a child, ready");
        b.write16(SEND, 0xBEEF, Access::N);
        b.write16(SIOCNT, 0x6080, Access::N);
        gba.run_frame(&InputState::default());
        let b = &mut gba.bus;
        assert_eq!([0, 2, 4, 6].map(|at| b.read16(MULTI + at, Access::N)), [0xBEEF, 0xFFFF, 0xFFFF, 0xFFFF]);
        assert_eq!(b.read16(SIOCNT, Access::N) & 0x80, 0);
        // Normal mode: its own clock ends the transfer, another's never comes.
        b.write16(SIOCNT, 0x0081, Access::N);
        b.write16(SIOCNT, 0x0081, Access::N);
        gba.run_frame(&InputState::default());
        assert_eq!(gba.bus.read16(SIOCNT, Access::N) & 0x84, 0x04);
        assert_eq!(gba.bus.read16(SEND, Access::N) & 0xFF, 0xFF);
        gba.bus.write16(SIOCNT, 0x0080, Access::N);
        gba.run_frame(&InputState::default());
        assert_eq!(gba.bus.read16(SIOCNT, Access::N) & 0x80, 0x80);
    }

    #[test]
    fn linked_machines_replay_from_a_save_state_and_tile_their_pictures() {
        let mut l = machines(3);
        assert_eq!((l.framebuffer().width, l.framebuffer().height), (480, 320));
        assert_eq!(machines(2).framebuffer().height, 160);
        multi(&mut l);
        write(&mut l, 0, SIOCNT, 0x6080);
        let mut w = StateWriter::new();
        l.save_state(&mut w);
        let state = w.into_bytes();
        l.run_frame(&InputState::default());
        let after = read(&mut l, 2, MULTI + 2);
        assert_eq!(after, 0x2220);
        write(&mut l, 1, SEND, 0);
        l.load_state(&mut StateReader::new(&state)).unwrap();
        assert_eq!(read(&mut l, 2, MULTI + 2), 0, "back before the transfer ended");
        l.run_frame(&InputState::default());
        assert_eq!(read(&mut l, 2, MULTI + 2), 0x2220);
        // The cable survives a reset.
        l.reset();
        assert_eq!(l.machines[2].bus.serial.id, 2);
    }
}
