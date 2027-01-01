//! The arcade board with a cartridge in, as a frontend runs it.

use std::time::{SystemTime, UNIX_EPOCH};

use tessera_core::{
    BiosFile, Button, Framebuffer, InputState, Key, MemoryRegion, SettingDef, StateError,
    StateReader, StateWriter, System, SystemInfo,
};
use tessera_cpu::m68k;

use crate::bios::{Bios, Chips, Region};
use crate::board::{Board, FREE_PLAY, OPERATORS_MENU, Setup};
use crate::cart::{Cart, LoadError};
use crate::controls::{Held, PANEL, PANEL_COIN, PANEL_START, Pressed};
use crate::video::{HEIGHT, WIDTH};
use crate::{BIOS, INFO, SETTINGS};

pub struct NeoGeo {
    cpu: m68k::Cpu,
    /// Nothing until there's a BIOS: the cartridge waits beside it.
    board: Option<Board>,
    cart: Option<Cart>,
    chips: Chips,
    region: Region,
    setup: Setup,
    /// SNK's number for the game.
    number: u32,
    hide_edges: bool,
    /// Where the ball's player last pointed, in dots.
    pointed: Option<(i32, i32)>,
    blank: Framebuffer,
    resets: u32,
}

impl NeoGeo {
    /// With a cartridge, a `.neo` file's image.
    pub fn new(image: Vec<u8>) -> Result<NeoGeo, LoadError> {
        let cart = Cart::new(image)?;
        let held = Held::of(cart.number);
        Ok(NeoGeo {
            cpu: m68k::Cpu::default(),
            board: None,
            number: cart.number,
            cart: Some(cart),
            hide_edges: false,
            pointed: None,
            chips: Chips::default(),
            region: Region::Europe,
            setup: Setup {
                held,
                ..Setup::default()
            },
            blank: Framebuffer::new(WIDTH, HEIGHT),
            resets: 0,
        })
    }

    /// Take the chips of a BIOS that were in the game's own archive: if it's
    /// whole, it serves until there's a `neogeo.zip`.
    pub fn take_bios(&mut self, chips: Chips) {
        self.chips = chips;
        let _ = self.choose_bios();
    }

    /// Put in the BIOS for the region, of those there are.
    fn choose_bios(&mut self) -> Result<(), String> {
        let bios = match self.chips.knowing(self.held(), self.region) {
            Some(bios) => bios,
            None => self.chips.bios(self.region, self.setup.home)?,
        };
        self.set_bios(bios);
        Ok(())
    }

    /// Put a BIOS in, and switch the power on. What a battery keeps, and the
    /// memory card, stay.
    pub fn set_bios(&mut self, bios: Bios) {
        let (cart, kept) = match self.board.take() {
            Some(Board { wires, .. }) => (wires.cart, Some((wires.backup, wires.card))),
            None => (
                self.cart.take().expect("the cartridge waits for the board"),
                None,
            ),
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.map_or(0, |d| d.as_secs());
        let board = self.board.insert(Board::new(cart, bios, self.setup, now));
        if let Some(kept) = kept {
            (board.wires.backup, board.wires.card) = kept;
        }
        board.wires.video.hide_edges(self.hide_edges);
        self.cpu = m68k::Cpu::default();
        self.press_reset();
    }

    fn press_reset(&mut self) {
        if let Some(board) = &mut self.board {
            board.reset();
            self.cpu.reset(board);
        }
    }

    /// How often the watchdog has started the board over.
    pub fn resets(&self) -> u32 {
        self.resets
    }

    /// What's plugged in: the home console has no place for some.
    fn held(&self) -> Held {
        match self.setup.held {
            held if !self.setup.home || held == Held::Mahjong => held,
            _ => Held::Pads,
        }
    }

    /// Turn the ball or the dials as far as the players did in a frame: by
    /// whatever points at the picture, or by a stick or the pad's arrows.
    fn turn(&mut self, inputs: &[Option<InputState>]) {
        let held = self.held();
        let Some(board) = self.board.as_mut().filter(|_| held.turns()) else {
            return;
        };
        let by_pad = |input: &InputState| {
            let way =
                |less, more| i32::from(input.is_pressed(more)) - i32::from(input.is_pressed(less));
            let arrows = (
                way(Button::Left, Button::Right),
                way(Button::Up, Button::Down),
            );
            match input.left_stick {
                (0.0, 0.0) => (arrows.0 * 4, arrows.1 * 4),
                (x, y) => ((x * 8.0) as i32, (y * 8.0) as i32),
            }
        };
        let player = |n: usize| inputs.get(n).copied().flatten().unwrap_or_default();
        let first = player(0);
        let mut by = by_pad(&first);
        let dots = |(x, y): (f32, f32)| ((x * WIDTH as f32) as i32, (y * HEIGHT as f32) as i32);
        let at = first.gun.at.map(dots);
        if let (Some(now), Some(was)) = (at, self.pointed) {
            by = (by.0 + now.0 - was.0, by.1 + now.1 - was.1);
        }
        self.pointed = at.or(self.pointed);
        // The ball's wheels count the other way.
        let by = match held {
            Held::Ball => [-by.0, -by.1],
            _ => [by.0, by_pad(&player(1)).0],
        };
        for (at, by) in board.wires.turned.iter_mut().zip(by) {
            *at = at.wrapping_add(by as u8);
        }
    }
}

pub fn pressed(inputs: &[Option<InputState>]) -> Pressed {
    let mut all = Pressed::default();
    for (player, input) in inputs.iter().take(4).enumerate() {
        let Some(input) = input else { continue };
        let on = |button: Button, bit: usize| u8::from(input.is_pressed(button)) << bit;
        use Button::{Down, East, Left, North, Right, Select, South, Start, Up, West};
        all.pads[player] = [Up, Down, Left, Right, South, East, West, North]
            .into_iter()
            .enumerate()
            .fold(0, |pad, (bit, button)| pad | on(button, bit));
        all.starts |= on(Start, player * 2) | on(Select, player * 2 + 1);
        // Two coin slots, for the first pair and the second.
        all.coins |= on(Select, player % 2);
        if player == 0 {
            let keys = input.keys as u32;
            all.panel = keys & (PANEL_COIN - 1);
            all.starts |= u8::from(keys & PANEL_START != 0) | u8::from(keys & PANEL_COIN != 0) << 1;
            all.coins |= u8::from(keys & PANEL_COIN != 0);
        }
        // A click is the first button.
        all.pads[player] |= u8::from(input.gun.trigger) << 4;
    }
    all
}

impl System for NeoGeo {
    fn info(&self) -> SystemInfo {
        let four = self.held() == Held::Four;
        SystemInfo {
            players: if four { 4 } else { INFO.players },
            ..INFO
        }
    }

    fn light_gun(&self) -> bool {
        self.held().turns()
    }

    fn uses_left_stick(&self) -> bool {
        self.held().turns()
    }

    fn own_pointer(&self) -> bool {
        self.held().turns()
    }

    fn keyboard(&self) -> &'static [&'static [Key]] {
        match self.held() {
            Held::Mahjong => PANEL,
            _ => &[],
        }
    }

    fn run_frame(&mut self, input: &InputState) {
        self.run_frame_with(&[Some(*input)]);
    }

    fn run_frame_with(&mut self, inputs: &[Option<InputState>]) {
        self.turn(inputs);
        let Some(board) = &mut self.board else { return };
        board.wires.pressed = pressed(inputs);
        board.wires.video.ended = false;
        while !board.wires.video.ended {
            let level = board.interrupt();
            if level != 0 {
                self.cpu.interrupt(board, level);
            }
            self.cpu.step(board);
            if board.left_alone() {
                self.resets += 1;
                board.reset();
                self.cpu.reset(board);
            }
        }
        board.run_z80();
    }

    fn framebuffer(&self) -> &Framebuffer {
        self.board
            .as_ref()
            .map_or(&self.blank, |b| &b.wires.video.picture)
    }

    fn drain_audio(&mut self, out: &mut Vec<f32>) {
        if let Some(board) = &mut self.board {
            out.append(&mut board.wires.ym.out);
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        let Some(board) = &self.board else { return };
        w.section(*b"NGEO", 2);
        w.u8(board.wires.bios.which);
        w.bool(board.wires.setup.home);
        self.cpu.save_state(w);
        board.z80.save_state(w);
        board.wires.save_state(w);
    }

    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let Some(board) = &mut self.board else {
            return Err(StateError::NotYet);
        };
        let version = r.section(*b"NGEO")?;
        // A game is in the middle of the BIOS's program much of the time, so
        // the state brings its own back.
        let (which, home) = (r.u8()?, r.bool()?);
        if (which, home) != (board.wires.bios.which, board.wires.setup.home) {
            let bios = self.chips.numbered(which, home);
            board.wires.bios = bios.map_err(|_| StateError::OtherBios)?;
            board.wires.setup.home = home;
        }
        self.cpu = m68k::Cpu::load_state(r)?;
        board.z80 = tessera_cpu::z80::Cpu::load_state(r)?;
        board.wires.load_state(r, version)
    }

    fn reset(&mut self) {
        if self.choose_bios().is_err()
            && let Some(board) = &self.board
        {
            // One that came by itself.
            self.set_bios(board.wires.bios.clone());
        }
    }

    /// The arcade's memory, then the memory card's.
    fn battery_save(&self) -> Option<Vec<u8>> {
        let wires = &self.board.as_ref()?.wires;
        let mut all = [&wires.backup[..], &wires.card[..]].concat();
        let cart = wires.cart.guard.kept().into_iter().flatten();
        all.extend(cart.flat_map(|word| word.to_be_bytes()));
        Some(all)
    }

    fn load_battery_save(&mut self, data: &[u8]) -> Result<(), String> {
        let wires = &mut self.board.as_mut().ok_or("there's no BIOS yet")?.wires;
        let parts = data
            .split_at_checked(wires.backup.len())
            .and_then(|(backup, rest)| Some((backup, rest.split_at_checked(wires.card.len())?)))
            // A longer one has something after it that isn't ours.
            .filter(|(_, (_, cart))| {
                cart.len() >= wires.cart.guard.kept().map_or(0, |k| k.len() * 2)
            });
        let (backup, (card, cart)) =
            parts.ok_or("it's too short for a Neo Geo's memory and card")?;
        wires.backup.copy_from_slice(backup);
        wires.card.copy_from_slice(card);
        let to = wires.cart.guard.kept_mut().into_iter().flatten();
        for (to, from) in to.zip(cart.as_chunks::<2>().0) {
            *to = u16::from_be_bytes(*from);
        }
        Ok(())
    }

    fn settings(&self) -> &'static [SettingDef] {
        SETTINGS
    }

    fn apply_setting(&mut self, key: &str, value: &str) -> Result<(), String> {
        let setting = SETTINGS.iter().find(|s| s.key == key);
        setting
            .ok_or_else(|| format!("unknown setting {key:?}"))?
            .validate(value)?;
        let before = (self.region, self.setup);
        let switch =
            |switches: u8, bit: u8| switches & !bit | if value == "true" { bit } else { 0 };
        match key {
            "console" => self.setup.home = value == "home",
            "region" => {
                self.region = match value {
                    "america" => Region::America,
                    "japan" => Region::Japan,
                    "universe" => Region::Universe,
                    _ => Region::Europe,
                }
            }
            "controllers" => {
                self.setup.held = match value {
                    "pads" => Held::Pads,
                    "mahjong" => Held::Mahjong,
                    "four" => Held::Four,
                    "ball" => Held::Ball,
                    "dial" => Held::Dial,
                    _ => Held::of(self.number),
                };
            }
            "hide-edges" => {
                self.hide_edges = value == "true";
                if let Some(board) = &mut self.board {
                    board.wires.video.hide_edges(self.hide_edges);
                }
            }
            "free-play" => self.setup.switches = switch(self.setup.switches, FREE_PLAY),
            _ => self.setup.switches = switch(self.setup.switches, OPERATORS_MENU),
        }
        if let Some(board) = &mut self.board {
            board.wires.setup.switches = self.setup.switches;
            board.wires.setup.held = self.setup.held;
            let other = (self.region, self.setup.home) != (before.0, before.1.home);
            let other = other || self.setup.held != before.1.held;
            if (other || key == "operator")
                && let Err(e) = self.choose_bios()
            {
                (self.region, self.setup) = before;
                return Err(e);
            }
        }
        Ok(())
    }

    fn diagnostics(&self) -> Vec<String> {
        vec![format!(
            "the 68000 is at {:06X}; the watchdog started the board over {} times",
            self.cpu.pc, self.resets
        )]
    }

    fn memory_regions(&self) -> Vec<MemoryRegion> {
        let region = |id, name, size, guest_base| MemoryRegion {
            id,
            name,
            size,
            guest_base,
            writable: true,
        };
        vec![
            region("ram", "Work RAM", 0x1_0000, 0x10_0000),
            region("backup", "Backup RAM", 0x1_0000, 0xD0_0000),
            region("card", "Memory card", 0x800, 0x80_0000),
            region("sound", "Sound RAM", 0x800, 0xF800),
            // Words, high byte first.
            MemoryRegion {
                writable: false,
                ..region("vram", "Video memory", 0x8800 * 2, 0)
            },
        ]
    }

    fn read_memory(&self, region: &str, offset: usize, buf: &mut [u8]) -> bool {
        let Some(Board { wires, .. }) = &self.board else {
            return false;
        };
        let memory = match region {
            "ram" => &wires.ram[..],
            "backup" => &wires.backup[..],
            "card" => &wires.card[..],
            "sound" => &wires.sound_ram[..],
            "vram" => {
                let words = &wires.video.memory;
                let Some(end) = offset
                    .checked_add(buf.len())
                    .filter(|e| *e <= words.len() * 2)
                else {
                    return false;
                };
                for (at, byte) in (offset..end).zip(buf) {
                    *byte = words[at / 2].to_be_bytes()[at % 2];
                }
                return true;
            }
            _ => return false,
        };
        let from = offset
            .checked_add(buf.len())
            .and_then(|end| memory.get(offset..end));
        from.map(|from| buf.copy_from_slice(from)).is_some()
    }

    fn write_memory(&mut self, region: &str, offset: usize, data: &[u8]) -> bool {
        let Some(Board { wires, .. }) = &mut self.board else {
            return false;
        };
        let memory = match region {
            "ram" => &mut wires.ram[..],
            "backup" => &mut wires.backup[..],
            "card" => &mut wires.card[..],
            "sound" => &mut wires.sound_ram[..],
            _ => return false,
        };
        let to = offset
            .checked_add(data.len())
            .and_then(|end| memory.get_mut(offset..end));
        to.map(|to| to.copy_from_slice(data)).is_some()
    }

    fn bios_files(&self) -> &'static [BiosFile] {
        BIOS
    }

    fn load_bios(&mut self, file_name: &str, data: &[u8]) -> Result<(), String> {
        if !BIOS.iter().any(|b| b.file_name == file_name) {
            return Err(format!(
                "{file_name} is not a firmware file for this system"
            ));
        }
        self.chips.add_zip(data)?;
        // Either may hold only what the other kind of console needs.
        match self.choose_bios() {
            Err(e) if !self.setup.home && file_name == BIOS[0].file_name => Err(e),
            _ => Ok(()),
        }
    }

    fn missing_firmware(&self) -> Option<&'static str> {
        self.board.is_none().then_some(if self.setup.home {
            "the home console's BIOS (aes.zip), or the Universe BIOS in neogeo.zip"
        } else {
            "the arcade BIOS (neogeo.zip)"
        })
    }
}

#[cfg(test)]
mod tests {
    use m68k::Bus;

    use super::*;
    use crate::bios::tests::archive;
    use crate::cart::tests::neo;

    /// A BIOS of a program from $C00100, and a sound program.
    fn bios(program: &[u16], sound: &[u8]) -> Bios {
        let mut main = vec![0; 0x2_0000];
        let mut at = |addr: usize, words: &[u16]| {
            for (i, w) in words.iter().enumerate() {
                main[addr + i * 2..addr + i * 2 + 2].copy_from_slice(&w.to_be_bytes());
            }
        };
        at(0, &[0x0010, 0xF300, 0x00C0, 0x0100]);
        at(0x100, program);
        let mut sound = sound.to_vec();
        sound.resize(0x2_0000, 0);
        Bios {
            which: 0xFF,
            main,
            text: vec![0; 0x2_0000],
            shrink: Vec::new(),
            sound,
        }
    }

    fn console(program: &[u16], sound: &[u8]) -> NeoGeo {
        let mut console = NeoGeo::new(neo(&[0; 0x200], &[0; 0x100])).unwrap();
        assert!(console.missing_firmware().is_some());
        console.set_bios(bios(program, sound));
        console
    }

    #[test]
    fn the_processors_talk() {
        // move.b #$42,$320000, then move.b $320000,$100000 for
        // ever, seeing to the watchdog.
        let program = [
            0x13FC, 0x0042, 0x0032, 0x0000, 0x13F9, 0x0032, 0x0000, 0x0010, 0x0000, 0x13C0, 0x0030,
            0x0001, 0x60EE,
        ];
        // out (8),a; jr $; and at $66: in a,(0); inc a; out (12),a; retn.
        let mut sound = vec![0xD3, 8, 0x18, 0xFE];
        sound.resize(0x66, 0);
        sound.extend([0xDB, 0, 0x3C, 0xD3, 12, 0xED, 0x45]);
        let mut console = console(&program, &sound);
        console.run_frame(&InputState::default());
        let mut got = [0];
        assert!(console.read_memory("ram", 0, &mut got));
        assert_eq!((got[0], console.resets()), (0x43, 0));
        // And the same again from a state.
        let mut w = StateWriter::new();
        console.save_state(&mut w);
        let state = w.into_bytes();
        console.run_frame(&InputState::default());
        let mut later = StateWriter::new();
        console.save_state(&mut later);
        console.load_state(&mut StateReader::new(&state)).unwrap();
        console.run_frame(&InputState::default());
        let mut again = StateWriter::new();
        console.save_state(&mut again);
        assert!(later.into_bytes() == again.into_bytes());
        // One from before there were controllers, which has less at its end.
        let mut old = state[..state.len() - 3].to_vec();
        old[4] = 1;
        console.load_state(&mut StateReader::new(&old)).unwrap();
    }

    #[test]
    fn what_is_kept_stays_when_the_bios_changes() {
        let all = ["sfix.sfix", "000-lo.lo", "sm1.sm1", "sp-s2.sp1"];
        let mut console = NeoGeo::new(neo(&[0; 0x200], &[0; 0x100])).unwrap();
        console.load_bios("neogeo.zip", &archive(&all)).unwrap();
        let mut save = vec![1; 0x1_0000];
        save.extend([2; 0x800]);
        console.load_battery_save(&save).unwrap();
        assert!(console.load_battery_save(&save[1..]).is_err());
        let longer = [&save[..], &[3; 16]].concat();
        console.load_battery_save(&longer).unwrap();
        let mut w = StateWriter::new();
        console.save_state(&mut w);
        let arcade = w.into_bytes();

        // It can't be a home console without a BIOS for one, and goes on.
        assert!(console.apply_setting("console", "home").is_err());
        assert!(console.missing_firmware().is_none());
        console
            .load_bios("aes.zip", &archive(&["neo-epo.bin"]))
            .unwrap();
        console.apply_setting("console", "home").unwrap();
        assert!(console.battery_save().as_ref() == Some(&save));
        let on_bus = |console: &mut NeoGeo| {
            let board = console.board.as_mut().unwrap();
            board.wires.pressed.starts = 0b11;
            (
                board.read_word(0x38_0000, 5) >> 8,
                board.read_word(0xC0_0000, 5),
            )
        };
        assert_eq!(on_bus(&mut console), (0x0C, 0x656E), "both pressed; `en`");
        // A state from the arcade brings that back.
        console.load_state(&mut StateReader::new(&arcade)).unwrap();
        assert_eq!(on_bus(&mut console), (0x8E, 0x7073), "no Select; `ps`");
        assert!(console.apply_setting("region", "mars").is_err());
    }

    #[test]
    fn a_ball_goes_as_far_as_the_pointer() {
        let all = ["sfix.sfix", "000-lo.lo", "sm1.sm1", "sp-s2.sp1"];
        let mut console = NeoGeo::new(neo(&[0; 0x200], &[0; 0x100])).unwrap();
        console.load_bios("neogeo.zip", &archive(&all)).unwrap();
        console.apply_setting("controllers", "ball").unwrap();
        assert!(console.light_gun() && console.own_pointer());
        let mut point = |x: f32, y: f32, stick: f32, button: Option<Button>| {
            let mut input = InputState::default();
            input.left_stick.0 = stick;
            input.gun.at = Some((x, y));
            button.into_iter().for_each(|b| input.set(b, true));
            console.run_frame(&input);
            console.board.as_ref().unwrap().wires.turned
        };
        assert_eq!(point(0.5, 0.5, 0.0, None), [0, 0], "where it starts");
        // Ten dots right, and four up; then held there.
        let at = (170.0 / 320.0, 108.0 / 224.0);
        assert_eq!(point(at.0, at.1, 0.0, None), [(-10i8) as u8, 4]);
        assert_eq!(point(at.0, at.1, 0.0, None), [(-10i8) as u8, 4]);
        assert_eq!(point(at.0, at.1, -1.0, None), [(-2i8) as u8, 4]);
        assert_eq!(
            point(at.0, at.1, 0.0, Some(Button::Right)),
            [(-6i8) as u8, 4]
        );
        console.apply_setting("hide-edges", "true").unwrap();
        console.run_frame(&InputState::default());
        assert_eq!(console.framebuffer().width, 304);
        console.apply_setting("controllers", "four").unwrap();
        assert_eq!(
            (console.info().players, console.framebuffer().width),
            (4, 304)
        );
    }

    #[test]
    fn a_program_that_hangs_starts_over() {
        // addq.b #1,$100000, then bra to itself.
        let mut console = console(&[0x5239, 0x0010, 0x0000, 0x60FE], &[0x18, 0xFE]);
        (0..20).for_each(|_| console.run_frame(&InputState::default()));
        let mut got = [0];
        console.read_memory("ram", 0, &mut got);
        assert_eq!((got[0], console.resets()), (3, 2));
    }
}
