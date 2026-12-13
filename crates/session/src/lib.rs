//! The emulation session shared by every frontend.
//!
//! A frontend (desktop SDL3 app, Android app, a future GUI) supplies a
//! window, an audio device and raw input codes. This crate does everything
//! else: pacing, audio rate control, input mapping, hotkeys, save states,
//! rewind, battery saves, screenshots and configuration.

pub mod config;
pub mod input;
pub mod nav;
pub mod rewind;
pub mod session;
pub mod storage;
pub mod timing;

pub use config::{ButtonNames, Config, FpsCounter, Layout, LibraryView, Profile, Scaling, SearchKeyboard, SystemIcons, ThemeChoice};
pub use input::{Action, HotkeyEvent, InputMapper, default_bindings};
pub use nav::{NavAction, NavInput};
pub use session::{Notice, SLOT_COUNT, Session, SlotInfo, Status, bios_roots, find_bios};
pub use storage::{GameFiles, Moved, Paths, Slot, move_game_data};
