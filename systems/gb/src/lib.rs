//! Nintendo Game Boy (DMG) and Game Boy Color.
//!
//! Implemented: complete SM83 CPU, interrupts, timer, joypad, serial output,
//! PPU (background, window, sprites, STAT/VBlank interrupts), OAM DMA, APU
//! (all four channels), every licensed cartridge type (MBC1-7, MMM01, M161,
//! HuC1, HuC-3, TAMA5, the Pocket Camera) plus Wisdom Tree's, optional boot
//! ROM, save states.
//! Game Boy Color: Color games (header flag 0x80 or 0xC0) run in CGB mode
//! (double speed, WRAM and VRAM banks, color palettes, tile attributes,
//! HDMA); original games run as on a DMG, in the chosen screen palette, or
//! colorized the way the Color does it (with its boot ROM, cgb_boot.bin).
//! The DMG and CGB boot ROMs run when installed.

mod apu;
mod cartridge;
pub mod cheats;
mod link;
mod memory;
mod ppu;
pub mod retroarch;
mod sgb;
mod timer;

pub use link::Linked;
pub use cartridge::{Cartridge, CartridgeError, Clock, Header};
pub use ppu::{DMG_SHADES, PALETTES};

use memory::Memory;
use tessera_core::{
    BiosFile, Button, CheatFormat, Framebuffer, InputState, MemoryRegion, SettingDef, SettingKind, StateError, StateReader, StateWriter, System,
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
const STATE_VERSION: u16 = 8;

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

/// Which hardware runs the game: the `model` setting.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Model {
    /// Color games on a Color, original games on an original Game Boy.
    Auto,
    Dmg,
    Cgb,
    /// A Super Game Boy 2 (the first one ran 2.4% fast).
    Sgb,
}

/// The colors a Color's boot ROM gives an original game it doesn't know
/// (BG palette 0, OBJ palettes 0 and 1, as BGR555): white, green, blue and
/// black, with salmon and brown objects. Mealybug Tearoom's CGB screenshots
/// show them.
const COMPAT_DEFAULT_COLORS: [u8; 24] = [
    0xFF, 0x7F, 0xEF, 0x1B, 0x80, 0x61, 0x00, 0x00, // BG
    0xFF, 0x7F, 0x1F, 0x42, 0xF2, 0x1C, 0x00, 0x00, // OBJ 0
    0xFF, 0x7F, 0x1F, 0x42, 0xF2, 0x1C, 0x00, 0x00, // OBJ 1
];

/// Where the boot ROMs leave the timer's counter and the PPU (its line and
/// dot) as the game starts: the real ones end here, and the counters are the
/// ones Mooneye's `boot_div` expects. For an original game on a Color it
/// depends a little on the game, by the colors it gets.
const DMG_HAND_OFF: (u16, u8, u32) = (0xABCC, 153, 399);
const CGB_HAND_OFF: (u16, u8, u32) = (0x1EA0, 144, 167);
const COMPAT_HAND_OFF: (u16, u8, u32) = (0x2678, 148, 355);

const SETTINGS: &[SettingDef] = &[
    SettingDef {
    key: "palette",
    label: "Screen palette",
    description: "Colors used for the four shades of original Game Boy games. Game Boy Color: the colors a Color picks for each game, which needs cgb_boot.bin (without it, Original). Color games use their own colors.",
    kind: SettingKind::Choice(&[
        ("dmg", "Original (green)"),
        ("pocket", "Pocket (gray)"),
        ("gray", "Grayscale"),
        ("backlit", "Backlit (teal)"),
        ("sgb", "Super Game Boy"),
        ("amber", "Amber"),
        ("blue", "Blue"),
        ("inverted", "Inverted (dark)"),
        ("color", "Game Boy Color"),
        ("custom", "Custom"),
    ]),
    default: "dmg",
    },
    SettingDef {
        key: "palette_colors",
        label: "Custom palette",
        description: "The Custom palette's four colors, lightest first, as #RRGGBB: set palette_colors in settings.toml.",
        kind: SettingKind::Colors(4),
        default: "#E0F8D0 #88C070 #346856 #081820",
    },
    SettingDef {
        key: "color_correction",
        label: "Color correction",
        description: "Show Game Boy Color games with the softer colors of its screen, as they were designed to look. Off shows the raw colors, which look brighter.",
        kind: SettingKind::Toggle,
        default: "true",
    },
    SettingDef {
        key: "boot_rom",
        label: "Startup animation",
        description: "Run the boot ROM (the startup logo) before the game, if installed: dmg_boot.bin for original games, cgb_boot.bin for Color games, sgb2_boot.bin on a Super Game Boy.",
        kind: SettingKind::Toggle,
        default: "true",
    },
    SettingDef {
        key: "model",
        label: "Hardware",
        description: "Which Game Boy runs the game. Automatic: Color games on a Game Boy Color, the rest on the original. Original Game Boy: every game that works on one, Color games that also run there included. Game Boy Color: every game on a Color, original games in the colors it picks for them (with cgb_boot.bin; else its default colors), over the screen palette. Super Game Boy: the adapter for the Super Nintendo, on which many original games have their own colors and a border; other games get its default colors. Games made only for the Color always run on one. Changing it restarts the game.",
        kind: SettingKind::Choice(&[("auto", "Automatic"), ("dmg", "Original Game Boy"), ("cgb", "Game Boy Color"), ("sgb", "Super Game Boy")]),
        default: "auto",
    },
    SettingDef {
        key: "sgb_border",
        label: "Super Game Boy border",
        description: "With Hardware on Super Game Boy, show the border a game draws around its screen. Off shows the screen alone, larger.",
        kind: SettingKind::Toggle,
        default: "true",
    },
];

const DMG_BOOT: &str = "dmg_boot.bin";
const CGB_BOOT: &str = "cgb_boot.bin";
const SGB_BOOT: &str = "sgb2_boot.bin";
const CAMERA_PICTURE: &str = "camera.png";
const DMG_BOOT_SIZE: usize = 256;
const CGB_BOOT_SIZE: usize = 0x900;

const BIOS: &[BiosFile] = &[
    BiosFile {
        file_name: DMG_BOOT,
        alt_names: &["gb_bios.bin", "dmg0_boot.bin", "dmg_rom.bin"],
        description: "Game Boy boot ROM (startup logo). Optional.",
        size: DMG_BOOT_SIZE,
        required: false,
    },
    BiosFile {
        file_name: CGB_BOOT,
        alt_names: &["gbc_bios.bin", "cgb_bios.bin", "cgb_rom.bin"],
        description: "Game Boy Color boot ROM (startup logo; colors for original games). Optional.",
        size: CGB_BOOT_SIZE,
        required: false,
    },
    BiosFile {
        file_name: SGB_BOOT,
        alt_names: &["sgb2.boot.rom", "sgb2_bios.bin"],
        description: "Super Game Boy 2 boot ROM (the logo, before its border). Optional.",
        size: DMG_BOOT_SIZE,
        required: false,
    },
    BiosFile {
        file_name: CAMERA_PICTURE,
        alt_names: &[],
        description: "The picture the Game Boy Camera takes, any size. Optional: without it, a built-in picture.",
        size: 0,
        required: false,
    },
];

/// A PNG as grayscale fitted to the camera's sensor.
fn camera_picture(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("picture too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let channels = info.color_type.samples();
    let gray: Vec<u8> = buf[..info.buffer_size()]
        .chunks(channels)
        .map(|p| match p {
            [r, g, b, ..] => ((*r as u32 * 299 + *g as u32 * 587 + *b as u32 * 114) / 1000) as u8,
            [l, ..] => *l,
            [] => 0,
        })
        .collect();
    Ok(cartridge::fit_picture(&gray, info.width as usize, info.height as usize))
}

pub struct GameBoy {
    cpu: Cpu,
    mem: Memory,
    frame_count: u64,
    /// Index into [`PALETTES`], or its length for the custom palette; kept
    /// across resets, as is the custom palette.
    palette: usize,
    custom: [[u8; 4]; 4],
    /// The Game Boy Color palette choice: original games in the colors the
    /// Color's boot ROM picks for them.
    colorize: bool,
    /// Those colors for this game once worked out (`Some(None)`: the boot
    /// ROM isn't installed or didn't finish); kept across resets.
    boot_colors: Option<Option<[u8; 24]>>,
    dmg_boot: Option<Box<[u8]>>,
    cgb_boot: Option<Box<[u8]>>,
    sgb_boot: Option<Box<[u8]>>,
    use_boot_rom: bool,
    /// Rumble motor duty over the last frame.
    rumble: f32,
    /// The Color's screen look for Color games; kept across resets.
    color_correction: bool,
    /// Which hardware runs the game (the `model` setting). Kept across resets.
    model: Model,
    /// Show a Super Game Boy game's border. Kept across resets.
    sgb_border: bool,
    /// GameShark codes in effect: bank, address and value. Kept across
    /// resets (the cartridge keeps the Game Genie's).
    ram_cheats: Vec<(u8, u16, u8)>,
}

impl GameBoy {
    /// The chosen palette's shades.
    fn shades(&self) -> [[u8; 4]; 4] {
        PALETTES.get(self.palette).map_or(self.custom, |p| p.2)
    }

    pub fn new(cart: Option<Cartridge>) -> Self {
        let cgb = cart.as_ref().is_some_and(|c| c.header.is_color());
        let mut gb = Self {
            cpu: Cpu::new(),
            mem: Memory::new(cart),
            frame_count: 0,
            palette: 0,
            custom: DMG_SHADES,
            colorize: false,
            boot_colors: None,
            dmg_boot: None,
            cgb_boot: None,
            sgb_boot: None,
            use_boot_rom: true,
            rumble: 0.0,
            color_correction: true,
            model: Model::Auto,
            sgb_border: true,
            ram_cheats: Vec::new(),
        };
        gb.start_without_boot_rom(cgb, cgb, false);
        gb
    }

    /// Give the PPU the screen palette and, for an original game with the
    /// Game Boy Color choice, the colors the Color's boot ROM picks.
    fn update_colors(&mut self) {
        self.mem.ppu.set_shades(self.shades());
        let original = self.mem.cart.is_some() && !self.mem.cgb;
        let colors = if self.mem.dmg_compat() {
            // A Color shows original games in the colors in its palette RAM.
            Some(self.mem.ppu.boot_palettes())
        } else if self.colorize && original {
            self.boot_colors()
        } else {
            None
        };
        self.mem.ppu.set_boot_colors(colors);
    }

    fn boot_colors(&mut self) -> Option<[u8; 24]> {
        if self.boot_colors.is_none() {
            self.boot_colors = Some(self.run_cgb_boot_for_colors());
        }
        self.boot_colors.flatten()
    }

    /// Run the Color's boot ROM on the side, over a copy of this game's
    /// header, and take the palettes it leaves for an original game. It
    /// picks them from the header (by title, for Nintendo's games), as a
    /// Color does at power-on. `None` without the boot ROM, or if it
    /// doesn't finish (it locks up on a bad logo).
    fn run_cgb_boot_for_colors(&self) -> Option<[u8; 24]> {
        let boot = self.cgb_boot.clone()?;
        let cart = self.mem.cart.as_ref()?;
        // A 32 KiB ROM-only cartridge with the game's header.
        let mut rom = vec![0xFF; 0x8000];
        for (a, byte) in rom.iter_mut().enumerate().take(0x150).skip(0x100) {
            *byte = cart.read(a as u16);
        }
        rom[0x147..0x14A].fill(0);
        rom[0x14D] = rom[0x134..0x14D].iter().fold(0u8, |x, b| x.wrapping_sub(*b).wrapping_sub(1));
        let mut mem = Memory::with_boot_rom(Some(Cartridge::from_bytes(rom).ok()?), boot, true);
        let mut cpu = Cpu::default();
        // It takes about 3 seconds; give up after 6.
        while mem.boot_mapped() && mem.cycle < 6 * CLOCK_HZ {
            cpu.step(&mut mem).ok()?;
        }
        (!mem.boot_mapped()).then(|| mem.ppu.boot_palettes())
    }

    /// Start the game as its boot ROM would leave things, without running it.
    fn start_without_boot_rom(&mut self, color_game: bool, color_hw: bool, sgb: bool) {
        let (counter, ly, dot) = match (color_hw, color_game) {
            _ if sgb => {
                self.mem.power_on_sgb();
                self.cpu.regs = tessera_cpu::sm83::Registers::post_boot_sgb2();
                // Its boot ROM builds the header's packets at the start of
                // work RAM, and leaves them.
                self.mem.wram[..0x60].copy_from_slice(&sgb::header_packets(self.mem.cart.as_ref()));
                sgb::hand_off(self.mem.cart.as_ref())
            }
            (false, _) => DMG_HAND_OFF,
            (true, true) => {
                self.power_on_cgb();
                CGB_HAND_OFF
            }
            (true, false) => {
                self.power_on_dmg_compat();
                COMPAT_HAND_OFF
            }
        };
        self.mem.boot_logo();
        if color_hw {
            // The Color's boot ROM clears work RAM's bank 2, where it then
            // keeps its palette tables (about 900 bytes, which only the
            // boot ROM itself has: here they're left clear). The rest of
            // work RAM is as the power left it.
            self.mem.wram[0x2000..0x3000].fill(0);
            // The Color's boot ROM fills wave RAM; a DMG's is random.
            for i in 0..16 {
                self.mem.apu.write(0xFF30 + i, if i % 2 == 0 { 0x00 } else { 0xFF });
            }
        }
        self.mem.set_div_counter(counter);
        self.mem.ppu.hand_off(ly, dot);
    }

    /// An original game on a Color starts as the Color's boot ROM leaves it:
    /// DMG compatibility mode, the colors it picks for the game (from the
    /// boot ROM if installed, else its default ones), and its registers
    /// (Pan Docs, Power Up Sequence; Mooneye's `boot_regs-cgb`).
    fn power_on_dmg_compat(&mut self) {
        let palettes = self.run_cgb_boot_for_colors().unwrap_or(COMPAT_DEFAULT_COLORS);
        self.mem.set_cgb(true);
        self.mem.ppu.set_compat_palettes(palettes);
        self.mem.set_dmg_compat();
        let header = |a: u16| self.mem.cart.as_ref().map_or(0, |c| c.read(a));
        // B is the title's checksum for Nintendo's games, which the boot ROM
        // looked up for colors; HL is where it left off.
        let nintendo = header(0x14B) == 0x01 || (header(0x14B) == 0x33 && header(0x144) == b'0' && header(0x145) == b'1');
        let b = if nintendo { (0x134..0x144).fold(0u8, |s, a| s.wrapping_add(header(a))) } else { 0 };
        let hl: u16 = if b == 0x43 || b == 0x58 { 0x991A } else { 0x007C };
        let [h, l] = hl.to_be_bytes();
        self.cpu.regs = tessera_cpu::sm83::Registers { b, c: 0, d: 0, e: 0x08, h, l, ..tessera_cpu::sm83::Registers::post_boot_cgb() };
    }

    /// Color games start as the CGB boot ROM leaves things.
    fn power_on_cgb(&mut self) {
        self.mem.set_cgb(true);
        self.cpu.regs = tessera_cpu::sm83::Registers::post_boot_cgb();
        // It set up the palettes: 64 bytes of background, one of objects.
        self.mem.ppu.write(0xFF68, 0x80);
        self.mem.ppu.write(0xFF6A, 0x80);
        self.mem.ppu.write(0xFF6B, 0x00);
    }

    /// Work RAM and video RAM as this mode has them: the Color's banks only
    /// in CGB mode.
    fn write_ram_cheats(&mut self) {
        for &(bank, addr, value) in &self.ram_cheats {
            let a = addr as usize;
            match addr {
                0xA000..=0xBFFF => {
                    // An MBC7 has an EEPROM here, not RAM.
                    if let Some(cart) = self.mem.cart.as_mut().filter(|c| !c.has_tilt() && !c.ram().is_empty()) {
                        let ram = cart.ram_mut();
                        let at = (bank as usize * 0x2000 + a - 0xA000) % ram.len();
                        ram[at] = value;
                    }
                }
                // 0xE000 up is echo RAM.
                0xC000..=0xFDFF => {
                    let offset = (a - 0xC000) & 0x1FFF;
                    let bank = if self.mem.cgb { (bank as usize & 7).max(1) } else { 1 };
                    let at = if offset < 0x1000 { offset } else { bank * 0x1000 + offset - 0x1000 };
                    self.mem.wram[at] = value;
                }
                0xFF80..=0xFFFE => self.mem.hram[a - 0xFF80] = value,
                _ => {}
            }
        }
    }

    fn wram_size(&self) -> usize {
        if self.mem.cgb { 0x8000 } else { 0x2000 }
    }

    fn vram_size(&self) -> usize {
        if self.mem.cgb { 0x4000 } else { 0x2000 }
    }

    /// Whether the game runs in Game Boy Color mode.
    pub fn is_color(&self) -> bool {
        self.mem.cgb
    }

    pub fn cartridge(&self) -> Option<&Cartridge> {
        self.mem.cart.as_ref()
    }

    /// Set if the CPU locked up on an illegal opcode.
    pub fn cpu_error(&self) -> Option<StepError> {
        self.cpu.locked
    }

    /// The CPU registers. Mooneye's test ROMs leave their result in them.
    pub fn cpu_registers(&self) -> &tessera_cpu::sm83::Registers {
        &self.cpu.regs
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

impl GameBoy {
    /// Take the buttons for the frame about to run.
    fn begin_frame(&mut self, input: &InputState) {
        let pad = Self::joypad_bits(input);
        if pad & !self.mem.joypad != 0 {
            // A newly pressed button raises the joypad interrupt.
            self.mem.request_interrupt(irq::JOYPAD);
        }
        self.mem.joypad = pad;
        // An MBC7's tilt sensor follows the right stick, or the left one
        // while the right is centered.
        if let Some(cart) = self.mem.cart.as_mut().filter(|c| c.has_tilt()) {
            let (x, y) = if input.right_stick != (0.0, 0.0) { input.right_stick } else { input.left_stick };
            cart.set_tilt(x, y);
        }

        // Frames end as VBlank starts, when a GameShark writes.
        self.write_ram_cheats();
    }

    /// Run an instruction, and whatever copy it left the CPU waiting for.
    #[inline]
    fn step(&mut self) {
        // The CPU runs the hardware as it goes (Bus::tick). A locked CPU
        // idles; time (and the PPU) keep running.
        self.mem.ppu.cpu_halted = self.cpu.halted;
        if self.cpu.step(&mut self.mem).is_err() {
            self.mem.tick(4);
        }
        // HDMA and GDMA copies stop the CPU; time keeps running.
        if self.mem.cpu_stalled() {
            for _ in 0..self.mem.take_cpu_stall() / 4 {
                self.mem.tick(4);
            }
        }
        if std::mem::take(&mut self.cpu.stopped) {
            self.mem.stop();
        }
    }

    /// The picture is done: `drawn` unless the screen is off. A Super Game
    /// Boy colors it.
    fn draw_frame(&mut self, drawn: bool) {
        if let Some(sgb) = &mut self.mem.sgb {
            sgb.end_frame(self.mem.ppu.shades_out.as_deref().filter(|_| drawn), self.sgb_border);
        }
    }

    fn end_frame(&mut self) {
        self.mem.flush_apu();
        self.rumble = self.mem.cart.as_mut().map_or(0.0, Cartridge::take_rumble);
        self.frame_count += 1;
    }

    /// Load a state; with `as_saved`, as if no time had passed since.
    fn load(&mut self, rd: &mut StateReader, as_saved: bool) -> Result<(), StateError> {
        let version = rd.section(STATE_TAG)?;
        // Version 4 states (before Game Boy Color) and 5 (before states
        // recorded when they were saved) still load.
        if !(4..=STATE_VERSION).contains(&version) {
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
        self.mem.load(rd, version, as_saved)?;
        self.cpu = cpu;
        self.frame_count = frame_count;
        // Saved when such a game could be put in another Game Boy: it's
        // stuck on its "only for Game Boy Color" screen, so start it over.
        if !self.mem.color_hw && self.mem.cart.as_ref().is_some_and(|c| c.header.is_color_only()) {
            self.reset();
            return Ok(());
        }
        self.update_colors();
        if let Some(sgb) = &mut self.mem.sgb {
            sgb.draw(self.sgb_border);
        }
        Ok(())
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
            players: 1,
        }
    }

    fn uses_left_stick(&self) -> bool {
        self.mem.cart.as_ref().is_some_and(|c| c.has_tilt())
    }

    /// Runs until the PPU enters VBlank. With the LCD off there is no
    /// VBlank, so a frame's worth of cycles is used as the limit instead.
    fn run_frame(&mut self, input: &InputState) {
        self.begin_frame(input);
        let start = self.mem.cycle;
        let drawn = loop {
            self.step();
            let elapsed = self.mem.cycle - start;
            if self.mem.ppu.take_frame_ready() {
                break self.mem.ppu.lcd_on();
            }
            if (elapsed >= CYCLES_PER_FRAME && !self.mem.ppu.lcd_on()) || elapsed >= 2 * CYCLES_PER_FRAME {
                break false;
            }
        };
        self.draw_frame(drawn);
        self.end_frame();
    }

    fn framebuffer(&self) -> &Framebuffer {
        self.mem.sgb.as_ref().map_or_else(|| self.mem.ppu.frame(), |s| s.frame())
    }

    fn drain_audio(&mut self, out: &mut Vec<f32>) {
        self.mem.apu.drain(out);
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
        self.load(rd, false)
    }

    fn load_state_as_saved(&mut self, rd: &mut StateReader) -> Result<(), StateError> {
        self.load(rd, true)
    }

    fn diagnostics(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(cart) = self.cartridge() {
            let h = &cart.header;
            lines.push(format!("cart: {:?}, {}, {} ROM banks, {} KiB RAM", h.title, cart.mapper_name(), h.rom_banks, h.ram_bytes / 1024));
        }
        if !self.serial_output().is_empty() {
            lines.push(format!("serial: {}", String::from_utf8_lossy(self.serial_output())));
        }
        lines.push(match self.cpu_error() {
            Some(e) => format!("CPU LOCKED: {e:?}"),
            None => "CPU still running".into(),
        });
        lines
    }

    fn reset(&mut self) {
        // Power cycling keeps cartridge RAM (it's battery-backed), settings
        // and the boot ROM.
        let cart = self.mem.cart.take();
        let fresh = Self::new(None);
        let old = std::mem::replace(self, fresh);
        self.palette = old.palette;
        self.custom = old.custom;
        self.colorize = old.colorize;
        self.boot_colors = old.boot_colors;
        self.use_boot_rom = old.use_boot_rom;
        self.dmg_boot = old.dmg_boot;
        self.cgb_boot = old.cgb_boot;
        self.sgb_boot = old.sgb_boot;
        self.color_correction = old.color_correction;
        self.model = old.model;
        self.sgb_border = old.sgb_border;
        self.ram_cheats = old.ram_cheats;
        let color_game = cart.as_ref().is_some_and(|c| c.header.is_color());
        // On anything else, a game only for the Color just says so.
        let model = if cart.as_ref().is_some_and(|c| c.header.is_color_only()) { Model::Cgb } else { self.model };
        let color_hw = match model {
            Model::Auto => color_game,
            Model::Dmg | Model::Sgb => false,
            Model::Cgb => true,
        };
        let sgb = model == Model::Sgb;
        // An original Game Boy runs the DMG's boot ROM and a Color the
        // Color's (which puts an original game in DMG compatibility mode);
        // without one, a game starts as its boot ROM leaves things.
        let boot = if sgb {
            &self.sgb_boot
        } else if color_hw {
            &self.cgb_boot
        } else {
            &self.dmg_boot
        };
        match boot.clone().filter(|_| self.use_boot_rom) {
            Some(boot) => {
                self.mem = Memory::with_boot_rom(cart, boot, color_hw);
                self.mem.set_sgb(sgb);
                // The boot ROM starts from all-zero registers at 0x0000.
                self.cpu = Cpu::default();
            }
            None => {
                self.mem = Memory::new(cart);
                self.mem.set_sgb(sgb);
                self.start_without_boot_rom(color_game, color_hw, sgb);
            }
        }
        self.mem.ppu.set_color_correction(self.color_correction);
        self.update_colors();
        if let Some(sgb) = &mut self.mem.sgb {
            sgb.draw(self.sgb_border);
        }
    }

    fn battery_save(&self) -> Option<Vec<u8>> {
        self.mem.cart.as_ref()?.battery_data()
    }

    fn load_battery_save(&mut self, data: &[u8]) -> Result<(), String> {
        match self.mem.cart.as_mut() {
            Some(cart) if cart.header.has_battery() => cart.load_battery_data(data),
            _ => Err("this cartridge has no battery-backed RAM".into()),
        }
    }

    fn memory_regions(&self) -> Vec<MemoryRegion> {
        let region = |id, name, size, guest_base| MemoryRegion { id, name, size, guest_base, writable: true };
        let mut regions = vec![
            region("wram", "Work RAM", self.wram_size(), 0xC000),
            region("vram", "Video RAM", self.vram_size(), 0x8000),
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
            "wram" => &self.mem.wram[..self.wram_size()],
            "vram" => &self.mem.ppu.vram[..self.vram_size()],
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
            "wram" => {
                let n = self.wram_size();
                &mut self.mem.wram[..n]
            }
            "vram" => {
                let n = self.vram_size();
                &mut self.mem.ppu.vram[..n]
            }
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

    fn cheat_formats(&self) -> &'static [CheatFormat] {
        &[
            CheatFormat { name: "Game Genie", example: "ABC-DEF-GHI" },
            CheatFormat { name: "GameShark", example: "01AABBCC" },
        ]
    }

    fn check_cheat(&self, code: &str) -> Result<(), String> {
        cheats::parse(code).map(|_| ())
    }

    fn set_cheats(&mut self, codes: &[String]) -> Result<(), String> {
        let (mut rom, mut ram) = (Vec::new(), Vec::new());
        for code in codes {
            match cheats::parse(code)? {
                cheats::Cheat::Rom(patch) => rom.push(patch),
                cheats::Cheat::Ram { bank, addr, value } => ram.push((bank, addr, value)),
            }
        }
        if let Some(cart) = &mut self.mem.cart {
            cart.set_rom_patches(rom);
        }
        self.ram_cheats = ram;
        Ok(())
    }

    fn apply_setting(&mut self, key: &str, value: &str) -> Result<(), String> {
        match key {
            "palette" => {
                // Game Boy Color falls back to Original without the boot ROM.
                self.colorize = value == "color";
                self.palette = match value {
                    "custom" => PALETTES.len(),
                    "color" => 0,
                    _ => PALETTES.iter().position(|(id, _, _)| *id == value).ok_or_else(|| format!("unknown palette {value:?}"))?,
                };
                self.update_colors();
                Ok(())
            }
            "palette_colors" => {
                let colors = tessera_core::settings::parse_colors(value).filter(|c| c.len() == 4).ok_or_else(|| format!("palette_colors needs four #RRGGBB colors, not {value:?}"))?;
                for (shade, [r, g, b]) in self.custom.iter_mut().zip(colors) {
                    *shade = [r, g, b, 0xFF];
                }
                self.update_colors();
                Ok(())
            }
            "boot_rom" => {
                self.use_boot_rom = value == "true";
                Ok(())
            }
            "model" => {
                let model = match value {
                    "auto" => Model::Auto,
                    "dmg" => Model::Dmg,
                    "cgb" => Model::Cgb,
                    "sgb" => Model::Sgb,
                    _ => return Err(format!("unknown model {value:?}")),
                };
                // Other hardware is a power cycle.
                if model != self.model {
                    self.model = model;
                    self.reset();
                }
                Ok(())
            }
            "sgb_border" => {
                self.sgb_border = value == "true";
                if let Some(sgb) = &mut self.mem.sgb {
                    sgb.draw(self.sgb_border);
                }
                Ok(())
            }
            "color_correction" => {
                self.color_correction = value == "true";
                self.mem.ppu.set_color_correction(self.color_correction);
                Ok(())
            }
            _ => Err(format!("unknown setting {key:?}")),
        }
    }

    fn bios_files(&self) -> &'static [BiosFile] {
        BIOS
    }

    fn load_bios(&mut self, file_name: &str, data: &[u8]) -> Result<(), String> {
        let (name, size) = match file_name {
            CAMERA_PICTURE => {
                let picture = camera_picture(data).map_err(|e| format!("{file_name}: {e}"))?;
                if let Some(cart) = self.mem.cart.as_mut() {
                    cart.set_camera_picture(picture);
                }
                return Ok(());
            }
            DMG_BOOT => ("DMG", DMG_BOOT_SIZE),
            CGB_BOOT => ("CGB", CGB_BOOT_SIZE),
            SGB_BOOT => ("Super Game Boy 2", DMG_BOOT_SIZE),
            _ => return Err(format!("{file_name} is not a Game Boy firmware file")),
        };
        if data.len() != size {
            return Err(format!("{file_name} is {} bytes; the {name} boot ROM is {size} bytes", data.len()));
        }
        let boot = Some(data.into());
        match file_name {
            CGB_BOOT => {
                self.cgb_boot = boot;
                self.boot_colors = None;
            }
            SGB_BOOT => self.sgb_boot = boot,
            _ => self.dmg_boot = boot,
        }
        self.reset();
        Ok(())
    }

    fn rumble(&self) -> f32 {
        self.rumble
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tessera_core::Bus;

    #[test]
    fn camera_picture_loads_any_png() {
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, 320, 240);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            let data: Vec<u8> = (0..320 * 240).flat_map(|i| [(i % 320 * 255 / 319) as u8, 0, 0]).collect();
            enc.write_header().unwrap().write_image_data(&data).unwrap();
        }
        let picture = camera_picture(&png_bytes).unwrap();
        assert_eq!(picture.len(), cartridge::SENSOR_W * cartridge::SENSOR_H);
        assert!(picture[0] < picture[cartridge::SENSOR_W - 1], "the red ramp survives as gray");
        assert!(camera_picture(b"not a png").is_err());
    }

    /// A 64 KiB MBC1 game of nothing but a jump to itself, in which 0x4123
    /// holds 0x11 in bank 1, 0x22 in bank 2.
    fn cheat_game(color: bool) -> GameBoy {
        let mut rom = vec![0u8; 0x1_0000];
        rom[0x100..0x102].copy_from_slice(&[0x18, 0xFE]);
        rom[0x143] = if color { 0x80 } else { 0 };
        rom[0x147] = 0x03;
        rom[0x148] = 0x01;
        rom[0x149] = 0x02;
        rom[0x4123] = 0x11;
        rom[0x8123] = 0x22;
        GameBoy::new(Some(Cartridge::from_bytes(rom).unwrap()))
    }

    #[test]
    fn game_genie_codes_change_what_the_rom_reads_as() {
        use tessera_core::Bus;
        let mut gb = cheat_game(false);
        // 0x4123 reads as 0x99 where it holds 0x11: FCDE = 0xB123, GI =
        // (0x11 ^ 0xBA) rotated left 2.
        let gi = (0x11u8 ^ 0xBA).rotate_left(2);
        let code = format!("991-23B-{:X}0{:X}", gi >> 4, gi & 0xF);
        gb.set_cheats(&[code]).unwrap();
        assert_eq!(gb.mem.peek8(0x4123), 0x99);
        gb.mem.write8(0x2000, 2);
        assert_eq!(gb.mem.peek8(0x4123), 0x22, "another bank is left alone");
        gb.reset();
        gb.mem.write8(0x2000, 1);
        assert_eq!(gb.mem.peek8(0x4123), 0x99, "a reset keeps it");
        gb.set_cheats(&[]).unwrap();
        assert_eq!(gb.mem.peek8(0x4123), 0x11);
    }

    #[test]
    fn gameshark_codes_write_ram_every_frame() {
        let at = |gb: &GameBoy, region: &str, offset: usize| {
            let mut b = [0];
            assert!(gb.read_memory(region, offset, &mut b));
            b[0]
        };
        let mut gb = cheat_game(true);
        let codes = ["0142 00C1", "0143 00D1", "9344 00D1", "0145 10A0", "0146 90FF"].map(String::from);
        gb.set_cheats(&codes).unwrap();
        gb.reset();
        for _ in 0..2 {
            gb.run_frame(&InputState::default());
            assert_eq!(at(&gb, "wram", 0x0100), 0x42);
            assert_eq!(at(&gb, "wram", 0x1100), 0x43, "0xD100 in bank 1");
            assert_eq!(at(&gb, "wram", 0x3100), 0x44, "0xD100 in bank 3");
            assert_eq!(at(&gb, "cart_ram", 0x0010), 0x45, "bank 1 of a cartridge with one");
            assert_eq!(at(&gb, "hram", 0x10), 0x46);
            gb.write_memory("wram", 0x0100, &[0]);
        }
        assert!(gb.set_cheats(&["nonsense".into()]).is_err());
        gb.run_frame(&InputState::default());
        assert_eq!(at(&gb, "wram", 0x0100), 0x42, "a bad code changes nothing");
    }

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
        gb.apply_setting("palette", "gray").unwrap();
        gb.reset();
        gb.run_frame(&InputState::default());
        assert_eq!(&gb.framebuffer().pixels[..4], &[0xFF, 0xFF, 0xFF, 0xFF]);
    }

    #[test]
    fn the_custom_palette_takes_its_colors_in_either_order() {
        let mut gb = GameBoy::new(None);
        gb.apply_setting("palette", "custom").unwrap();
        assert!(gb.apply_setting("palette_colors", "#112233").is_err());
        gb.apply_setting("palette_colors", "#102030 #000000 #000000 #000000").unwrap();
        gb.reset();
        gb.run_frame(&InputState::default());
        assert_eq!(&gb.framebuffer().pixels[..4], &[0x10, 0x20, 0x30, 0xFF]);

        let mut gb = GameBoy::new(None);
        gb.apply_setting("palette_colors", "#405060 #000000 #000000 #000000").unwrap();
        gb.apply_setting("palette", "custom").unwrap();
        gb.run_frame(&InputState::default());
        assert_eq!(&gb.framebuffer().pixels[..4], &[0x40, 0x50, 0x60, 0xFF]);
    }

    #[test]
    fn every_palette_choice_has_shades() {
        let SettingKind::Choice(choices) = SETTINGS[0].kind else { panic!() };
        // Game Boy Color and Custom have no fixed shades.
        let ids: Vec<&str> = PALETTES.iter().map(|p| p.0).chain(["color", "custom"]).collect();
        assert_eq!(choices.iter().map(|c| c.0).collect::<Vec<_>>(), ids);
        for (id, label) in choices.iter().filter(|c| !["color", "custom"].contains(&c.0)) {
            assert_eq!(PALETTES.iter().find(|p| p.0 == *id).unwrap().1, *label);
        }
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

    /// A stand-in boot ROM: `LD A,1`, NOPs, then `LDH (0x50),A` in the last
    /// two bytes, so it unmaps itself and falls through to 0x0100 like the
    /// real one.
    fn fake_boot_rom() -> Vec<u8> {
        let mut boot = vec![0u8; 256];
        boot[0] = 0x3E;
        boot[1] = 0x01;
        boot[0xFE] = 0xE0;
        boot[0xFF] = 0x50;
        boot
    }

    #[test]
    fn boot_rom_runs_then_unmaps() {
        use tessera_core::Bus;
        let mut gb = GameBoy::new(Some(battery_cart()));
        assert!(gb.load_bios("dmg_boot.bin", &[0; 10]).is_err(), "wrong size");
        assert!(gb.load_bios("bios.bin", &fake_boot_rom()).is_err(), "wrong name");
        gb.load_bios("dmg_boot.bin", &fake_boot_rom()).unwrap();
        assert_eq!(gb.cpu.regs.pc, 0);
        assert_eq!(gb.mem.peek8(0x0000), 0x3E, "boot ROM overlays the cartridge");
        gb.run_frame(&InputState::default());
        assert_eq!(gb.mem.peek8(0x0000), 0x00, "unmapped after the write to 0xFF50");
        assert!(gb.cpu.regs.pc >= 0x100);
    }

    /// A stand-in CGB boot ROM: copies the 24 bytes at 0x0200 (its upper
    /// part) into background palette 0 and OBJ palettes 0 and 1, then
    /// unmaps itself at 0x00FE, falling through to 0x0100.
    fn fake_cgb_boot_rom(palettes: [u8; 24]) -> Vec<u8> {
        let mut boot = vec![0u8; CGB_BOOT_SIZE];
        #[rustfmt::skip]
        let prog: &[u8] = &[
            0x3E, 0x80, 0xE0, 0x68, // BCPS: index 0, auto-increment
            0x21, 0x00, 0x02, // HL = 0x0200
            0x06, 0x08, // B = 8
            0x2A, 0xE0, 0x69, 0x05, 0x20, 0xFA, // copy B bytes to BCPD
            0x3E, 0x80, 0xE0, 0x6A, // OCPS: index 0, auto-increment
            0x06, 0x10, // B = 16
            0x2A, 0xE0, 0x6B, 0x05, 0x20, 0xFA, // copy B bytes to OCPD
            0xC3, 0xFC, 0x00, // JP 0x00FC
        ];
        boot[..prog.len()].copy_from_slice(prog);
        boot[0xFC..0x100].copy_from_slice(&[0x3E, 0x11, 0xE0, 0x50]);
        boot[0x200..0x218].copy_from_slice(&palettes);
        boot
    }

    /// Red, then 23 bytes counting up.
    fn test_palettes() -> [u8; 24] {
        std::array::from_fn(|i| if i < 2 { [0x1F, 0x00][i] } else { i as u8 })
    }

    #[test]
    fn cgb_boot_rom_runs_for_color_games() {
        use tessera_core::Bus;
        let mut rom = vec![0u8; 0x8000];
        rom[0x143] = 0x80;
        let mut gb = GameBoy::new(Some(Cartridge::from_bytes(rom).unwrap()));
        assert!(gb.load_bios("cgb_boot.bin", &fake_boot_rom()).is_err(), "wrong size");
        gb.load_bios("cgb_boot.bin", &fake_cgb_boot_rom(test_palettes())).unwrap();
        assert_eq!(gb.cpu.regs.pc, 0);
        assert_eq!(gb.mem.peek8(0x0000), 0x3E, "boot ROM below the header");
        assert_eq!(gb.mem.peek8(0x0143), 0x80, "the header shows through");
        assert_eq!(gb.mem.peek8(0x0200), 0x1F, "boot ROM above the header");
        gb.run_frame(&InputState::default());
        assert_eq!(gb.mem.peek8(0x0000), 0x00, "unmapped after the write to 0xFF50");
        assert!(gb.cpu.regs.pc >= 0x100);
        assert_eq!(gb.mem.ppu.boot_palettes(), test_palettes(), "it ran in CGB mode");
    }

    #[test]
    fn game_boy_color_palette_takes_the_cgb_boot_roms_colors() {
        let mut gb = GameBoy::new(Some(battery_cart()));
        gb.apply_setting("color_correction", "false").unwrap();
        gb.apply_setting("palette", "color").unwrap();
        let top_left = |gb: &mut GameBoy| {
            gb.run_frame(&InputState::default());
            gb.framebuffer().pixels[..4].to_vec()
        };
        // A blank screen is background color 0, shade 0.
        assert_eq!(top_left(&mut gb), DMG_SHADES[0], "Original without cgb_boot.bin");
        gb.load_bios("cgb_boot.bin", &fake_cgb_boot_rom(test_palettes())).unwrap();
        assert_eq!(gb.cpu.regs.pc, 0x100, "an original game doesn't run it");
        assert_eq!(top_left(&mut gb), [0xFF, 0, 0, 0xFF], "background palette 0, color 0");
        gb.apply_setting("palette", "gray").unwrap();
        assert_ne!(top_left(&mut gb), [0xFF, 0, 0, 0xFF]);
    }

    #[test]
    fn model_setting_runs_color_games_on_an_original_game_boy() {
        let mut rom = vec![0u8; 0x8000];
        rom[0x143] = 0x80;
        let mut gb = GameBoy::new(Some(Cartridge::from_bytes(rom).unwrap()));
        assert!(gb.is_color());
        gb.apply_setting("model", "dmg").unwrap();
        assert!(!gb.is_color(), "restarted as a DMG");
        assert_eq!(gb.cpu.regs.a, 0x01, "with the DMG's registers");
        gb.reset();
        assert!(!gb.is_color(), "kept across resets");
        gb.apply_setting("model", "auto").unwrap();
        assert!(gb.is_color());
        assert!(gb.apply_setting("model", "gba").is_err());
    }

    #[test]
    fn games_only_for_the_color_run_on_one_whatever_the_model() {
        let mut rom = vec![0u8; 0x8000];
        rom[0x143] = 0xC0;
        let mut gb = GameBoy::new(Some(Cartridge::from_bytes(rom).unwrap()));
        for model in ["dmg", "sgb", "auto"] {
            gb.apply_setting("model", model).unwrap();
            assert!(gb.is_color() && gb.mem.sgb.is_none(), "{model}");
            assert_eq!(gb.cpu.regs.a, 0x11, "{model}");
        }
        // A state from before that was so holds only the game's refusal.
        let mut old = GameBoy::new(None);
        old.mem.cart = gb.mem.cart.clone();
        old.start_without_boot_rom(false, false, false);
        old.run_frame(&InputState::default());
        let mut w = StateWriter::new();
        old.save_state(&mut w);
        gb.load_state(&mut StateReader::new(&w.into_bytes())).unwrap();
        assert!(gb.is_color());
        assert_eq!(gb.cpu.regs.a, 0x11, "started over");
    }

    #[test]
    fn model_setting_runs_original_games_on_a_color() {
        use tessera_core::Bus;
        let mut rom = vec![0u8; 0x8000];
        rom[0x134..0x138].copy_from_slice(b"TEST");
        let mut gb = GameBoy::new(Some(Cartridge::from_bytes(rom.clone()).unwrap()));
        gb.apply_setting("model", "cgb").unwrap();
        assert!(!gb.is_color(), "in DMG compatibility mode");
        assert!(gb.mem.dmg_compat());
        let r = &gb.cpu.regs;
        assert_eq!((r.a, r.b, r.e, r.h, r.l), (0x11, 0, 0x08, 0x00, 0x7C), "the Color's registers");
        // Its registers are locked, but for a few.
        assert_eq!(gb.mem.read8(0xFF4F), 0xFE);
        assert_eq!(gb.mem.read8(0xFF4D), 0xFF);
        gb.mem.write8(0xFF70, 3);
        assert_eq!(gb.mem.read8(0xFF70), 0xFF);
        gb.mem.write8(0xFF72, 0x5A);
        assert_eq!(gb.mem.read8(0xFF72), 0x5A);
        assert_eq!(gb.mem.read8(0xFF00), 0xFF, "no button row selected");
        // The default colors: white, green, blue, black.
        assert_eq!(gb.mem.ppu.boot_palettes(), COMPAT_DEFAULT_COLORS);

        // Nintendo's games leave the title's checksum in B.
        rom[0x14B] = 0x01;
        let mut gb = GameBoy::new(Some(Cartridge::from_bytes(rom).unwrap()));
        gb.apply_setting("model", "cgb").unwrap();
        let sum = b"TEST".iter().fold(0u8, |s, &c| s.wrapping_add(c));
        assert_eq!(gb.cpu.regs.b, sum);
    }

    #[test]
    fn boot_rom_can_be_turned_off() {
        let mut gb = GameBoy::new(None);
        gb.apply_setting("boot_rom", "false").unwrap();
        gb.load_bios("dmg_boot.bin", &fake_boot_rom()).unwrap();
        assert_eq!(gb.cpu.regs.pc, 0x100, "skips straight to the game");
    }

    #[test]
    fn games_make_sound() {
        // Program: power on, full volume, channel 2 at 50% duty, trigger, loop.
        let mut rom = vec![0u8; 0x8000];
        let prog: &[u8] = &[
            0x3E, 0x80, 0xE0, 0x26, // NR52 = 0x80
            0x3E, 0x77, 0xE0, 0x24, // NR50 = 0x77
            0x3E, 0xFF, 0xE0, 0x25, // NR51 = 0xFF
            0x3E, 0x80, 0xE0, 0x16, // NR21: 50% duty
            0x3E, 0xF0, 0xE0, 0x17, // NR22: volume 15
            0x3E, 0xD6, 0xE0, 0x18, // NR23
            0x3E, 0x86, 0xE0, 0x19, // NR24: trigger
            0x18, 0xFE, // JR -2
        ];
        rom[0x100..0x104].copy_from_slice(&[0x00, 0xC3, 0x50, 0x01]);
        rom[0x150..0x150 + prog.len()].copy_from_slice(prog);
        rom[0x14D] = rom[0x134..=0x14C].iter().fold(0u8, |a, &b| a.wrapping_sub(b).wrapping_sub(1));
        let mut gb = GameBoy::new(Some(Cartridge::from_bytes(rom).unwrap()));
        let mut out = Vec::new();
        for _ in 0..30 {
            gb.run_frame(&InputState::default());
        }
        gb.drain_audio(&mut out);
        let peak = out.iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!(peak > 0.1, "peak {peak}");
    }

    #[test]
    fn mbc3_clock_survives_save_states() {
        let mut rom = vec![0u8; 0x8000];
        rom[0x147] = 0x10; // MBC3 + timer + RAM + battery
        rom[0x149] = 0x02;
        rom[0x14D] = rom[0x134..=0x14C].iter().fold(0u8, |a, &b| a.wrapping_sub(b).wrapping_sub(1));
        let mut gb = GameBoy::new(Some(Cartridge::from_bytes(rom.clone()).unwrap()));
        for _ in 0..61 {
            gb.run_frame(&InputState::default()); // ~1 s: the clock ticks once
        }
        let mut w = StateWriter::new();
        gb.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut other = GameBoy::new(Some(Cartridge::from_bytes(rom).unwrap()));
        other.load_state(&mut StateReader::new(&bytes)).unwrap();
        assert_eq!(other.battery_save().unwrap()[..0x2000 + 40], gb.battery_save().unwrap()[..0x2000 + 40]);
    }

    /// The real boot ROMs, where there are any, leave what starting without
    /// one does (docs/systems/gb/test-roms.md says where they go).
    #[test]
    fn real_boot_roms_hand_off_as_the_built_in_start_does() {
        let dir = std::env::var("TESSERA_GB_BOOT_ROMS").unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/../../test-roms/gb/boot").into());
        let dir = std::path::Path::new(&dir);
        // The Super Game Boy's timing depends on the header: a few of them.
        let sgb = (0..8).map(|title| (SGB_BOOT, "sgb", false, title));
        let others = [(DMG_BOOT, "dmg", false, 0), (CGB_BOOT, "cgb", false, 0), (CGB_BOOT, "cgb", true, 0)];
        for (file, model, color_game, title) in others.into_iter().chain(sgb) {
            let Ok(boot) = std::fs::read(dir.join(file)) else { continue };
            // A blank game with the logo the boot ROM checks for, its own copy
            // (on a Super Game Boy, the Super Nintendo checks it).
            let mut rom = vec![0u8; 0x8000];
            if let Some(logo) = boot.windows(4).position(|w| w == [0xCE, 0xED, 0x66, 0x66]) {
                rom[0x104..0x134].copy_from_slice(&boot[logo..logo + 48]);
            }
            rom[0x134] = title * 31;
            rom[0x143] = if color_game { 0xC0 } else { 0 };
            rom[0x14D] = rom[0x134..0x14D].iter().fold(0u8, |a, &b| a.wrapping_sub(b).wrapping_sub(1));
            let start = |boot_rom: &str| {
                let mut gb = GameBoy::new(Some(Cartridge::from_bytes(rom.clone()).unwrap()));
                gb.apply_setting("model", model).unwrap();
                gb.load_bios(file, &boot).unwrap();
                gb.apply_setting("boot_rom", boot_rom).unwrap();
                gb.reset();
                gb
            };
            let (mut real, built_in) = (start("true"), start("false"));
            while real.mem.boot_mapped() {
                assert!(real.mem.cycle < 8 * CLOCK_HZ, "{file} never finished");
                real.cpu.step(&mut real.mem).unwrap();
                for _ in 0..real.mem.take_cpu_stall() / 4 {
                    real.mem.tick(4);
                }
            }
            let case = format!("{file}, color game: {color_game}, title {title}");
            assert_eq!(format!("{:02X?}", real.cpu.regs), format!("{:02X?}", built_in.cpu.regs), "{case}");
            assert_eq!(real.mem.ppu.position(), built_in.mem.ppu.position(), "{case}");
            for a in (0xFF00..=0xFF7F).chain([0xFFFF]) {
                assert_eq!(real.mem.peek8(a), built_in.mem.peek8(a), "{case}: {a:04X}");
            }
            assert!(real.mem.ppu.vram[..] == built_in.mem.ppu.vram[..], "{case}: VRAM");
        }
    }
}
