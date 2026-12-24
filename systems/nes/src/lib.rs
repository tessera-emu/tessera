//! Nintendo Entertainment System: NTSC, PAL and the Dendy.
//!
//! Implemented: the 2A03's 6502 (`tessera-cpu`'s `mos6502`), the PPU
//! (background, sprites, scrolling, sprite 0 hit, NMI), the APU (all five
//! channels and the frame counter), up to four controllers, the light gun, the
//! paddle and the Oeka Kids tablet, OAM DMA, and
//! the boards of nearly every licensed game (`board`) with their sound, from
//! iNES and NES 2.0 files. Battery saves, save states.
//! Not yet: the Famicom Disk System.

mod apu;
mod board;
mod bus;
pub mod cartridge;
mod palette;
mod ppu;
pub mod retroarch;
mod vs;

pub use cartridge::{Cartridge, CartridgeError, Controllers, Header, Mirroring, Region, is_disk};

use bus::NesBus;
use tessera_core::{
    BiosFile,
    Bus, Button, Framebuffer, InputState, MemoryRegion, SettingDef, SettingKind, StateError,
    StateReader, StateWriter, System, SystemInfo,
};
use tessera_cpu::mos6502::{Cpu, StepError};

pub const SCREEN_W: u32 = ppu::WIDTH;
pub const SCREEN_H: u32 = ppu::HEIGHT;

/// The TV system the console was built for, which sets its clocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tv {
    Ntsc,
    Pal,
    /// The Russian and Asian clones' own: PAL's lines and speed, with
    /// vblank as short and a CPU nearly as fast as NTSC's.
    Dendy,
}

impl Tv {
    /// The one a game was made for. Those for any play on NTSC, faster.
    pub fn of(region: Region) -> Self {
        match region {
            Region::Ntsc | Region::Multi => Tv::Ntsc,
            Region::Pal => Tv::Pal,
            Region::Dendy => Tv::Dendy,
        }
    }

    /// The CPU's clock in Hz, as a fraction: NTSC is 236.25 MHz ÷ 11 ÷ 12,
    /// the others 26.6017125 MHz ÷ 16 or 15.
    const fn clock(self) -> (u64, u64) {
        match self {
            Tv::Ntsc => (19_687_500, 11),
            Tv::Pal => (53_203_425, 32),
            Tv::Dendy => (53_203_425, 30),
        }
    }

    const fn lines(self) -> u16 {
        match self {
            Tv::Ntsc => 262,
            _ => 312,
        }
    }

    const fn vblank_line(self) -> u16 {
        match self {
            Tv::Dendy => 291,
            _ => 241,
        }
    }

    pub const fn frame_rate(self) -> f64 {
        let (num, den) = self.clock();
        let dots_per_cycle = match self {
            Tv::Pal => 3.2,
            _ => 3.0,
        };
        // Every other NTSC frame skips a dot.
        let skipped = match self {
            Tv::Ntsc => 0.5,
            _ => 0.0,
        };
        num as f64 / den as f64 * dots_per_cycle / (341.0 * self.lines() as f64 - skipped)
    }

    /// How wide a pixel is on its TV.
    const fn pixel_aspect(self) -> f64 {
        match self {
            Tv::Ntsc => 8.0 / 7.0,
            _ => 7_375_000.0 / 5_320_342.5,
        }
    }
}

/// Lines hidden at the top and bottom, or columns at each side, when they
/// are cropped.
const OVERSCAN: u32 = 8;
pub const AUDIO_RATE: u32 = apu::AUDIO_RATE;
/// The longest a frame is, on the Dendy.
const CYCLES_PER_FRAME: u64 = 35_464;

const STATE_TAG: [u8; 4] = *b"NES ";
/// 4 had two controllers and nothing to say about others, and 5 one more
/// sound filter.
const STATE_VERSION: u16 = 6;

/// The controller's, and the mat's after them.
pub const ALL_BUTTONS: &[(Button, &str)] = &[
    (Button::Up, "Up"),
    (Button::Down, "Down"),
    (Button::Left, "Left"),
    (Button::Right, "Right"),
    (Button::East, "A"),
    (Button::South, "B"),
    (Button::Select, "Select"),
    (Button::Start, "Start"),
    (Button::Mat1, "Mat 1"),
    (Button::Mat2, "Mat 2"),
    (Button::Mat3, "Mat 3"),
    (Button::Mat4, "Mat 4"),
    (Button::Mat5, "Mat 5"),
    (Button::Mat6, "Mat 6"),
    (Button::Mat7, "Mat 7"),
    (Button::Mat8, "Mat 8"),
    (Button::Mat9, "Mat 9"),
    (Button::Mat10, "Mat 10"),
    (Button::Mat11, "Mat 11"),
    (Button::Mat12, "Mat 12"),
];
const BUTTONS: &[(Button, &str)] = ALL_BUTTONS.split_at(8).0;

const SETTINGS: &[SettingDef] = &[
    SettingDef {
        key: "region",
        label: "Region",
        description: "The console the game runs on. Auto goes by the game's header, which old files often get wrong: a European game that runs too fast wants PAL. NTSC runs at 60 frames a second, PAL and Dendy at 50.",
        kind: SettingKind::Choice(&[
            ("auto", "Auto"),
            ("ntsc", "NTSC (America, Japan)"),
            ("pal", "PAL (Europe, Australia)"),
            ("dendy", "Dendy (clones)"),
        ]),
        default: "auto",
    },
    SettingDef {
        key: "crop_overscan",
        label: "Crop overscan",
        description: "Hide the top and bottom eight lines, which TVs cut off and games often leave untidy. The picture becomes 256×224.",
        kind: SettingKind::Toggle,
        default: "false",
    },
    SettingDef {
        key: "crop_sides",
        label: "Crop sides",
        description: "Hide the left and right eight columns, which many TVs cut off. Games that scroll sideways, Super Mario Bros. 3 for one, often leave a strip of the wrong scenery there. The picture becomes 240 pixels wide.",
        kind: SettingKind::Toggle,
        default: "false",
    },
    SettingDef {
        key: "sprite_limit",
        label: "Sprite limit",
        description: "Show at most eight sprites on a line, as the console does. Off draws them all, which stops the flicker games use to cope, though a few games hide things behind the limit on purpose.",
        kind: SettingKind::Toggle,
        default: "true",
    },
    SettingDef {
        key: "disk_sides",
        label: "Turn disks automatically",
        description: "Famicom Disk System: put in the side a game asks for, so \"Please set side B\" passes by itself. Off, sides are turned from the Disc menu, which always works too.",
        kind: SettingKind::Toggle,
        default: "true",
    },
    SettingDef {
        key: "controllers",
        label: "Controllers",
        description: "What's plugged in. Auto goes by the game's header; choose for a game whose file is too old to say. With four, the players past the first get a controller from the pause menu. Aim and fire the light gun, or move the paddle, with the mouse, by touching the picture, or with the right stick and R1. Most mat games use side B, the numbered one.",
        kind: SettingKind::Choice(&[
            ("auto", "Auto"),
            ("two", "Two controllers"),
            ("four", "Four controllers"),
            ("four_famicom", "Four (Famicom games)"),
            ("light_gun", "Light gun"),
            ("paddle", "Paddle"),
            ("mat_b", "Power Pad, side B"),
            ("mat_a", "Power Pad, side A"),
        ]),
        default: "auto",
    },
];

/// The Disk System's BIOS, under the names collections have it by. The
/// Twin Famicom's starts games the same.
const BIOS: &[BiosFile] = &[BiosFile {
    file_name: "disksys.rom",
    alt_names: &["fdsbios.nes", "FDS_disksys.rom", "FDS_disksys-twinfc.rom", "disksys-twinfc.rom", "fdsbios.bin"],
    description: "Famicom Disk System BIOS",
    size: 0x2000,
    // Only disks need it.
    required: false,
}];

pub struct Nes {
    tv: Tv,
    cpu: Cpu,
    bus: NesBus,
    frame_count: u64,
    crop_overscan: bool,
    crop_sides: bool,
    /// The setting; `None` goes by the game's header.
    controllers: Option<Controllers>,
    cropped: Framebuffer,
}

impl Nes {
    pub fn new(cart: Cartridge) -> Self {
        let tv = Tv::of(cart.header.region);
        let mut nes = Self {
            tv,
            cpu: Cpu::new(),
            bus: NesBus::new(cart, tv),
            frame_count: 0,
            crop_overscan: false,
            crop_sides: false,
            controllers: None,
            cropped: Framebuffer::new(SCREEN_W, SCREEN_H),
        };
        nes.power_on();
        nes
    }

    /// A console with no cartridge (an empty NROM board), for what the
    /// system is without a game.
    pub fn without_game() -> Self {
        let mut rom = vec![b'N', b'E', b'S', 0x1A, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        rom.resize(16 + 0x4000 + 0x2000, 0);
        Self::new(Cartridge::from_bytes(&rom).expect("a valid empty NROM"))
    }

    pub fn tv(&self) -> Tv {
        self.tv
    }

    pub fn cartridge(&self) -> &Cartridge {
        &self.bus.cart
    }

    pub fn cpu(&self) -> &Cpu {
        &self.cpu
    }

    pub fn cpu_mut(&mut self) -> &mut Cpu {
        &mut self.cpu
    }

    /// Set if the CPU hit a `KIL` opcode.
    pub fn cpu_error(&self) -> Option<StepError> {
        self.cpu.jammed
    }

    /// CPU cycles since power-on.
    pub fn cycles(&self) -> u64 {
        self.bus.cycles
    }

    /// The PPU's scanline and dot.
    pub fn ppu_position(&self) -> (u16, u16) {
        self.bus.ppu.position()
    }

    /// A CPU-space read with no side effects.
    pub fn peek(&self, addr: u16) -> u8 {
        self.bus.peek8(addr as u64)
    }

    /// Run one instruction (or interrupt), as `run_frame` does.
    pub fn step(&mut self) -> Result<u32, StepError> {
        let cycles = self.cpu.step(&mut self.bus);
        self.bus.settle();
        cycles
    }

    /// The controller's shift-register order: A, B, Select, Start, Up,
    /// Down, Left, Right from bit 0. Nintendo's A is the right face button.
    fn pad_bits(input: &InputState) -> u8 {
        const MAP: [(Button, u8); 8] = [
            (Button::East, 0x01),
            (Button::South, 0x02),
            (Button::Select, 0x04),
            (Button::Start, 0x08),
            (Button::Up, 0x10),
            (Button::Down, 0x20),
            (Button::Left, 0x40),
            (Button::Right, 0x80),
        ];
        let mut bits = MAP
            .iter()
            .filter(|(b, _)| input.is_pressed(*b))
            .fold(0, |acc, (_, bit)| acc | bit);
        // A D-pad can't press opposite directions; some games crash if both
        // come through.
        if bits & 0x30 == 0x30 {
            bits &= !0x30;
        }
        if bits & 0xC0 == 0xC0 {
            bits &= !0xC0;
        }
        bits
    }

    /// The mat's spots stepped on, by side B's numbers. Turned over, each
    /// row runs the other way.
    fn mat_spots(&self, input: &InputState) -> u16 {
        let turned = matches!(self.controllers(), Controllers::Mat { side_a: true, .. });
        let on = Button::MAT.iter().enumerate();
        on.filter(|(_, b)| input.is_pressed(**b))
            .fold(0, |spots, (i, _)| {
                spots | 1 << if turned { i ^ 3 } else { i }
            })
    }

    /// What's plugged in.
    fn controllers(&self) -> Controllers {
        let own = self.bus.cart.header.controllers;
        match self.controllers {
            // The header knows better which kind.
            Some(c) if c == Controllers::FourScore && own.four() => own,
            Some(c) if c.paddle() && own.paddle() => own,
            Some(Controllers::Mat { side_a, .. }) => match own {
                Controllers::Mat { famicom, .. } => Controllers::Mat { famicom, side_a },
                _ => Controllers::Mat {
                    famicom: false,
                    side_a,
                },
            },
            Some(c) => c,
            None => own,
        }
    }

    /// Whether any edge is hidden, so `cropped` is the picture shown.
    fn crops(&self) -> bool {
        self.crop_overscan || self.crop_sides
    }

    /// The part of the frame that shows: its left, top, width and height.
    fn shown(&self) -> (u32, u32, u32, u32) {
        let edge = |on: bool| if on { OVERSCAN } else { 0 };
        let (x, y) = (edge(self.crop_sides), edge(self.crop_overscan));
        (x, y, SCREEN_W - 2 * x, SCREEN_H - 2 * y)
    }

    /// The pixel a light gun points at, of the whole frame.
    fn aim(&self, (across, down): (f32, f32)) -> Option<(u32, u32)> {
        let (x, y, w, h) = self.shown();
        let inside = (0.0..1.0).contains(&across) && (0.0..1.0).contains(&down);
        inside.then(|| (x + (across * w as f32) as u32, y + (down * h as f32) as u32))
    }

    /// Copies out the part of the frame that shows.
    fn crop(&mut self) {
        let (x, y, w, h) = self.shown();
        if (self.cropped.width, self.cropped.height) != (w, h) {
            self.cropped = Framebuffer::new(w, h);
        }
        let rows = self.bus.ppu.frame().pixels.chunks(SCREEN_W as usize * 4);
        let shown = self.cropped.pixels.chunks_exact_mut(w as usize * 4);
        for (to, from) in shown.zip(rows.skip(y as usize)) {
            to.copy_from_slice(&from[x as usize * 4..][..w as usize * 4]);
        }
    }

    fn power_on(&mut self) {
        self.bus.ram = [0; 0x800];
        let limit = self.bus.ppu.sprite_limit;
        self.bus.ppu = ppu::Ppu::new(self.tv);
        self.bus.apu = apu::Apu::new(self.tv);
        // It starts before the CPU does.
        self.bus.apu.run(4, None);
        self.bus.ppu.sprite_limit = limit;
        self.bus.ppu.set_vs(self.bus.cart.header.vs);
        self.bus.cart.reset();
        self.bus.reset();
        self.bus.cycles = 0;
        self.cpu = Cpu::new();
        self.cpu.reset(&mut self.bus);
        self.bus.settle();
    }

    /// [`System::load_state`], which may fail with part of it loaded.
    fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let version = r.section(STATE_TAG)?;
        if !(4..=STATE_VERSION).contains(&version) {
            return Err(StateError::UnsupportedVersion {
                section: STATE_TAG,
                version,
            });
        }
        let cpu = Cpu::load_state(r)?;
        let frame_count = r.u64()?;
        self.bus.load(r, version)?;
        self.cpu = cpu;
        self.frame_count = frame_count;
        if self.crops() {
            self.crop();
        }
        Ok(())
    }
}

impl System for Nes {
    fn info(&self) -> SystemInfo {
        SystemInfo {
            id: "nes",
            name: "Nintendo Entertainment System",
            frame_rate: self.tv.frame_rate(),
            audio_sample_rate: AUDIO_RATE,
            pixel_aspect: self.tv.pixel_aspect() as _,
            buttons: if self.controllers().mat() {
                ALL_BUTTONS
            } else {
                BUTTONS
            },
            players: match self.controllers() {
                c if c.four() => 4,
                // It has the second port.
                Controllers::Mat { .. } => 1,
                _ => 2,
            },
        }
    }

    fn run_frame(&mut self, input: &InputState) {
        self.run_frame_with(&[Some(*input)]);
    }

    /// Runs until the PPU enters vblank.
    fn run_frame_with(&mut self, inputs: &[Option<InputState>]) {
        self.bus.pads = std::array::from_fn(|port| {
            inputs
                .get(port)
                .copied()
                .flatten()
                .map(|i| Self::pad_bits(&i))
        });
        let first = inputs.first().copied().flatten().unwrap_or_default();
        self.bus.mat = self.mat_spots(&first);
        let gun = first.gun;
        let at = gun.at.and_then(|at| self.aim(at));
        self.bus.plug(self.controllers(), at, gun.trigger);
        let start = self.bus.cycles;
        loop {
            // A jammed CPU still keeps the bus (and so the PPU) going.
            let _ = self.cpu.step(&mut self.bus);
            if self.bus.ppu.take_frame_ready() || self.bus.cycles - start > 2 * CYCLES_PER_FRAME {
                break;
            }
        }
        self.bus.settle();
        if self.crops() {
            self.crop();
        }
        self.frame_count += 1;
    }

    fn light_gun(&self) -> bool {
        self.controllers().points()
    }

    fn framebuffer(&self) -> &Framebuffer {
        if self.crops() {
            &self.cropped
        } else {
            self.bus.ppu.frame()
        }
    }

    fn drain_audio(&mut self, out: &mut Vec<f32>) {
        self.bus.apu.drain(out);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.section(STATE_TAG, STATE_VERSION);
        self.cpu.save_state(w);
        w.u64(self.frame_count);
        self.bus.save(w);
    }

    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        // A state that fails partway would leave the console half loaded.
        let mut before = StateWriter::new();
        self.save_state(&mut before);
        let loaded = self.load(r);
        if loaded.is_err() {
            let before = before.into_bytes();
            self.load(&mut StateReader::new(&before))
                .expect("a state just saved loads");
        }
        loaded
    }

    fn reset(&mut self) {
        self.power_on();
    }

    /// The CPU restarts at the reset vector, the PPU and APU go quiet, and
    /// RAM keeps what it had. Some test ROMs ask for it.
    fn soft_reset(&mut self) {
        self.bus.write8(0x2000, 0);
        self.bus.write8(0x2001, 0);
        self.bus.apu.reset();
        self.bus.cart.press_reset();
        self.bus.reset();
        (self.cpu.nmi, self.cpu.irq) = (false, false);
        self.cpu.reset(&mut self.bus);
        self.bus.settle();
    }

    fn diagnostics(&self) -> Vec<String> {
        let cart = &self.bus.cart;
        let h = &cart.header;
        vec![
            format!(
                "cart: mapper {} ({}), {:?}, {} KiB PRG, {} KiB CHR{}, {:?} mirroring{}",
                h.mapper,
                cart.mapper_name(),
                self.tv,
                h.prg_rom / 1024,
                h.chr_rom.max(h.chr_ram) / 1024,
                if h.chr_rom == 0 { " RAM" } else { "" },
                h.mirroring,
                if h.battery { ", battery" } else { "" }
            ),
            match self.cpu_error() {
                Some(e) => format!("CPU JAMMED: {e:?}"),
                None => "CPU still running".into(),
            },
        ]
    }

    fn bios_files(&self) -> &'static [BiosFile] {
        BIOS
    }

    fn load_bios(&mut self, file_name: &str, data: &[u8]) -> Result<(), String> {
        if BIOS.iter().all(|b| b.file_name != file_name) {
            return Err(format!("{file_name} isn't a firmware file for the NES"));
        }
        // A cartridge has no use for it.
        if self.bus.cart.fds().is_none() {
            return Ok(());
        }
        self.bus.cart.set_bios(data)?;
        self.power_on();
        Ok(())
    }

    fn missing_firmware(&self) -> Option<&'static str> {
        self.bus.cart.needs_bios().then_some("the Famicom Disk System's BIOS (disksys.rom)")
    }

    fn discs(&self) -> Vec<String> {
        let sides = self.bus.cart.fds().map_or(0, |f| f.sides());
        if sides < 2 {
            return Vec::new();
        }
        (0..sides)
            .map(|i| {
                let side = if i % 2 == 0 { 'A' } else { 'B' };
                match sides {
                    ..=2 => format!("Side {side}"),
                    _ => format!("Disk {} Side {side}", i / 2 + 1),
                }
            })
            .collect()
    }

    fn current_disc(&self) -> usize {
        self.bus.cart.fds().and_then(|f| f.side()).unwrap_or(0)
    }

    /// The disk comes out and goes back in a moment later, turned over or
    /// changed for the next.
    fn change_disc(&mut self, i: usize) -> Result<(), String> {
        self.bus.settle();
        match self.bus.cart.fds_mut() {
            Some(fds) if i < fds.sides() => {
                fds.turn_to(i);
                Ok(())
            }
            Some(_) => Err(format!("the disk has no side {}", i + 1)),
            None => Err("a cartridge has no disk to change".into()),
        }
    }

    fn battery_save(&self) -> Option<Vec<u8>> {
        self.bus.cart.has_battery().then(|| self.bus.cart.battery())
    }

    fn load_battery_save(&mut self, data: &[u8]) -> Result<(), String> {
        if !self.bus.cart.has_battery() {
            return Err("this cartridge has no battery-backed RAM".into());
        }
        self.bus.cart.load_battery(data)
    }

    fn memory_regions(&self) -> Vec<MemoryRegion> {
        let region = |id, name, size, guest_base| MemoryRegion {
            id,
            name,
            size,
            guest_base,
            writable: true,
        };
        let mut regions = vec![
            region("ram", "Work RAM", 0x800, 0x0000),
            region("nametables", "Nametables (PPU)", 0x800, 0x2000),
            region("oam", "Sprite attributes (OAM)", 0x100, 0),
            region("palette", "Palette (PPU)", 0x20, 0x3F00),
        ];
        let ram = self.bus.cart.prg_ram().len();
        if ram > 0 {
            regions.insert(1, region("cart_ram", "Cartridge RAM", ram, 0x6000));
        }
        regions
    }

    fn read_memory(&self, region: &str, offset: usize, buf: &mut [u8]) -> bool {
        let src: &[u8] = match region {
            "ram" => &self.bus.ram,
            "cart_ram" => self.bus.cart.prg_ram(),
            "nametables" => &self.bus.cart.vram[..0x800],
            "oam" => &self.bus.ppu.oam,
            "palette" => &self.bus.ppu.palette,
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
            "ram" => &mut self.bus.ram,
            "cart_ram" => self.bus.cart.prg_ram_mut(),
            "nametables" => &mut self.bus.cart.vram[..0x800],
            "oam" => &mut self.bus.ppu.oam,
            "palette" => &mut self.bus.ppu.palette,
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
        if key == "region" {
            self.tv = match value {
                "auto" => Tv::of(self.bus.cart.header.region),
                "ntsc" => Tv::Ntsc,
                "pal" => Tv::Pal,
                "dendy" => Tv::Dendy,
                _ => return Err(format!("no region {value:?}")),
            };
            self.bus.set_tv(self.tv);
            return Ok(());
        }
        if key == "controllers" {
            self.controllers = match value {
                "auto" => None,
                "two" => Some(Controllers::Pads),
                "four" => Some(Controllers::FourScore),
                "four_famicom" => Some(Controllers::FourFamicom),
                "light_gun" => Some(Controllers::Zapper),
                "paddle" => Some(Controllers::Paddle),
                "mat_a" | "mat_b" => Some(Controllers::Mat {
                    famicom: false,
                    side_a: value == "mat_a",
                }),
                _ => return Err(format!("no controllers {value:?}")),
            };
            return Ok(());
        }
        let on = match value {
            "true" => true,
            "false" => false,
            _ => return Err(format!("{key} is true or false, not {value:?}")),
        };
        match key {
            "crop_overscan" | "crop_sides" => {
                if key == "crop_sides" {
                    self.crop_sides = on;
                } else {
                    self.crop_overscan = on;
                }
                if self.crops() {
                    self.crop();
                }
            }
            "sprite_limit" => self.bus.ppu.sprite_limit = on,
            "disk_sides" => {
                if let Some(drive) = self.bus.cart.fds_mut() {
                    drive.turns_itself = on;
                }
            }
            _ => return Err(format!("unknown setting {key:?}")),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cartridge::tests::rom;

    /// An NROM game whose program is `code` at 0x8000, with the reset
    /// vector pointing at it and the NMI vector at `nmi` (if any).
    fn program(code: &[u8], nmi: Option<&[u8]>) -> Nes {
        let mut data = rom(0, 2, 1, 0x02);
        let prg = 16;
        data[prg..prg + code.len()].copy_from_slice(code);
        if let Some(nmi) = nmi {
            data[prg + 0x100..prg + 0x100 + nmi.len()].copy_from_slice(nmi);
        }
        // Vectors at 0xFFFA: NMI 0x8100, reset 0x8000, IRQ 0x8000.
        data[prg + 0x7FFA..prg + 0x8000].copy_from_slice(&[0x00, 0x81, 0x00, 0x80, 0x00, 0x80]);
        Nes::new(Cartridge::from_bytes(&data).unwrap())
    }

    #[test]
    fn frames_follow_the_ppu() {
        // JMP $8000
        let mut nes = program(&[0x4C, 0x00, 0x80], None);
        nes.run_frame(&InputState::default());
        let a = nes.cycles();
        nes.run_frame(&InputState::default());
        let b = nes.cycles();
        assert!((b - a).abs_diff(29_781) <= 4, "{}", b - a);
        assert!((nes.info().frame_rate - 60.0988).abs() < 0.0001);
        // PAL: 341 by 312 dots, 3.2 to a CPU cycle; Dendy 3.
        for (region, cycles) in [("pal", 33_247), ("dendy", 35_464)] {
            nes.apply_setting("region", region).unwrap();
            nes.run_frame(&InputState::default());
            let a = nes.cycles();
            nes.run_frame(&InputState::default());
            let took = nes.cycles() - a;
            assert!(took.abs_diff(cycles) <= 4, "{region}: {took}");
            assert!((nes.info().frame_rate - 50.0070).abs() < 0.0001);
        }
    }

    #[test]
    fn nmi_runs_each_frame() {
        // Turn NMIs on, then spin; the handler counts frames in RAM 0x10.
        let mut nes = program(
            &[0xA9, 0x80, 0x8D, 0x00, 0x20, 0x4C, 0x05, 0x80],
            Some(&[0xE6, 0x10, 0x40]),
        );
        for _ in 0..5 {
            nes.run_frame(&InputState::default());
        }
        let mut ram = [0];
        nes.read_memory("ram", 0x10, &mut ram);
        assert!((4..=5).contains(&ram[0]), "{}", ram[0]);
    }

    #[test]
    fn a_light_gun_sees_where_the_beam_just_was() {
        // Wait out the PPU's warm-up, make the backdrop white and point the
        // PPU away from the palette. Then count the reads of 0x4017 that see
        // light in 0x10 (low) and 0x11, and keep the last in 0x12.
        let mut nes = program(
            &[
                0x2C, 0x02, 0x20, 0x10, 0xFB, // wait for vblank, twice
                0x2C, 0x02, 0x20, 0x10, 0xFB, //
                0xA9, 0x3F, 0x8D, 0x06, 0x20, 0xA9, 0x00, 0x8D, 0x06, 0x20, // 0x3F00
                0xA9, 0x30, 0x8D, 0x07, 0x20, // white
                0xA9, 0x00, 0x8D, 0x06, 0x20, 0x8D, 0x06, 0x20, // 0x0000
                0xAD, 0x17, 0x40, 0x85, 0x12, // the loop, at 0x8021
                0x29, 0x08, 0xD0, 0xF7, // dark
                0xE6, 0x10, 0xD0, 0xF3, 0xE6, 0x11, 0xD0, 0xEF,
            ],
            None,
        );
        let run = |nes: &mut Nes, at, trigger| {
            let mut input = InputState::default();
            input.gun = tessera_core::Gun { at, trigger };
            nes.write_memory("ram", 0x10, &[0; 3]);
            nes.run_frame(&input);
            let mut ram = [0; 3];
            nes.read_memory("ram", 0x10, &mut ram);
            (u16::from_le_bytes([ram[0], ram[1]]), ram[2] & 0x10 != 0)
        };
        for _ in 0..4 {
            run(&mut nes, None, false);
        }
        let middle = Some((0.5, 0.5));
        assert!(!run(&mut nes, middle, true).1, "no gun plugged in");
        nes.apply_setting("controllers", "light_gun").unwrap();
        // About 20 lines, a read every 20 cycles or so.
        let (seen, trigger) = run(&mut nes, middle, true);
        assert!((80..=180).contains(&seen), "{seen}");
        assert!(trigger);
        assert_eq!(run(&mut nes, None, false), (0, false), "off the screen");
        // Black: a game's screen before it lights its targets.
        nes.write_memory("palette", 0, &[0x0F]);
        assert_eq!(run(&mut nes, middle, false).0, 0);
    }

    #[test]
    fn the_controller_shifts_out_a_then_b() {
        // Strobe, then read 0x4016 eight times into 0x00..0x07.
        let mut code = vec![0xA9, 0x01, 0x8D, 0x16, 0x40, 0xA9, 0x00, 0x8D, 0x16, 0x40];
        for i in 0..8u8 {
            code.extend([0xAD, 0x16, 0x40, 0x85, i]);
        }
        code.extend([0x4C, code.len() as u8, 0x80]);
        let mut nes = program(&code, None);
        let mut input = InputState::default();
        input.set(Button::East, true);
        input.set(Button::Start, true);
        input.set(Button::Left, true);
        input.set(Button::Right, true);
        nes.run_frame(&input);
        let mut ram = [0; 8];
        nes.read_memory("ram", 0, &mut ram);
        assert_eq!(
            ram.map(|b| b & 1),
            [1, 0, 0, 1, 0, 0, 0, 0],
            "A and Start; Left and Right cancel"
        );
    }

    /// Strobes, then reads a port 24 times into 0x00 on.
    fn read_port(port: u8) -> Nes {
        program(
            &[
                0xA9, 0x01, 0x8D, 0x16, 0x40, 0xA9, 0x00, 0x8D, 0x16, 0x40, //
                0xA2, 0x00, 0xAD, port, 0x40, 0x95, 0x00, 0xE8, 0xE0, 0x18, 0xD0, 0xF6, //
                0x4C, 0x16, 0x80,
            ],
            None,
        )
    }

    fn port_after(nes: &mut Nes, inputs: &[Option<InputState>], line: u8) -> u32 {
        nes.reset();
        nes.run_frame_with(inputs);
        let mut ram = [0; 24];
        nes.read_memory("ram", 0, &mut ram);
        ram.iter()
            .rev()
            .fold(0, |bits, b| bits << 1 | (b >> line & 1) as u32)
    }

    #[test]
    fn four_controllers_share_two_ports() {
        let press = |b| {
            let mut i = InputState::default();
            i.set(b, true);
            Some(i)
        };
        // A, B, Select and Start: a bit each, from the lowest.
        let players = [Button::East, Button::South, Button::Select, Button::Start].map(press);
        let mut ports = [0x16, 0x17].map(|p| {
            let mut nes = read_port(p);
            assert_eq!(nes.info().players, 2);
            assert_eq!(
                port_after(&mut nes, &players, 0) >> 8,
                0xFFFF,
                "1s after two"
            );
            nes.apply_setting("controllers", "four").unwrap();
            assert_eq!(nes.info().players, 4);
            nes
        });
        assert_eq!(port_after(&mut ports[0], &players, 0), 0x08_04_01);
        assert_eq!(port_after(&mut ports[1], &players, 0), 0x04_08_02);
        for (nes, (own, other)) in ports.iter_mut().zip([(1, 4), (2, 8)]) {
            nes.apply_setting("controllers", "four_famicom").unwrap();
            assert_eq!(port_after(nes, &players, 0) & 0xFF, own);
            assert_eq!(port_after(nes, &players, 1) & 0xFF, other);
        }
    }

    #[test]
    fn a_paddle_sends_how_far_it_is_turned() {
        let mut nes = read_port(0x17);
        nes.apply_setting("controllers", "paddle").unwrap();
        assert!(nes.light_gun());
        for (across, turned) in [(0.0, 0x54), (0.999, 0xF4)] {
            let mut input = InputState::default();
            input.gun = tessera_core::Gun {
                at: Some((across, 0.5)),
                trigger: true,
            };
            // The highest bit first, upside down.
            let sent = port_after(&mut nes, &[Some(input)], 4) as u8;
            assert_eq!(!sent.reverse_bits(), turned);
            assert_eq!(port_after(&mut nes, &[Some(input)], 3), 0xFF_FFFF, "fire");
        }
    }

    /// Stepping on these spots of a mat, counted from the top left.
    fn step_on(spots: &[usize]) -> Option<InputState> {
        let mut input = InputState::default();
        for &n in spots {
            input.set(Button::MAT[n - 1], true);
        }
        Some(input)
    }

    #[test]
    fn a_power_pad_sends_its_spots_on_two_lines() {
        let mut nes = read_port(0x17);
        nes.apply_setting("controllers", "mat_b").unwrap();
        assert_eq!((nes.info().players, nes.info().buttons.len()), (1, 20));
        // The order they're wired in, then 1s.
        for (line, wired) in [(3, &[2, 1, 5, 9, 6, 10, 11, 7][..]), (4, &[4, 3, 12, 8])] {
            for spot in 1..=12 {
                let sent = port_after(&mut nes, &[step_on(&[spot])], line);
                let own = wired.iter().position(|n| *n == spot).map_or(0, |i| 1 << i);
                assert_eq!(
                    sent,
                    0xFF_FFFF << wired.len() & 0xFF_FFFF | own,
                    "{spot} on {line}"
                );
            }
        }
        // Turned over, the top left one is what was the top right.
        nes.apply_setting("controllers", "mat_a").unwrap();
        assert_eq!(port_after(&mut nes, &[step_on(&[1])], 4) & 0xF, 1);
        // The first player's controller still works.
        let mut first = read_port(0x16);
        first.apply_setting("controllers", "mat_b").unwrap();
        let mut input = step_on(&[1, 2]).unwrap();
        input.set(Button::Start, true);
        assert_eq!(port_after(&mut first, &[Some(input)], 0) & 0xFF, 0x08);
        assert_eq!(port_after(&mut first, &[Some(input)], 3), 0);
    }

    #[test]
    fn a_famicoms_mat_is_read_by_rows() {
        // Each row alone, then the three at once, then none.
        let mut code = Vec::new();
        for (i, rows) in [3, 5, 6, 0, 7].into_iter().enumerate() {
            code.extend([
                0xA9, rows, 0x8D, 0x16, 0x40, 0xAD, 0x17, 0x40, 0x85, i as u8,
            ]);
        }
        code.extend([0x4C, code.len() as u8, 0x80]);
        let mut data = rom(0, 2, 1, 0);
        // An NES 2.0 header says which: a Family Trainer, side B.
        (data[7], data[15]) = (0x08, 0x0E);
        data[16..16 + code.len()].copy_from_slice(&code);
        data[16 + 0x7FFA..16 + 0x8000].copy_from_slice(&[0, 0x80, 0, 0x80, 0, 0x80]);
        let mut nes = Nes::new(Cartridge::from_bytes(&data).unwrap());
        let mut columns = |spots: &[usize]| {
            nes.reset();
            nes.run_frame_with(&[step_on(spots)]);
            let mut ram = [0; 5];
            nes.read_memory("ram", 0, &mut ram);
            ram.map(|v| v & 0x1F)
        };
        assert_eq!(columns(&[]), [0x1E; 5]);
        assert_eq!(columns(&[1, 8, 10]), [0x0E, 0x1C, 0x16, 0x04, 0x1E]);
    }

    #[test]
    fn battery_ram_saves_and_loads() {
        let mut nes = program(&[0x4C, 0x00, 0x80], None);
        assert!(nes.write_memory("cart_ram", 0x10, b"SAVE"));
        let save = nes.battery_save().unwrap();
        assert_eq!(save.len(), 0x2000);
        nes.reset();
        assert_eq!(nes.battery_save().unwrap(), save, "a power cycle keeps it");
        let mut other = program(&[0x4C, 0x00, 0x80], None);
        assert!(other.load_battery_save(&save[..10]).is_err());
        other.load_battery_save(&save).unwrap();
        assert_eq!(other.battery_save().unwrap(), save);
        assert!(Nes::without_game().battery_save().is_none());
    }

    #[test]
    fn a_state_that_fails_to_load_changes_nothing() {
        let code = [
            0xA9, 0x01, 0x8D, 0x15, 0x40, 0xA9, 0xBF, 0x8D, 0x00, 0x40, 0xA9, 0x40, 0x8D, 0x02,
            0x40, 0xA9, 0x08, 0x8D, 0x03, 0x40, 0xA9, 0x80, 0x8D, 0x00, 0x20, 0xA9, 0x1E, 0x8D,
            0x01, 0x20, 0x4C, 0x1E, 0x80,
        ];
        let mut nes = program(&code, Some(&[0xE6, 0x10, 0x40]));
        for _ in 0..10 {
            nes.run_frame(&InputState::default());
        }
        let state = |nes: &Nes| {
            let mut w = StateWriter::new();
            nes.save_state(&mut w);
            w.into_bytes()
        };
        let good = state(&nes);
        // Cut short at every length, and with its bytes spoiled.
        for len in (0..good.len()).step_by(7) {
            let mut bad = good[..len].to_vec();
            for b in bad.iter_mut().skip(16) {
                *b = 0xFF;
            }
            assert!(nes.load_state(&mut StateReader::new(&bad)).is_err());
            assert!(state(&nes) == good, "cut at {len}");
        }
        // Spoiled at full length it may load, and then has to run.
        let mut bad = good.clone();
        for b in bad.iter_mut().skip(16) {
            *b = 0xFF;
        }
        let _ = nes.load_state(&mut StateReader::new(&bad));
        for _ in 0..3 {
            nes.run_frame(&InputState::default());
        }
    }

    #[test]
    fn save_states_replay_exactly() {
        // A loop that keeps the APU and PPU busy: a pulse note, NMIs on.
        let code = [
            0xA9, 0x01, 0x8D, 0x15, 0x40, 0xA9, 0xBF, 0x8D, 0x00, 0x40, 0xA9, 0x40, 0x8D, 0x02,
            0x40, 0xA9, 0x08, 0x8D, 0x03, 0x40, 0xA9, 0x80, 0x8D, 0x00, 0x20, 0xA9, 0x1E, 0x8D,
            0x01, 0x20, 0x4C, 0x1E, 0x80,
        ];
        let mut nes = program(&code, Some(&[0xE6, 0x10, 0x40]));
        for _ in 0..10 {
            nes.run_frame(&InputState::default());
        }
        let mut w = StateWriter::new();
        nes.save_state(&mut w);
        let state = w.into_bytes();
        let run = |nes: &mut Nes| {
            let mut audio = Vec::new();
            nes.drain_audio(&mut Vec::new());
            for _ in 0..10 {
                nes.run_frame(&InputState::default());
                nes.drain_audio(&mut audio);
            }
            (nes.framebuffer().pixels.clone(), audio, nes.cycles())
        };
        let first = run(&mut nes);
        nes.load_state(&mut StateReader::new(&state)).unwrap();
        let again = run(&mut nes);
        assert_eq!(first.2, again.2, "cycles");
        assert!(first.0 == again.0, "frames");
        assert_eq!(first.1.len(), again.1.len());
        assert!(first.1 == again.1, "sound");
        assert!(first.1.iter().any(|s| s.abs() > 0.05), "it made sound");
    }

    #[test]
    fn cropping_overscan_changes_the_picture_size() {
        let mut nes = Nes::without_game();
        assert_eq!(
            (nes.framebuffer().width, nes.framebuffer().height),
            (256, 240)
        );
        nes.apply_setting("crop_overscan", "true").unwrap();
        nes.run_frame(&InputState::default());
        assert_eq!(
            (nes.framebuffer().width, nes.framebuffer().height),
            (256, 224)
        );
        nes.apply_setting("crop_sides", "true").unwrap();
        // The corners that show come from eight pixels in.
        let whole = nes.bus.ppu.frame().pixels.clone();
        let at = |x: usize, y: usize| whole[(y * 256 + x) * 4..][..4].to_vec();
        let shown = nes.framebuffer();
        assert_eq!((shown.width, shown.height), (240, 224));
        assert_eq!(shown.pixels[..4], at(8, 8));
        assert_eq!(shown.pixels[shown.pixels.len() - 4..], at(247, 231));
        nes.apply_setting("crop_overscan", "false").unwrap();
        assert_eq!(
            (nes.framebuffer().width, nes.framebuffer().height),
            (240, 240)
        );
        assert!(nes.apply_setting("crop_overscan", "maybe").is_err());
        for def in nes.settings() {
            assert!(def.validate(def.default).is_ok());
        }
    }

    /// In the arcade Select drops a coin, which passes the switch once
    /// however long it's held, and Start is where a pad has Select.
    #[test]
    fn the_arcade_takes_coins() {
        // Counts the frames a coin is seen for, by the frame's NMI.
        let mut data = rom(99, 2, 1, 0);
        let main = [0xA9, 0x80, 0x8D, 0x00, 0x20, 0x4C, 0x05, 0x80];
        // LDA $4016, AND #$20, BEQ +2, INC $10, RTI.
        let nmi = [0xAD, 0x16, 0x40, 0x29, 0x20, 0xF0, 0x02, 0xE6, 0x10, 0x40];
        data[16..16 + main.len()].copy_from_slice(&main);
        data[16 + 0x100..][..nmi.len()].copy_from_slice(&nmi);
        data[16 + 0x7FFA..16 + 0x8000].copy_from_slice(&[0, 0x81, 0, 0x80, 0, 0x80]);
        let mut nes = Nes::new(Cartridge::from_bytes(&data).unwrap());
        let mut input = InputState::default();
        for _ in 0..10 {
            nes.run_frame(&input);
        }
        let seen = |nes: &Nes| nes.bus.ram[0x10];
        assert_eq!(seen(&nes), 0);
        input.set(Button::Select, true);
        for _ in 0..30 {
            nes.run_frame(&input);
        }
        assert_eq!(seen(&nes), 4);
    }
}
