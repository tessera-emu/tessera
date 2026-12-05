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
pub use ppu::{DMG_SHADES, PALETTES};

use memory::Memory;
use tessera_core::{
    Button, Framebuffer, InputState, MemoryRegion, SettingDef, SettingKind, StateError, StateReader, StateWriter, System,
    SystemInfo,
};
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

const BUTTONS: &[(Button, &str)] = &[
    (Button::Up, "Up"),
    (Button::Down, "Down"),
    (Button::Left, "Left"),
    (Button::Right, "Right"),
    (Button::East, "A"),
    (Button::South, "B"),
    (Button::Select, "Select"),
    (Button::Start, "Start"),
];

const SETTINGS: &[SettingDef] = &[SettingDef {
    key: "palette",
    label: "Screen palette",
    description: "Colours used for the four shades of the monochrome screen.",
    kind: SettingKind::Choice(&[("dmg", "Original (green)"), ("pocket", "Pocket (grey)"), ("grey", "Greyscale")]),
    default: "dmg",
}];

pub struct GameBoy {
    cpu: Cpu,
    mem: Memory,
    frame_count: u64,
    /// Fractional audio sample accumulator so long-run sample count is exact.
    audio_phase: u64,
    audio: Vec<f32>,
    /// Index into [`PALETTES`]; kept across resets.
    palette: usize,
}

impl GameBoy {
    pub fn new(cart: Option<Cartridge>) -> Self {
        Self { cpu: Cpu::new(), mem: Memory::new(cart), frame_count: 0, audio_phase: 0, audio: Vec::new(), palette: 0 }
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
            pixel_aspect: 1.0,
            buttons: BUTTONS,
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
        // Power cycling keeps cartridge RAM (it's battery-backed) and settings.
        let cart = self.mem.cart.take();
        let palette = self.palette;
        *self = Self::new(cart);
        self.palette = palette;
        self.mem.ppu.set_shades(PALETTES[palette].2);
    }

    fn battery_save(&self) -> Option<Vec<u8>> {
        let cart = self.mem.cart.as_ref()?;
        (cart.header.has_battery() && !cart.ram().is_empty()).then(|| cart.ram().to_vec())
    }

    fn load_battery_save(&mut self, data: &[u8]) -> Result<(), String> {
        match self.mem.cart.as_mut() {
            Some(cart) if cart.header.has_battery() => cart.load_ram(data),
            _ => Err("this cartridge has no battery-backed RAM".into()),
        }
    }

    fn memory_regions(&self) -> Vec<MemoryRegion> {
        let region = |id, name, size, guest_base| MemoryRegion { id, name, size, guest_base, writable: true };
        let mut regions = vec![
            region("wram", "Work RAM", 0x2000, 0xC000),
            region("vram", "Video RAM", 0x2000, 0x8000),
            region("oam", "Sprite attributes (OAM)", 0xA0, 0xFE00),
            region("hram", "High RAM", 0x7F, 0xFF80),
        ];
        let cart_ram = self.mem.cart.as_ref().map_or(0, |c| c.ram().len());
        if cart_ram > 0 {
            regions.push(region("cart_ram", "Cartridge RAM", cart_ram, 0xA000));
        }
        regions
    }

    fn read_memory(&self, region: &str, offset: usize, buf: &mut [u8]) -> bool {
        let src: &[u8] = match region {
            "wram" => &self.mem.wram[..],
            "vram" => &self.mem.ppu.vram[..],
            "oam" => &self.mem.ppu.oam,
            "hram" => &self.mem.hram,
            "cart_ram" => match &self.mem.cart {
                Some(c) => c.ram(),
                None => return false,
            },
            _ => return false,
        };
        match src.get(offset..offset + buf.len()) {
            Some(s) => {
                buf.copy_from_slice(s);
                true
            }
            None => false,
        }
    }

    fn write_memory(&mut self, region: &str, offset: usize, data: &[u8]) -> bool {
        let dst: &mut [u8] = match region {
            "wram" => &mut self.mem.wram[..],
            "vram" => &mut self.mem.ppu.vram[..],
            "oam" => &mut self.mem.ppu.oam,
            "hram" => &mut self.mem.hram,
            "cart_ram" => match &mut self.mem.cart {
                Some(c) => c.ram_mut(),
                None => return false,
            },
            _ => return false,
        };
        match dst.get_mut(offset..offset + data.len()) {
            Some(d) => {
                d.copy_from_slice(data);
                true
            }
            None => false,
        }
    }

    fn settings(&self) -> &'static [SettingDef] {
        SETTINGS
    }

    fn apply_setting(&mut self, key: &str, value: &str) -> Result<(), String> {
        match key {
            "palette" => {
                let i = PALETTES.iter().position(|(id, _, _)| *id == value).ok_or_else(|| format!("unknown palette {value:?}"))?;
                self.palette = i;
                self.mem.ppu.set_shades(PALETTES[i].2);
                Ok(())
            }
            _ => Err(format!("unknown setting {key:?}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn battery_cart() -> Cartridge {
        let mut rom = vec![0u8; 0x8000];
        rom[0x147] = 0x03; // MBC1 + RAM + battery
        rom[0x149] = 0x02; // 8 KiB RAM
        rom[0x14D] = rom[0x134..=0x14C].iter().fold(0u8, |a, &b| a.wrapping_sub(b).wrapping_sub(1));
        Cartridge::from_bytes(rom).unwrap()
    }

    #[test]
    fn battery_save_round_trips_and_survives_reset() {
        let mut gb = GameBoy::new(Some(battery_cart()));
        assert!(gb.write_memory("cart_ram", 0x10, b"SAVE"));
        let save = gb.battery_save().expect("battery cart");
        assert_eq!(save.len(), 0x2000);

        gb.reset();
        assert_eq!(gb.battery_save().unwrap(), save, "reset keeps battery RAM");

        let mut fresh = GameBoy::new(Some(battery_cart()));
        fresh.load_battery_save(&save).unwrap();
        let mut buf = [0u8; 4];
        assert!(fresh.read_memory("cart_ram", 0x10, &mut buf));
        assert_eq!(&buf, b"SAVE");
        assert!(fresh.load_battery_save(&save[..10]).is_err());
    }

    #[test]
    fn non_battery_cart_has_no_save() {
        assert!(GameBoy::new(None).battery_save().is_none());
    }

    #[test]
    fn memory_regions_bounds_checked() {
        let mut gb = GameBoy::new(None);
        assert!(gb.memory_regions().iter().all(|r| r.id != "cart_ram"));
        assert!(gb.write_memory("wram", 0x1FFE, &[1, 2]));
        assert!(!gb.write_memory("wram", 0x1FFF, &[1, 2]));
        assert!(!gb.read_memory("nope", 0, &mut [0]));
    }

    #[test]
    fn palette_setting_validates_and_persists_over_reset() {
        let mut gb = GameBoy::new(None);
        for def in gb.settings() {
            assert!(def.validate(def.default).is_ok());
        }
        assert!(gb.apply_setting("palette", "pink").is_err());
        gb.apply_setting("palette", "grey").unwrap();
        gb.reset();
        gb.run_frame(&InputState::default());
        assert_eq!(&gb.framebuffer().pixels[..4], &[0xFF, 0xFF, 0xFF, 0xFF]);
    }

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
