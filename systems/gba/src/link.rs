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
    ///
    /// `ends` is when each machine's frame ends by its own clock, which is
    /// how far along each is: the transfer ends at one moment for them
    /// all, so one that has run a little ahead of `i` waits that much less.
    fn carry(&mut self, i: usize, since: u64, ends: &[u64]) {
        let mode = self.machines[i].bus.serial_mode();
        let cycles = self.machines[i].bus.serial_cycles(self.machines.len() - 1);
        let gone = self.machines[i].bus.now.saturating_sub(since);
        let left = |m: &Gba, k: usize| ends[k] as i64 - m.bus.now as i64;
        let mine = left(&self.machines[i], i);
        let ends_at: Vec<u64> = self
            .machines
            .iter()
            .enumerate()
            .map(|(k, m)| (cycles as i64 - gone as i64 - (mine - left(m, k))).max(1) as u64)
            .collect();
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
                    m.bus.serial_receive(ends_at[k], heard);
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
            self.machines[k].bus.serial_receive(ends_at[k], [from[0], from[1], 0xFFFF, 0xFFFF]);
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
                self.carry(i, since, &end);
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
            // All at the same point of their frames.
            let ends: Vec<u64> = l.machines.iter().map(|m| m.bus.now).collect();
            l.carry(i, since, &ends);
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

    /// How long until machine `i` is no longer busy.
    fn until_done(l: &mut Linked, i: usize) -> u64 {
        let from = l.machines[i].bus.now;
        while read(l, i, SIOCNT) & 0x80 != 0 {
            l.machines[i].step();
        }
        l.machines[i].bus.now - from
    }

    #[test]
    fn a_transfer_ends_at_one_moment_for_a_machine_that_ran_ahead() {
        let mut l = machines(2);
        multi(&mut l);
        // The child has run 700 clocks further into the frame than the
        // parent, as one that was halted does.
        let (parent, child) = (l.machines[0].bus.now, l.machines[1].bus.now);
        l.machines[0].bus.write16(SIOCNT, 0x6083, Access::N);
        let since = l.machines[0].bus.serial.started.take().unwrap();
        l.carry(0, since, &[parent + 50_000, child + 50_000 - 700]);
        let (first, second) = (until_done(&mut l, 0), until_done(&mut l, 1));
        assert!(first > 5_000, "at 115,200 baud: {first}");
        // To within an instruction.
        assert!((690..=710).contains(&(first - second)), "{first} and {second}");
        // The BIOS sends a game word after word: one that ended late would
        // lose the next.
    }

    #[test]
    fn a_machine_with_no_cartridge_waits_in_its_bios() {
        let game: Vec<u8> = 0xEAFF_FFFEu32.to_le_bytes().into_iter().chain([0; 0x1FC]).collect();
        let with = |rom: &[u8]| {
            let mut m = Gba::new(rom.to_vec());
            m.apply_setting("boot_rom", "false").unwrap();
            m.set_bios(&[0; 0x4000]).unwrap();
            m
        };
        // The handheld's starts from the top, whatever the setting:
        // there's no game to skip to.
        assert!(with(&[]).cpu.r[15] < 0x4000 && with(&[]).multiboot.is_none());
        assert!(with(&game).cpu.r[15] >= 0x0800_0000);
        // Ours listens in Multi-Player mode.
        let mut ours = Gba::new(Vec::new());
        assert!(ours.multiboot.is_some() && Gba::new(game).multiboot.is_none());
        assert_eq!(ours.bus.serial_mode(), Mode::Multi);
        ours.reset();
        assert!(ours.multiboot.is_some());
    }

    /// The first machine sends a halfword as a game would, and this is
    /// what the second answered.
    fn sent(l: &mut Linked, word: u16) -> u16 {
        write(l, 0, SEND, word);
        write(l, 0, SIOCNT, 0x2083);
        l.run_frame(&InputState::default());
        read(l, 0, MULTI + 2)
    }

    /// A game's part of sending itself: find the other machine, send it
    /// the header, and agree on the keys. Then the BIOS's call, with
    /// `hand` mixed into the checksum last on the taking end.
    fn share(l: &mut Linked, game: &[u8], spoil: u16) {
        const PARAM: u32 = 0x0200_0000;
        const SRC: u32 = 0x0200_1000;
        write(l, 0, RCNT, 0);
        write(l, 0, SIOCNT, 0x2003);
        assert_eq!(sent(l, 0x6200), 0, "it's there");
        assert_eq!(sent(l, 0x6200), 0x7202, "and it's the second machine");
        assert_eq!(sent(l, 0x6102), 0x7202);
        for i in 0..0x60u16 {
            assert_eq!(sent(l, 0x1000 + i), (0x60 - i) << 8 | 2, "header word {i}");
        }
        assert_eq!(sent(l, 0x6200), 2);
        assert_eq!(sent(l, 0x6202), 0x7202);
        assert_eq!(sent(l, 0x63D1), 0x7202);
        let data = sent(l, 0x63D1);
        assert_eq!(data >> 8, 0x73);
        let hand = (0x11 + (data & 0xFF) + 0xFF + 0xFF) & 0xFF;
        assert_eq!(sent(l, 0x6400 | (hand ^ spoil)) >> 8, 0x73);

        let m = &mut l.machines[0];
        for (i, byte) in game.iter().enumerate() {
            m.bus.write8(SRC + i as u32, *byte, Access::N);
        }
        for (at, byte) in [(0x19, data as u8), (0x1A, 0xFF), (0x1B, 0xFF), (0x1C, 0xD1), (0x1E, 2)] {
            m.bus.write8(PARAM + at, byte, Access::N);
        }
        m.bus.write32(PARAM + 0x20, SRC, Access::N);
        m.bus.write32(PARAM + 0x24, SRC + game.len() as u32, Access::N);
        // `SWI 0x25` in Multi-Player mode, from the game's first instruction.
        let was = m.cpu.cpsr;
        m.multiboot = crate::multiboot::Multiboot::send(&mut m.bus, PARAM, 1, was, 0x0800_0000);
        assert!(m.multiboot.is_some());
    }

    /// A game to send: it stays where it starts.
    fn small_game() -> Vec<u8> {
        let mut game: Vec<u8> = (0..0x200u32).map(|i| (i * 7 + 3) as u8).collect();
        game[..4].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes());
        game
    }

    fn sharing() -> Linked {
        let rom: Vec<u8> = 0xEAFF_FFFEu32.to_le_bytes().into_iter().chain([0; 0x1FC]).collect();
        Linked::new(vec![Gba::new(rom), Gba::new(Vec::new())])
    }

    #[test]
    fn our_bios_sends_a_game_to_a_machine_with_no_cartridge() {
        let (mut l, game) = (sharing(), small_game());
        share(&mut l, &game, 0);
        // Partway through, a save state: both ends go on from it.
        for _ in 0..5 {
            l.run_frame(&InputState::default());
        }
        assert!(l.machines.iter().all(|m| m.multiboot.is_some()), "still at it");
        let mut state = StateWriter::new();
        l.save_state(&mut state);
        let state = state.into_bytes();
        for again in [false, true] {
            if again {
                l.load_state(&mut StateReader::new(&state)).unwrap();
                assert!(l.machines.iter().all(|m| m.multiboot.is_some()));
            }
            for _ in 0..20 {
                l.run_frame(&InputState::default());
            }
            assert!(l.machines.iter().all(|m| m.multiboot.is_none()), "done");
            assert_eq!(l.machines[0].cpu.r[0], 0, "and the call says so");
            let taken = &mut l.machines[1];
            let got: Vec<u8> = (0..game.len() as u32).map(|i| taken.bus.read8(0x0200_00C0 + i, Access::N)).collect();
            // How it came and which machine this is, written over the game.
            assert_eq!(got[4..6], [3, 1]);
            assert_eq!((&got[..4], &got[6..]), (&game[..4], &game[6..]));
            assert_eq!(taken.bus.read16(0x0200_0002, Access::N), 0x1001, "the header");
            assert!((0x0200_00C0..0x0200_00D0).contains(&taken.cpu.r[15]), "running it: {:08X}", taken.cpu.r[15]);
        }
    }

    #[test]
    fn a_game_that_arrives_wrong_is_not_started() {
        let mut l = sharing();
        share(&mut l, &small_game(), 1);
        for _ in 0..25 {
            l.run_frame(&InputState::default());
        }
        assert!(l.machines[0].multiboot.is_none() && l.machines[1].multiboot.is_some(), "it waits for another");
        assert_eq!(l.machines[0].cpu.r[0], 1);
        // And a call with nothing on the cable, or no game, fails.
        let mut alone = machines(2);
        let m = &mut alone.machines[0];
        assert!(crate::multiboot::Multiboot::send(&mut m.bus, 0x0200_0000, 1, 0, 0).is_none(), "no game described");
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
