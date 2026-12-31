//! The console: the processor, and everything it's wired to.

use tessera_core::{
    Button, Framebuffer, InputState, MemoryRegion, StateError, StateReader, StateWriter, System,
    SystemInfo,
};
use tessera_cpu::huc6280::{Bus, Cpu, IRQ1, OnChip};

use crate::INFO;
use crate::card::Card;
use crate::video::Video;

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

/// Everything but the processor.
struct Wires {
    card: Card,
    ram: [u8; 0x2000],
    chip: OnChip,
    video: Video,
    /// A block move is under way.
    block: bool,
    /// The controller's buttons, a bit 0 while one is down: the directions
    /// in the low four, then I, II, Select and Run.
    pad: u8,
    /// The two lines the program sets to choose which four it reads.
    pad_lines: u8,
}

impl Wires {
    fn new(card: Card) -> Wires {
        Wires {
            card,
            ram: [0; 0x2000],
            chip: OnChip::default(),
            video: Video::new(),
            block: false,
            pad: 0xFF,
            pad_lines: 0,
        }
    }

    /// The processor looks at the picture chip's interrupt a little before
    /// its cycle ends.
    #[inline]
    fn ask(&mut self) {
        let before = if self.chip.fast { 1 } else { 4 };
        if self.video.vdc.asks(self.video.now - before) {
            self.chip.asked |= IRQ1;
        } else {
            self.chip.asked &= !IRQ1;
        }
    }

    fn cycle_clocks(&self) -> i32 {
        if self.chip.fast { 3 } else { 12 }
    }

    /// The processor stands still until the picture chip's memory is done
    /// with what it asked for before.
    fn wait(&mut self, addr: u32, write: bool) {
        while self.video.waits(addr, write, self.chip.fast) {
            self.cycle();
        }
    }

    fn read_pad(&self) -> u8 {
        let four = match self.pad_lines {
            0 => self.pad >> 4,
            1 => self.pad & 0x0F,
            // The line that starts a five-player adapter over.
            _ => 0,
        };
        // ponytail: as an American console with no CD, which every game
        // takes. The controllers proper come with the sound.
        0xB0 | four
    }

    fn read_register(&mut self, addr: u32) -> u8 {
        match addr >> 10 & 7 {
            0 => {
                self.wait(addr, false);
                let v = self.video.read_picture(addr, self.chip.fast);
                self.ask();
                v
            }
            1 => self.video.read_color(addr, self.cycle_clocks(), self.block),
            2 => self.chip.last,
            3 => self.chip.read_timer(),
            4 => {
                self.chip.last = self.read_pad();
                self.chip.last
            }
            5 => self.chip.read_interrupts(addr),
            _ => 0xFF,
        }
    }

    fn write_register(&mut self, addr: u32, v: u8) {
        match addr >> 10 & 7 {
            0 => {
                self.wait(addr, true);
                self.video.write_picture(addr, v, self.chip.fast);
                self.ask();
            }
            1 => {
                self.video
                    .write_color(addr, v, self.cycle_clocks(), self.block);
                self.ask();
            }
            2 => self.chip.last = v,
            3 => self.chip.write_timer(addr, v),
            4 => {
                self.chip.last = v;
                self.pad_lines = v & 3;
            }
            5 => self.chip.write_interrupts(addr, v),
            _ => {}
        }
    }
}

impl Bus for Wires {
    #[inline]
    fn cycle(&mut self) {
        self.video.now += self.chip.cycle() as i32;
        if self.video.now >= self.video.next {
            self.video.run(self.video.now);
        }
        self.ask();
    }

    #[inline]
    fn read(&mut self, addr: u32) -> u8 {
        match addr >> 13 {
            0..=0x7F => self.card.read(addr),
            0xF8..=0xFB => self.ram[addr as usize & 0x1FFF],
            0xFF => self.read_register(addr),
            _ => 0xFF,
        }
    }

    #[inline]
    fn write(&mut self, addr: u32, v: u8) {
        match addr >> 13 {
            0..=0x7F => self.card.write(addr, v),
            0xF8..=0xFB => self.ram[addr as usize & 0x1FFF] = v,
            0xFF => self.write_register(addr, v),
            _ => {}
        }
    }

    #[inline]
    fn interrupts(&self) -> u8 {
        self.chip.interrupts()
    }

    fn set_speed(&mut self, fast: bool) {
        self.chip.fast = fast;
    }

    fn block_move(&mut self, on: bool) {
        self.block = on;
    }
}

/// A PC Engine with a card in it.
pub struct PcEngine {
    cpu: Cpu,
    wires: Wires,
}

impl PcEngine {
    pub fn new(file: &[u8]) -> Result<PcEngine, LoadError> {
        let card = Card::new(file).ok_or(LoadError::Empty)?;
        let mut console = PcEngine {
            cpu: Cpu::new(),
            wires: Wires::new(card),
        };
        console.reset();
        Ok(console)
    }
}

/// The controller's buttons, from the lowest bit.
const PAD: [Button; 8] = [
    Button::Up,
    Button::Right,
    Button::Down,
    Button::Left,
    Button::East,
    Button::South,
    Button::Select,
    Button::Start,
];

impl System for PcEngine {
    fn info(&self) -> SystemInfo {
        INFO
    }

    fn run_frame(&mut self, input: &InputState) {
        self.wires.pad = !PAD
            .iter()
            .enumerate()
            .fold(0, |v, (i, b)| v | u8::from(input.is_pressed(*b)) << i);
        self.wires.video.frame = false;
        while !self.wires.video.frame {
            self.cpu.step(&mut self.wires);
        }
    }

    fn framebuffer(&self) -> &Framebuffer {
        &self.wires.video.framebuffer
    }

    fn pixel_aspect(&self) -> f32 {
        INFO.pixel_aspect * self.wires.video.pixel_clocks as f32 / 4.0
    }

    fn drain_audio(&mut self, _out: &mut Vec<f32>) {}

    fn save_state(&self, _w: &mut StateWriter) {}

    fn load_state(&mut self, _r: &mut StateReader) -> Result<(), StateError> {
        Err(StateError::NotYet)
    }

    fn reset(&mut self) {
        let mut card = self.wires.card.clone();
        card.reset();
        self.wires = Wires::new(card);
        self.cpu = Cpu::new();
        self.cpu.reset(&mut self.wires);
    }

    fn memory_regions(&self) -> Vec<MemoryRegion> {
        vec![MemoryRegion {
            id: "ram",
            name: "Work RAM",
            size: self.wires.ram.len(),
            guest_base: 0x2000,
            writable: true,
        }]
    }

    fn read_memory(&self, region: &str, offset: usize, buf: &mut [u8]) -> bool {
        match self.wires.ram.get(offset..offset + buf.len()) {
            Some(bytes) if region == "ram" => {
                buf.copy_from_slice(bytes);
                true
            }
            _ => false,
        }
    }

    fn write_memory(&mut self, region: &str, offset: usize, data: &[u8]) -> bool {
        match self.wires.ram.get_mut(offset..offset + data.len()) {
            Some(bytes) if region == "ram" => {
                bytes.copy_from_slice(data);
                true
            }
            _ => false,
        }
    }
}
