//! The systems a library sorts its games under, and what each is called.
//!
//! One emulator ([`SystemKind`]) can play several: the Game Boy core plays
//! Game Boy and Game Boy Color games, and a library keeps them apart.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::SystemKind;

/// A system games are for, as the library and the skins show it. Two are
/// the same if their `id`s are.
#[derive(Debug)]
pub struct GameSystem {
    /// Its ES-DE folder name (`gbc`), which its icon goes by too. What's
    /// kept in files is this, so the names can change.
    pub id: &'static str,
    /// The name shown ("Game Boy Color"), unless the player goes by its
    /// other one ([`GameSystem::shown_name`]). Skins look systems up by it.
    pub name: &'static str,
    /// The short code on badges ("GBC").
    pub code: &'static str,
    pub maker: &'static str,
    /// What plays its games.
    pub kind: SystemKind,
    /// The folder names that say games are for it, `id` among them, as
    /// [`folder_key`] has them: ES-DE's, and the names RetroArch playlists
    /// and No-Intro sets use.
    pub folders: &'static [&'static str],
}

impl PartialEq for GameSystem {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for GameSystem {}

pub static GAME_BOY: GameSystem = GameSystem {
    id: "gb",
    name: "Game Boy",
    code: "GB",
    maker: "Nintendo",
    kind: SystemKind::GameBoy,
    // Super Game Boy folders hold Game Boy games.
    folders: &["gb", "gameboy", "nintendogameboy", "sgb", "supergameboy"],
};

pub static GAME_BOY_COLOR: GameSystem = GameSystem {
    id: "gbc",
    name: "Game Boy Color",
    code: "GBC",
    maker: "Nintendo",
    kind: SystemKind::GameBoy,
    folders: &["gbc", "gameboycolor", "nintendogameboycolor"],
};

pub static PLAYSTATION: GameSystem = GameSystem {
    id: "psx",
    name: "PlayStation",
    code: "PS1",
    maker: "Sony",
    kind: SystemKind::PlayStation,
    folders: &["psx", "ps1", "playstation", "sonyplaystation"],
};

pub static NES: GameSystem = GameSystem {
    id: "nes",
    name: "NES",
    code: "NES",
    maker: "Nintendo",
    kind: SystemKind::Nes,
    folders: &["nes", "famicom", "nintendoentertainmentsystem", "nintendonintendoentertainmentsystem"],
};

/// The Famicom's disk drive: the NES core plays its disks.
pub static FAMICOM_DISK_SYSTEM: GameSystem = GameSystem {
    id: "fds",
    name: "Famicom Disk System",
    code: "FDS",
    maker: "Nintendo",
    kind: SystemKind::Nes,
    folders: &["fds", "famicomdisksystem", "nintendofamicomdisksystem", "nintendofamilycomputerdisksystem"],
};

pub static GAME_BOY_ADVANCE: GameSystem = GameSystem {
    id: "gba",
    name: "Game Boy Advance",
    code: "GBA",
    maker: "Nintendo",
    kind: SystemKind::Gba,
    folders: &["gba", "gameboyadvance", "nintendogameboyadvance"],
};

pub static SUPER_NINTENDO: GameSystem = GameSystem {
    id: "snes",
    name: "Super Nintendo",
    code: "SNES",
    maker: "Nintendo",
    kind: SystemKind::Snes,
    folders: &["snes", "sfc", "supernintendo", "superfamicom", "nintendosupernintendo", "nintendosnes", "nintendosuperfamicom", "supernintendoentertainmentsystem", "nintendosupernintendoentertainmentsystem"],
};

/// The Super Famicom's satellite receiver: the Super Nintendo core plays
/// what was kept of its downloads.
pub static SATELLAVIEW: GameSystem = GameSystem {
    id: "satellaview",
    name: "Satellaview",
    code: "BS-X",
    maker: "Nintendo",
    kind: SystemKind::Snes,
    folders: &["satellaview", "bsx", "nintendosatellaview"],
};

/// Sega's 16-bit console: the Genesis in North America, the Mega Drive
/// everywhere else.
pub static MEGA_DRIVE: GameSystem = GameSystem {
    id: "megadrive",
    name: "Genesis",
    code: "GEN",
    maker: "Sega",
    kind: SystemKind::Megadrive,
    folders: &["megadrive", "genesis", "megadrivejp", "segagenesis", "segamegadrive", "segamegadrivegenesis", "megadrivegenesis", "genesismegadrive"],
};

/// The Genesis's disc drive, the Mega-CD outside North America: a
/// console of its own here, as its games are.
pub static SEGA_CD: GameSystem = GameSystem {
    id: "segacd",
    name: "Sega CD",
    code: "SCD",
    maker: "Sega",
    kind: SystemKind::SegaCd,
    folders: &["segacd", "megacd", "megacdjp", "segamegacd", "segamegacdsegacd", "segacdmegacd", "megacdsegacd"],
};

/// The Genesis's other expansion, in the cartridge slot: a console of its
/// own here, as its games are.
pub static SEGA_32X: GameSystem = GameSystem {
    id: "sega32x",
    name: "32X",
    code: "32X",
    maker: "Sega",
    kind: SystemKind::Sega32x,
    folders: &["sega32x", "sega32xjp", "sega32xna", "32x", "segamegadrive32x", "segagenesis32x", "segasuper32x"],
};

/// Sega's first console.
pub static SG_1000: GameSystem = GameSystem {
    id: "sg-1000",
    name: "SG-1000",
    code: "SG",
    maker: "Sega",
    kind: SystemKind::Sg1000,
    folders: &["sg1000", "segasg1000"],
};

/// The console after it, in Japan first the Mark III.
pub static MASTER_SYSTEM: GameSystem = GameSystem {
    id: "mastersystem",
    name: "Master System",
    code: "SMS",
    maker: "Sega",
    kind: SystemKind::MasterSystem,
    folders: &["mastersystem", "sms", "markiii", "mark3", "segamastersystem", "segamarkiii", "segamastersystemmarkiii"],
};

pub static GAME_GEAR: GameSystem = GameSystem {
    id: "gamegear",
    name: "Game Gear",
    code: "GG",
    maker: "Sega",
    kind: SystemKind::GameGear,
    folders: &["gamegear", "gg", "segagamegear"],
};

/// NEC's console: the TurboGrafx-16 in North America, the PC Engine in
/// Japan. Its games are cards.
pub static TURBOGRAFX_16: GameSystem = GameSystem {
    id: "pcengine",
    name: "TurboGrafx-16",
    code: "TG16",
    maker: "NEC",
    kind: SystemKind::PcEngine,
    folders: &["pcengine", "tg16", "pce", "turbografx16", "turbografx", "necpcengine", "necturbografx16", "necpcengineturbografx16", "pcengineturbografx16", "turbografx16pcengine"],
};

/// The later model with two picture chips, and five games of its own.
pub static SUPERGRAFX: GameSystem = GameSystem {
    id: "supergrafx",
    name: "SuperGrafx",
    code: "SGX",
    maker: "NEC",
    kind: SystemKind::PcEngine,
    folders: &["supergrafx", "sgx", "necsupergrafx", "pcenginesupergrafx", "necpcenginesupergrafx"],
};

/// Its disc drive, the CD-ROM² in Japan: a console of its own here, as its
/// games are.
pub static TURBOGRAFX_CD: GameSystem = GameSystem {
    id: "pcenginecd",
    name: "TurboGrafx-CD",
    code: "TGCD",
    maker: "NEC",
    kind: SystemKind::PcEngineCd,
    folders: &["pcenginecd", "tgcd", "tg16cd", "pcecd", "turbografxcd", "necpcenginecd", "necturbografxcd", "necpcenginecdturbografxcd", "pcenginecdturbografxcd", "turbografxcdpcenginecd"],
};

/// SNK's, whose arcade board and home console played the same cartridges.
pub static NEO_GEO: GameSystem = GameSystem {
    id: "neogeo",
    name: "Neo Geo",
    code: "NEO",
    maker: "SNK",
    kind: SystemKind::NeoGeo,
    folders: &["neogeo", "neogeomvs", "neogeoaes", "snkneogeo", "snkneogeomvs", "snkneogeoaes"],
};

pub static NEO_GEO_CD: GameSystem = GameSystem {
    id: "neogeocd",
    name: "Neo Geo CD",
    code: "NGCD",
    maker: "SNK",
    kind: SystemKind::NeoGeoCd,
    folders: &["neogeocd", "neogeocdjp", "neocd", "snkneogeocd", "neogeocdz"],
};

/// Every system, in the order skins have their icons
/// (`Theme.system-icons`).
pub static SYSTEMS: [&GameSystem; 19] = [&GAME_BOY, &GAME_BOY_COLOR, &PLAYSTATION, &NES, &FAMICOM_DISK_SYSTEM, &GAME_BOY_ADVANCE, &SUPER_NINTENDO, &SATELLAVIEW, &MEGA_DRIVE, &SEGA_CD, &SEGA_32X, &SG_1000, &MASTER_SYSTEM, &GAME_GEAR, &TURBOGRAFX_16, &SUPERGRAFX, &TURBOGRAFX_CD, &NEO_GEO, &NEO_GEO_CD];

/// Whether NEC's and Sega's consoles go by their other names.
static PC_ENGINE_NAMES: AtomicBool = AtomicBool::new(false);
static MEGA_DRIVE_NAMES: AtomicBool = AtomicBool::new(false);

/// Which names the player goes by, from now on and for the whole app: PC
/// Engine or TurboGrafx, and Mega Drive or Genesis.
pub fn use_names(pc_engine: bool, mega_drive: bool) {
    PC_ENGINE_NAMES.store(pc_engine, Ordering::Relaxed);
    MEGA_DRIVE_NAMES.store(mega_drive, Ordering::Relaxed);
}

impl GameSystem {
    /// The other name and code of one that was sold under two, and whether
    /// the player goes by it.
    pub fn other_name(&self) -> Option<(&'static str, &'static str, bool)> {
        let (name, code, chosen) = match self.id {
            "pcengine" => ("PC Engine", "PCE", &PC_ENGINE_NAMES),
            "pcenginecd" => ("PC Engine CD", "PCECD", &PC_ENGINE_NAMES),
            "megadrive" => ("Mega Drive", "MD", &MEGA_DRIVE_NAMES),
            "segacd" => ("Mega-CD", "MCD", &MEGA_DRIVE_NAMES),
            _ => return None,
        };
        Some((name, code, chosen.load(Ordering::Relaxed)))
    }

    fn shown(&self) -> (&'static str, &'static str) {
        match self.other_name() {
            Some((name, code, true)) => (name, code),
            _ => (self.name, self.code),
        }
    }

    /// The name to show, as the player calls it ([`use_names`]).
    pub fn shown_name(&self) -> &'static str {
        self.shown().0
    }

    /// The short code to show with it.
    pub fn shown_code(&self) -> &'static str {
        self.shown().1
    }

    pub fn by_id(id: &str) -> Option<&'static GameSystem> {
        SYSTEMS.into_iter().find(|s| s.id == id)
    }

    pub fn by_name(name: &str) -> Option<&'static GameSystem> {
        SYSTEMS.into_iter().find(|s| s.name == name)
    }

    /// The system a folder is named for, if it's one Tessera runs.
    pub fn by_folder(folder: &str) -> Option<&'static GameSystem> {
        let key = folder_key(folder);
        SYSTEMS.into_iter().find(|s| s.folders.contains(&key.as_str()))
    }
}

/// A folder name as they're compared: letters and digits, lower case
/// (`Sega 32X` → `sega32x`).
pub fn folder_key(folder: &str) -> String {
    folder.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_name_one_system_each() {
        for (i, s) in SYSTEMS.iter().enumerate() {
            assert!(s.folders.contains(&folder_key(s.id).as_str()), "{}: its ES-DE folder", s.id);
            for f in s.folders {
                assert_eq!(*f, folder_key(f), "{}: compared as folder_key has it", s.id);
                assert_eq!(GameSystem::by_folder(f), Some(*s), "{f} is another system's too");
            }
            assert!(SYSTEMS[..i].iter().all(|o| o.id != s.id && o.name != s.name && o.code != s.code), "{}", s.id);
        }
        assert_eq!(GameSystem::by_folder("Nintendo - Game Boy Color"), Some(&GAME_BOY_COLOR));
        assert_eq!(GameSystem::by_folder("Sony - PlayStation"), Some(&PLAYSTATION));
        assert_eq!(GameSystem::by_folder("Nintendo - Family Computer Disk System"), Some(&FAMICOM_DISK_SYSTEM));
        assert_eq!(GameSystem::by_folder("Homebrew"), None);
    }
}
