//! The emulation session shared by every frontend.
//!
//! A frontend (desktop SDL3 app, Android app, a future GUI) supplies a
//! window, an audio device and raw input codes. This crate does everything
//! else: pacing, audio rate control, input mapping, hotkeys, save states,
//! rewind, battery saves, screenshots and configuration.

pub mod cheats;
pub mod config;
pub mod input;
pub mod nav;
pub mod players;
pub mod recording;
pub mod rewind;
pub mod session;
pub mod storage;
pub mod stored;
pub mod timing;

pub use cheats::Cheat;
pub use config::{Aspect, ButtonNames, Config, FpsCounter, LibraryView, Profile, Scaling, SearchKeyboard, SystemIcons, ThemeChoice};
pub use input::{Action, HotkeyEvent, InputMapper, default_bindings, game_buttons_first};
pub use nav::{NavAction, NavInput};
pub use players::{Player, Players};
pub use recording::Recording;
pub use session::{Movie, Notice, SLOT_COUNT, Seat, Session, SlotInfo, Status, bios_roots, find_bios, find_firmware};
pub use storage::{FirmwareFile, FirmwareSource, GameFiles, Moved, Paths, Slot, move_dirs, move_game_data};
