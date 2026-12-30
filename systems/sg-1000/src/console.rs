//! The console: the processor, and everything it's wired to.

use tessera_chips::sn76489::{Maker, Psg};
use tessera_core::{
    Button, Framebuffer, InputState, Key, MemoryRegion, SettingDef, StateError, StateReader,
    StateWriter, System, SystemInfo,
};
use tessera_cpu::z80;

use crate::cart::{Board, Cart};
use crate::keyboard::{self, Chooser};
use crate::vdp::{self, Vdp};
use crate::{CLOCKS_PER_LINE, FRAME_RATE_PAL, INFO, PIXEL_ASPECT_PAL, SETTINGS};

/// The game couldn't be started.
#[derive(Debug, PartialEq, Eq)]
pub enum LoadError {
    Empty,
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Empty => write!(f, "the file is empty"),
        }
    }
}

impl std::error::Error for LoadError {}

/// The sound chip takes a step every 16 clocks, and four make a sample.
const PSG_STEP: u32 = 16;
const PSG_STEPS: u8 = 4;
/// How long the sound chip holds the processor when it's written to.
const PSG_WAIT: u32 = 32;
/// The way out to the TV doesn't carry a level that stays: about 20 Hz.
const HIGH_PASS: f32 = 0.002_25;

/// Everything but the processor.
struct Wires {
    cart: Cart,
    /// The console's 1 KB, or the computer's 2.
    ram: [u8; 0x800],
    /// It's an SC-3000, with a keyboard: its rows, and the chip they're
    /// read through.
    computer: bool,
    keys: [u16; 7],
    chooser: Chooser,
    vdp: Vdp,
    psg: Psg,
    /// What the two controllers hold, as the two ports have it: a bit is 0
    /// while its button is down.
    pads: [u8; 2],
    /// Clocks until the next line, and until the sound chip's next step.
    to_line: u32,
    to_step: u32,
    /// The sample being added up, and the filter's memory.
    step: u8,
    sum: i32,
    level: f32,
    out: Vec<f32>,
    /// The picture has finished.
    frame: bool,
}

impl Wires {
    fn new(cart: Cart, pal: bool) -> Wires {
        Wires {
            cart,
            ram: [0; 0x800],
            computer: false,
            keys: [0xFFFF; 7],
            chooser: Chooser::new(),
            vdp: Vdp::new(pal),
            psg: Psg::new(Maker::TexasInstruments),
            pads: [0xFF; 2],
            to_line: CLOCKS_PER_LINE,
            to_step: PSG_STEP,
            step: 0,
            sum: 0,
            level: 0.0,
            out: Vec::with_capacity(4096),
            frame: false,
        }
    }

    /// Time goes by for the chips.
    #[inline]
    fn run(&mut self, mut clocks: u32) {
        while clocks >= self.to_line.min(self.to_step) {
            let until = self.to_line.min(self.to_step);
            clocks -= until;
            self.to_line -= until;
            self.to_step -= until;
            if self.to_line == 0 {
                self.to_line = CLOCKS_PER_LINE;
                self.frame |= self.vdp.start_line();
            }
            if self.to_step == 0 {
                self.to_step = PSG_STEP;
                self.step_sound();
            }
        }
        self.to_line -= clocks;
        self.to_step -= clocks;
    }

    fn step_sound(&mut self) {
        self.psg.step();
        self.sum += self.psg.output();
        self.step += 1;
        if self.step == PSG_STEPS {
            let sample = self.sum as f32 / f32::from(PSG_STEPS) / 32768.0;
            self.level += (sample - self.level) * HIGH_PASS;
            self.out.extend([sample - self.level; 2]);
            self.step = 0;
            self.sum = 0;
        }
    }

    /// How much memory it has, which comes round again and again.
    fn ram_size(&self) -> usize {
        if self.computer { 0x800 } else { 0x400 }
    }

    fn read_memory(&mut self, addr: u16) -> u8 {
        self.cart
            .read(addr)
            .unwrap_or_else(|| self.ram[usize::from(addr) & (self.ram_size() - 1)])
    }
}

impl z80::Bus for Wires {
    fn fetch(&mut self, addr: u16, _refresh: u16) -> u8 {
        self.run(4);
        self.read_memory(addr)
    }

    fn read(&mut self, addr: u16) -> u8 {
        self.run(3);
        self.read_memory(addr)
    }

    fn write(&mut self, addr: u16, value: u8) {
        self.run(3);
        if !self.cart.write(addr, value) && addr >= 0xC000 {
            self.ram[usize::from(addr) & (self.ram_size() - 1)] = value;
        }
    }

    // The two top address lines choose the chip and the bottom one which
    // of its ports; the rest aren't looked at.
    fn input(&mut self, port: u16) -> u8 {
        self.run(4);
        match (port & 0xC0, port & 1) {
            (0x80, 0) => self.vdp.read_data(),
            (0x80, _) => self.vdp.read_status(),
            (0xC0, _) if self.computer => match port & 0x20 {
                0 => self.chooser.read(self.pads, &self.keys, port),
                _ => 0xFF,
            },
            (0xC0, which) => self.pads[usize::from(which)],
            _ => 0xFF,
        }
    }

    fn output(&mut self, port: u16, value: u8) {
        self.run(4);
        match (port & 0xC0, port & 1) {
            (0x40, _) => {
                self.psg.write(value);
                self.run(PSG_WAIT);
            }
            (0x80, 0) => self.vdp.write_data(value),
            (0x80, _) => self.vdp.write_control(value),
            (0xC0, _) if self.computer && port & 0x20 == 0 => self.chooser.write(port, value),
            _ => {}
        }
    }

    fn idle(&mut self, t: u32) {
        self.run(t);
    }

    fn acknowledge(&mut self, _refresh: u16) -> u8 {
        self.run(6);
        0xFF
    }
}

/// An SG-1000 with a cartridge in it.
pub struct Sg1000 {
    cpu: z80::Cpu,
    wires: Wires,
    /// The board the game was sold on.
    own: Board,
    /// Its file says it's for the SC-3000.
    for_computer: bool,
    /// The Pause button is down, which counts as it goes down.
    pause: bool,
}

/// Version 1 had no SC-3000.
const STATE_VERSION: u16 = 2;

impl Sg1000 {
    /// A console with this game in it, switched on. `crc32` is the file's,
    /// which a cartridge with more than ROM is known by.
    /// `for_computer`: its file says it's for the SC-3000, as `.sc` does.
    pub fn new(rom: &[u8], crc32: u32, for_computer: bool) -> Result<Sg1000, LoadError> {
        if rom.is_empty() {
            return Err(LoadError::Empty);
        }
        let own = Board::of(rom, crc32);
        let mut wires = Wires::new(Cart::new(rom, own), false);
        wires.computer = for_computer;
        Ok(Sg1000 {
            cpu: started(),
            wires,
            own,
            for_computer,
            pause: false,
        })
    }

    /// Switch on again with the cartridge on this board.
    fn power(&mut self, board: Board) {
        let computer = self.wires.computer;
        self.wires = Wires::new(self.wires.cart.fresh(board), self.wires.vdp.pal());
        self.wires.computer = computer;
        self.cpu = started();
        self.pause = false;
    }

    /// Hand the ports what the players hold, before a frame.
    fn press(&mut self, inputs: &[Option<InputState>]) {
        const PAD: [Button; 6] = [
            Button::Up,
            Button::Down,
            Button::Left,
            Button::Right,
            Button::South,
            Button::East,
        ];
        let bits = |player: usize| {
            let input = inputs.get(player).copied().flatten().unwrap_or_default();
            PAD.iter()
                .enumerate()
                .map(|(i, b)| u16::from(input.is_pressed(*b)) << i)
                .sum::<u16>()
        };
        self.wires.pads = (!(bits(0) | bits(1) << 6)).to_le_bytes();

        let first = inputs.first().copied().flatten().unwrap_or_default();
        self.wires.keys = keyboard::rows(first.keys);
        let pause =
            first.is_pressed(Button::Start) || self.wires.computer && keyboard::reset(first.keys);
        if pause && !self.pause {
            self.cpu.nmi(&mut self.wires);
        }
        self.pause = pause;

        let dots =
            |share: f32, size: usize| (share * size as f32).clamp(0.0, size as f32 - 1.0) as u8;
        let touching = first.gun.trigger || first.is_pressed(Button::South);
        self.wires.cart.tablet.pen = first
            .gun
            .at
            .filter(|_| touching)
            .map(|(x, y)| (dots(x, vdp::WIDTH), dots(y, vdp::HEIGHT)));
    }

    /// A region's bytes.
    fn region(&self, id: &str) -> Option<&[u8]> {
        match id {
            "wram" => Some(&self.wires.ram[..self.wires.ram_size()]),
            "cartram" => Some(&self.wires.cart.ram),
            "vram" => Some(self.wires.vdp.vram()),
            _ => None,
        }
    }
}

/// The processor with its stack where most games put it: some push before
/// they say where.
fn started() -> z80::Cpu {
    z80::Cpu {
        sp: 0xC3F0,
        ..z80::Cpu::new()
    }
}

impl System for Sg1000 {
    fn info(&self) -> SystemInfo {
        if self.wires.vdp.pal() {
            SystemInfo {
                frame_rate: FRAME_RATE_PAL,
                pixel_aspect: PIXEL_ASPECT_PAL,
                ..INFO
            }
        } else {
            INFO
        }
    }

    fn run_frame(&mut self, input: &InputState) {
        self.run_frame_with(&[Some(*input)]);
    }

    fn run_frame_with(&mut self, inputs: &[Option<InputState>]) {
        self.press(inputs);
        self.wires.frame = false;
        while !self.wires.frame {
            if !(self.wires.vdp.interrupts() && self.cpu.interrupt(&mut self.wires)) {
                self.cpu.step(&mut self.wires);
            }
        }
    }

    fn light_gun(&self) -> bool {
        self.wires.cart.board == Board::Tablet
    }

    fn keyboard(&self) -> &'static [&'static [Key]] {
        if self.wires.computer {
            keyboard::KEYS
        } else {
            &[]
        }
    }

    fn framebuffer(&self) -> &Framebuffer {
        self.wires.vdp.framebuffer()
    }

    fn drain_audio(&mut self, out: &mut Vec<f32>) {
        out.append(&mut self.wires.out);
    }

    fn save_state(&self, w: &mut StateWriter) {
        let wires = &self.wires;
        w.section(*b"SG1K", STATE_VERSION);
        self.cpu.save_state(w);
        w.bool(self.pause);
        w.bytes(&wires.ram);
        w.u8(self.wires.chooser.row());
        w.u32(wires.to_line);
        w.u32(wires.to_step);
        w.u8(wires.step);
        w.u32(wires.sum as u32);
        w.u32(wires.level.to_bits());
        wires.cart.save_state(w);
        wires.vdp.save_state(w);
        wires.psg.save_state(w);
    }

    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let version = r.section(*b"SG1K")?;
        if !(1..=STATE_VERSION).contains(&version) {
            return Err(StateError::UnsupportedVersion {
                section: *b"SG1K",
                version,
            });
        }
        self.cpu = z80::Cpu::load_state(r)?;
        self.pause = r.bool()?;
        let wires = &mut self.wires;
        if version == 1 {
            r.bytes_into(&mut wires.ram[..0x400])?;
        } else {
            r.bytes_into(&mut wires.ram)?;
            wires.chooser.set_row(r.u8()?);
        }
        wires.to_line = r.u32()?.clamp(1, CLOCKS_PER_LINE);
        wires.to_step = r.u32()?.clamp(1, PSG_STEP);
        wires.step = r.u8()? % PSG_STEPS;
        wires.sum = r.u32()? as i32;
        wires.level = f32::from_bits(r.u32()?);
        wires.out.clear();
        wires.cart.load_state(r)?;
        wires.vdp.load_state(r)?;
        wires.psg.load_state(r)
    }

    fn reset(&mut self) {
        self.power(self.wires.cart.board);
    }

    fn diagnostics(&self) -> Vec<String> {
        let cart = &self.wires.cart;
        vec![
            format!(
                "cartridge: {} KB, {:?}",
                cart.rom().len() / 1024,
                cart.board
            ),
            format!(
                "Z80: {:04X}{}",
                self.cpu.pc,
                if self.cpu.halted && !self.cpu.iff1 {
                    " (halted for good)"
                } else {
                    ""
                }
            ),
        ]
    }

    fn memory_regions(&self) -> Vec<MemoryRegion> {
        let mut regions = vec![
            MemoryRegion {
                id: "wram",
                name: "Work RAM",
                size: self.wires.ram_size(),
                guest_base: 0xC000,
                writable: true,
            },
            MemoryRegion {
                id: "vram",
                name: "Video RAM",
                size: 0x4000,
                guest_base: 0x1_0000,
                writable: true,
            },
        ];
        if let Some((start, size)) = self.wires.cart.board.ram() {
            // First, since type B's is where the console's would be.
            regions.insert(
                0,
                MemoryRegion {
                    id: "cartram",
                    name: "Cartridge RAM",
                    size,
                    guest_base: start.into(),
                    writable: true,
                },
            );
        }
        regions
    }

    fn read_memory(&self, region: &str, offset: usize, buf: &mut [u8]) -> bool {
        let bytes = self
            .region(region)
            .and_then(|r| r.get(offset..offset.checked_add(buf.len())?));
        bytes.map(|bytes| buf.copy_from_slice(bytes)).is_some()
    }

    fn write_memory(&mut self, region: &str, offset: usize, data: &[u8]) -> bool {
        let bytes = match region {
            "wram" => {
                let size = self.wires.ram_size();
                &mut self.wires.ram[..size]
            }
            "cartram" => &mut self.wires.cart.ram[..],
            "vram" => self.wires.vdp.vram_mut(),
            _ => return false,
        };
        let place = offset
            .checked_add(data.len())
            .and_then(|end| bytes.get_mut(offset..end));
        place.map(|place| place.copy_from_slice(data)).is_some()
    }

    fn settings(&self) -> &'static [SettingDef] {
        SETTINGS
    }

    fn apply_setting(&mut self, key: &str, value: &str) -> Result<(), String> {
        match (key, value) {
            ("tv", "60" | "50") => self.wires.vdp.set_pal(value == "50"),
            ("ram", _) => {
                let board = match value {
                    "auto" => self.own,
                    "none" => Board::Plain,
                    "type_a" => Board::TypeA,
                    "type_b" => Board::TypeB,
                    "castle" => Board::Castle,
                    _ => return Err(format!("no memory {value:?}")),
                };
                if board != self.wires.cart.board {
                    self.power(board);
                }
            }
            ("keyboard", "auto" | "on" | "off") => {
                let computer = match value {
                    "auto" => self.for_computer,
                    _ => value == "on",
                };
                if computer != self.wires.computer {
                    self.wires.computer = computer;
                    self.power(self.wires.cart.board);
                }
            }
            ("keyboard", _) => return Err(format!("keyboard is auto, on or off, not {value:?}")),
            ("tv", _) => return Err(format!("tv is 60 or 50, not {value:?}")),
            _ => return Err(format!("unknown setting {key:?}")),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A console whose game is this program, in 32 KB.
    fn console(program: &[u8]) -> Sg1000 {
        let mut rom = program.to_vec();
        rom.resize(0x8000, 0);
        Sg1000::new(&rom, 0, false).unwrap()
    }

    fn state(console: &Sg1000) -> Vec<u8> {
        let mut w = StateWriter::new();
        console.save_state(&mut w);
        w.into_bytes()
    }

    fn held(buttons: &[Button]) -> InputState {
        let mut input = InputState::default();
        buttons.iter().for_each(|b| input.set(*b, true));
        input
    }

    /// The interrupt on, and each counted at $C000; the Pause button at
    /// $C001; and a tone from the sound chip.
    fn busy() -> Sg1000 {
        let mut rom = vec![0; 0x8000];
        // DI; IM 1; LD SP,$C3F0; JP $0100
        rom[..9].copy_from_slice(&[0xF3, 0xED, 0x56, 0x31, 0xF0, 0xC3, 0xC3, 0x00, 0x01]);
        // PUSH AF; IN A,($BF); LD A,($C000); INC A; LD ($C000),A; POP AF; EI; RET
        rom[0x38..0x38 + 13].copy_from_slice(&[
            0xF5, 0xDB, 0xBF, 0x3A, 0x00, 0xC0, 0x3C, 0x32, 0x00, 0xC0, 0xF1, 0xFB, 0xC9,
        ]);
        // PUSH AF; LD A,($C001); INC A; LD ($C001),A; POP AF; RETN
        rom[0x66..0x66 + 11].copy_from_slice(&[
            0xF5, 0x3A, 0x01, 0xC0, 0x3C, 0x32, 0x01, 0xC0, 0xF1, 0xED, 0x45,
        ]);
        // Register 1 = $E0; a tone of period $0FE at full volume; EI; then
        // INC HL; LD ($C010),HL for ever.
        let main = [
            0x3E, 0xE0, 0xD3, 0xBF, 0x3E, 0x81, 0xD3, 0xBF, 0x3E, 0x8E, 0xD3, 0x7F, 0x3E, 0x0F,
            0xD3, 0x7F, 0x3E, 0x90, 0xD3, 0x7F, 0xFB, 0x23, 0x22, 0x10, 0xC0, 0x18, 0xFA,
        ];
        rom[0x100..0x100 + main.len()].copy_from_slice(&main);
        Sg1000::new(&rom, 0, false).unwrap()
    }

    #[test]
    fn a_frame_is_an_interrupt() {
        let mut console = busy();
        for _ in 0..61 {
            console.run_frame(&InputState::default());
        }
        assert_eq!(console.wires.ram[..2], [60, 0]);
    }

    #[test]
    fn pause_counts_as_it_goes_down() {
        let mut console = busy();
        for frame in 0..40 {
            console.run_frame(&if frame % 20 > 9 {
                held(&[Button::Start])
            } else {
                InputState::default()
            });
        }
        assert_eq!(console.wires.ram[1], 2);
    }

    #[test]
    fn the_sound_comes_at_the_rate_it_says_and_at_its_pitch() {
        for tv in ["60", "50"] {
            let mut console = busy();
            console.apply_setting("tv", tv).unwrap();
            let mut sound = Vec::new();
            for _ in 0..10 {
                console.run_frame(&InputState::default());
            }
            console.drain_audio(&mut sound);
            sound.clear();
            for _ in 0..100 {
                console.run_frame(&InputState::default());
            }
            console.drain_audio(&mut sound);
            let info = console.info();
            let seconds = 100.0 / info.frame_rate;
            let rate = sound.len() as f64 / 2.0 / seconds;
            assert!(
                (rate / f64::from(info.audio_sample_rate) - 1.0).abs() < 0.001,
                "{tv}: {rate}"
            );
            // 3.58 MHz over 32 and the period.
            let left: Vec<f32> = sound.iter().copied().step_by(2).collect();
            let ups = left
                .windows(2)
                .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
                .count() as f64
                / seconds;
            assert!((ups - 440.4).abs() < 1.0, "{tv}: {ups}");
        }
    }

    #[test]
    fn the_controllers_are_on_their_ports() {
        // IN A,($DC); LD ($C000),A; IN A,($DD); LD ($C001),A; JR back
        let mut console = console(&[
            0xDB, 0xDC, 0x32, 0x00, 0xC0, 0xDB, 0xDD, 0x32, 0x01, 0xC0, 0x18, 0xF4,
        ]);
        let mut read = |one: &[Button], two: &[Button]| {
            console.run_frame_with(&[Some(held(one)), Some(held(two))]);
            [!console.wires.ram[0], !console.wires.ram[1]]
        };
        assert_eq!(read(&[], &[]), [0, 0]);
        assert_eq!(read(&[Button::Up, Button::East], &[]), [0x21, 0]);
        assert_eq!(
            read(&[Button::South], &[Button::Up, Button::Down]),
            [0xD0, 0]
        );
        assert_eq!(
            read(
                &[],
                &[Button::Left, Button::Right, Button::South, Button::East]
            ),
            [0, 0x0F]
        );
    }

    #[test]
    fn the_consoles_memory_comes_round_every_kilobyte() {
        // LD A,$5A; LD ($C400),A; LD A,($FC00); LD ($C001),A; HALT
        let mut console = console(&[
            0x3E, 0x5A, 0x32, 0x00, 0xC4, 0x3A, 0x00, 0xFC, 0x32, 0x01, 0xC0, 0x76,
        ]);
        console.run_frame(&InputState::default());
        assert_eq!(console.wires.ram[..2], [0x5A, 0x5A]);
        assert!(console.diagnostics()[1].contains("halted"));
    }

    #[test]
    fn a_state_goes_on_as_it_would_have() {
        let mut one = busy();
        for frame in 0..100 {
            let mut two = busy();
            two.load_state(&mut StateReader::new(&state(&one))).unwrap();
            let input = if frame % 7 == 0 {
                held(&[Button::Start])
            } else {
                InputState::default()
            };
            let mut sound = [Vec::new(), Vec::new()];
            one.drain_audio(&mut sound[0]);
            sound[0].clear();
            for (console, sound) in [&mut one, &mut two].into_iter().zip(&mut sound) {
                console.run_frame(&input);
                console.drain_audio(sound);
            }
            assert!(
                state(&one) == state(&two) && sound[0] == sound[1],
                "{frame}"
            );
        }
        // Cut short anywhere, it's refused.
        let whole = state(&one);
        for end in (0..whole.len()).step_by(97) {
            assert!(
                busy()
                    .load_state(&mut StateReader::new(&whole[..end]))
                    .is_err()
            );
        }
    }

    #[test]
    fn memory_can_be_chosen_and_is_seen_from_outside() {
        let mut console = busy();
        assert!(console.region("cartram").unwrap().is_empty());
        console.apply_setting("ram", "type_b").unwrap();
        console.run_frame(&InputState::default());
        console.run_frame(&InputState::default());
        assert_eq!((console.wires.ram[0], console.wires.cart.ram[0]), (0, 1));
        // A cheat for $D123 goes to it.
        let patch = tessera_core::RamPatch::parse("D123=05").unwrap().unwrap();
        assert_eq!(patch.place(&console), Some(("cartram", 0x1123)));
        assert!(
            console.write_memory("cartram", 0x1123, &[5])
                && !console.write_memory("cartram", 0x2000, &[5])
        );
        let mut byte = [0];
        assert!(console.read_memory("cartram", 0x1123, &mut byte) && byte == [5]);
        for def in SETTINGS {
            let tessera_core::SettingKind::Choice(choices) = def.kind else {
                continue;
            };
            for (value, _) in choices {
                console.apply_setting(def.key, value).unwrap();
            }
            assert!(console.apply_setting(def.key, "nonsense").is_err());
        }
    }

    #[test]
    fn the_tablet_is_pointed_at() {
        let mut rom = vec![0; 0x2000];
        // LD A,1; LD ($6000),A; LD A,($A000); LD ($C000),A; XOR A;
        // LD ($6000),A; LD A,($A000); LD ($C001),A; JR back
        let code = [
            0x3E, 1, 0x32, 0x00, 0x60, 0x3A, 0x00, 0xA0, 0x32, 0x00, 0xC0, 0xAF, 0x32, 0x00, 0x60,
            0x3A, 0x00, 0xA0, 0x32, 0x01, 0xC0, 0x18, 0xE9,
        ];
        rom[..code.len()].copy_from_slice(&code);
        let mut console = Sg1000::new(&rom, 0xDD4A_661B, false).unwrap();
        assert!(console.light_gun());
        let mut input = InputState::default();
        input.gun.at = Some((0.5, 1.0));
        input.gun.trigger = true;
        console.run_frame(&input);
        assert_eq!(console.wires.ram[..2], [128, 191 + 0x20]);
    }

    #[test]
    fn a_program_reads_the_keyboard() {
        // LD A,$92; OUT ($DF),A; then LD A,1; OUT ($DE),A; IN A,($DC);
        // LD ($C400),A; LD A,7; OUT ($DE),A; IN A,($DC); LD ($C001),A; back
        let mut rom = vec![0; 0x2000];
        let code = [
            0x3E, 0x92, 0xD3, 0xDF, 0x3E, 1, 0xD3, 0xDE, 0xDB, 0xDC, 0x32, 0x00, 0xC4, 0x3E, 7,
            0xD3, 0xDE, 0xDB, 0xDC, 0x32, 0x01, 0xC0, 0x18, 0xEC,
        ];
        rom[..code.len()].copy_from_slice(&code);
        let mut console = Sg1000::new(&rom, 0, true).unwrap();
        let keys = console.keyboard();
        let space = keys
            .iter()
            .copied()
            .flatten()
            .position(|k| k.label == "SPACE");
        let mut input = held(&[Button::Down]);
        input.keys = 1 << space.unwrap();
        console.run_frame(&input);
        // Its second kilobyte isn't its first again.
        let ram = &console.wires.ram;
        assert_eq!([ram[0], ram[1], ram[0x400]], [0, 0xFD, 0xEF]);
        let saved = state(&console);
        let mut other = Sg1000::new(&rom, 0, true).unwrap();
        other.load_state(&mut StateReader::new(&saved)).unwrap();
        assert!(state(&other) == saved);
        console.apply_setting("keyboard", "off").unwrap();
        assert!(console.keyboard().is_empty());
    }
}
