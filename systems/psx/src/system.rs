//! The PlayStation as the app runs it: a [`System`] with a disc, the BIOS
//! for the disc's region, the pad on port 1 and the game's memory card in
//! slot 1, kept as its save file.
//!
//! Save states hold the whole machine but the BIOS and the disc.

use crate::bus::RAM_SIZE;
use crate::cdrom::disc_region;
use crate::machine::Psx;
use crate::sio::CARD_SIZE;
use crate::state::Field;
use crate::{BIOS, INFO};
use tessera_core::{
    Disc, Framebuffer, InputState, MemoryRegion, SettingDef, SettingKind, StateError, StateReader,
    StateWriter, System, SystemInfo,
};

/// OpenBIOS (PCSX-Redux, MIT; packaging/licenses/openbios.txt), for players
/// without a BIOS: Libreboot 20241206's build, `roms/playstation/openbios.bin`
/// on its mirrors, SHA-512 b953da6507ba049e…. A few games don't run on it.
const OPENBIOS: &[u8] = include_bytes!("../openbios.bin");

const STATE_TAG: [u8; 4] = *b"PSX0";
/// Bump when a field is added, removed or moved in any part's list.
const STATE_VERSION: u16 = 5;

pub struct PlayStation {
    /// The BIOS loaded for each region, in [`BIOS`]'s order (USA, Europe,
    /// Japan).
    bios: [Option<Vec<u8>>; 3],
    /// The disc, until the machine starts and takes it.
    disc: Option<Box<dyn Disc>>,
    /// The region letter of the disc's license: A, E or I.
    region: u8,
    card: Option<Vec<u8>>,
    /// The pad starts analog (the `analog` setting).
    analog: bool,
    machine: Option<Psx>,
    fb: Framebuffer,
    /// Fractions of an audio sample owed from frames before.
    samples_owed: f64,
}

impl PlayStation {
    pub fn new(mut disc: Box<dyn Disc>) -> Self {
        let region = disc_region(disc.as_mut());
        Self {
            bios: [None, None, None],
            disc: Some(disc),
            region,
            card: None,
            analog: false,
            machine: None,
            fb: Framebuffer::new(320, 240),
            samples_owed: 0.0,
        }
    }

    /// The BIOS to start with: the disc's region's, else any, else OpenBIOS.
    fn bios(&self) -> &[u8] {
        let want = match self.region {
            b'E' => 1,
            b'I' => 2,
            _ => 0,
        };
        self.bios[want]
            .as_deref()
            .or_else(|| self.bios.iter().flatten().next().map(Vec::as_slice))
            .unwrap_or(OPENBIOS)
    }

    /// Start the machine: the disc goes in, the card in its slot.
    fn start(&mut self) {
        let Ok(mut psx) = Psx::new(self.bios()) else { return };
        psx.bus.cdrom.insert(self.disc.take());
        psx.bus.sio.insert_card(0, self.card.as_deref());
        psx.bus.sio.analog = self.analog;
        self.machine = Some(psx);
    }
}

impl System for PlayStation {
    fn info(&self) -> SystemInfo {
        INFO
    }

    fn run_frame(&mut self, input: &InputState) {
        if self.machine.is_none() {
            self.start();
        }
        if let Some(psx) = &mut self.machine {
            psx.bus.sio.set_input(input);
            psx.run_frame();
            psx.bus.gpu.display(&mut self.fb);
        }
    }

    fn framebuffer(&self) -> &Framebuffer {
        &self.fb
    }

    /// A TV shows every width and height at 4:3.
    fn pixel_aspect(&self) -> f32 {
        4.0 / 3.0 * self.fb.height as f32 / self.fb.width as f32
    }

    /// The sound chip's samples; silence, a frame's worth, before the
    /// machine starts.
    fn drain_audio(&mut self, out: &mut Vec<f32>) {
        match &mut self.machine {
            Some(psx) => out.append(&mut psx.bus.spu.out),
            None => {
                self.samples_owed += INFO.audio_sample_rate as f64 / INFO.frame_rate;
                let n = self.samples_owed as usize;
                self.samples_owed -= n as f64;
                out.extend(std::iter::repeat_n(0.0, 2 * n));
            }
        }
    }

    /// The whole machine but the BIOS and the disc, about 4 MB.
    fn save_state(&self, w: &mut StateWriter) {
        w.section(STATE_TAG, STATE_VERSION);
        w.bool(self.machine.is_some());
        if let Some(psx) = &self.machine {
            psx.put(w);
        }
    }

    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let version = r.section(STATE_TAG)?;
        if version != STATE_VERSION {
            return Err(StateError::UnsupportedVersion {
                section: STATE_TAG,
                version,
            });
        }
        if !r.bool()? {
            return Ok(());
        }
        if self.machine.is_none() {
            self.start();
        }
        let Some(psx) = &mut self.machine else {
            return Err(StateError::NotYet);
        };
        psx.take(r)
    }

    fn reset(&mut self) {
        if let Some(mut psx) = self.machine.take() {
            self.card = Some(
                psx.bus.sio.cards[0]
                    .as_deref()
                    .map_or_else(|| vec![0; CARD_SIZE], |c| c.to_vec()),
            );
            self.disc = psx.bus.cdrom.take();
        }
        self.start();
    }

    fn battery_save(&self) -> Option<Vec<u8>> {
        match &self.machine {
            Some(psx) => psx.bus.sio.cards[0].as_deref().map(|c| c.to_vec()),
            None => self.card.clone(),
        }
    }

    /// A memory card image: 128 KB, as RetroArch's Beetle PSX keeps one;
    /// of a longer file with a header in front, its last 128 KB.
    fn load_battery_save(&mut self, data: &[u8]) -> Result<(), String> {
        let data = crate::retroarch::card(data)?;
        match &mut self.machine {
            Some(psx) => psx.bus.sio.insert_card(0, Some(data)),
            None => self.card = Some(data.to_vec()),
        }
        Ok(())
    }

    /// Main RAM, as cheats and RetroAchievements address it, and the
    /// scratchpad.
    fn memory_regions(&self) -> Vec<MemoryRegion> {
        vec![
            MemoryRegion {
                id: "ram",
                name: "Main RAM",
                size: RAM_SIZE,
                guest_base: 0x8000_0000,
                writable: true,
            },
            MemoryRegion {
                id: "scratchpad",
                name: "Scratchpad",
                size: 1024,
                guest_base: 0x1F80_0000,
                writable: true,
            },
        ]
    }

    fn read_memory(&self, region: &str, offset: usize, buf: &mut [u8]) -> bool {
        let Some(psx) = &self.machine else {
            return false;
        };
        let src = match region {
            "ram" => &psx.bus.ram[..],
            "scratchpad" => &psx.bus.scratchpad[..],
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
        let Some(psx) = &mut self.machine else {
            return false;
        };
        let dst = match region {
            "ram" => &mut psx.bus.ram[..],
            "scratchpad" => &mut psx.bus.scratchpad[..],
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

    /// The DualShock's motors: the large one's speed, or full while the
    /// small one runs.
    fn rumble(&self) -> f32 {
        self.machine.as_ref().map_or(0.0, |psx| {
            let sio = &psx.bus.sio;
            if sio.small_motor { 1.0 } else { sio.large_motor as f32 / 255.0 }
        })
    }

    fn settings(&self) -> &'static [SettingDef] {
        &[SettingDef {
            key: "analog",
            label: "Start the pad in analog",
            description: "The sticks are on from the start, as if Analog were pressed. A few early games want a digital pad.",
            kind: SettingKind::Toggle,
            default: "false",
        }]
    }

    fn apply_setting(&mut self, key: &str, value: &str) -> Result<(), String> {
        match key {
            "analog" => {
                self.analog = value == "true";
                Ok(())
            }
            _ => Err(format!("unknown setting {key:?}")),
        }
    }

    fn bios_files(&self) -> &'static [tessera_core::BiosFile] {
        BIOS
    }

    fn load_bios(&mut self, file_name: &str, data: &[u8]) -> Result<(), String> {
        let i = BIOS
            .iter()
            .position(|b| b.file_name == file_name)
            .ok_or_else(|| format!("{file_name} isn't a PlayStation BIOS"))?;
        if data.len() != 512 * 1024 {
            return Err(format!(
                "a PlayStation BIOS is 512 KB; this is {} bytes",
                data.len()
            ));
        }
        self.bios[i] = Some(data.to_vec());
        Ok(())
    }

    fn diagnostics(&self) -> Vec<String> {
        let mut lines = match &self.machine {
            Some(psx) => vec![format!("pc {:08x}", psx.cpu.pc)],
            None => vec!["not started".into()],
        };
        if self.bios.iter().all(Option::is_none) {
            lines.push("no BIOS found: OpenBIOS, bundled".into());
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tessera_core::{Disc, DiscError, Track, TrackKind, disc::SECTOR_BYTES};

    struct Blank;
    impl Disc for Blank {
        fn tracks(&self) -> &[Track] {
            const T: &[Track] = &[Track {
                number: 1,
                kind: TrackKind::Mode2,
                start: 0,
                pregap: 0,
                length: 100,
            }];
            T
        }
        fn read_sector(&mut self, _: u32, out: &mut [u8; SECTOR_BYTES]) -> Result<(), DiscError> {
            out.fill(0);
            Ok(())
        }
    }

    /// A machine with a made-up BIOS: a loop that writes a counter to RAM,
    /// so time passing changes memory.
    fn machine() -> PlayStation {
        // 0xBFC00000: addiu t0, t0, 1; sw t0, 0(zero); j 0xBFC00000; nop
        let mut bios = vec![0u8; 512 * 1024];
        for (i, w) in [0x2508_0001u32, 0xAC08_0000, 0x0BF0_0000, 0]
            .iter()
            .enumerate()
        {
            bios[4 * i..4 * i + 4].copy_from_slice(&w.to_le_bytes());
        }
        let mut ps = PlayStation::new(Box::new(Blank));
        ps.load_bios("scph5501.bin", &bios).unwrap();
        ps
    }

    fn state(ps: &PlayStation) -> Vec<u8> {
        let mut w = StateWriter::new();
        ps.save_state(&mut w);
        w.into_bytes()
    }

    #[test]
    fn every_picture_is_shown_at_4_3() {
        let mut ps = PlayStation::new(Box::new(Blank));
        for (w, h) in [(320, 240), (512, 240), (640, 480), (368, 240)] {
            ps.fb = Framebuffer::new(w, h);
            let shown = w as f32 * ps.pixel_aspect() / h as f32;
            assert!((shown - 4.0 / 3.0).abs() < 1e-6, "{w}x{h}");
        }
    }

    #[test]
    fn without_a_bios_openbios_runs() {
        let mut ps = PlayStation::new(Box::new(Blank));
        ps.run_frame(&InputState::default());
        assert!(ps.machine.is_some());
        assert!(ps.diagnostics().iter().any(|l| l.contains("OpenBIOS")));
    }

    #[test]
    fn a_state_loads_back_and_runs_on_the_same() {
        let mut a = machine();
        a.run_frame(&InputState::default());
        let saved = state(&a);
        a.run_frame(&InputState::default());
        let mut b = machine();
        b.load_state(&mut StateReader::new(&saved)).unwrap();
        assert_eq!(state(&b), saved, "it reads back what was written");
        b.run_frame(&InputState::default());
        assert_eq!(state(&b), state(&a), "and runs on the same");
        assert_ne!(state(&b), saved, "time passed");
    }

    #[test]
    fn the_memories_stay_put_when_a_queue_grows() {
        let mut ps = machine();
        ps.run_frame(&InputState::default());
        let before = state(&ps);
        ps.machine.as_mut().unwrap().bus.spu.cd.extend([(1, 2); 100]);
        let after = state(&ps);
        assert_eq!(after.len(), before.len() + 400);
        // RAM, VRAM and sound RAM come first, so rewind finds them in the
        // same place.
        let memories = 2 * 1024 * 1024 + 2 * 1024 * 512 + 512 * 1024;
        assert_eq!(after[..memories], before[..memories]);
    }
}
