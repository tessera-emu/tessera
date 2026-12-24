//! The Game Boy Advance.
//!
//! So far: the CPU on its bus with interrupts, timers and DMA, and the
//! picture. Sound, saves, the serial port and the free BIOS are still to
//! come, and the app doesn't start games on it yet: the plan is
//! `docs/systems/gba/plan.md`.

use tessera_core::{BiosFile, Button, Framebuffer, InputState, SettingDef, StateError, StateReader, StateWriter, System, SystemInfo};
use tessera_cpu::arm7tdmi::{Cpu, MODE_IRQ, MODE_SVC, MODE_SYS};

mod bus;
mod header;
pub mod ppu;
pub use bus::Bus;
pub use header::Header;

/// The handheld's clock, 2^24 Hz, over the 280,896 cycles of a frame: 228
/// lines of 1,232.
pub const FRAME_RATE: f64 = 16_777_216.0 / 280_896.0;

const BUTTONS: &[(Button, &str)] = &[
    (Button::Up, "Up"),
    (Button::Down, "Down"),
    (Button::Left, "Left"),
    (Button::Right, "Right"),
    (Button::East, "A"),
    (Button::South, "B"),
    (Button::L1, "L"),
    (Button::R1, "R"),
    (Button::Select, "Select"),
    (Button::Start, "Start"),
];

pub const INFO: SystemInfo = SystemInfo {
    id: "gba",
    name: "Nintendo Game Boy Advance",
    frame_rate: FRAME_RATE,
    // What the sound's bias register asks for until a game changes it.
    audio_sample_rate: 32_768,
    pixel_aspect: 1.0,
    buttons: BUTTONS,
    players: 1,
};

/// The BIOS is 16 KiB.
pub const BIOS_SIZE: usize = 0x4000;

/// The handheld's own BIOS. Games will start without it, on a free one.
pub const BIOS: &[BiosFile] = &[BiosFile {
    file_name: "gba_bios.bin",
    alt_names: &[
        "gba_bios.rom",
        "gba.bin",
        "gba.rom",
        "agb_bios.bin",
        "bios_gba.bin",
    ],
    description: "Game Boy Advance BIOS",
    size: BIOS_SIZE,
    required: false,
}];

pub const SETTINGS: &[SettingDef] = &[];

/// A Game Boy Advance.
///
/// Without the handheld's BIOS it starts a game as the BIOS would leave
/// it, on a few instructions of its own that pass interrupts on to the
/// game. The BIOS's calls (`SWI`) do nothing then: the free BIOS that
/// answers them is still to come (docs/systems/gba/plan.md).
pub struct Gba {
    pub cpu: Cpu,
    pub bus: Bus,
    has_bios: bool,
    frames: u64,
}

const STATE_TAG: [u8; 4] = *b"GBA ";
const STATE_VERSION: u16 = 1;

/// What stands in for the BIOS: every vector returns, but the IRQ one,
/// which calls the handler the game left at 0x03007FFC, as the BIOS does.
const STAND_IN: [(usize, u32); 12] = [
    (0x00, 0xEAFF_FFFE), // reset: stay
    (0x04, 0xE1B0_F00E), // undefined: MOVS PC, LR
    (0x08, 0xE1B0_F00E), // SWI: MOVS PC, LR
    (0x0C, 0xE25E_F004), // aborts: SUBS PC, LR, #4
    (0x10, 0xE25E_F008),
    (0x18, 0xEA00_0042), // IRQ: B 0x128
    (0x128, 0xE92D_500F), // STMFD SP!, {R0-R3, R12, LR}
    (0x12C, 0xE3A0_0301), // MOV R0, #0x04000000
    (0x130, 0xE28F_E000), // ADD LR, PC, #0
    (0x134, 0xE510_F004), // LDR PC, [R0, #-4]
    (0x138, 0xE8BD_500F), // LDMFD SP!, {R0-R3, R12, LR}
    (0x13C, 0xE25E_F004), // SUBS PC, LR, #4
];

impl Gba {
    pub fn new(rom: Vec<u8>) -> Self {
        let mut gba = Self { cpu: Cpu::new(), bus: Bus::new(rom), has_bios: false, frames: 0 };
        gba.power_on();
        gba
    }

    /// Give it the handheld's BIOS, and start over from it.
    pub fn set_bios(&mut self, data: &[u8]) -> Result<(), String> {
        if data.len() != BIOS_SIZE {
            return Err(format!("a Game Boy Advance BIOS is {BIOS_SIZE} bytes, not {}", data.len()));
        }
        self.bus.bios.copy_from_slice(data);
        self.has_bios = true;
        self.power_on();
        Ok(())
    }

    fn power_on(&mut self) {
        let rom = std::mem::take(&mut self.bus.rom);
        let bios = self.bus.bios.clone();
        self.bus = Bus::new(rom);
        self.bus.bios = bios;
        self.cpu = Cpu::new();
        self.frames = 0;
        if self.has_bios {
            self.cpu.reset(&mut self.bus);
            return;
        }
        for (at, word) in STAND_IN {
            self.bus.bios[at..at + 4].copy_from_slice(&word.to_le_bytes());
        }
        self.bus.skip_bios();
        self.cpu.set_cpsr(MODE_SVC);
        self.cpu.r[13] = 0x0300_7FE0;
        self.cpu.set_cpsr(MODE_IRQ);
        self.cpu.r[13] = 0x0300_7FA0;
        self.cpu.set_cpsr(MODE_SYS);
        self.cpu.r[13] = 0x0300_7F00;
        self.cpu.jump(&mut self.bus, 0x0800_0000);
    }

    /// One instruction, one DMA, or the wait of a halted CPU.
    pub fn step(&mut self) {
        if self.bus.halted {
            if self.bus.dma_waiting() {
                self.bus.run_dma();
            } else if self.bus.wake() {
                self.bus.leave_halt();
            } else {
                self.bus.skip_to_event();
            }
        } else {
            self.cpu.irq = self.bus.irq_line();
            self.cpu.step(&mut self.bus);
        }
    }

    fn keys(input: &InputState) -> u16 {
        // In `KEYINPUT`'s order.
        [Button::East, Button::South, Button::Select, Button::Start, Button::Right, Button::Left, Button::Up, Button::Down, Button::R1, Button::L1]
            .into_iter()
            .enumerate()
            .fold(0, |keys, (bit, b)| keys | (input.is_pressed(b) as u16) << bit)
    }

    fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let version = r.section(STATE_TAG)?;
        if version != STATE_VERSION {
            return Err(StateError::UnsupportedVersion { section: STATE_TAG, version });
        }
        self.cpu.load(r)?;
        self.frames = r.u64()?;
        self.bus.load(r)
    }
}

impl System for Gba {
    fn info(&self) -> SystemInfo {
        INFO
    }

    /// Runs until the picture's last line is drawn.
    fn run_frame(&mut self, input: &InputState) {
        self.bus.set_keys(Self::keys(input));
        self.bus.frame_done = false;
        while !self.bus.frame_done {
            self.step();
        }
        self.frames += 1;
    }

    fn framebuffer(&self) -> &Framebuffer {
        &self.bus.ppu.frame
    }

    /// Sound is still to come.
    fn drain_audio(&mut self, _out: &mut Vec<f32>) {}

    fn save_state(&self, w: &mut StateWriter) {
        w.section(STATE_TAG, STATE_VERSION);
        self.cpu.save(w);
        w.u64(self.frames);
        self.bus.save(w);
    }

    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        // A state that fails partway would leave the machine half loaded.
        let mut before = StateWriter::new();
        self.save_state(&mut before);
        let loaded = self.load(r);
        if loaded.is_err() {
            let before = before.into_bytes();
            self.load(&mut StateReader::new(&before)).expect("a state just saved loads");
        }
        loaded
    }

    fn reset(&mut self) {
        self.power_on();
    }

    fn bios_files(&self) -> &'static [BiosFile] {
        BIOS
    }

    fn load_bios(&mut self, _file_name: &str, data: &[u8]) -> Result<(), String> {
        self.set_bios(data)
    }

    fn game_frames(&self) -> Option<u64> {
        Some(self.frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A game that turns the screen on and counts up the backdrop's color.
    fn counting_rom() -> Vec<u8> {
        let code: [u32; 7] = [
            0xE3A0_2301, // MOV  R2, #0x04000000
            0xE3A0_3000, // MOV  R3, #0
            0xE1C2_30B0, // STRH R3, [R2]
            0xE3A0_0405, // MOV  R0, #0x05000000
            0xE281_1001, // ADD  R1, R1, #1
            0xE1C0_10B0, // STRH R1, [R0]
            0xEAFF_FFFC, // B    back to the ADD
        ];
        code.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    fn state(gba: &Gba) -> Vec<u8> {
        let mut w = StateWriter::new();
        gba.save_state(&mut w);
        w.into_bytes()
    }

    #[test]
    fn runs_a_game_without_the_bios() {
        let mut gba = Gba::new(counting_rom());
        gba.run_frame(&InputState::default());
        gba.run_frame(&InputState::default());
        let pixels = &gba.framebuffer().pixels;
        assert_eq!(pixels.len(), 240 * 160 * 4);
        // The backdrop changes many times a line.
        assert!(pixels.chunks(4).any(|p| p != &pixels[..4]));
        assert_eq!(gba.game_frames(), Some(2));
    }

    #[test]
    fn a_loaded_state_carries_on_the_same() {
        let mut gba = Gba::new(counting_rom());
        for _ in 0..3 {
            gba.run_frame(&InputState::default());
        }
        let saved = state(&gba);
        for _ in 0..2 {
            gba.run_frame(&InputState::default());
        }
        let first = state(&gba);
        gba.load_state(&mut StateReader::new(&saved)).unwrap();
        assert_eq!(state(&gba), saved);
        for _ in 0..2 {
            gba.run_frame(&InputState::default());
        }
        assert!(state(&gba) == first, "the same two frames, twice");
    }

    #[test]
    fn a_broken_state_changes_nothing() {
        let mut gba = Gba::new(counting_rom());
        gba.run_frame(&InputState::default());
        let before = state(&gba);
        assert!(gba.load_state(&mut StateReader::new(&before[..before.len() / 2])).is_err());
        assert!(state(&gba) == before);
    }

    #[test]
    fn the_bios_must_be_the_right_size() {
        let mut gba = Gba::new(counting_rom());
        assert!(gba.set_bios(&[0; 100]).is_err());
        assert!(gba.set_bios(&[0; BIOS_SIZE]).is_ok());
    }
}
