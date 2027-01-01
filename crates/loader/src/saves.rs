//! RetroArch's cores for each system, and converting saves to and from
//! theirs.

use tessera_core::CoreSave;
use tessera_gb::retroarch as gb;
use tessera_gba::retroarch as gba;
use tessera_mastersystem::retroarch as mastersystem;
use tessera_megadrive::retroarch as megadrive;
use tessera_pcengine::retroarch as pcengine;
use tessera_psx::retroarch as psx;
use tessera_nes::retroarch as nes;
use tessera_snes::retroarch as snes;

use crate::SystemKind;

/// A RetroArch core, for one system: a core that plays several (mGBA) is
/// one of these for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Core {
    GameBoy(gb::Core),
    PlayStation(psx::Core),
    Nes(nes::Core),
    Gba(gba::Core),
    Snes(snes::Core),
    Megadrive(megadrive::Core),
    /// The Genesis's core that keeps a Sega CD's memory as a save.
    SegaCd(megadrive::Core),
    /// The Genesis's cores, for the Master System and the Game Gear.
    MasterSystem(megadrive::Core),
    PcEngine(pcengine::Core),
}

impl Core {
    /// The core's name, which RetroArch also names its saves folder after.
    pub fn name(self) -> &'static str {
        match self {
            Core::GameBoy(c) => c.name(),
            Core::PlayStation(c) => c.name(),
            Core::Nes(c) => c.name(),
            Core::Gba(c) => c.name(),
            Core::Snes(c) => c.name(),
            Core::Megadrive(c) | Core::SegaCd(c) | Core::MasterSystem(c) => c.name(),
            Core::PcEngine(c) => c.name(),
        }
    }

    /// Every core's name, once each.
    pub fn names() -> Vec<&'static str> {
        let mut names = Vec::new();
        for core in SystemKind::ALL.into_iter().flat_map(SystemKind::cores) {
            if !names.contains(&core.name()) {
                names.push(core.name());
            }
        }
        names
    }

    /// The core's name as it's written, from `name` in any case.
    pub fn named(name: &str) -> Option<&'static str> {
        Self::names().into_iter().find(|n| n.eq_ignore_ascii_case(name.trim()))
    }

    /// Tessera's save `sav` of the game in `rom`, as this core keeps it.
    /// Also says what didn't come across.
    pub fn export(self, rom: Vec<u8>, sav: &[u8], now: u64) -> Result<(CoreSave, Vec<String>), String> {
        match self {
            Core::GameBoy(c) => gb::export(rom, sav, c, now),
            Core::PlayStation(_) => psx::export(sav),
            Core::Nes(_) => Ok((nes::export(sav), Vec::new())),
            Core::Gba(c) => Ok((gba::export(sav, c), Vec::new())),
            Core::Snes(c) => Ok((snes::export(c, sav), Vec::new())),
            Core::Megadrive(_) => Ok((megadrive::export(sav), Vec::new())),
            Core::SegaCd(_) => Ok((megadrive::export_cd(sav), vec!["the memory cartridge's saves stay here".to_string()])),
            Core::MasterSystem(_) => Ok((mastersystem::export(sav), Vec::new())),
            Core::PcEngine(_) => Ok(pcengine::export(sav)),
        }
    }

    /// This core's save of the game in `rom`, as Tessera keeps it. Also
    /// says what didn't come across.
    pub fn import(self, rom: Vec<u8>, save: &CoreSave, now: u64) -> Result<(Vec<u8>, Vec<String>), String> {
        match self {
            Core::GameBoy(c) => gb::import(rom, save, c, now),
            Core::PlayStation(_) => psx::import(save),
            Core::Nes(_) => Ok((nes::import(save), Vec::new())),
            Core::Gba(_) => gba::import(&rom, save),
            Core::Snes(c) => Ok((snes::import(c, save), Vec::new())),
            Core::Megadrive(_) => Ok((megadrive::import(save), Vec::new())),
            Core::SegaCd(_) => Ok((megadrive::import_cd(save)?, Vec::new())),
            Core::MasterSystem(_) => Ok((mastersystem::import(save), Vec::new())),
            Core::PcEngine(_) => Ok((pcengine::import(save)?, Vec::new())),
        }
    }
}

impl SystemKind {
    /// The cores whose saves can be converted, the usual one first. Empty
    /// for a system whose saves can't be.
    pub fn cores(self) -> Vec<Core> {
        match self {
            SystemKind::GameBoy => gb::Core::ALL.into_iter().map(Core::GameBoy).collect(),
            SystemKind::PlayStation => psx::Core::ALL.into_iter().map(Core::PlayStation).collect(),
            SystemKind::Nes => nes::Core::ALL.into_iter().map(Core::Nes).collect(),
            SystemKind::Gba => gba::Core::ALL.into_iter().map(Core::Gba).collect(),
            SystemKind::Snes => snes::Core::ALL.into_iter().map(Core::Snes).collect(),
            SystemKind::Megadrive => megadrive::Core::ALL.into_iter().map(Core::Megadrive).collect(),
            // Genesis Plus GX keeps a Sega CD's memory in files of its own.
            SystemKind::SegaCd => vec![Core::SegaCd(megadrive::Core::PicoDrive)],
            // The Genesis's cores that play it: a cartridge's memory is the same.
            SystemKind::Sega32x => vec![Core::Megadrive(megadrive::Core::PicoDrive)],
            // No game of its keeps anything.
            SystemKind::Sg1000 => Vec::new(),
            SystemKind::MasterSystem | SystemKind::GameGear => [megadrive::Core::GenesisPlusGx, megadrive::Core::PicoDrive].map(Core::MasterSystem).to_vec(),
            SystemKind::PcEngine | SystemKind::PcEngineCd => pcengine::Core::ALL.into_iter().map(Core::PcEngine).collect(),
            // Geolith keeps the board's memory and the card in files of their own.
            SystemKind::NeoGeo | SystemKind::NeoGeoCd => Vec::new(),
        }
    }

    /// Its core named `name`, in any case.
    pub fn core(self, name: &str) -> Option<Core> {
        self.cores().into_iter().find(|c| c.name().eq_ignore_ascii_case(name.trim()))
    }

    /// Its cores whose clock file is `size` bytes long.
    pub fn cores_by_clock_size(self, size: usize) -> Vec<Core> {
        match self {
            SystemKind::GameBoy => gb::Core::by_clock_size(size).iter().copied().map(Core::GameBoy).collect(),
            SystemKind::PlayStation => Vec::new(),
            // No NES cartridge has a clock.
            SystemKind::Nes => Vec::new(),
            SystemKind::Gba => Vec::new(),
            SystemKind::Snes => Vec::new(),
            SystemKind::Megadrive => Vec::new(),
            SystemKind::SegaCd => Vec::new(),
            SystemKind::Sega32x => Vec::new(),
            SystemKind::Sg1000 => Vec::new(),
            SystemKind::MasterSystem | SystemKind::GameGear => Vec::new(),
            SystemKind::PcEngine | SystemKind::PcEngineCd => Vec::new(),
            SystemKind::NeoGeo | SystemKind::NeoGeoCd => Vec::new(),
        }
    }
}
