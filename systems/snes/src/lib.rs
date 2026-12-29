//! The Super Nintendo Entertainment System and the Super Famicom.
//!
//! The main processor ([`tessera_cpu::wdc65816`]) runs an instruction at a
//! time against the [`bus`], which keeps the clock and brings the picture
//! and the sound unit up to it. Of the cartridges' own chips, the Super FX
//! ([`superfx`]): the plan is `docs/systems/snes/plan.md`.

use tessera_core::{BiosFile, Button, CheatFormat, Framebuffer, InputState, MemoryRegion, SettingDef, SettingKind, StateError, StateReader, StateWriter, System, SystemInfo};
use tessera_cpu::wdc65816::Cpu;

mod apu;
pub mod bsmemory;
mod bus;
mod cart;
pub mod cheats;
mod dsp;
mod header;
pub mod pack;
pub mod ports;
mod ppu;
pub mod retroarch;
pub mod cx4;
pub mod necdsp;
pub mod mcc;
pub mod obc1;
pub mod rtc;
pub mod sdd1;
pub mod sa1;
pub mod satellaview;
pub mod spc7110;
pub mod st018;
pub mod superfx;
pub use bus::Bus;
pub use cart::{Cart, NotAGame};
pub use header::{COPIER_HEADER, Chip, Header, Map, checksum};
pub use pack::PackHeader;
use ports::{Held, Plugged};

/// The master clock of a 60 Hz console, over a frame's: 262 lines of 1,364
/// clocks, less the four of the one short line every other frame.
pub const FRAME_RATE: f64 = 21_477_272.727 / (262.0 * 1364.0 - 2.0);

/// A 50 Hz console's: 312 lines, and a slower clock.
pub const FRAME_RATE_PAL: f64 = 21_281_370.0 / (312.0 * 1364.0);

const BUTTONS: &[(Button, &str)] = &[
    (Button::Up, "Up"),
    (Button::Down, "Down"),
    (Button::Left, "Left"),
    (Button::Right, "Right"),
    (Button::East, "A"),
    (Button::South, "B"),
    (Button::North, "X"),
    (Button::West, "Y"),
    (Button::L1, "L"),
    (Button::R1, "R"),
    (Button::Select, "Select"),
    (Button::Start, "Start"),
];

/// How long the BS-X cartridge's program is given before a download
/// started by itself takes over: to its first picture.
const SET_UP_FRAMES: u32 = 180;

pub const INFO: SystemInfo = SystemInfo {
    id: "snes",
    name: "Super Nintendo",
    frame_rate: FRAME_RATE,
    // The sound chip's own rate.
    audio_sample_rate: 32_040,
    // 256 pixels across a 4:3 screen 224 lines high.
    pixel_aspect: 8.0 / 7.0,
    buttons: BUTTONS,
    players: 2,
};

/// The programs of the chips some cartridges have, which the cartridge's
/// file doesn't hold: a game with one of these chips can't start without
/// its file, and no other game needs any. Each is the chip's program and
/// data in one file, as most collections have them.
pub const BIOS: &[BiosFile] = &[
    chip("dsp1.rom", &["SNES_dsp1.rom"],
        "DSP-1 chip (Super Mario Kart, Pilotwings)",
        0x2000,
    ),
    chip("dsp1b.rom", &["SNES_dsp1b.rom"],
        "DSP-1B chip (later copies of the same games)",
        0x2000,
    ),
    chip("dsp2.rom", &["SNES_dsp2.rom"], "DSP-2 chip (Dungeon Master)", 0x2000),
    chip("dsp3.rom", &["SNES_dsp3.rom"], "DSP-3 chip (SD Gundam GX)", 0x2000),
    chip("dsp4.rom", &["SNES_dsp4.rom"], "DSP-4 chip (Top Gear 3000)", 0x2000),
    chip("st010.rom", &["SNES_st010.rom"], "ST010 chip (F1 ROC II)", 0xD000),
    chip("st011.rom", &["SNES_st011.rom"],
        "ST011 chip (Hayazashi Nidan Morita Shougi)",
        0xD000,
    ),
    chip("st018.rom", &["SNES_st018.rom"],
        "ST018 chip (Hayazashi Nidan Morita Shougi 2)",
        0x2_8000,
    ),
    chip("cx4.rom", &["SNES_cx4.rom"],
        "CX4 chip's table (Mega Man X2, Mega Man X3)",
        0xC00,
    ),
    chip("BS-X.bin", &["Satellaview_BS-X.sfc", "BS-X BIOS.sfc"],
        "BS-X cartridge (the Satellaview's town)",
        0x10_0000,
    ),
];

const fn chip(file_name: &'static str, alt_names: &'static [&'static str], description: &'static str, size: usize) -> BiosFile {
    BiosFile {
        file_name,
        alt_names,
        description,
        size,
        required: false,
    }
}

pub const SETTINGS: &[SettingDef] = &[
    SettingDef {
        key: "region",
        label: "Region",
        description: "The console the game runs on. Auto goes by the game's header. NTSC runs at 60 frames a second, PAL at 50: a game made for one runs at the wrong speed on the other, and some refuse to start.",
        kind: SettingKind::Choice(&[("auto", "Auto"), ("ntsc", "NTSC (America, Japan)"), ("pal", "PAL (Europe, Australia)")]),
        default: "auto",
    },
    SettingDef {
        key: "crop_overscan",
        label: "Crop overscan",
        description: "A few games draw 239 lines where most draw 224. This hides the extra lines, at the top and bottom, which TVs cut off, so the picture keeps one size.",
        kind: SettingKind::Toggle,
        default: "false",
    },
    SettingDef {
        key: "controllers",
        label: "Controllers",
        description: "What's plugged in. The multitap goes in the second port with four pads, for five players. The mouse goes in the first port and moves as far as whatever points at the picture does: a mouse, which is the game's until you pause, a finger, or the right stick; B is its left button, as a click or a tap is, and A its right. The Super Scope and the Justifier are light guns in the second port, aimed the same way: a click, a tap or R fires, L is the Super Scope's Cursor, Select its Turbo switch, and Start its Pause or the Justifier's Start.",
        kind: SettingKind::Choice(&[("pads", "Two pads"), ("multitap", "Multitap, five players"), ("mouse", "Mouse"), ("super_scope", "Super Scope"), ("justifier", "Justifier")]),
        default: "pads",
    },
    SettingDef {
        key: "broadcast_clock",
        label: "Broadcast clock",
        description: "For Satellaview games: the time it is on the satellite when a game starts. Some follow that clock. BS Zelda was on from 18:00 to 19:00: Link can't move before 18:07, and play ends at about 18:57. Automatic starts BS Zelda at 18:06:30 and other games at 18:00. A change counts the next time a game starts anew; a save state keeps its own time.",
        kind: SettingKind::Choice(&[("auto", "Automatic"), ("1800", "18:00"), ("1810", "18:10"), ("1820", "18:20"), ("1830", "18:30"), ("1840", "18:40"), ("1850", "18:50"), ("here", "This device's time")]),
        default: "auto",
    },
];

/// 4 added the controller ports, 5 the Satellaview's streams.
const STATE_VERSION: u16 = 5;

/// Where in the console's memory the BS-X program keeps the broadcast's
/// list of channels (`$7E:9BEC`).
const CHANNEL_LIST: usize = 0x9BEC;

/// The pad's buttons, in the order the console reads them: the first is
/// the top bit.
const PAD: [Button; 12] = [Button::South, Button::West, Button::Select, Button::Start, Button::Up, Button::Down, Button::Left, Button::Right, Button::East, Button::North, Button::L1, Button::R1];

pub struct Snes {
    cpu: Cpu,
    pub bus: Bus,
    frame: Framebuffer,
    frames: u64,
    /// The region setting: a console chosen over the header's.
    region: Option<bool>,
    crop_overscan: bool,
    /// Cheats that keep a byte in memory: whether it's the cartridge's
    /// (or the console's), where, and the byte.
    ram_cheats: Vec<(bool, usize, u8)>,
    /// Where the mouse's player last pointed, in the picture's dots: the
    /// mouse goes as far as that has since.
    pointed: Option<(i32, i32)>,
}

/// Where a cheat's byte goes.
enum Target {
    Rom(usize),
    CartRam(usize),
    Wram(usize),
}

impl Snes {
    pub fn new(cart: Cart) -> Self {
        let mut snes = Self::powered(cart);
        if snes.bus.cart.starts_straight() {
            snes.hand_over();
        }
        snes
    }

    /// Start a Satellaview download as the BS-X cartridge would, without
    /// its town. That cartridge's program runs first, unseen, as far as
    /// its first picture. Then the machine is made what that program
    /// makes it on starting a download from its menu, which is the same
    /// for every download and was read from the program doing it
    /// (`crates/loader/examples/bsx_trace.rs`):
    ///
    /// - the board set for the download, and the download in the
    ///   board's memory if it is one that is copied
    /// - the save memory and the console's memory as the program has
    ///   them: it leaves routines in the first that downloads call, and
    ///   they use the second
    /// - the sound chip waiting for a program, with the program's own
    ///   still in its memory, which some downloads count on
    /// - the processor at the download's start in the upper half of the
    ///   banks, with the registers below
    ///
    /// The rest of the console is as the power leaves it. With the
    /// picture and interrupt registers as they are at the program's
    /// first picture, which isn't how it has them on starting a
    /// download, some downloads run off into nothing.
    fn hand_over(&mut self) {
        for _ in 0..SET_UP_FRAMES {
            self.run_frame_with(&[]);
        }
        self.bus.sync_apu();
        let mut cart = self.bus.cart.clone();
        if let Some(bsx) = &mut cart.bsx {
            bsx.hand_over();
        }
        let mut old = std::mem::replace(self, Self::powered(cart));
        self.bus.wram = std::mem::take(&mut old.bus.wram);
        // The program reads the broadcast's list of channels as its
        // town opens, which this start never gets to: so it is put
        // where the program keeps it, for a download that asks where
        // the time is.
        let list = satellaview::channel_list();
        self.bus.wram[CHANNEL_LIST..CHANNEL_LIST + list.len()].copy_from_slice(&list);
        self.bus.apu = old.bus.apu;
        self.bus.apu.reset();
        // Nothing of those frames is heard.
        self.bus.apu.drain_audio(&mut Vec::new());
        use tessera_cpu::wdc65816::Bus as _;
        let start = u16::from_le_bytes([self.bus.read(0x80_FFFC), self.bus.read(0x80_FFFD)]);
        let cpu = &mut self.cpu;
        (cpu.pbr, cpu.pc, cpu.dbr, cpu.d, cpu.s) = (0x80, start, 0x80, 0, 0x1E7C);
        (cpu.a, cpu.x, cpu.y) = (0x5A80, 0xFFFF, 0);
        // Native mode, an 8-bit accumulator and 16-bit index registers,
        // interrupts held off.
        (cpu.e, cpu.p) = (false, 0xA5);
    }

    fn powered(cart: Cart) -> Self {
        let mut snes = Self { cpu: Cpu::new(), bus: Bus::new(cart), frame: Framebuffer::new(256, 224), frames: 0, region: None, crop_overscan: false, ram_cheats: Vec::new(), pointed: None };
        snes.bus.reset_delay();
        snes.cpu.reset(&mut snes.bus);
        snes
    }

    /// Put a Satellaview memory pack in the cartridge's slot, or take
    /// it out, and start the game again: whether the cartridge has a
    /// slot.
    pub fn set_pack(&mut self, file: Option<&[u8]>) -> bool {
        let slot = self.bus.cart.set_pack(file);
        if slot {
            tessera_core::System::reset(self);
        }
        slot
    }

    pub fn header(&self) -> &Header {
        &self.bus.cart.header
    }

    /// What a cheat's address is, on this cartridge.
    fn target(&self, cheat: &cheats::Cheat) -> Result<Target, String> {
        let (bank, addr) = ((cheat.addr >> 16) as u8, cheat.addr as u16);
        let target = match bank {
            0x7E | 0x7F => Some(Target::Wram((bank as usize & 1) << 16 | addr as usize)),
            _ if bank & 0x40 == 0 && addr < 0x2000 => Some(Target::Wram(addr as usize)),
            _ => self.bus.cart.place(bank, addr).map(|(ram, at)| if ram { Target::CartRam(at) } else { Target::Rom(at) }),
        };
        match target {
            Some(Target::Rom(at)) => Ok(Target::Rom(at)),
            Some(_) if cheat.rom_only => Err(format!("This Game Genie code changes ${:06X}, which isn't in the game's ROM", cheat.addr)),
            Some(t) => Ok(t),
            None => Err(format!("This code changes ${:06X}, which is neither the game's ROM nor memory", cheat.addr)),
        }
    }

    fn write_ram_cheats(&mut self) {
        for &(cart, at, value) in &self.ram_cheats {
            let memory = if cart { &mut self.bus.cart.ram } else { &mut self.bus.wram };
            if let Some(byte) = memory.get_mut(at) {
                *byte = value;
            }
        }
    }

    fn set_region(&mut self, region: Option<bool>) {
        self.region = region;
        self.bus.set_pal(region.unwrap_or(self.header().is_pal()));
    }

    pub fn cpu(&self) -> &Cpu {
        &self.cpu
    }

    /// The dot and line a player points at, from shares of the picture
    /// shown.
    fn aim(&self, (across, down): (f32, f32)) -> Option<(u16, u16)> {
        let inside = (0.0..1.0).contains(&across) && (0.0..1.0).contains(&down);
        let lines = self.bus.ppu.vdisp() - 1;
        let (top, shown) = if self.crop_overscan && lines == 239 { (7, 224) } else { (0, lines) };
        inside.then(|| ((across * 256.0) as u16, top + (down * shown as f32) as u16))
    }

    /// Hands the ports what the players hold, before a frame.
    fn plug(&mut self, inputs: &[Option<InputState>]) {
        let pad = |n: usize| inputs.get(n).copied().flatten().map_or(0, |i| Self::pad(&i));
        let first = inputs.first().copied().flatten().unwrap_or_default();
        let at = first.gun.at.and_then(|at| self.aim(at));
        self.bus.pads = [pad(0), pad(1)];
        let mut held = Held::default();
        match self.bus.ports.plugged {
            Plugged::Pads => {}
            Plugged::Multitap => held.taps = std::array::from_fn(|n| pad(n + 1)),
            Plugged::Mouse => {
                // In dots, past the picture's edges too: a held mouse goes
                // on there.
                let lines = self.bus.ppu.vdisp() - 1;
                let shown = if self.crop_overscan && lines == 239 { 224 } else { lines };
                let at = first.gun.at.map(|(across, down)| ((across * 256.0) as i32, (down * shown as f32) as i32));
                if let (Some(now), Some(before)) = (at, self.pointed) {
                    self.bus.ports.moved.0 += now.0 - before.0;
                    self.bus.ports.moved.1 += now.1 - before.1;
                    // The game's pointer may be elsewhere, with room left:
                    // a stick held at the picture's edge goes on, about as
                    // fast as it crosses the picture.
                    let on = |at: f32, stick: f32| {
                        let edge = at <= 0.0 && stick < 0.0 || at >= 0.999 && stick > 0.0;
                        if edge { (stick * 3.5) as i32 } else { 0 }
                    };
                    let (share, stick) = (first.gun.at.unwrap_or_default(), first.right_stick);
                    self.bus.ports.moved.0 += on(share.0, stick.0);
                    self.bus.ports.moved.1 += on(share.1, stick.1);
                }
                self.pointed = at.or(self.pointed);
                held.trigger = first.gun.trigger || first.is_pressed(Button::South);
                held.cursor = first.is_pressed(Button::East);
            }
            Plugged::SuperScope | Plugged::Justifier => {
                held.aim = at;
                held.trigger = first.gun.trigger;
                held.cursor = first.is_pressed(Button::L1);
                held.turbo = first.is_pressed(Button::Select);
                held.pause = first.is_pressed(Button::Start);
            }
        }
        self.bus.ports.held = held;
    }

    fn pad(input: &InputState) -> u16 {
        let mut bits = PAD.iter().enumerate().fold(0, |bits, (i, &b)| bits | (input.is_pressed(b) as u16) << (15 - i));
        // A pad can't be pushed two opposite ways at once.
        if bits & 0x0C00 == 0x0C00 {
            bits &= !0x0C00;
        }
        if bits & 0x0300 == 0x0300 {
            bits &= !0x0300;
        }
        bits
    }
}

impl System for Snes {
    fn info(&self) -> SystemInfo {
        SystemInfo { frame_rate: if self.bus.is_pal() { FRAME_RATE_PAL } else { FRAME_RATE }, players: self.bus.ports.plugged.players(), ..INFO }
    }

    fn run_frame(&mut self, input: &InputState) {
        self.run_frame_with(&[Some(*input)]);
    }

    /// Runs until the picture's last line is drawn.
    fn run_frame_with(&mut self, inputs: &[Option<InputState>]) {
        self.plug(inputs);
        self.write_ram_cheats();
        let start = self.bus.clock;
        // A stopped processor still lets the clock run. A picture left
        // over from a step that ran through two fields is taken as it is.
        while self.bus.frames_ready == 0 && self.bus.clock - start < 2 * 312 * 1364 {
            self.cpu.step(&mut self.bus);
        }
        self.bus.frames_ready = self.bus.frames_ready.saturating_sub(1);
        if let Some(bsx) = &mut self.bus.cart.bsx {
            bsx.unit.frame();
        }
        self.bus.sync_apu();
        // What the chip owes the save memory is written before anything
        // outside the frame reads it.
        self.bus.cart.settle();
        let (width, mut height) = self.bus.ppu.frame(&mut self.frame.pixels);
        // The 239 lines are the 224 with seven more above and eight
        // below; twice that when the picture is interlaced.
        if self.crop_overscan && height % 239 == 0 {
            let (fields, row) = (height as usize / 239, width as usize * 4);
            self.frame.pixels.truncate(231 * fields * row);
            self.frame.pixels.drain(..7 * fields * row);
            height = 224 * fields as u32;
        }
        self.frame.width = width;
        self.frame.height = height;
        self.frames += 1;
    }

    fn framebuffer(&self) -> &Framebuffer {
        &self.frame
    }

    fn pixel_aspect(&self) -> f32 {
        // Twice the pixels across the same screen, or twice the lines.
        INFO.pixel_aspect * 256.0 / self.frame.width as f32 * (self.frame.height / 240 + 1) as f32
    }

    fn drain_audio(&mut self, out: &mut Vec<f32>) {
        self.bus.apu.drain_audio(out);
    }

    fn light_gun(&self) -> bool {
        self.bus.ports.plugged.points()
    }

    fn own_pointer(&self) -> bool {
        self.bus.ports.plugged == Plugged::Mouse
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.section(*b"SNES", STATE_VERSION);
        self.cpu.save_state(w);
        w.u64(self.frames);
        self.bus.save_state(w);
    }

    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let version = r.section(*b"SNES")?;
        let cpu = Cpu::load_state(r)?;
        let frames = r.u64()?;
        // A Satellaview state from before its streams is of a game that
        // found no time and stopped asking: it would wait for ever.
        if version < 5 && self.bus.cart.bsx.is_some() {
            return Err(StateError::UnsupportedVersion { section: *b"SNES", version });
        }
        self.bus.load_state(r, version >= 4)?;
        self.cpu = cpu;
        self.frames = frames;
        Ok(())
    }

    fn reset(&mut self) {
        let mut cart = self.bus.cart.clone();
        cart.power();
        let (pads, region, crop) = (self.bus.pads, self.region, self.crop_overscan);
        let plugged = self.bus.ports.plugged;
        let ram_cheats = std::mem::take(&mut self.ram_cheats);
        *self = Self::new(cart);
        self.ram_cheats = ram_cheats;
        self.bus.pads = pads;
        self.bus.ports.plugged = plugged;
        self.crop_overscan = crop;
        self.set_region(region);
    }

    fn soft_reset(&mut self) {
        self.bus.cart.power();
        self.bus.reset();
        self.bus.reset_delay();
        self.cpu.reset(&mut self.bus);
    }

    fn diagnostics(&self) -> Vec<String> {
        let h = self.header();
        let [apu, dsp] = self.bus.apu.describe();
        vec![
            format!("cartridge: {} ({}, {} KiB save{}{})", h.title.trim(), match h.map {
                Map::LoRom => "LoROM",
                Map::HiRom => "HiROM",
                Map::ExHiRom => "ExHiROM",
            }, h.ram / 1024, if h.battery { ", battery" } else { "" }, match (self.bus.cart.has_slot(), self.bus.cart.has_pack()) {
                (false, _) => "",
                (true, false) => ", an empty slot",
                (true, true) => ", a memory pack in its slot",
            }),
            format!("cpu: {:02X}:{:04X}{}", self.cpu.pbr, self.cpu.pc, if self.cpu.stopped { " (stopped)" } else { "" }),
            self.bus.ppu.describe(),
            apu,
            dsp,
        ]
    }

    fn battery_save(&self) -> Option<Vec<u8>> {
        self.bus.cart.battery_save()
    }

    fn load_battery_save(&mut self, data: &[u8]) -> Result<(), String> {
        self.bus.cart.load_battery_save(data)
    }

    fn bios_files(&self) -> &'static [BiosFile] {
        BIOS
    }

    fn load_bios(&mut self, file_name: &str, data: &[u8]) -> Result<(), String> {
        if BIOS.iter().all(|b| b.file_name != file_name) {
            return Err(format!("{file_name} isn't a chip's file for the Super Nintendo"));
        }
        // The game starts again with its chip in place. A game with
        // another chip, or none, has no use for the file.
        if self.bus.cart.set_chip_file(file_name, data)? {
            self.reset();
        }
        Ok(())
    }

    fn slot(&self) -> Option<&'static str> {
        // The BS-X cartridge's own slot isn't offered: a download is a
        // game of its own, started with that cartridge behind it.
        self.bus.cart.has_slot().then_some("Memory pack").filter(|_| self.bus.cart.bsx.is_none())
    }

    fn set_slot(&mut self, file: Option<&[u8]>) -> Result<(), String> {
        if self.slot().is_none() {
            return Err("this game's cartridge has no slot".into());
        }
        if file.is_some_and(|file| file.is_empty() || file.len() % 0x2_0000 != 0) {
            return Err("a memory pack's file is so many blocks of 128 KiB".into());
        }
        self.set_pack(file);
        Ok(())
    }

    fn missing_firmware(&self) -> Option<&'static str> {
        self.bus.cart.missing_program()
    }

    fn memory_regions(&self) -> Vec<MemoryRegion> {
        vec![MemoryRegion { id: "wram", name: "Work RAM", size: 0x2_0000, guest_base: 0x7E_0000, writable: true }]
    }

    fn read_memory(&self, region: &str, offset: usize, buf: &mut [u8]) -> bool {
        match self.bus.wram.get(offset..offset + buf.len()) {
            Some(bytes) if region == "wram" => {
                buf.copy_from_slice(bytes);
                true
            }
            _ => false,
        }
    }

    fn write_memory(&mut self, region: &str, offset: usize, data: &[u8]) -> bool {
        match self.bus.wram.get_mut(offset..offset + data.len()) {
            Some(bytes) if region == "wram" => {
                bytes.copy_from_slice(data);
                true
            }
            _ => false,
        }
    }

    fn settings(&self) -> &'static [SettingDef] {
        SETTINGS
    }

    fn cheat_formats(&self) -> &'static [CheatFormat] {
        &[CheatFormat { name: "Game Genie", example: "DD62-6DAD" }, CheatFormat { name: "Pro Action Replay", example: "7E0DBE63" }]
    }

    fn check_cheat(&self, code: &str) -> Result<(), String> {
        self.target(&cheats::parse(code)?).map(|_| ())
    }

    fn set_cheats(&mut self, codes: &[String]) -> Result<(), String> {
        let (mut rom, mut ram) = (Vec::new(), Vec::new());
        for code in codes {
            let cheat = cheats::parse(code)?;
            match self.target(&cheat)? {
                Target::Rom(at) => rom.push((at, cheat.value)),
                Target::CartRam(at) => ram.push((true, at, cheat.value)),
                Target::Wram(at) => ram.push((false, at, cheat.value)),
            }
        }
        self.bus.cart.set_rom_patches(&rom);
        self.ram_cheats = ram;
        Ok(())
    }

    fn apply_setting(&mut self, key: &str, value: &str) -> Result<(), String> {
        match (key, value) {
            ("region", "auto") => self.set_region(None),
            ("region", "ntsc") => self.set_region(Some(false)),
            ("region", "pal") => self.set_region(Some(true)),
            ("region", _) => return Err(format!("no region {value:?}")),
            ("crop_overscan", "true" | "false") => self.crop_overscan = value == "true",
            ("crop_overscan", _) => return Err(format!("crop_overscan is true or false, not {value:?}")),
            ("controllers", _) => {
                let plugged = match value {
                    "pads" => Plugged::Pads,
                    "multitap" => Plugged::Multitap,
                    "mouse" => Plugged::Mouse,
                    "super_scope" => Plugged::SuperScope,
                    "justifier" => Plugged::Justifier,
                    _ => return Err(format!("no controllers {value:?}")),
                };
                // Plugged in afresh, it starts as it would.
                if plugged != self.bus.ports.plugged {
                    self.bus.ports = ports::Ports::new(plugged);
                    self.pointed = None;
                }
            }
            ("broadcast_clock", _) => {
                let choice = match value {
                    "auto" => satellaview::Clock::Auto,
                    "here" => satellaview::Clock::Here,
                    "1800" | "1810" | "1820" | "1830" | "1840" | "1850" => satellaview::Clock::At(18 * 3_600 + value[2..].parse::<u64>().unwrap_or(0) * 60),
                    _ => return Err(format!("no broadcast clock {value:?}")),
                };
                if let Some(bsx) = &mut self.bus.cart.bsx {
                    bsx.unit.choice = choice;
                }
            }
            _ => return Err(format!("unknown setting {key:?}")),
        }
        Ok(())
    }

    fn game_frames(&self) -> Option<u64> {
        Some(self.frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A LoROM cartridge with 8 KiB of memory on a battery, whose program
    /// stores `value` at `$70:0123` and then goes round in a loop.
    fn game(value: u8) -> Snes {
        let mut rom = vec![0u8; 0x8_0000];
        rom[0x7FC0..0x7FC0 + 21].copy_from_slice(b"SAVE TEST            ");
        rom[0x7FD5..0x7FDA].copy_from_slice(&[0x20, 0x02, 0x09, 0x03, 0x01]);
        rom[0x7FDC..0x7FE0].copy_from_slice(&[0xFF, 0xFF, 0, 0]);
        rom[0x7FFC..0x7FFE].copy_from_slice(&0x8000u16.to_le_bytes());
        // SEI; LDA #value; STA $700123; BRA to itself.
        rom[..9].copy_from_slice(&[0x78, 0xA9, value, 0x8F, 0x23, 0x01, 0x70, 0x80, 0xFE]);
        Snes::new(Cart::from_bytes(&rom).unwrap())
    }

    fn press(button: Button) -> Option<InputState> {
        let mut input = InputState::default();
        input.set(button, true);
        Some(input)
    }

    /// Sixteen bits of a port, read by hand: its two lines.
    fn sixteen(snes: &mut Snes, port: u32) -> (u16, u16) {
        use tessera_cpu::wdc65816::Bus as _;
        (0..16).fold((0, 0), |(one, two), _| {
            let bits = snes.bus.read(0x4016 + port) as u16;
            (one << 1 | bits & 1, two << 1 | bits >> 1 & 1)
        })
    }

    fn joy(snes: &mut Snes, n: u32) -> u16 {
        use tessera_cpu::wdc65816::Bus as _;
        u16::from_le_bytes([snes.bus.read(0x4218 + n * 2), snes.bus.read(0x4219 + n * 2)])
    }

    #[test]
    fn an_nmi_switched_on_waits_out_the_cycle_after() {
        use tessera_cpu::wdc65816::Bus as _;
        let mut snes = game(0);
        // Into the vertical blank with NMI off, and its flag unread.
        snes.run_frame(&InputState::default());
        while snes.bus.read(0x4212) & 0x80 == 0 {
            snes.bus.idle();
        }
        for _ in 0..400 {
            snes.bus.idle();
        }
        // Switched on, NMI is asked for at once, but the processor's
        // look before the next cycle doesn't find it.
        snes.bus.write(0x4200, 0x80);
        assert!(!snes.bus.nmi());
        snes.bus.idle();
        assert!(snes.bus.nmi());
        assert!(!snes.bus.nmi(), "once");
    }

    #[test]
    fn a_multitap_gives_five_players() {
        use tessera_cpu::wdc65816::Bus as _;
        let mut snes = game(0);
        assert_eq!(snes.info().players, 2);
        snes.apply_setting("controllers", "multitap").unwrap();
        assert_eq!((snes.info().players, snes.light_gun()), (5, false));
        // The console reads the ports by itself each frame.
        snes.bus.write(0x4200, 0x01);
        let players = [Button::South, Button::West, Button::Select, Button::Start, Button::Up].map(press);
        snes.run_frame_with(&players);
        snes.run_frame_with(&players);
        // The first player's pad, then the second and third on the second
        // port's two lines.
        assert_eq!([joy(&mut snes, 0), joy(&mut snes, 1), joy(&mut snes, 3)], [0x8000, 0x4000, 0x2000]);
        assert_eq!(joy(&mut snes, 2), 0, "nothing is on the first port's second line");
        // With the port's pin down, the fourth and fifth.
        snes.bus.write(0x4201, 0x7F);
        assert_eq!(sixteen(&mut snes, 1), (0x1000, 0x0800));
        assert_eq!(snes.bus.read(0x4017) & 3, 3);

        // Unplugged, the second port is the second player's pad again.
        snes.apply_setting("controllers", "pads").unwrap();
        snes.bus.write(0x4201, 0xFF);
        snes.run_frame_with(&players);
        snes.run_frame_with(&players);
        assert_eq!([joy(&mut snes, 1), joy(&mut snes, 3)], [0x4000, 0]);
        assert!(snes.apply_setting("controllers", "a keyboard").is_err());
    }

    #[test]
    fn a_stick_held_at_the_edge_keeps_the_mouse_going() {
        let mut snes = game(0);
        snes.apply_setting("controllers", "mouse").unwrap();
        assert!(snes.own_pointer());
        let mut input = InputState::default();
        input.gun.at = Some((0.0, 0.5));
        input.right_stick = (-1.0, 0.0);
        snes.run_frame(&input);
        snes.run_frame(&input);
        assert_eq!(snes.bus.ports.moved, (-3, 0));
        // Let go, it stays.
        input.right_stick = (0.0, 0.0);
        snes.run_frame(&input);
        assert_eq!(snes.bus.ports.moved, (-3, 0));
        snes.apply_setting("controllers", "super_scope").unwrap();
        assert!(!snes.own_pointer());
    }

    #[test]
    fn a_held_mouse_goes_on_past_the_edge() {
        let mut snes = game(0);
        snes.apply_setting("controllers", "mouse").unwrap();
        let mut input = InputState::default();
        for at in [(0.5, 0.5), (-0.5, 1.5)] {
            input.gun.at = Some(at);
            snes.run_frame(&input);
        }
        assert_eq!(snes.bus.ports.moved, (-256, 224));
    }

    #[test]
    fn a_mouse_goes_as_far_as_the_player_points() {
        use tessera_cpu::wdc65816::Bus as _;
        let mut snes = game(0);
        snes.apply_setting("controllers", "mouse").unwrap();
        assert_eq!((snes.info().players, snes.light_gun()), (2, true));
        snes.bus.write(0x4200, 0x01);
        let mut input = InputState::default();
        input.gun.at = Some((0.5, 0.5));
        snes.run_frame(&input);
        // Ten dots right and five lines up, with the right button down.
        input.gun.at = Some((0.5 + 10.0 / 256.0, 0.5 - 5.0 / 224.0));
        input.set(Button::East, true);
        snes.run_frame(&input);
        input.set(Button::East, false);
        assert_eq!(joy(&mut snes, 0), 0x0081, "the right button, and what says it's a mouse");
        assert_eq!(sixteen(&mut snes, 0).0, 0x850A);
        // Pointing away from the picture moves nothing; back on it, the
        // mouse has gone from where it last was.
        for at in [None, Some((0.5, 0.5))] {
            input.gun.at = at;
            snes.run_frame(&input);
        }
        assert_eq!((joy(&mut snes, 0), sixteen(&mut snes, 0).0), (0x0001, 0x058A));
    }

    #[test]
    fn a_light_gun_latches_the_counters_where_it_points() {
        use tessera_cpu::wdc65816::Bus as _;
        let mut snes = game(0);
        assert!(!snes.light_gun());
        snes.apply_setting("controllers", "super_scope").unwrap();
        assert_eq!((snes.info().players, snes.light_gun()), (1, true));
        snes.bus.write(0x4200, 0x01);
        let mut input = InputState::default();
        input.gun = tessera_core::Gun { at: Some((0.25, 0.5)), trigger: true };
        snes.run_frame(&input);
        snes.run_frame(&input);
        // The flag, then the dot and the line.
        assert_eq!(snes.bus.read(0x213F) & 0x40, 0x40);
        assert_eq!((snes.bus.read(0x213C), snes.bus.read(0x213D)), (64, 112));
        assert_eq!(snes.bus.read(0x213F) & 0x40, 0, "the flag is read once");
        // The trigger, and after it eight bits that say it's a Super Scope.
        assert_eq!(joy(&mut snes, 1), 0x80FF);

        // Pointed away from the screen, it sees nothing and says so.
        input.gun.at = None;
        snes.run_frame(&input);
        snes.run_frame(&input);
        assert_eq!(snes.bus.read(0x213F) & 0x40, 0);
        assert_eq!(joy(&mut snes, 1), 0x02FF);

        // While the program holds the port's pin down the gun can't pull
        // it: the counters keep what the program's own pull latched, and
        // the flag reads as set until the pin is let go.
        input.gun.at = Some((0.25, 0.5));
        snes.bus.write(0x4201, 0x7F);
        snes.run_frame(&input);
        assert_eq!(snes.bus.read(0x213F) & 0x40, 0x40);
        assert_eq!(snes.bus.read(0x213F) & 0x40, 0x40);
        assert_eq!(snes.bus.read(0x213D), 225);
        snes.bus.write(0x4201, 0xFF);
        assert_eq!(snes.bus.read(0x213F) & 0x40, 0x40);
        assert_eq!(snes.bus.read(0x213F) & 0x40, 0);

        // A reset leaves it plugged in.
        snes.reset();
        assert!(snes.light_gun());
    }

    #[test]
    fn what_a_game_saves_is_kept_and_given_back() {
        let mut snes = game(0x5A);
        let fresh = snes.battery_save().expect("it has a battery");
        assert_eq!(fresh.len(), 0x2000);
        snes.run_frame(&InputState::default());
        let save = snes.battery_save().unwrap();
        assert_eq!(save[0x123], 0x5A);
        assert_eq!(save.iter().filter(|&&b| b != fresh[0]).count(), 1, "and nothing else was touched");

        // Another cartridge takes the save, and refuses one of another size.
        let mut other = game(0x5A);
        other.load_battery_save(&save).unwrap();
        assert_eq!(other.battery_save().unwrap(), save);
        assert!(other.load_battery_save(&save[..0x1000]).is_err());

        // A save state carries the memory too.
        let mut w = StateWriter::new();
        snes.save_state(&mut w);
        let mut third = game(0x5A);
        third.load_state(&mut StateReader::new(&w.into_bytes())).unwrap();
        assert_eq!(third.battery_save().unwrap(), save);
    }

    #[test]
    fn cheats_change_the_rom_and_hold_memory() {
        let mut snes = game(0x5A);
        // The value the program loads is the ROM's third byte, at $00:8002
        // and in its mirror at $80:8002.
        snes.set_cheats(&["80800233".into(), "7E001042".into(), "70012277".into()]).unwrap();
        snes.run_frame(&InputState::default());
        let save = snes.battery_save().unwrap();
        assert_eq!((save[0x123], save[0x122]), (0x33, 0x77));
        let mut byte = [0];
        assert!(snes.read_memory("wram", 0x10, &mut byte));
        assert_eq!(byte, [0x42]);

        // They outlast a reset, and go when they're taken away.
        snes.reset();
        snes.run_frame(&InputState::default());
        assert_eq!(snes.battery_save().unwrap()[0x123], 0x33);
        snes.set_cheats(&[]).unwrap();
        snes.reset();
        snes.run_frame(&InputState::default());
        assert_eq!(snes.battery_save().unwrap()[0x123], 0x5A);

        // A register is neither ROM nor memory, and a Game Genie code
        // can't change memory. With a bad code nothing changes.
        assert!(snes.check_cheat("00210055").is_err());
        assert!(snes.check_cheat("DDDD-DDDD").is_err(), "$00:0000 is memory");
        assert!(snes.set_cheats(&["80800244".into(), "00210055".into()]).is_err());
        snes.reset();
        snes.run_frame(&InputState::default());
        assert_eq!(snes.battery_save().unwrap()[0x123], 0x5A);
    }

    #[test]
    fn the_region_can_be_chosen_over_the_header() {
        let mut snes = game(0);
        assert_eq!(snes.info().frame_rate, FRAME_RATE);
        snes.apply_setting("region", "pal").unwrap();
        assert_eq!(snes.info().frame_rate, FRAME_RATE_PAL);
        snes.run_frame(&InputState::default());
        let start = snes.bus.clock;
        snes.run_frame(&InputState::default());
        // 312 lines, give or take the instruction the frame ends in.
        assert!((snes.bus.clock - start).abs_diff(312 * 1364) < 64);
        // It outlasts a reset, and goes back to the header's.
        snes.reset();
        assert_eq!(snes.info().frame_rate, FRAME_RATE_PAL);
        snes.apply_setting("region", "auto").unwrap();
        assert_eq!(snes.info().frame_rate, FRAME_RATE);
        assert!(snes.apply_setting("region", "mars").is_err());
    }
}
