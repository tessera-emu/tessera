//! The Super Nintendo Entertainment System and the Super Famicom.
//!
//! The main processor ([`tessera_cpu::wdc65816`]) runs an instruction at a
//! time against the [`bus`], which keeps the clock and brings the picture
//! and the sound unit up to it. No sound yet, and none of the cartridges'
//! own chips: the plan is `docs/systems/snes/plan.md`.

use tessera_core::{BiosFile, Button, Framebuffer, InputState, MemoryRegion, SettingDef, StateError, StateReader, StateWriter, System, SystemInfo};
use tessera_cpu::wdc65816::Cpu;

mod apu;
mod bus;
mod cart;
mod dsp;
mod header;
mod ppu;
pub use bus::Bus;
pub use cart::{Cart, NotAGame};
pub use header::{COPIER_HEADER, Chip, Header, Map, checksum};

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
    chip(
        "dsp1.rom",
        "DSP-1 chip (Super Mario Kart, Pilotwings)",
        0x2000,
    ),
    chip(
        "dsp1b.rom",
        "DSP-1B chip (later copies of the same games)",
        0x2000,
    ),
    chip("dsp2.rom", "DSP-2 chip (Dungeon Master)", 0x2000),
    chip("dsp3.rom", "DSP-3 chip (SD Gundam GX)", 0x2000),
    chip("dsp4.rom", "DSP-4 chip (Top Gear 3000)", 0x2000),
    chip("st010.rom", "ST010 chip (F1 ROC II)", 0xD000),
    chip(
        "st011.rom",
        "ST011 chip (Hayazashi Nidan Morita Shougi)",
        0xD000,
    ),
    chip(
        "st018.rom",
        "ST018 chip (Hayazashi Nidan Morita Shougi 2)",
        0x2_8000,
    ),
    chip(
        "cx4.rom",
        "CX4 chip's table (Mega Man X2, Mega Man X3)",
        0xC00,
    ),
];

const fn chip(file_name: &'static str, description: &'static str, size: usize) -> BiosFile {
    BiosFile {
        file_name,
        alt_names: &[],
        description,
        size,
        required: false,
    }
}

pub const SETTINGS: &[SettingDef] = &[];

const STATE_VERSION: u16 = 3;

/// The pad's buttons, in the order the console reads them: the first is
/// the top bit.
const PAD: [Button; 12] = [Button::South, Button::West, Button::Select, Button::Start, Button::Up, Button::Down, Button::Left, Button::Right, Button::East, Button::North, Button::L1, Button::R1];

pub struct Snes {
    cpu: Cpu,
    pub bus: Bus,
    frame: Framebuffer,
    frames: u64,
}

impl Snes {
    pub fn new(cart: Cart) -> Self {
        let mut snes = Self { cpu: Cpu::new(), bus: Bus::new(cart), frame: Framebuffer::new(256, 224), frames: 0 };
        snes.bus.reset_delay();
        snes.cpu.reset(&mut snes.bus);
        snes
    }

    pub fn header(&self) -> &Header {
        &self.bus.cart.header
    }

    pub fn cpu(&self) -> &Cpu {
        &self.cpu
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
        SystemInfo { frame_rate: if self.header().is_pal() { FRAME_RATE_PAL } else { FRAME_RATE }, ..INFO }
    }

    fn run_frame(&mut self, input: &InputState) {
        self.run_frame_with(&[Some(*input)]);
    }

    /// Runs until the picture's last line is drawn.
    fn run_frame_with(&mut self, inputs: &[Option<InputState>]) {
        self.bus.pads = std::array::from_fn(|port| inputs.get(port).copied().flatten().map_or(0, |i| Self::pad(&i)));
        let start = self.bus.clock;
        // A stopped processor still lets the clock run. A picture left
        // over from a step that ran through two fields is taken as it is.
        while self.bus.frames_ready == 0 && self.bus.clock - start < 2 * 312 * 1364 {
            self.cpu.step(&mut self.bus);
        }
        self.bus.frames_ready = self.bus.frames_ready.saturating_sub(1);
        self.bus.sync_apu();
        let (width, height) = self.bus.ppu.frame(&mut self.frame.pixels);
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

    fn save_state(&self, w: &mut StateWriter) {
        w.section(*b"SNES", STATE_VERSION);
        self.cpu.save_state(w);
        w.u64(self.frames);
        self.bus.save_state(w);
    }

    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.section(*b"SNES")?;
        let cpu = Cpu::load_state(r)?;
        let frames = r.u64()?;
        self.bus.load_state(r)?;
        self.cpu = cpu;
        self.frames = frames;
        Ok(())
    }

    fn reset(&mut self) {
        let cart = self.bus.cart.clone();
        let pads = self.bus.pads;
        *self = Self::new(cart);
        self.bus.pads = pads;
    }

    fn soft_reset(&mut self) {
        self.bus.reset();
        self.bus.reset_delay();
        self.cpu.reset(&mut self.bus);
    }

    fn diagnostics(&self) -> Vec<String> {
        let h = self.header();
        let [apu, dsp] = self.bus.apu.describe();
        vec![
            format!("cartridge: {} ({}, {} KiB save{})", h.title.trim(), match h.map {
                Map::LoRom => "LoROM",
                Map::HiRom => "HiROM",
                Map::ExHiRom => "ExHiROM",
            }, h.ram / 1024, if h.battery { ", battery" } else { "" }),
            format!("cpu: {:02X}:{:04X}{}", self.cpu.pbr, self.cpu.pc, if self.cpu.stopped { " (stopped)" } else { "" }),
            self.bus.ppu.describe(),
            apu,
            dsp,
        ]
    }

    fn battery_save(&self) -> Option<Vec<u8>> {
        let cart = &self.bus.cart;
        (cart.header.battery && !cart.ram.is_empty()).then(|| cart.ram.clone())
    }

    fn load_battery_save(&mut self, data: &[u8]) -> Result<(), String> {
        let ram = &mut self.bus.cart.ram;
        if data.len() != ram.len() {
            return Err(format!("the save is {} bytes and the cartridge keeps {}", data.len(), ram.len()));
        }
        ram.copy_from_slice(data);
        Ok(())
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
}
