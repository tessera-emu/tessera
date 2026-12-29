//! The console: the 68000, and the bus with everything else on it.

use tessera_core::{Framebuffer, InputState, StateError, StateReader, StateWriter, System, SystemInfo};
use tessera_cpu::m68k;

use crate::bus::Bus;
use crate::header::{Header, plain};
use crate::io::Device;
use crate::{AUDIO_RATE_PAL, FRAME_RATE_PAL, INFO};

/// Which console a game is played on.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Region {
    /// By the game's header: the Americas if it names them or names
    /// nothing, then Japan, then Europe.
    #[default]
    Auto,
    /// A Genesis: 60 Hz, sold outside Japan.
    Americas,
    /// A Mega Drive from Japan: 60 Hz.
    Japan,
    /// A Mega Drive from Europe: 50 Hz.
    Europe,
}

impl Region {
    fn of(self, header: Option<&Header>) -> Region {
        match (self, header.map(|h| h.regions)) {
            (Region::Auto, Some(r)) if !r.americas && r.japan => Region::Japan,
            (Region::Auto, Some(r)) if !r.americas && r.europe => Region::Europe,
            (Region::Auto, _) => Region::Americas,
            (region, _) => region,
        }
    }
}

/// A game couldn't be started.
#[derive(Debug, PartialEq, Eq)]
pub enum LoadError {
    /// The file is too short to hold the 68000's first two vectors.
    TooShort,
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::TooShort => write!(f, "the file is too short to be a Genesis game"),
        }
    }
}

impl std::error::Error for LoadError {}

/// A Genesis or Mega Drive with a cartridge in it.
pub struct Genesis {
    cpu: m68k::Cpu,
    bus: Bus,
    region: Region,
}

impl Genesis {
    /// A console with this cartridge in it, switched on. `file` is the
    /// game as it came, a copier's layout included.
    pub fn new(file: &[u8], region: Region) -> Result<Genesis, LoadError> {
        let header = Header::parse(file);
        let rom = plain(file);
        if rom.len() < 8 {
            return Err(LoadError::TooShort);
        }
        let region = region.of(header.as_ref());
        let pads = [Device::SixButton, Device::SixButton];
        let mut console = Genesis { cpu: m68k::Cpu::default(), bus: Bus::new(&rom, region == Region::Europe, region != Region::Japan, pads), region };
        console.cpu.reset(&mut console.bus);
        Ok(console)
    }

    /// The console the game is being played on, once `Auto` is settled.
    pub fn region(&self) -> Region {
        self.region
    }

    /// Plug something else into one of the two ports on the front.
    pub fn plug(&mut self, port: usize, device: Device) {
        self.bus.wires.ports[port].device = device;
    }

    /// The 68000's 64 KB, for tests and cheats to read.
    pub fn ram(&self) -> &[u8] {
        &self.bus.wires.memory.ram[..]
    }
}

impl System for Genesis {
    fn info(&self) -> SystemInfo {
        if self.region == Region::Europe { SystemInfo { frame_rate: FRAME_RATE_PAL, audio_sample_rate: AUDIO_RATE_PAL, ..INFO } } else { INFO }
    }

    fn run_frame(&mut self, input: &InputState) {
        self.run_frame_with(&[Some(*input)]);
    }

    fn run_frame_with(&mut self, inputs: &[Option<InputState>]) {
        for (port, input) in self.bus.wires.ports.iter_mut().zip(inputs) {
            port.press(&input.unwrap_or_default());
        }
        self.bus.wires.frame = false;
        while !self.bus.wires.frame {
            let level = self.bus.wires.seen;
            if level != 0 {
                self.cpu.interrupt(&mut self.bus, level);
            }
            self.cpu.step(&mut self.bus);
        }
        let wires = &mut self.bus.wires;
        wires.sound.run_to(wires.clock);
    }

    fn framebuffer(&self) -> &Framebuffer {
        self.bus.wires.vdp.framebuffer()
    }

    fn drain_audio(&mut self, out: &mut Vec<f32>) {
        let wires = &mut self.bus.wires;
        wires.sound.run_to(wires.clock);
        wires.sound.drain(out);
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.section(*b"MD68", 1);
        self.cpu.save_state(w);
        self.bus.save_state(w);
    }

    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.section(*b"MD68")?;
        self.cpu = m68k::Cpu::load_state(r)?;
        self.bus.load_state(r)
    }

    fn reset(&mut self) {
        self.bus.reset();
        self.cpu.reset(&mut self.bus);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sound_comes_at_the_rate_it_says() {
        // A stack, a start, and a branch to itself.
        let mut rom = vec![0; 0x400];
        rom[..8].copy_from_slice(&[0, 0xFF, 0, 0, 0, 0, 2, 0]);
        rom[0x200..0x202].copy_from_slice(&[0x60, 0xFE]);
        for region in [Region::Americas, Region::Europe] {
            let mut console = Genesis::new(&rom, region).unwrap();
            let mut sound = Vec::new();
            // The first frame after power-on is a short one.
            console.run_frame(&InputState::default());
            console.drain_audio(&mut sound);
            sound.clear();
            for _ in 0..100 {
                console.run_frame(&InputState::default());
            }
            console.drain_audio(&mut sound);
            let info = console.info();
            let rate = sound.len() as f64 / 2.0 / 100.0 * info.frame_rate;
            assert!((rate / f64::from(info.audio_sample_rate) - 1.0).abs() < 0.001, "{region:?}: {rate}");
        }
    }
}
