//! The PlayStation as the app runs it: a [`System`] with a disc, the BIOS
//! for the disc's region, the pad on port 1 and the game's memory card in
//! slot 1, kept as its save file.
//!
//! Save states hold the whole machine but the BIOS and the disc.

use crate::bus::RAM_SIZE;
use crate::cdrom::disc_region;
use crate::draws::{Colors, Frame, Recording};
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
const STATE_VERSION: u16 = 15;

/// The PlayStation's options, for its settings page.
pub const SETTINGS: &[SettingDef] = &[
    SettingDef {
        key: "analog",
        label: "Start the pad in analog",
        description: "The sticks are on from the start, as if Analog were pressed. A few early games want a digital pad.",
        kind: SettingKind::Toggle,
        default: "false",
    },
    SettingDef {
        key: "multitap",
        label: "Multitap",
        description: "Sony's adapter for four controllers in one port, for games of three to eight players. Each player past the first gets a controller from the pause menu. Off: a controller in each port, for two.",
        kind: SettingKind::Choice(&[("off", "Off"), ("1", "Port 1"), ("2", "Port 2"), ("both", "Both ports")]),
        default: "off",
    },
    SettingDef {
        key: "recompiler",
        label: "Recompiler",
        description: "Run the game's code compiled for this device's processor: faster, with the same results. Off runs it an instruction at a time, which is slower.",
        kind: SettingKind::Toggle,
        default: "true",
    },
    SettingDef {
        key: "resolution",
        label: "Resolution",
        description: "Draw the picture on the GPU at a multiple of the PlayStation's resolution: sharper 3D, the same game. The screen sizes are where most games' 240 lines fill that screen. Software draws it on the processor, as the console did.",
        kind: SettingKind::Choice(&[
            ("software", "Software"),
            ("1", "1×"),
            ("2", "2×"),
            ("3", "3× (720p)"),
            ("4", "4×"),
            ("5", "5× (1080p)"),
            ("6", "6× (1440p)"),
            ("7", "7×"),
            ("8", "8×"),
            ("9", "9× (4K)"),
        ]),
        default: "software",
    },
    SettingDef {
        key: "dithering",
        label: "Dithering",
        description: "How the GPU resolutions draw the PlayStation's dithering, the dots that stand in for colors between its steps. As the console: by its pixel, so the dots grow with the resolution. Fine: the same dots at the picture's resolution. Off: no dots, with the colors kept whole (true color).",
        kind: SettingKind::Choice(&[("console", "As the console"), ("fine", "Fine"), ("off", "Off")]),
        default: "console",
    },
    SettingDef {
        key: "pgxp",
        label: "Precise geometry (PGXP)",
        description: "The GPU resolutions draw 3D where the game worked out its corners, finer than the PlayStation's whole pixels, so polygons stop shaking and the seams between them close. The game runs the same; only the picture changes. Software draws as the console did.",
        kind: SettingKind::Toggle,
        default: "false",
    },
    SettingDef {
        key: "perspective",
        label: "Textures in perspective",
        description: "With precise geometry, textures lie flat in perspective instead of sliding across their polygons, from the depth the game gave each corner. Off keeps the PlayStation's flat mapping, for a game whose depths bend its textures.",
        kind: SettingKind::Toggle,
        default: "true",
    },
];

/// How long the lid stays open when the player changes discs: a second.
const LID_OPEN_FRAMES: u32 = 60;

pub struct PlayStation {
    /// The BIOS loaded for each region, in [`BIOS`]'s order (USA, Europe,
    /// Japan).
    bios: [Option<Vec<u8>>; 3],
    /// The game's discs; the one in the drive is out of here, in the
    /// machine's.
    discs: Vec<Option<Box<dyn Disc>>>,
    /// The discs' names, for the player (`Disc 2`).
    disc_names: Vec<String>,
    /// The disc in the drive, or going in once the lid closes.
    current: usize,
    /// Frames until the lid closes on a changed disc; 0 while it's shut.
    lid_open: u32,
    /// The region letter of the disc's license: A, E or I.
    region: u8,
    card: Option<Vec<u8>>,
    /// The pad starts analog (the `analog` setting).
    analog: bool,
    /// A multitap in each port (the `multitap` setting).
    taps: [bool; 2],
    /// The CPU runs on the recompiler (the `recompiler` setting).
    recompiler: bool,
    /// The hardware renderer's scale, 0 for the software picture (the
    /// `resolution` setting).
    resolution: u32,
    /// How the hardware renderer dithers (the `dithering` setting).
    colors: Colors,
    /// PGXP's textures in perspective (the `perspective` setting).
    perspective: bool,
    /// The hardware renderer draws corners where the GTE projected them
    /// (the `pgxp` setting).
    pgxp: bool,
    /// What frames left for the hardware renderer.
    video: Option<Frame>,
    machine: Option<Psx>,
    fb: Framebuffer,
    /// New pictures the game has shown ([`System::game_frames`]).
    pictures: u64,
    /// Fractions of an audio sample owed from frames before.
    samples_owed: f64,
}

impl PlayStation {
    pub fn new(disc: Box<dyn Disc>) -> Self {
        Self::with_discs(vec![disc], vec!["Disc 1".into()], 0)
    }

    /// A game on several discs, named `names`, starting with `first`.
    pub fn with_discs(discs: Vec<Box<dyn Disc>>, names: Vec<String>, first: usize) -> Self {
        let mut discs: Vec<Option<Box<dyn Disc>>> = discs.into_iter().map(Some).collect();
        let region = match discs[first].as_mut() {
            Some(d) => disc_region(d.as_mut()),
            None => b'A',
        };
        Self {
            bios: [None, None, None],
            discs,
            disc_names: names,
            current: first,
            lid_open: 0,
            region,
            card: None,
            analog: false,
            taps: [false; 2],
            recompiler: true,
            resolution: 0,
            colors: Colors::Console,
            perspective: true,
            pgxp: false,
            video: None,
            machine: None,
            fb: Framebuffer::new(320, 240),
            pictures: 0,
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
        // Where there's no recompiler for the processor, the interpreter
        // runs.
        let _ = psx.use_recompiler(self.recompiler);
        psx.bus.cdrom.insert(self.discs[self.current].take());
        psx.bus.sio.insert_card(0, self.card.as_deref());
        psx.bus.sio.pads[0].analog = self.analog;
        psx.bus.sio.start_analog = self.analog;
        psx.bus.sio.taps_in = self.taps;
        self.machine = Some(psx);
        self.record();
    }

    /// The software GPU records what it draws while the hardware renderer
    /// is on, from all of VRAM.
    fn record(&mut self) {
        if let Some(psx) = &mut self.machine {
            psx.bus.gpu.recording = (self.resolution > 0).then(|| Recording { draws: Vec::new(), full: true });
            psx.set_pgxp(self.pgxp && self.resolution > 0);
            psx.bus.perspective = self.perspective;
        }
        if self.resolution == 0 {
            self.video = None;
        }
    }
}

impl System for PlayStation {
    fn info(&self) -> SystemInfo {
        let pal = self.machine.as_ref().is_some_and(|psx| psx.bus.gpu.display_mode & 1 << 3 != 0);
        // Four players a multitap, one a port without.
        let players = self.taps.iter().map(|&t| if t { 4 } else { 1 }).sum();
        SystemInfo { frame_rate: if pal { crate::FRAME_RATE_PAL } else { INFO.frame_rate }, players, ..INFO }
    }

    fn uses_left_stick(&self) -> bool {
        true
    }

    fn run_frame(&mut self, input: &InputState) {
        self.run_frame_with(&[Some(*input)]);
    }

    /// Port 1's player, then the others: port 2's, or with multitaps, each
    /// of their slots in turn.
    fn run_frame_with(&mut self, inputs: &[Option<InputState>]) {
        if self.machine.is_none() {
            self.start();
        }
        if let Some(psx) = &mut self.machine {
            psx.bus.sio.set_inputs(inputs);
            psx.run_frame();
            psx.bus.gpu.display(&mut self.fb);
            self.pictures += psx.bus.gpu.take_new_picture() as u64;
            if self.lid_open > 0 {
                self.lid_open -= 1;
                if self.lid_open == 0 {
                    psx.bus.cdrom.insert(self.discs[self.current].take());
                }
            }
        }
    }

    fn game_frames(&self) -> Option<u64> {
        Some(self.pictures)
    }

    fn discs(&self) -> Vec<String> {
        if self.disc_names.len() > 1 { self.disc_names.clone() } else { Vec::new() }
    }

    fn current_disc(&self) -> usize {
        self.current
    }

    /// The lid opens, the disc comes out, and a second later it closes on
    /// disc `i`, as a player would swap them.
    fn change_disc(&mut self, i: usize) -> Result<(), String> {
        if i >= self.discs.len() {
            return Err(format!("there's no disc {}", i + 1));
        }
        let Some(psx) = &mut self.machine else {
            self.current = i;
            return Ok(());
        };
        if self.lid_open == 0 {
            self.discs[self.current] = psx.bus.cdrom.take();
        }
        self.current = i;
        self.lid_open = LID_OPEN_FRAMES;
        Ok(())
    }

    fn framebuffer(&self) -> &Framebuffer {
        &self.fb
    }

    fn hardware_video(&mut self) -> Option<&mut dyn std::any::Any> {
        let gpu = &mut self.machine.as_mut()?.bus.gpu;
        let display = gpu.display_info();
        let rec = gpu.recording.as_mut()?;
        let frame = self.video.get_or_insert_with(|| Frame { recording: Recording::default(), vram: Vec::new(), display, scale: 0, colors: Colors::Console, perspective: true, wants_vram: true });
        frame.recording.draws.append(&mut rec.draws);
        frame.recording.full |= std::mem::take(&mut rec.full);
        // VRAM goes along only when the renderer starts over from it.
        frame.vram.clear();
        if frame.recording.full || frame.wants_vram || frame.scale != self.resolution {
            frame.vram.extend_from_slice(&gpu.vram);
        }
        frame.display = display;
        frame.colors = self.colors;
        frame.perspective = self.perspective;
        frame.scale = self.resolution;
        Some(frame)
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
            w.u8(self.current as u8);
            w.u32(self.lid_open);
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
        let (current, lid_open) = (r.u8()? as usize, r.u32()?);
        if current >= self.discs.len() {
            return Err(StateError::UnexpectedEof);
        }
        if self.machine.is_none() {
            self.start();
        }
        let Some(psx) = &mut self.machine else {
            return Err(StateError::NotYet);
        };
        psx.take(r)?;
        // The renderer starts over from the state's VRAM.
        if let Some(rec) = &mut psx.bus.gpu.recording {
            rec.draws.clear();
            rec.full = true;
        }
        // The drive gets the disc the state's had: none while its lid is
        // open.
        if let Some(d) = psx.bus.cdrom.swap_disc(None) {
            self.discs[self.current] = Some(d);
        }
        (self.current, self.lid_open) = (current, lid_open);
        if lid_open == 0 {
            psx.bus.cdrom.swap_disc(self.discs[current].take());
        }
        Ok(())
    }

    fn reset(&mut self) {
        if let Some(mut psx) = self.machine.take() {
            self.card = Some(
                psx.bus.sio.cards[0]
                    .as_deref()
                    .map_or_else(|| vec![0; CARD_SIZE], |c| c.to_vec()),
            );
            if let Some(d) = psx.bus.cdrom.take() {
                self.discs[self.current] = Some(d);
            }
        }
        self.lid_open = 0;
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
            let pad = &psx.bus.sio.pads[0];
            if pad.small_motor { 1.0 } else { pad.large_motor as f32 / 255.0 }
        })
    }

    fn settings(&self) -> &'static [SettingDef] {
        SETTINGS
    }

    fn apply_setting(&mut self, key: &str, value: &str) -> Result<(), String> {
        match key {
            "analog" => {
                self.analog = value == "true";
                if let Some(psx) = &mut self.machine {
                    psx.bus.sio.start_analog = self.analog;
                }
                Ok(())
            }
            // Plugged in or out while the game runs, as on a console.
            "multitap" => {
                self.taps = match value {
                    "1" => [true, false],
                    "2" => [false, true],
                    "both" => [true, true],
                    _ => [false, false],
                };
                if let Some(psx) = &mut self.machine {
                    psx.bus.sio.taps_in = self.taps;
                }
                Ok(())
            }
            // The machine is the same either way, so it can change while
            // the game runs.
            "recompiler" => {
                self.recompiler = value == "true";
                if let Some(psx) = &mut self.machine {
                    let _ = psx.use_recompiler(self.recompiler);
                }
                Ok(())
            }
            // Only the picture changes, so it can change while the game runs.
            "pgxp" => {
                self.pgxp = value == "true";
                if let Some(psx) = &mut self.machine {
                    psx.set_pgxp(self.pgxp && self.resolution > 0);
                }
                Ok(())
            }
            "perspective" => {
                self.perspective = value == "true";
                if let Some(psx) = &mut self.machine {
                    psx.bus.perspective = self.perspective;
                }
                Ok(())
            }
            "dithering" => {
                self.colors = match value {
                    "fine" => Colors::Fine,
                    "off" => Colors::True,
                    _ => Colors::Console,
                };
                Ok(())
            }
            "resolution" => {
                let scale = if value == "software" { 0 } else { value.parse::<u32>().map_err(|_| format!("resolution {value:?}"))?.clamp(1, 9) };
                if scale != self.resolution {
                    self.resolution = scale;
                    self.record();
                }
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
            Some(psx) => vec![
                format!("pc {:08x}", psx.cpu.pc),
                if psx.jit.is_some() { "CPU: recompiler".into() } else { "CPU: interpreter".into() },
            ],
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
        let mut ps = PlayStation::with_discs(vec![Box::new(Blank), Box::new(Blank)], vec!["Disc 1".into(), "Disc 2".into()], 0);
        ps.load_bios("scph5501.bin", &bios).unwrap();
        ps
    }

    fn in_drive(ps: &mut PlayStation) -> bool {
        let psx = ps.machine.as_mut().unwrap();
        let d = psx.bus.cdrom.swap_disc(None);
        let there = d.is_some();
        psx.bus.cdrom.swap_disc(d);
        there
    }

    #[test]
    fn changing_discs_opens_the_lid_for_a_second() {
        let mut ps = machine();
        let none = InputState::default();
        ps.run_frame(&none);
        ps.change_disc(1).unwrap();
        assert!(!in_drive(&mut ps), "the lid is open");
        // A state taken now has the lid open, and loads so.
        let open = state(&ps);
        for _ in 0..LID_OPEN_FRAMES {
            ps.run_frame(&none);
        }
        assert!(in_drive(&mut ps) && ps.current_disc() == 1);
        ps.load_state(&mut StateReader::new(&open)).unwrap();
        assert!(!in_drive(&mut ps));
        for _ in 0..LID_OPEN_FRAMES {
            ps.run_frame(&none);
        }
        assert!(in_drive(&mut ps));
        assert_eq!(ps.discs.iter().filter(|d| d.is_some()).count(), 1, "the other disc is out");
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
