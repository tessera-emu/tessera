//! What RetroArch's cores keep for a game, for moving saves to and from
//! them. Each system that can does the converting.

/// A game's save as RetroArch keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreSave {
    /// `<game>.srm`: what the cartridge or memory card keeps.
    pub srm: Vec<u8>,
    /// `<game>.rtc`: the clock, for games with one the core keeps.
    pub rtc: Option<Vec<u8>>,
    /// When the files were written (UNIX seconds), if known: for cores
    /// whose clock file doesn't say when it was right.
    pub written: Option<u64>,
}
