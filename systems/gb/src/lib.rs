//! Nintendo Game Boy (DMG).
//!
//! Implemented: complete SM83 CPU, interrupts, timer, joypad, serial output,
//! PPU (background, window, sprites, STAT/VBlank interrupts), OAM DMA,
//! ROM-only and MBC1 cartridges, save states.
//! Not yet: APU (silence is produced), MBC2/3/5, Game Boy Color.

mod cartridge;
mod memory;
mod ppu;
mod timer;

pub use cartridge::{Cartridge, CartridgeError, Header};
pub use ppu::DMG_SHADES;

use memory::Memory;
use tessera_core::{Button, Framebuffer, InputState, StateError, StateReader, StateWriter, System, SystemInfo};
use tessera_cpu::sm83::{Cpu, StepError, irq};

pub const SCREEN_W: u32 = 160;
pub const SCREEN_H: u32 = 144;
/// Master clock in T-cycles per second.
pub const CLOCK_HZ: u64 = 4_194_304;
pub const CYCLES_PER_LINE: u64 = 456;
/// 154 scanlines × 456 T-cycles.
pub const CYCLES_PER_FRAME: u64 = CYCLES_PER_LINE * 154;
pub const AUDIO_RATE: u32 = 48_000;

const STATE_TAG: [u8; 4] = *b"GB  ";
const STATE_VERSION: u16 = 3;

pub struct GameBoy {
    cpu: Cpu,
    mem: Memory,
    frame_count: u64,
    /// Fractional audio sample accumulator so long-run sample count is exact.
    audio_phase: u64,
    audio: Vec<f32>,
}

impl GameBoy {
    pub fn new(cart: Option<Cartridge>) -> Self {
        Self { cpu: Cpu::new(), mem: Memory::new(cart), frame_count: 0, audio_phase: 0, audio: Vec::new() }
    }

    pub fn cartridge(&self) -> Option<&Cartridge> {
        self.mem.cart.as_ref()
    }

    /// Set if the CPU locked up on an illegal opcode.
    pub fn cpu_error(&self) -> Option<StepError> {
        self.cpu.locked
    }

    /// Everything written to the serial port so far. Blargg-style test ROMs
    /// report their results here.
    pub fn serial_output(&self) -> &[u8] {
        &self.mem.serial_out
    }

    /// Total T-cycles emulated since power-on.
    pub fn cycles(&self) -> u64 {
        self.mem.cycle
    }

    /// Silence until the APU exists, at a sample count exactly matching the
    /// emulated time so frontends' audio sync behaves like it will later.
    fn generate_silence(&mut self, cycles: u64) {
        self.audio_phase += AUDIO_RATE as u64 * cycles;
        let n = self.audio_phase / CLOCK_HZ;
        self.audio_phase %= CLOCK_HZ;
        self.audio.extend(std::iter::repeat_n(0.0, n as usize * 2));
    }

    /// Map abstract buttons onto the DMG pad. Nintendo's A is the right face
    /// button (East) and B the bottom one (South).
    fn joypad_bits(input: &InputState) -> u8 {
        const MAP: [(Button, u8); 8] = [
            (Button::Right, 0x01),
            (Button::Left, 0x02),
            (Button::Up, 0x04),
            (Button::Down, 0x08),
            (Button::East, 0x10),
            (Button::South, 0x20),
            (Button::Select, 0x40),
            (Button::Start, 0x80),
        ];
        MAP.iter().filter(|(b, _)| input.is_pressed(*b)).fold(0, |acc, (_, bit)| acc | bit)
    }
}

impl System for GameBoy {
    fn info(&self) -> SystemInfo {
        SystemInfo {
            id: "gb",
            name: "Nintendo Game Boy",
            frame_rate: CLOCK_HZ as f64 / CYCLES_PER_FRAME as f64,
            audio_sample_rate: AUDIO_RATE,
        }
    }

    /// Runs until the PPU enters VBlank. With the LCD off there is no
    /// VBlank, so a frame's worth of cycles is used as the limit instead.
    fn run_frame(&mut self, input: &InputState) {
        let pad = Self::joypad_bits(input);
        if pad & !self.mem.joypad != 0 {
            // A newly pressed button raises the joypad interrupt.
            self.mem.request_interrupt(irq::JOYPAD);
        }
        self.mem.joypad = pad;

        let start = self.mem.cycle;
        loop {
            // A locked CPU idles; time (and the PPU) keep running.
            let cycles = self.cpu.step(&mut self.mem).unwrap_or(4) as u64;
            self.mem.tick(cycles);

            let elapsed = self.mem.cycle - start;
            if self.mem.ppu.take_frame_ready()
                || (elapsed >= CYCLES_PER_FRAME && !self.mem.ppu.lcd_on())
                || elapsed >= 2 * CYCLES_PER_FRAME
            {
                break;
            }
        }
        self.generate_silence(self.mem.cycle - start);
        self.frame_count += 1;
    }

    fn framebuffer(&self) -> &Framebuffer {
        self.mem.ppu.frame()
    }

    fn drain_audio(&mut self, out: &mut Vec<f32>) {
        out.append(&mut self.audio);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.section(STATE_TAG, STATE_VERSION);
        let c = &self.cpu;
        let r = &c.regs;
        for v in [r.a, r.f, r.b, r.c, r.d, r.e, r.h, r.l] {
            w.u8(v);
        }
        w.u16(r.sp);
        w.u16(r.pc);
        w.bool(c.ime);
        w.bool(c.ei_pending);
        w.bool(c.halted);
        w.bool(c.halt_bug);
        w.u64(self.frame_count);
        self.mem.save(w);
    }

    fn load_state(&mut self, rd: &mut StateReader) -> Result<(), StateError> {
        let version = rd.section(STATE_TAG)?;
        if version != STATE_VERSION {
            return Err(StateError::UnsupportedVersion { section: STATE_TAG, version });
        }
        let mut cpu = Cpu::new();
        let r = &mut cpu.regs;
        for v in [&mut r.a, &mut r.f, &mut r.b, &mut r.c, &mut r.d, &mut r.e, &mut r.h, &mut r.l] {
            *v = rd.u8()?;
        }
        r.sp = rd.u16()?;
        r.pc = rd.u16()?;
        cpu.ime = rd.bool()?;
        cpu.ei_pending = rd.bool()?;
        cpu.halted = rd.bool()?;
        cpu.halt_bug = rd.bool()?;
        let frame_count = rd.u64()?;
        self.mem.load(rd)?;
        self.cpu = cpu;
        self.frame_count = frame_count;
        Ok(())
    }

    fn reset(&mut self) {
        let cart = self.mem.cart.take();
        *self = Self::new(cart);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_matches_emulated_time() {
        let mut gb = GameBoy::new(None);
        let mut out = Vec::new();
        for _ in 0..60 {
            gb.run_frame(&InputState::default());
        }
        gb.drain_audio(&mut out);
        let expected = AUDIO_RATE as u64 * gb.cycles() / CLOCK_HZ;
        assert_eq!(out.len() as u64, expected * 2);
    }

    #[test]
    fn frames_are_paced_by_vblank() {
        let mut gb = GameBoy::new(None);
        gb.run_frame(&InputState::default()); // partial first frame
        let a = gb.cycles();
        gb.run_frame(&InputState::default());
        let b = gb.cycles();
        // One frame apart, within one instruction of slack.
        assert!((b - a).abs_diff(CYCLES_PER_FRAME) <= 24, "{}", b - a);
    }

    #[test]
    fn save_state_round_trips() {
        let mut gb = GameBoy::new(None);
        for _ in 0..3 {
            gb.run_frame(&InputState::default());
        }
        let mut w = StateWriter::new();
        gb.save_state(&mut w);
        let bytes = w.into_bytes();

        let mut other = GameBoy::new(None);
        other.load_state(&mut StateReader::new(&bytes)).unwrap();
        assert_eq!(other.frame_count, 3);
        assert_eq!(other.cycles(), gb.cycles());
        gb.run_frame(&InputState::default());
        other.run_frame(&InputState::default());
        assert_eq!(other.cycles(), gb.cycles());
        assert_eq!(other.framebuffer().pixels, gb.framebuffer().pixels);
    }
}
