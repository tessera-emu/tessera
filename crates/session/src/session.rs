//! The emulation session: one loaded game plus everything around it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use tessera_core::{Framebuffer, InputState, RamPatch, StateReader, StateWriter, System, SystemInfo};
use tessera_loader::{Loaded, LoadedPair};
use tessera_platform::AudioOutput;

use crate::cheats::{self, Cheat};
use crate::config::Config;
use crate::input::Action;
use crate::recording::{self, Frame, Playback, Recording};
use crate::rewind::RewindBuffer;
use crate::storage::{self, GameFiles, Paths, Shared, Slot};
use crate::timing::{AudioResampler, FramePacer};

pub const SLOT_COUNT: u8 = 10;

/// A numbered save slot, as the pause menu shows it.
#[derive(Debug, Clone, Default)]
pub struct SlotInfo {
    /// When it was saved; `None` if the slot is empty.
    pub saved: Option<std::time::SystemTime>,
    /// The game's picture when it was saved.
    pub thumbnail: Option<PathBuf>,
}

/// How often (in emulated frames) battery RAM is checked for changes.
const BATTERY_CHECK_INTERVAL: u32 = 60;
/// Time budget per update when fast-forwarding without a speed cap.
const UNCAPPED_BUDGET: Duration = Duration::from_millis(14);

/// What the session is currently doing, for display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Running,
    Paused,
    FastForward,
    Rewinding,
}

/// A short message for the user ("Saved to slot 3"). Frontends show these as
/// toasts; they're also logged.
#[derive(Debug, Clone)]
pub struct Notice {
    pub text: String,
    pub at: Instant,
}

/// What the session is recording or playing back, in seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Movie {
    Recording { at: u32 },
    Playing { at: u32, of: u32 },
}

enum MovieState {
    Recording { rec: Recording, path: PathBuf },
    /// `back` is the machine as it was before, put back at the end.
    Playing { play: Box<Playback>, back: Vec<u8> },
}

/// One side of a link cable: whose it is, and the machine's state to start
/// from, if not where they left the game.
pub struct Seat {
    pub paths: Paths,
    pub config: Config,
    pub state: Option<Vec<u8>>,
}

/// A machine past the first of those linked: its game, and its player's
/// files.
struct Partner {
    files: GameFiles,
    paths: Paths,
    auto_resume: bool,
    last_battery: Option<Vec<u8>>,
    kept: Kept,
}

/// A game's own two files, as they were last here.
#[derive(Default)]
struct Kept {
    save: Shared,
    left_off: Shared,
}

impl Kept {
    fn at(files: &GameFiles, paths: &Paths) -> Self {
        Self { save: Shared::at(&files.battery(paths)), left_off: Shared::at(&files.state(paths, Slot::Auto)) }
    }
}

pub struct Session {
    system: Box<dyn System>,
    info: SystemInfo,
    title: String,
    files: GameFiles,
    /// Names the states, pictures and recordings: the game's, or a linked
    /// pair's own, which are no use to either game alone.
    shared_files: GameFiles,
    paths: Paths,
    config: Config,
    /// The machines past the first, when games are linked.
    partners: Vec<Partner>,
    /// The other players' buttons for the next frame, from the second on:
    /// the linked partner's, or those at the system's other controllers.
    /// `None`: no one there.
    others: Vec<Option<InputState>>,

    paused: bool,
    frame_advance: bool,
    ff_held: bool,
    ff_toggled: bool,
    rewinding: bool,
    slot: u8,

    pacer: FramePacer,
    /// The display's refresh rate, if known, for locking emulation to it.
    display_hz: Option<f64>,
    resampler: Option<AudioResampler>,
    samples: Vec<f32>,
    rewind: RewindBuffer,
    frames_since_rewind: u32,
    /// Frames emulated so far, rewound ones included.
    frames_run: u64,

    last_battery: Option<Vec<u8>>,
    kept: Kept,
    frames_since_battery_check: u32,
    /// The Tessera folder couldn't be used any more: see
    /// [`Session::left_folder`].
    left_folder: bool,

    cheats: Vec<Cheat>,
    /// Why the cheat file couldn't be read: it's left alone then.
    cheats_broken: Option<String>,
    /// The memory cheats in effect: region, offset and bytes, written
    /// before every frame.
    ram_patches: Vec<(&'static str, usize, Vec<u8>)>,

    /// The game's CRC-32.
    game_crc: u32,
    movie: Option<MovieState>,
    /// A playback reached its end since [`Session::take_playback_ended`].
    playback_ended: bool,

    notices: Vec<Notice>,
}

impl Session {
    /// Start a session for a loaded game: apply per-system settings, restore
    /// the battery save, and resume from the auto-save if enabled.
    pub fn new(loaded: Loaded, paths: Paths, config: Config) -> Self {
        let Loaded { mut system, title, file, kind } = loaded;
        let files = GameFiles::new(kind.game_system(&file).id, &file.name);
        set_up(system.as_mut(), &files, &config, &paths);
        let title = if title.is_empty() { files.name().to_string() } else { title };
        let game_crc = tessera_loader::crc32(&file.data);
        let mut session = Self::with(system, title, files, game_crc, paths, config);
        session.load_battery();
        session.kept = Kept::at(&session.files, &session.paths);
        session.load_cheats();
        let left_off = session.files.state(&session.paths, Slot::Auto);
        if session.config.general.auto_resume && left_off.exists() {
            match session.load_from(Slot::Auto) {
                Ok(()) => session.notify("Resumed where you left off"),
                Err(e) => {
                    session.notify(format!("Could not resume: {e}"));
                    keep_unreadable(&left_off);
                }
            }
        }
        session
    }

    /// Start games joined by a link cable, a seat for each, each game on
    /// from its player's save (or where they left it, or the state given).
    ///
    /// Ending it leaves each game where they all got to, for its player to
    /// carry on alone: a trade stays made. See [`Session::shutdown`].
    ///
    /// # Panics
    /// With fewer than two games, or not a seat for each.
    pub fn linked(pair: LoadedPair, seats: Vec<Seat>) -> Self {
        let LoadedPair { mut system, files: games, kind } = pair;
        assert!(games.len() >= 2 && games.len() == seats.len(), "a seat for each of two games or more");
        let all: Vec<GameFiles> = games.iter().map(|g| GameFiles::new(kind.game_system(g).id, &g.name)).collect();
        let mut warnings = Vec::new();
        for (i, (files, seat)) in all.iter().zip(&seats).enumerate() {
            let Some(machine) = system.machine_mut(i) else { continue };
            set_up(machine, files, &seat.config, &seat.paths);
            // No cartridge: nothing of its player's to go on from.
            if games[i].data.is_empty() {
                continue;
            }
            if let Err(e) = carry_on(machine, files, seat) {
                warnings.push(format!("{}: {e}", files.name()));
            }
        }
        let empty: Vec<bool> = games.iter().map(|g| g.data.is_empty()).collect();
        // In the first game's system's folder.
        let names: Vec<&str> = all.iter().enumerate().map(|(i, f)| if i == 0 { &f.key } else { f.name() }).collect();
        let shared = GameFiles { key: names.join(" + ") };
        let game_crc = tessera_loader::crc32(&games[0].data);
        let mut sides = all.into_iter().zip(seats);
        let (files, mine) = sides.next().expect("two games or more");
        let mut session = Self::with(system, files.name().to_string(), files, game_crc, mine.paths, mine.config);
        session.shared_files = shared;
        session.last_battery = session.machine(0).battery_save();
        session.kept = Kept::at(&session.files, &session.paths);
        for (i, (files, seat)) in sides.enumerate() {
            let last_battery = session.machine(i + 1).battery_save();
            // Nor is where a game sent down the cable got to kept: it
            // couldn't go on without the one that sent it.
            let auto_resume = seat.config.general.auto_resume && !empty[i + 1];
            let kept = Kept::at(&files, &seat.paths);
            session.partners.push(Partner { files, paths: seat.paths, auto_resume, last_battery, kept });
        }
        session.load_cheats();
        warnings.into_iter().for_each(|w| session.notify(w));
        session
    }

    fn with(
        system: Box<dyn System>,
        title: String,
        files: GameFiles,
        game_crc: u32,
        paths: Paths,
        config: Config,
    ) -> Self {
        let info = system.info();

        let rewind_capacity = if config.emulation.rewind_seconds == 0 {
            0
        } else {
            (config.emulation.rewind_seconds as f64 * info.frame_rate / config.emulation.rewind_interval.max(1) as f64)
                as usize
        };

        Self {
            title,
            system,
            info,
            shared_files: files.clone(),
            files,
            paths,
            partners: Vec::new(),
            others: Vec::new(),
            paused: false,
            frame_advance: false,
            ff_held: false,
            ff_toggled: false,
            rewinding: false,
            slot: 1,
            pacer: FramePacer::default(),
            display_hz: None,
            resampler: None,
            samples: Vec::new(),
            rewind: RewindBuffer::new(rewind_capacity),
            frames_since_rewind: 0,
            frames_run: 0,
            last_battery: None,
            kept: Kept::default(),
            frames_since_battery_check: 0,
            left_folder: false,
            cheats: Vec::new(),
            cheats_broken: None,
            ram_patches: Vec::new(),
            game_crc,
            movie: None,
            playback_ended: false,
            notices: Vec::new(),
            config,
        }
    }

    // ----- accessors ----------------------------------------------------------

    /// The game's system and name, in the config's `[games]` and as save
    /// files have it ([`GameFiles::key`]).
    pub fn game(&self) -> &str {
        &self.files.key
    }

    /// Change one of the system's settings while it runs.
    pub fn apply_setting(&mut self, key: &str, value: &str) -> Result<(), String> {
        let def = self.system.settings().iter().find(|d| d.key == key).ok_or_else(|| format!("unknown setting {key:?}"))?;
        def.validate(value)?;
        // Most settings only change the picture. One that changes the
        // machine (its model) ends a recording, which couldn't follow it.
        let before = self.movie.is_some().then(|| recording::checksum(self.system()));
        let result = self.system.apply_setting(key, value);
        if before.is_some_and(|b| b != recording::checksum(self.system())) {
            self.stop_movie();
        }
        // How many can play: the PlayStation's multitaps.
        self.info.players = self.system.info().players;
        result
    }

    /// Whether two games are joined by a link cable.
    pub fn is_linked(&self) -> bool {
        !self.partners.is_empty()
    }

    /// The other players' buttons, from the second on, for the frames to
    /// come; `None` for a place no one plays.
    pub fn set_other_inputs(&mut self, inputs: Vec<Option<InputState>>) {
        self.others = inputs;
    }

    /// The `i`th machine of a linked pair, or the one there is.
    fn machine(&self, i: usize) -> &dyn System {
        self.system.machine(i).unwrap_or(self.system.as_ref())
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn info(&self) -> &SystemInfo {
        &self.info
    }

    pub fn framebuffer(&self) -> &Framebuffer {
        self.system.framebuffer()
    }

    pub fn system(&self) -> &dyn System {
        self.system.as_ref()
    }

    /// What the system's frames left for its hardware renderer
    /// ([`System::hardware_video`]); it changes nothing in the game.
    pub fn hardware_video(&mut self) -> Option<&mut dyn std::any::Any> {
        self.system.hardware_video()
    }

    /// Frames emulated so far: the frame rate is how fast this grows.
    pub fn frames_run(&self) -> u64 {
        self.frames_run
    }

    pub fn slot(&self) -> u8 {
        self.slot
    }

    pub fn status(&self) -> Status {
        if self.rewinding {
            Status::Rewinding
        } else if self.paused {
            Status::Paused
        } else if self.fast_forwarding() {
            Status::FastForward
        } else {
            Status::Running
        }
    }

    /// What goes in the slot of the game's cartridge, if it has one
    /// ([`System::slot`]).
    pub fn cartridge_slot(&self) -> Option<&'static str> {
        self.system.slot()
    }

    /// What the game can't start without and doesn't have, if anything
    /// ([`System::missing_firmware`]): a session to drop, not to play.
    pub fn missing_firmware(&self) -> Option<&'static str> {
        self.system.missing_firmware()
    }

    /// Notices raised since the last call.
    pub fn take_notices(&mut self) -> Vec<Notice> {
        std::mem::take(&mut self.notices)
    }

    fn notify(&mut self, text: impl Into<String>) {
        let text = text.into();
        log::info!("{text}");
        self.notices.push(Notice { text, at: Instant::now() });
    }

    /// Whether fast-forward is held or toggled on.
    pub fn fast_forwarding(&self) -> bool {
        self.ff_held || self.ff_toggled
    }

    // ----- running --------------------------------------------------------------

    /// Tell the session how fast the display refreshes (`None`: unknown or
    /// variable). When the rate is the system's frame rate or a multiple of
    /// it, emulation locks to the display: one frame per refresh, none
    /// repeated (see [`FramePacer`]).
    pub fn set_display_rate(&mut self, hz: Option<f64>) {
        // Log when pacing changes mode: unknown, timed, or locked (n per frame).
        let mode = hz.map(|hz| crate::timing::refreshes_per_frame(hz, self.info.frame_rate));
        if self.display_hz.map(|old| crate::timing::refreshes_per_frame(old, self.info.frame_rate)) != mode {
            match (hz, mode.flatten()) {
                (Some(hz), Some(n)) => log::info!("pacing: locked to the {hz:.2} Hz display ({n} refresh(es) per frame)"),
                (Some(hz), None) => log::info!("pacing: {hz:.2} Hz display, timed to {:.4} fps", self.info.frame_rate),
                (None, _) => log::info!("pacing: display rate unknown, timed"),
            }
        }
        self.display_hz = hz;
    }

    fn frames_due(&mut self, elapsed: Duration, speed: f64) -> u32 {
        let fps = self.info.frame_rate;
        match self.display_hz {
            Some(hz) => self.pacer.frames_due_on_display(elapsed, hz, fps, speed),
            None => self.pacer.frames_due(elapsed, fps, speed),
        }
    }

    /// Advance emulation by `elapsed` host time. Call once per host frame
    /// (per display refresh, for display locking). Returns true if a new
    /// frame was produced.
    pub fn update(&mut self, elapsed: Duration, input: &InputState, audio: &mut dyn AudioOutput) -> bool {
        if self.rewinding {
            return self.step_rewind(elapsed);
        }
        if self.paused {
            if std::mem::take(&mut self.frame_advance) {
                self.run_frame(input, None);
                return true;
            }
            return false;
        }

        let ff = self.fast_forwarding();
        let speed = if ff { self.config.emulation.fast_forward_speed } else { 1 };

        if ff && speed == 0 {
            let start = Instant::now();
            loop {
                self.run_frame(input, None);
                if self.paused || start.elapsed() >= UNCAPPED_BUDGET {
                    break;
                }
            }
            return true;
        }

        let due = self.frames_due(elapsed, speed as f64);
        for _ in 0..due {
            // Audio is muted while fast-forwarding.
            self.run_frame(input, if ff { None } else { Some(&mut *audio) });
            // A playback's end pauses.
            if self.paused {
                break;
            }
        }
        due > 0
    }

    fn run_frame(&mut self, input: &InputState, audio: Option<&mut dyn AudioOutput>) {
        let playing = matches!(self.movie, Some(MovieState::Playing { .. }));
        let input = match &mut self.movie {
            None => *input,
            Some(MovieState::Recording { rec, .. }) => {
                let frame = Frame::of(input);
                rec.push(frame);
                frame.input()
            }
            Some(MovieState::Playing { play, .. }) => match play.advance() {
                Some(input) => input,
                None => return self.end_playback(),
            },
        };
        self.run_system(&input);
        self.frames_run += 1;
        // A PlayStation's frame rate is the standard its GPU is set to,
        // NTSC or PAL, which the BIOS or the game picks as it starts.
        // A Genesis's sound goes by the same crystal.
        let now = self.system.info();
        if now.frame_rate != self.info.frame_rate {
            log::info!("frame rate now {:.4} fps", now.frame_rate);
            self.info.frame_rate = now.frame_rate;
        }
        if now.audio_sample_rate != self.info.audio_sample_rate {
            self.info.audio_sample_rate = now.audio_sample_rate;
            self.resampler = None;
        }
        let strayed = match &mut self.movie {
            Some(MovieState::Recording { rec, .. }) => {
                rec.check(self.system.as_ref());
                false
            }
            Some(MovieState::Playing { play, .. }) => play.check(self.system.as_ref()),
            None => false,
        };
        if strayed {
            self.notify("This recording no longer plays back exactly");
        }

        self.samples.clear();
        self.system.drain_audio(&mut self.samples);
        if let Some(audio) = audio {
            let rate = audio.sample_rate();
            let target = (self.config.audio.latency_ms as usize * rate as usize / 1000).max(1);
            let fill = audio.buffered_frames() as f64 / target as f64;
            let resampler =
                self.resampler.get_or_insert_with(|| AudioResampler::new(self.info.audio_sample_rate, rate));
            let out = resampler.process(&self.samples, fill, self.config.audio.volume.clamp(0.0, 1.0));
            audio.queue(out);
        }

        // A playback isn't the player's game: nothing of it is kept.
        if playing {
            return;
        }
        self.frames_since_rewind += 1;
        if self.frames_since_rewind >= self.config.emulation.rewind_interval.max(1) {
            self.frames_since_rewind = 0;
            let mut w = StateWriter::reusing(self.rewind.take_spare());
            self.system.save_state(&mut w);
            self.rewind.push(w.into_bytes());
        }

        self.frames_since_battery_check += 1;
        if self.frames_since_battery_check >= BATTERY_CHECK_INTERVAL {
            self.frames_since_battery_check = 0;
            self.flush_battery();
        }
    }

    /// Run one frame, with the memory cheats in effect.
    fn run_system(&mut self, input: &InputState) {
        for (region, offset, bytes) in &self.ram_patches {
            self.system.write_memory(region, *offset, bytes);
        }
        let mut inputs = Vec::with_capacity(1 + self.others.len());
        inputs.push(Some(*input));
        inputs.extend_from_slice(&self.others);
        self.system.run_frame_with(&inputs);
    }

    /// Rewind plays back captured states at the native frame rate.
    fn step_rewind(&mut self, elapsed: Duration) -> bool {
        let due = self.frames_due(elapsed, 1.0);
        let mut changed = false;
        for _ in 0..due {
            // Keep the oldest state so releasing rewind resumes from it.
            if self.rewind.len() <= 1 {
                break;
            }
            self.rewind.pop();
            if let Some(prev) = self.rewind.peek() {
                if let Err(e) = self.system.load_state(&mut StateReader::new(prev)) {
                    log::error!("rewind: {e}");
                    self.rewind.clear();
                    break;
                }
                changed = true;
            }
        }
        changed
    }

    // ----- hotkeys --------------------------------------------------------------

    /// Handle a hotkey press or release. Returns true if the user asked to quit.
    pub fn hotkey(&mut self, action: Action, pressed: bool) -> bool {
        match (action, pressed) {
            (Action::FastForward, p) => self.ff_held = p,
            (Action::Rewind, p) => self.set_rewinding(p),
            (_, false) => {}
            (Action::Pause, true) => self.toggle_pause(),
            (Action::FrameAdvance, true) => {
                self.paused = true;
                self.frame_advance = true;
            }
            (Action::FastForwardToggle, true) => {
                self.ff_toggled = !self.ff_toggled;
                self.pacer.reset();
            }
            (Action::Reset, true) => self.reset(),
            (Action::SaveState, true) => { self.save_slot(self.slot); }
            (Action::LoadState, true) => { self.load_slot(self.slot); }
            (Action::NextSlot, true) => self.select_slot(self.slot % SLOT_COUNT + 1),
            (Action::PrevSlot, true) => self.select_slot((self.slot + SLOT_COUNT - 2) % SLOT_COUNT + 1),
            (Action::Screenshot, true) => self.screenshot(),
            (Action::Quit, true) => return true,
            _ => {}
        }
        false
    }

    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        self.pacer.reset();
        self.notify(if self.paused { "Paused" } else { "Resumed" });
    }

    /// Use changed audio settings (volume, latency) from the next frame.
    pub fn set_audio(&mut self, audio: crate::config::Audio) {
        self.config.audio = audio;
    }

    /// How many states rewind is keeping, and the memory they take.
    pub fn rewind_memory(&self) -> (usize, usize) {
        (self.rewind.len(), self.rewind.memory_bytes())
    }

    /// Whether the game is running backwards.
    pub fn rewinding(&self) -> bool {
        self.rewinding
    }

    pub fn set_rewinding(&mut self, on: bool) {
        if on && self.movie_blocks("rewind") {
            return;
        }
        if on && self.rewind.len() <= 1 {
            if self.config.emulation.rewind_seconds == 0 {
                self.notify("Rewind is disabled in settings");
            }
            return;
        }
        self.rewinding = on;
        self.pacer.reset();
    }

    /// Put in disc `i` of a game on several discs ([`System::discs`]).
    pub fn change_disc(&mut self, i: usize) {
        if self.movie_blocks("change discs") {
            return;
        }
        match self.system.change_disc(i) {
            Ok(()) => self.notify(format!("{} in", self.system.discs().get(i).map_or("Disc", String::as_str))),
            Err(e) => self.notify(e),
        }
    }

    pub fn reset(&mut self) {
        if self.movie_blocks("reset") {
            return;
        }
        self.system.soft_reset();
        self.rewind.clear();
        self.notify("Reset");
    }

    pub fn select_slot(&mut self, slot: u8) {
        self.slot = slot.clamp(1, SLOT_COUNT);
        let used = self.shared_files.state(&self.paths, Slot::Numbered(self.slot)).exists();
        self.notify(format!("Slot {}{}", self.slot, if used { "" } else { " (empty)" }));
    }

    // ----- save states ----------------------------------------------------------

    /// Save to `slot`, which becomes the current slot. True if it worked.
    pub fn save_slot(&mut self, slot: u8) -> bool {
        if matches!(self.movie, Some(MovieState::Playing { .. })) && self.movie_blocks("save") {
            return false;
        }
        self.slot = slot.clamp(1, SLOT_COUNT);
        match self.save_to(Slot::Numbered(self.slot)) {
            Ok(()) => { self.notify(format!("Saved to slot {}", self.slot)); true }
            Err(e) => { self.notify(format!("Save failed: {e}")); false }
        }
    }

    /// Load from `slot`, which becomes the current slot. True if it worked.
    pub fn load_slot(&mut self, slot: u8) -> bool {
        if self.movie_blocks("load a state") {
            return false;
        }
        self.slot = slot.clamp(1, SLOT_COUNT);
        match self.load_from(Slot::Numbered(self.slot)) {
            Ok(()) => { self.notify(format!("Loaded slot {}", self.slot)); true }
            Err(e) => { self.notify(format!("Load failed: {e}")); false }
        }
    }

    /// What's in `slot`: when it was saved and its picture, if it's used.
    pub fn slot_info(&self, slot: u8) -> SlotInfo {
        let state = self.shared_files.state(&self.paths, Slot::Numbered(slot));
        let thumbnail = self.shared_files.thumbnail(&self.paths, Slot::Numbered(slot));
        SlotInfo {
            saved: std::fs::metadata(state).and_then(|m| m.modified()).ok(),
            thumbnail: thumbnail.exists().then_some(thumbnail),
        }
    }

    fn save_to(&mut self, slot: Slot) -> Result<(), String> {
        self.keep(|s| {
            let (state, picture) = state_files(s.system.as_ref());
            storage::write_atomic(&s.shared_files.state(&s.paths, slot), &state).map_err(|e| e.to_string())?;
            write_picture(&s.shared_files.thumbnail(&s.paths, slot), picture);
            Ok(())
        })
    }

    fn load_from(&mut self, slot: Slot) -> Result<(), String> {
        let path = self.shared_files.state(&self.paths, slot);
        let file = std::fs::read(&path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => "slot is empty".to_string(),
            _ => e.to_string(),
        })?;
        let state = storage::unwrap_state(self.info.id, &file)?;

        // Systems only commit after parsing succeeds (see
        // `System::load_state`), so a bad file can't corrupt the running game.
        self.system.load_state(&mut StateReader::new(state)).map_err(|e| e.to_string())?;
        self.rewind.clear();
        self.pacer.reset();
        Ok(())
    }

    // ----- a Tessera folder that goes away -------------------------------------------

    /// Whether the Tessera folder went away during the game, which is saved
    /// on the device since.
    pub fn left_folder(&self) -> bool {
        self.left_folder
    }

    /// Notice whether it has: for a game that's paused, and writes nothing.
    pub fn check_folder(&mut self) {
        if self.paths.gone() {
            self.leave_folder();
        }
    }

    /// Write something, on the device if the Tessera folder has gone or
    /// can't be written in.
    fn keep<T>(&mut self, write: impl Fn(&mut Self) -> Result<T, String>) -> Result<T, String> {
        self.check_folder();
        match write(self) {
            Err(e) if self.leave_folder() => {
                log::warn!("saving on the device: {e}");
                write(self)
            }
            done => done,
        }
    }

    /// Go on with the device's own files. False if they're the ones in use.
    fn leave_folder(&mut self) -> bool {
        let Some(away) = self.paths.away.take() else { return false };
        self.paths = Paths { firmware: self.paths.firmware.take(), ..*away };
        // Not what's on the device yet, if anything is.
        (self.last_battery, self.kept) = Default::default();
        for p in &mut self.partners {
            if let Some(away) = p.paths.away.take() {
                p.paths = *away;
                (p.last_battery, p.kept) = Default::default();
            }
        }
        if let Some(MovieState::Recording { path, .. }) = &mut self.movie {
            *path = self.shared_files.next_recording(&self.paths);
        }
        self.left_folder = true;
        self.notify("Your Tessera folder can't be reached: saving on this device until it's back");
        true
    }

    // ----- battery saves ----------------------------------------------------------

    fn load_battery(&mut self) {
        let path = self.files.battery(&self.paths);
        match std::fs::read(&path) {
            Ok(data) => match self.system.load_battery_save(&data) {
                Ok(()) => log::info!("loaded {}", path.display()),
                Err(e) => self.notify(format!("Could not load save file: {e}")),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => self.notify(format!("Could not read save file: {e}")),
        }
        self.last_battery = self.system.battery_save();
    }

    /// Write the battery save if it changed since the last write.
    pub fn flush_battery(&mut self) {
        if matches!(self.movie, Some(MovieState::Playing { .. })) {
            return;
        }
        match self.keep(Self::write_batteries) {
            // Their resume states follow at once: an older one would undo a
            // trade if this never got to end properly.
            Ok(true) if self.is_linked() => self.save_resume_states(),
            Ok(_) => {}
            Err(e) => self.notify(format!("Could not write save file: {e}")),
        }
    }

    /// Whether any had changed.
    fn write_batteries(&mut self) -> Result<bool, String> {
        let mut result = Ok(false);
        let mut others = false;
        if let Some(data) = self.machine(0).battery_save() {
            result = write_battery(data, &self.files.battery(&self.paths), &mut self.last_battery, &mut self.kept.save, &mut others);
        }
        for i in 0..self.partners.len() {
            let Some(data) = self.machine(i + 1).battery_save() else { continue };
            let p = &mut self.partners[i];
            let wrote = write_battery(data, &p.files.battery(&p.paths), &mut p.last_battery, &mut p.kept.save, &mut others);
            result = result.and_then(|mine| Ok(mine | wrote?));
        }
        self.tell_kept(others, "save");
        result.map_err(|e| e.to_string())
    }

    /// Say that another device's file was kept, if it was.
    fn tell_kept(&mut self, others: bool, what: &str) {
        // What an earlier game left on the device isn't another device's.
        if others && !self.left_folder {
            self.notify(format!("Another device changed this game's {what}: that one is kept as .bak"));
        }
    }

    // ----- cheats -----------------------------------------------------------------

    fn load_cheats(&mut self) {
        match cheats::read(&self.files.cheats(&self.paths)) {
            Ok(cheats) => self.cheats = cheats,
            Err(e) => {
                self.notify(format!("Could not read the cheat file: {e}"));
                self.cheats_broken = Some(e);
            }
        }
        self.apply_cheats();
        match self.cheats_on() {
            0 => {}
            1 => self.notify("1 cheat on"),
            n => self.notify(format!("{n} cheats on")),
        }
    }

    pub fn cheats(&self) -> &[Cheat] {
        &self.cheats
    }

    /// How many cheats are in effect.
    pub fn cheats_on(&self) -> usize {
        self.cheats.iter().filter(|c| c.on && self.check_cheat(&c.code).is_ok()).count()
    }

    /// Whether this game's system can use `code` (or codes, joined with
    /// `+`), or what's wrong with it.
    pub fn check_cheat(&self, code: &str) -> Result<(), String> {
        let cheat = Cheat::new("", code);
        if cheat.codes().next().is_none() {
            return Err("There's no code".into());
        }
        // Memory cheats one by one; the system's own lines together.
        let mut lines = Vec::new();
        for c in cheat.codes() {
            match RamPatch::parse(c) {
                Some(patch) => {
                    let patch = patch?;
                    patch.place(self.system()).ok_or_else(|| format!("{:X} isn't in this game's memory", patch.addr))?;
                }
                None => lines.push(c),
            }
        }
        if lines.is_empty() { Ok(()) } else { self.system.check_cheat_lines(&lines) }
    }

    /// Add a cheat, turned on.
    pub fn add_cheat(&mut self, name: &str, code: &str) -> Result<(), String> {
        self.check_cheat(code)?;
        self.change_cheats(|cheats| cheats.push(Cheat::new(name, code)))
    }

    pub fn set_cheat(&mut self, i: usize, on: bool) -> Result<(), String> {
        let cheat = self.cheats.get(i).ok_or("no such cheat")?;
        if on {
            self.check_cheat(&cheat.code)?;
        }
        self.change_cheats(|cheats| cheats[i].on = on)
    }

    pub fn remove_cheat(&mut self, i: usize) -> Result<(), String> {
        if i >= self.cheats.len() {
            return Err("no such cheat".into());
        }
        self.change_cheats(|cheats| {
            cheats.remove(i);
        })
    }

    /// Change the cheats, keeping the change only if the file can be
    /// written, and put them in effect.
    fn change_cheats(&mut self, change: impl FnOnce(&mut Vec<Cheat>)) -> Result<(), String> {
        if let Some(e) = &self.cheats_broken {
            return Err(format!("Could not read the cheat file: {e}"));
        }
        if self.movie.is_some() {
            return Err("Stop the recording first to change cheats".into());
        }
        let mut cheats = self.cheats.clone();
        change(&mut cheats);
        self.keep(|s| storage::write_atomic(&s.files.cheats(&s.paths), cheats::format(&cheats).as_bytes()).map_err(|e| e.to_string()))
            .map_err(|e| format!("Could not write the cheat file: {e}"))?;
        self.cheats = cheats;
        self.apply_cheats();
        Ok(())
    }

    /// Put the cheats that are on in effect, without those this system
    /// can't use.
    fn apply_cheats(&mut self) {
        self.apply_codes(&self.codes_on());
    }

    /// The codes of the cheats that are on and that this system can use:
    /// each memory cheat, and each cheat's other lines joined with `+`,
    /// so the lines that belong together stay together.
    fn codes_on(&self) -> Vec<String> {
        let mut codes = Vec::new();
        for cheat in self.cheats.iter().filter(|c| c.on) {
            match self.check_cheat(&cheat.code) {
                Ok(()) => {
                    let (memory, lines): (Vec<_>, Vec<_>) = cheat.codes().partition(|c| RamPatch::parse(c).is_some());
                    codes.extend(memory.into_iter().map(str::to_string));
                    if !lines.is_empty() {
                        codes.push(lines.join("+"));
                    }
                }
                Err(e) => log::warn!("cheat {:?}: {e}", cheat.name),
            }
        }
        codes
    }

    /// Put these codes in effect, and no others.
    fn apply_codes(&mut self, all: &[String]) {
        let (mut patches, mut groups) = (Vec::new(), Vec::new());
        for code in all {
            match RamPatch::parse(code) {
                Some(Ok(p)) => patches.extend(p.place(self.system()).map(|(region, at)| (region, at, p.bytes))),
                _ => groups.push(code.split('+').map(str::to_string).collect::<Vec<_>>()),
            }
        }
        self.ram_patches = patches;
        if let Err(e) = self.system.set_cheat_groups(&groups) {
            log::warn!("cheats: {e}");
        }
    }

    // ----- recordings -------------------------------------------------------------

    /// What's being recorded or played back.
    pub fn movie(&self) -> Option<Movie> {
        let seconds = |frames: u32| (f64::from(frames) / self.info.frame_rate) as u32;
        Some(match self.movie.as_ref()? {
            MovieState::Recording { rec, .. } => Movie::Recording { at: seconds(rec.frames()) },
            MovieState::Playing { play, .. } => {
                Movie::Playing { at: seconds(play.played()), of: seconds(play.recording().frames()) }
            }
        })
    }

    /// The game's recordings, oldest first, with their numbers.
    pub fn recordings(&self) -> Vec<(u32, PathBuf)> {
        self.files.recordings(&self.paths)
    }

    /// Record play from here on, until [`Session::stop_movie`].
    pub fn record(&mut self) -> Result<(), String> {
        if self.movie.is_some() {
            return Err("Stop the recording first".into());
        }
        if self.is_linked() {
            return Err("linked games can't be recorded yet".into());
        }
        let state = self.state();
        // Start from the saved state, as a playback will.
        self.load_as_saved(&state)?;
        let rec = Recording::new(self.info.id, self.game_crc, self.codes_on(), state);
        let path = self.files.next_recording(&self.paths);
        self.movie = Some(MovieState::Recording { rec, path });
        log::info!("recording");
        Ok(())
    }

    /// Play a recording of this game back. The game waits as it was, and
    /// comes back at the end: none of the playback is saved.
    pub fn play(&mut self, rec: Recording) -> Result<(), String> {
        if self.movie.is_some() {
            return Err("Stop the recording first".into());
        }
        if rec.system != self.info.id || rec.game != self.game_crc {
            return Err("It's of another game, or another version of this one".into());
        }
        self.flush_battery();
        let back = self.state();
        if let Err(e) = self.load_as_saved(&rec.state) {
            self.load_as_saved(&back)?;
            return Err(e);
        }
        self.apply_codes(&rec.cheats);
        self.rewinding = false;
        self.playback_ended = false;
        self.movie = Some(MovieState::Playing { play: Box::new(Playback::new(rec)), back });
        self.pacer.reset();
        Ok(())
    }

    /// Stop recording, keeping what was recorded, or stop playing back.
    pub fn stop_movie(&mut self) {
        match self.movie {
            Some(MovieState::Recording { .. }) => {
                let kept = self.keep(|s| s.keep_recording());
                self.movie = None;
                match kept {
                    Ok(()) => self.notify("Recording saved"),
                    Err(e) => self.notify(format!("Recording failed: {e}")),
                }
            }
            Some(MovieState::Playing { .. }) => self.put_back(),
            None => {}
        }
    }

    /// Whether a playback has come to its end since the last call. The game
    /// is paused then, back where it was.
    pub fn take_playback_ended(&mut self) -> bool {
        std::mem::take(&mut self.playback_ended)
    }

    /// Write the recording so far to its file.
    fn keep_recording(&self) -> Result<(), String> {
        match &self.movie {
            Some(MovieState::Recording { rec, path }) if rec.frames() > 0 => {
                storage::write_atomic(path, &rec.to_bytes()).map_err(|e| e.to_string())
            }
            _ => Ok(()),
        }
    }

    fn end_playback(&mut self) {
        self.put_back();
        self.paused = true;
        self.playback_ended = true;
        self.notify("The recording is over");
    }

    /// End a playback: the machine as it was before it, and its cheats.
    fn put_back(&mut self) {
        let Some(MovieState::Playing { back, .. }) = self.movie.take() else { return };
        self.apply_cheats();
        // A state has no picture: run a frame to draw it, then go back.
        let result = self.load_as_saved(&back).and_then(|()| {
            self.run_system(&InputState::default());
            // Its clock, if it has one, catches up on the time since.
            self.system.load_state(&mut StateReader::new(&back)).map_err(|e| e.to_string())
        });
        self.samples.clear();
        self.system.drain_audio(&mut self.samples);
        if let Err(e) = result {
            log::error!("after the recording: {e}");
        }
        self.pacer.reset();
    }

    /// While recording or playing back, say that `what` has to wait.
    fn movie_blocks(&mut self, what: &str) -> bool {
        let blocks = self.movie.is_some();
        if blocks {
            self.notify(format!("Stop the recording first to {what}"));
        }
        blocks
    }

    fn state(&self) -> Vec<u8> {
        let mut w = StateWriter::new();
        self.system.save_state(&mut w);
        w.into_bytes()
    }

    fn load_as_saved(&mut self, state: &[u8]) -> Result<(), String> {
        self.system.load_state_as_saved(&mut StateReader::new(state)).map_err(|e| e.to_string())
    }

    // ----- screenshots ------------------------------------------------------------

    pub fn screenshot(&mut self) {
        let result = self.keep(|s| {
            let path = s.shared_files.next_screenshot(&s.paths);
            let png = storage::encode_png(s.system.framebuffer()).map_err(|e| e.to_string())?;
            storage::write_atomic(&path, &png).map_err(|e| e.to_string())?;
            Ok(path)
        });
        match result {
            Ok(path) => self.notify(format!("Screenshot saved: {}", path.display())),
            Err(e) => self.notify(format!("Screenshot failed: {e}")),
        }
    }

    /// Persist everything: battery RAM and the resume state. Call before
    /// exit, and whenever the process may be killed (an Android app leaving
    /// the screen). Safe to call more than once.
    pub fn shutdown(&mut self) {
        // A playback ends; a recording goes on, if the app does.
        if matches!(self.movie, Some(MovieState::Playing { .. })) {
            self.put_back();
        }
        if let Err(e) = self.keep(|s| s.keep_recording()) {
            log::error!("saving the recording failed: {e}");
        }
        self.flush_battery();
        self.save_resume_states();
    }

    /// Each game's state for its player to resume: one, or a linked pair's
    /// two, each where the pair got to.
    fn save_resume_states(&mut self) {
        if let Err(e) = self.keep(Self::write_resume_states) {
            log::error!("auto-save failed: {e}");
        }
    }

    fn write_resume_states(&mut self) -> Result<(), String> {
        let mut result = Ok(false);
        if self.config.general.auto_resume {
            let (state, picture) = state_files(self.machine(0));
            result = write_left_off(&self.files, &self.paths, &state, picture, &mut self.kept.left_off);
        }
        for i in 0..self.partners.len() {
            if self.partners[i].auto_resume {
                let (state, picture) = state_files(self.machine(i + 1));
                let p = &mut self.partners[i];
                let wrote = write_left_off(&p.files, &p.paths, &state, picture, &mut p.kept.left_off);
                result = result.and_then(|others| Ok(others | wrote?));
            }
        }
        let others = result?;
        self.tell_kept(others, "place to resume from");
        Ok(())
    }

    /// The first machine's state, for its player to carry on alone with.
    pub fn own_state(&self) -> Vec<u8> {
        let mut w = StateWriter::new();
        self.machine(0).save_state(&mut w);
        w.into_bytes()
    }

    /// Carry on from [`Session::own_state`].
    pub fn resume_from(&mut self, state: &[u8]) -> Result<(), String> {
        self.system.load_state(&mut StateReader::new(state)).map_err(|e| e.to_string())
    }
}

/// Give a machine its player's settings for the game, and their firmware.
fn set_up(system: &mut dyn System, files: &GameFiles, config: &Config, paths: &Paths) {
    let id = system.info().id;
    for (key, value) in &config.game_settings(id, &files.key) {
        let valid = system.settings().iter().find(|d| d.key == key).map(|d| d.validate(value));
        match valid {
            Some(Ok(())) => {
                if let Err(e) = system.apply_setting(key, value) {
                    log::warn!("[systems.{id}] {key}: {e}");
                }
            }
            Some(Err(e)) => log::warn!("[systems.{id}] {e}"),
            // The app's own: the shader and its parameters.
            // And what the app puts in the cartridge's slot.
            None if key == "shader" || key.starts_with("shader.") || key == crate::config::SLOT => {}
            None => log::warn!("[systems.{id}] unknown setting {key:?}"),
        }
    }
    load_bios(system, id, &BiosFolders::new(config, paths), paths);
}

/// Put a machine where its player is in the game: the state given, or else
/// their save, and where they left off if they resume.
fn carry_on(machine: &mut dyn System, files: &GameFiles, seat: &Seat) -> Result<(), String> {
    let id = machine.info().id;
    match std::fs::read(files.battery(&seat.paths)) {
        Ok(data) => machine.load_battery_save(&data).map_err(|e| format!("Could not load save file: {e}"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("Could not read save file: {e}")),
    }
    let mut resume = |state: &[u8]| machine.load_state(&mut StateReader::new(state)).map_err(|e| e.to_string());
    if let Some(state) = &seat.state {
        return resume(state).map_err(|e| format!("Could not resume: {e}"));
    }
    let left_off = files.state(&seat.paths, Slot::Auto);
    let Some(file) = Some(()).filter(|()| seat.config.general.auto_resume).and_then(|()| std::fs::read(&left_off).ok())
    else {
        return Ok(());
    };
    storage::unwrap_state(id, &file).and_then(resume).map_err(|e| {
        keep_unreadable(&left_off);
        format!("Could not resume: {e}")
    })
}

/// Keep a resume state that couldn't be loaded from being written over when
/// the game is left: a version of Tessera that reads it could still use it.
fn keep_unreadable(left_off: &Path) {
    match storage::set_aside(left_off) {
        Ok(aside) => log::warn!("kept the state that couldn't be resumed as {}", aside.display()),
        Err(e) => log::error!("couldn't keep {} aside, so leaving the game writes over it: {e}", left_off.display()),
    }
}

/// Write a save if it isn't `last`, which it becomes. True if it did, and
/// `others` is set if it was another device's that was there.
fn write_battery(data: Vec<u8>, path: &Path, last: &mut Option<Vec<u8>>, kept: &mut Shared, others: &mut bool) -> std::io::Result<bool> {
    let changed = last.as_ref() != Some(&data);
    if changed {
        *others |= kept.write(path, &data)?;
        log::debug!("wrote {}", path.display());
        *last = Some(data);
    }
    Ok(changed)
}

/// A machine's state and picture, as they go in their files.
fn state_files(system: &dyn System) -> (Vec<u8>, Result<Vec<u8>, String>) {
    let mut w = StateWriter::new();
    system.save_state(&mut w);
    let state = storage::wrap_state(system.info().id, &w.into_bytes());
    (state, storage::encode_png(system.framebuffer()).map_err(|e| e.to_string()))
}

fn write_picture(path: &Path, picture: Result<Vec<u8>, String>) {
    if let Err(e) = picture.and_then(|png| storage::write_atomic(path, &png).map_err(|e| e.to_string())) {
        log::warn!("thumbnail: {e}");
    }
}

/// Write where a game is left. True if another device's was there.
fn write_left_off(files: &GameFiles, paths: &Paths, state: &[u8], picture: Result<Vec<u8>, String>, kept: &mut Shared) -> Result<bool, String> {
    let others = kept.write(&files.state(paths, Slot::Auto), state).map_err(|e| e.to_string())?;
    write_picture(&files.thumbnail(paths, Slot::Auto), picture);
    Ok(others)
}

/// A folder firmware is looked for in, listed the first time that's needed
/// and only then: a collection can have thousands of folders, on a network.
#[derive(Debug)]
struct BiosFolder {
    path: PathBuf,
    listed: OnceLock<Listed>,
}

/// A folder's files by name in lower case, and its folders in order.
type Listed = (HashMap<String, Vec<PathBuf>>, Vec<BiosFolder>);

impl BiosFolder {
    fn new(path: PathBuf) -> BiosFolder {
        BiosFolder { path, listed: OnceLock::new() }
    }

    fn listed(&self) -> &Listed {
        self.listed.get_or_init(|| {
            let mut entries: Vec<_> = std::fs::read_dir(&self.path).into_iter().flatten().flatten().collect();
            entries.sort_by_key(|e| e.file_name());
            let (mut files, mut dirs) = (HashMap::<_, Vec<_>>::new(), Vec::new());
            for e in entries {
                // The listing says which it is; only a link has to be followed.
                let Ok(kind) = e.file_type() else { continue };
                let path = e.path();
                if kind.is_dir() || (kind.is_symlink() && path.is_dir()) {
                    dirs.push(BiosFolder::new(path));
                } else {
                    files.entry(e.file_name().to_string_lossy().to_ascii_lowercase()).or_default().push(path);
                }
            }
            (files, dirs)
        })
    }

    /// List these, several at a time: on a network that's nearly all waiting.
    fn list(folders: &[&BiosFolder]) {
        let next = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..folders.len().min(16) {
                s.spawn(|| {
                    while let Some(f) = folders.get(next.fetch_add(1, Ordering::Relaxed)) {
                        f.listed();
                    }
                });
            }
        });
    }

    /// Every folder up to two levels down, in order.
    fn below(&self) -> &[BiosFolder] {
        let inside = &self.listed().1;
        if inside.iter().any(|f| f.listed.get().is_none()) {
            BiosFolder::list(&inside.iter().collect::<Vec<_>>());
            BiosFolder::list(&inside.iter().flat_map(|f| &f.listed().1).collect::<Vec<_>>());
        }
        inside
    }

    /// The folders to search under this root, best first: the one named for
    /// the system, the root, then every folder up to two levels deep (sorted,
    /// so the choice is stable). Collections are organized every way
    /// imaginable ("Nintendo - Gameboy", "gb", flat), so names decide, not
    /// folder layout.
    fn search<'a>(&'a self, system_id: &'a str) -> impl Iterator<Item = &'a BiosFolder> {
        let own = move |f: &&BiosFolder| f.path.file_name().is_some_and(|n| n.eq_ignore_ascii_case(system_id));
        let first = std::iter::once_with(move || self.listed().1.iter().find(own)).flatten();
        let rest = std::iter::once_with(|| self.below()).flatten();
        let rest = rest.flat_map(move |f| Some(f).filter(|f| !own(f)).into_iter().chain(&f.listed().1));
        first.chain(std::iter::once(self)).chain(rest)
    }
}

/// The folders firmware is looked for in, each listed once however many files
/// are asked for. What's put in them later isn't seen: make another.
#[derive(Debug)]
pub struct BiosFolders {
    roots: Vec<BiosFolder>,
    /// What [`BiosFolders::find`] answered, by system and name.
    found: RefCell<HashMap<(String, &'static str), Option<PathBuf>>>,
}

impl BiosFolders {
    pub fn new(config: &Config, paths: &Paths) -> BiosFolders {
        let roots = bios_roots(config, paths).into_iter().map(BiosFolder::new).collect();
        BiosFolders { roots, found: RefCell::default() }
    }

    /// The files under one of `bios`'s names, best first.
    fn named<'a>(&'a self, bios: &'static tessera_core::BiosFile, system_id: &'a str) -> impl Iterator<Item = &'a PathBuf> {
        let names: Vec<String> = std::iter::once(bios.file_name).chain(bios.alt_names.iter().copied()).map(str::to_ascii_lowercase).collect();
        self.roots.iter().flat_map(move |r| r.search(system_id)).flat_map(move |dir| {
            let files = &dir.listed().0;
            names.iter().filter_map(|n| files.get(n)).flatten().collect::<Vec<_>>()
        })
    }

    /// Where `bios` is: the first file under one of its names with the right
    /// size.
    fn find(&self, bios: &'static tessera_core::BiosFile, system_id: &str) -> Option<PathBuf> {
        let look = || {
            self.named(bios, system_id)
                // A size of 0 means any size (a picture, say).
                .find(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && (bios.size == 0 || m.len() == bios.size as u64)))
                .cloned()
        };
        self.found.borrow_mut().entry((system_id.to_string(), bios.file_name)).or_insert_with(look).clone()
    }
}

/// Where `bios` is, as people know the place: in the folders paths reach
/// ([`bios_roots`]), or else in those that are read another way
/// ([`FirmwareSource`]).
pub fn find_firmware(bios: &'static tessera_core::BiosFile, system_id: &str, folders: &BiosFolders, paths: &Paths) -> Option<String> {
    folders
        .find(bios, system_id)
        .map(|p| p.display().to_string())
        .or_else(|| elsewhere(bios, paths).into_iter().next().map(|f| f.shown))
}

/// The files that could be `bios` in the folders no path reaches: under one
/// of its names, and its size if that's known. Its own name comes first.
fn elsewhere(bios: &tessera_core::BiosFile, paths: &Paths) -> Vec<storage::FirmwareFile> {
    let Some(source) = &paths.firmware else {
        return Vec::new();
    };
    std::iter::once(bios.file_name)
        .chain(bios.alt_names.iter().copied())
        .flat_map(|name| source.find(name))
        .filter(|f| bios.size == 0 || f.size == 0 || f.size == bios.size as u64)
        .collect()
}

/// The firmware folders a session searches: the config's, then Tessera's own,
/// then for each game folder a `bios` folder in it, where ES-DE has it beside
/// the systems', or beside it, as handhelds' cards have `ROMs` and `BIOS`
/// side by side; or the game folder itself, if it's named so.
pub fn bios_roots(config: &Config, paths: &Paths) -> Vec<PathBuf> {
    let mut roots = if paths.bios_listed { Vec::new() } else { config.paths.bios.clone() };
    roots.push(paths.bios.clone());
    roots.extend(paths.portable.as_ref().map(|dir| dir.join("bios")));
    if paths.bios_listed {
        return roots;
    }
    let names = ["bios", "BIOS", "Bios"];
    let named = |dir: &Path| names.iter().map(|n| dir.join(n)).find(|p| p.is_dir());
    for r in &config.paths.roms {
        let is_bios = r.file_name().is_some_and(|n| names.iter().any(|b| n.eq_ignore_ascii_case(b)));
        let found = [is_bios.then(|| r.clone()), named(r), r.parent().and_then(named)];
        roots.extend(found.into_iter().flatten().filter(|p| !roots.contains(p)).collect::<Vec<_>>());
    }
    roots
}

/// Install every firmware file the system lists, from the first matching
/// file in `folders` that the system accepts. A file under a known name with
/// the wrong size or contents is skipped with a warning, and the search
/// continues, and goes on to the folders no path reaches ([`elsewhere`]).
fn load_bios(system: &mut dyn System, system_id: &str, folders: &BiosFolders, paths: &Paths) {
    for bios in system.bios_files() {
        let mut found = false;
        for path in folders.named(bios, system_id) {
            match std::fs::read(path).map_err(|e| e.to_string()).and_then(|d| system.load_bios(bios.file_name, &d)) {
                Ok(()) => {
                    log::info!("firmware: {}", path.display());
                    found = true;
                    break;
                }
                Err(e) => log::warn!("skipping {}: {e}", path.display()),
            }
        }
        if !found {
            for file in elsewhere(bios, paths) {
                let Some(source) = &paths.firmware else { break };
                match source.read(&file).map_err(|e| e.to_string()).and_then(|d| system.load_bios(bios.file_name, &d)) {
                    Ok(()) => {
                        log::info!("firmware: {}", file.shown);
                        found = true;
                        break;
                    }
                    Err(e) => log::warn!("skipping {}: {e}", file.shown),
                }
            }
        }
        if !found && bios.required {
            log::error!("missing required firmware {} ({})", bios.file_name, bios.description);
        }
    }
}
