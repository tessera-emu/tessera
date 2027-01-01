//! Platform-agnostic emulation core.
//!
//! Nothing in this crate (or in any `systems/*` crate) may touch the OS:
//! no files, no windows, no threads, no clocks. Systems receive input and
//! produce video/audio through plain data types, which keeps them portable
//! to every frontend and lets them run headless in CI.
//!
//! Frontend features (save states, rewind, cheats, the debugger, settings
//! screens) are written against the [`System`] trait only, so every system
//! that implements it gets them for free.

pub mod bus;
pub mod cheats;
pub mod disc;
pub mod hash;
pub mod input;
pub mod memory;
pub mod retroarch;
pub mod scheduler;
pub mod settings;
pub mod state;
pub mod video;

pub use bus::Bus;
pub use cheats::{CheatFormat, RamPatch};
pub use disc::{Disc, DiscError, Track, TrackKind};
pub use input::{Button, Gun, InputState, Key};
pub use memory::MemoryRegion;
pub use retroarch::CoreSave;
pub use scheduler::Scheduler;
pub use settings::{SettingDef, SettingKind};
pub use state::{StateError, StateReader, StateWriter};
pub use video::Framebuffer;

/// Static facts about an emulated system, used by frontends to configure
/// timing, audio, scaling and input mapping before the first frame runs.
#[derive(Debug, Clone)]
pub struct SystemInfo {
    /// Short identifier, e.g. `"gb"`. Used in file names and config keys.
    pub id: &'static str,
    /// Human-readable name, e.g. `"Nintendo Game Boy"`.
    pub name: &'static str,
    /// Native refresh rate in frames per second.
    pub frame_rate: f64,
    /// Rate of the interleaved stereo samples produced by [`System::drain_audio`].
    pub audio_sample_rate: u32,
    /// Width ÷ height of one emulated pixel on the original display, which
    /// the Aspect ratio setting can change (1.0: square, or a system
    /// whose shape [`System::pixel_aspect`] gives frame by frame).
    pub pixel_aspect: f32,
    /// The abstract buttons this system uses, with the label printed on the
    /// original controller. Drives input-mapping UIs.
    pub buttons: &'static [(Button, &'static str)],
    /// How many can play at once: the controller ports, or more with the
    /// adapters the system's settings plug in (the PlayStation's
    /// multitaps). [`System::run_frame_with`] takes up to this many inputs.
    pub players: u8,
}

/// A complete emulated machine. Every console implements this.
pub trait System {
    fn info(&self) -> SystemInfo;

    /// Emulate until the next frame is complete.
    fn run_frame(&mut self, input: &InputState);

    /// [`System::run_frame`] for several players, each with their own
    /// input, in [`SystemInfo::players`]' order; `None` where no one plays
    /// (a controller port left empty). A system with one takes the first.
    fn run_frame_with(&mut self, inputs: &[Option<InputState>]) {
        self.run_frame(&inputs.first().copied().flatten().unwrap_or_default());
    }

    /// Whether a light gun is plugged in, or something else that goes by
    /// where the player points (a paddle, a tablet): the first player aims it
    /// ([`InputState::gun`]).
    fn light_gun(&self) -> bool {
        false
    }

    /// The keyboard the system has, in rows from the top, 64 keys at most;
    /// none for a console.
    fn keyboard(&self) -> &'static [&'static [Key]] {
        &[]
    }

    /// Whether the game shows where the player points itself, as with a
    /// mouse: a crosshair would be a second pointer.
    fn own_pointer(&self) -> bool {
        false
    }

    /// Whether the left stick does something of its own (a pad with sticks, a
    /// cartridge that's tilted). Otherwise it's the D-pad too
    /// ([`InputState::stick_as_dpad`]).
    fn uses_left_stick(&self) -> bool {
        false
    }

    /// The most recently completed frame.
    fn framebuffer(&self) -> &Framebuffer;

    /// When the system's settings have it draw on the GPU, what its frames
    /// since the last call left for its hardware renderer (the loader's
    /// `hardware_renderer` gives that, and draws the picture to show in
    /// place of [`System::framebuffer`]'s). `None`: the software picture.
    fn hardware_video(&mut self) -> Option<&mut dyn std::any::Any> {
        None
    }

    /// Width ÷ height of the frame's pixels on the original display. A system whose picture's size changes (the PlayStation's
    /// is always 4:3 on the TV, 256 to 640 pixels wide) works it out from
    /// the frame.
    fn pixel_aspect(&self) -> f32 {
        self.info().pixel_aspect
    }

    /// Move all audio generated since the last call into `out` as
    /// interleaved stereo `f32` samples in `[-1.0, 1.0]`.
    fn drain_audio(&mut self, out: &mut Vec<f32>);

    /// Serialize the full machine state.
    fn save_state(&self, w: &mut StateWriter);

    /// Restore state previously written by [`System::save_state`]. The
    /// picture may be left as it was until the next frame: leaving it out of
    /// the state keeps states, and rewinding, small.
    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError>;

    /// [`System::load_state`], with no time passed since the state was
    /// saved: a clock in the game goes on from where it was rather than
    /// catching up. A recording must start the same way every time.
    fn load_state_as_saved(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.load_state(r)
    }

    /// Reset as if the power button were cycled.
    fn reset(&mut self);

    /// Press the console's own Reset button, where it has one: memory is
    /// kept. The pause menu's Reset does this; without a button it's
    /// [`System::reset`].
    fn soft_reset(&mut self) {
        self.reset();
    }

    /// Lines about the machine for runs with no window: what it wrote to its
    /// serial port, say, or whether the CPU locked up.
    fn diagnostics(&self) -> Vec<String> {
        Vec::new()
    }

    // ----- several machines in one ------------------------------------------

    /// In a system of several linked machines, the `i`th: each has its own
    /// game, save, settings and firmware. `None` in a system that's one.
    fn machine(&self, _i: usize) -> Option<&dyn System> {
        None
    }

    fn machine_mut(&mut self, _i: usize) -> Option<&mut dyn System> {
        None
    }

    // ----- battery-backed saves ---------------------------------------------

    /// Contents of battery-backed storage (cartridge save RAM, RTC, memory
    /// card...), or `None` if this game has none. Frontends persist this to
    /// a `.sav` file whenever it changes.
    fn battery_save(&self) -> Option<Vec<u8>> {
        None
    }

    /// Restore battery-backed storage from a `.sav` file.
    fn load_battery_save(&mut self, _data: &[u8]) -> Result<(), String> {
        Err("this game has no battery-backed save".into())
    }

    // ----- memory access (cheats, debugger, achievements) -------------------

    /// Named memory regions exposed to tools.
    fn memory_regions(&self) -> Vec<MemoryRegion> {
        Vec::new()
    }

    /// Read bytes from a region without side effects. Returns false if the
    /// region doesn't exist or the range is out of bounds.
    fn read_memory(&self, _region: &str, _offset: usize, _buf: &mut [u8]) -> bool {
        false
    }

    /// Write bytes into a region. Returns false if the region doesn't exist,
    /// is read-only, or the range is out of bounds.
    fn write_memory(&mut self, _region: &str, _offset: usize, _data: &[u8]) -> bool {
        false
    }

    // ----- cheats ------------------------------------------------------------

    /// The code formats this system reads, besides the RAM patches every
    /// system has ([`RamPatch`]).
    fn cheat_formats(&self) -> &'static [CheatFormat] {
        &[]
    }

    /// Whether `code` is one this system can use, or what's wrong with it.
    fn check_cheat(&self, _code: &str) -> Result<(), String> {
        Err("This system has no cheat codes of its own".into())
    }

    /// Put these codes in effect in place of the ones before. They outlast
    /// a reset and aren't in save states. With a bad code, nothing changes.
    fn set_cheats(&mut self, codes: &[String]) -> Result<(), String> {
        codes.iter().try_for_each(|c| self.check_cheat(c))
    }

    /// Whether one cheat's lines are usable together. Where a line stands
    /// by itself, as on most systems, that is whether each is; a system
    /// whose lines lean on each other (a value on the line after, a
    /// condition over the next few, a cheat's own encryption) says so
    /// here.
    fn check_cheat_lines(&self, lines: &[&str]) -> Result<(), String> {
        lines.iter().try_for_each(|l| self.check_cheat(l))
    }

    /// [`System::set_cheats`], with each cheat's lines kept together.
    fn set_cheat_groups(&mut self, cheats: &[Vec<String>]) -> Result<(), String> {
        self.set_cheats(&cheats.concat())
    }

    // ----- per-system settings ----------------------------------------------

    /// Options this system offers. GUIs render settings pages from this.
    fn settings(&self) -> &'static [SettingDef] {
        &[]
    }

    /// Apply a setting by key. Values are strings so they round-trip through
    /// config files unchanged; see [`SettingKind`] for the expected format.
    fn apply_setting(&mut self, key: &str, _value: &str) -> Result<(), String> {
        Err(format!("unknown setting {key:?}"))
    }

    // ----- BIOS / firmware --------------------------------------------------

    /// Firmware files this system can use. Users supply them; frontends look
    /// for them by file name in the system's BIOS folder.
    fn bios_files(&self) -> &'static [BiosFile] {
        &[]
    }

    /// Install a firmware file listed by [`System::bios_files`]. Takes effect
    /// immediately (the system resets onto it).
    fn load_bios(&mut self, file_name: &str, _data: &[u8]) -> Result<(), String> {
        Err(format!("{file_name} is not a firmware file for this system"))
    }

    /// What the game can't start without and doesn't have, said for its
    /// player ("a PlayStation BIOS"); `None` when it can start. Asked once
    /// the firmware found is loaded.
    fn missing_firmware(&self) -> Option<&'static str> {
        None
    }

    // ----- a slot in the cartridge ------------------------------------------

    /// What goes in the slot the game's cartridge has for another, said
    /// for its player ("Memory pack"); `None` for a cartridge with no
    /// slot.
    fn slot(&self) -> Option<&'static str> {
        None
    }

    /// Put a file in that slot, or take out what is there, with the
    /// power off: the game starts again.
    fn set_slot(&mut self, _file: Option<&[u8]>) -> Result<(), String> {
        Err("this game's cartridge has no slot".into())
    }

    // ----- feedback -----------------------------------------------------------

    /// How many new pictures the game has shown so far, for a system whose
    /// games draw at their own rate (a PlayStation game at 30 or 20 a
    /// second while the console runs at 60): the FPS counter's "game".
    /// `None` where every frame is a new picture.
    fn game_frames(&self) -> Option<u64> {
        None
    }

    /// Controller rumble strength over the last frame, 0.0 to 1.0.
    fn rumble(&self) -> f32 {
        0.0
    }

    // ----- discs -------------------------------------------------------------

    /// A game on several discs: their names, for the player (`Disc 2`).
    /// Empty for one disc or a cartridge.
    fn discs(&self) -> Vec<String> {
        Vec::new()
    }

    /// Which of [`System::discs`] is in the drive.
    fn current_disc(&self) -> usize {
        0
    }

    /// Put disc `i` of [`System::discs`] in, as the player would: the
    /// lid opens, and closes on it a moment later.
    fn change_disc(&mut self, _i: usize) -> Result<(), String> {
        Err("this game has one disc".into())
    }
}

/// A firmware file a system can use.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BiosFile {
    /// Expected file name, e.g. `"dmg_boot.bin"`.
    pub file_name: &'static str,
    /// Other names the same file commonly goes by in BIOS collections.
    pub alt_names: &'static [&'static str],
    pub description: &'static str,
    /// Exact size in bytes; 0 for any size.
    pub size: usize,
    /// Whether games can't run without it.
    pub required: bool,
}
