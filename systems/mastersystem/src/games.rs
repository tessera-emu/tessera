//! The few games that need more than their file says, by CRC-32: what is
//! plugged in, which console, which board.

/// What a game is played with, where that isn't a pad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    Pad,
    LightPhaser,
    Paddle,
    SportsPad,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trait {
    /// Played with this in the first port.
    With(Device),
    /// Sold where TVs run at 50 Hz, and wrong at 60.
    Fifty,
    /// Only for the 3-D glasses.
    Glasses,
    /// Goes wrong with the later video chip.
    FirstChip,
    /// A Japanese console's, though its header doesn't say so.
    Japanese,
    /// A Game Gear cartridge with a Master System game on it.
    AsMasterSystem,
    /// Korean boards, which change the last 16 KB by a write to $A000.
    Korean,
    /// Four games in one: three writes choose a game's banks.
    FourInOne,
    /// A serial memory of 128 bytes in place of battery RAM.
    Serial,
}

use Device::*;
use Trait::*;

const GAMES: &[(u32, Trait)] = &[
    (0x861B_6E79, With(LightPhaser)), // Assault City
    (0x5FC7_4D2A, With(LightPhaser)), // Gangster Town
    (0xE167_A561, With(LightPhaser)), // Hang-On & Safari Hunt
    (0x0CA9_5637, With(LightPhaser)), // Laser Ghost
    (0xE8EA_842C, With(LightPhaser)), // Marksman Shooting & Trap Shooting
    (0xE821_5C2E, With(LightPhaser)), // the same with Safari Hunt
    (0xFBE5_CFBB, With(LightPhaser)), // Missile Defense 3-D
    (0x205C_AAE8, With(LightPhaser)), // Operation Wolf
    (0xDA5A_7013, With(LightPhaser)), // Rambo III
    (0x79AC_8E7F, With(LightPhaser)), // Rescue Mission
    (0x4B05_1022, With(LightPhaser)), // Shooting Gallery
    (0xA908_CFF5, With(LightPhaser)), // Space Gun
    (0x5359_762D, With(LightPhaser)), // Wanted
    (0xF9DB_B533, With(Paddle)),      // BMX Trial: Alex Kidd
    (0xA6FA_42D0, With(Paddle)),      // Galactic Protector
    (0x29BC_7FAD, With(Paddle)),      // Megumi Rescue
    (0x7E0E_F8CB, With(Paddle)),      // Super Racing
    (0x3159_17D4, With(Paddle)),      // Woody Pop
    (0x946B_8C4A, With(SportsPad)),   // Great Ice Hockey
    (0xE42E_4998, With(SportsPad)),   // Sports Pad Football
    (0x41C9_48BF, With(SportsPad)),   // Sports Pad Soccer
    // The paddle was sold in Japan alone.
    (0xF9DB_B533, Japanese),
    (0xA6FA_42D0, Japanese),
    (0x29BC_7FAD, Japanese),
    (0x7E0E_F8CB, Japanese),
    (0x3159_17D4, Japanese),
    (0x8ECD_201C, Glasses),        // Blade Eagle 3-D
    (0x31B8_040B, Glasses),        // Maze Hunter 3-D
    (0xFBE5_CFBB, Glasses),        // Missile Defense 3-D
    (0xD6F4_3DDA, Glasses),        // OutRun 3-D
    (0xABD4_8AD2, Glasses),        // Poseidon Wars 3-D
    (0x6BD5_C2BF, Glasses),        // Space Harrier 3-D
    (0xA3EF_13CB, Glasses),        // Zaxxon 3-D
    (0x7242_0F38, Fifty),          // The Addams Family
    (0xE5FF_50D8, Fifty),          // Back to the Future Part II
    (0x2D48_C1D3, Fifty),          // Back to the Future Part III
    (0x1CBB_7BF1, Fifty),          // Battlemaniacs
    (0xC0E2_5D62, Fifty),          // California Games II
    (0x85CF_C9C9, Fifty),          // Taito Chase H.Q.
    (0x2982_2980, Fifty),          // Cosmic Spacehead
    (0xB966_4AE1, Fifty),          // Fantastic Dizzy
    (0xC9DB_F936, Fifty),          // Home Alone
    (0xA577_CE46, Fifty),          // Micro Machines
    (0xC660_FF34, Fifty),          // The NewZealand Story
    (0x205C_AAE8, Fifty),          // Operation Wolf
    (0x0047_B615, Fifty),          // Predator 2
    (0x9F95_1756, Fifty),          // RoboCop 3
    (0xF817_6918, Fifty),          // Sensible Soccer
    (0x1575_581D, Fifty),          // Shadow of the Beast
    (0xEC72_6C0D, Fifty),          // Xenon 2
    (0x5984_0FD6, AsMasterSystem), // Castle of Illusion
    (0xCC52_1975, AsMasterSystem), // Cave Dude
    (0xC838_1DEF, AsMasterSystem), // Chase H.Q.
    (0xAA14_0C9C, AsMasterSystem), // The Excellent Dizzy Collection
    (0xC888_222B, AsMasterSystem), // Fantastic Dizzy
    (0xA2F9_C7AF, AsMasterSystem), // Olympic Gold
    (0xF037_EC00, AsMasterSystem), // OutRun Europa
    (0xE5F7_89B9, AsMasterSystem), // Predator 2
    (0x311D_2863, AsMasterSystem), // Prince of Persia
    (0x5620_1996, AsMasterSystem), // R.C. Grand Prix
    (0x9C76_FB3A, AsMasterSystem), // Rastan Saga
    (0x01A2_D595, AsMasterSystem), // Street Battle
    (0x10DB_BEF4, AsMasterSystem), // Super Kick Off
    (0xDA8E_95A9, AsMasterSystem), // WWF WrestleMania: Steel Cage Challenge
    // Made for a Brazilian Mega Drive, whose chip has no taller modes, but
    // they ask for one.
    (0xB344_0203, FirstChip), // Acerte o Alvo
    (0xB288_5BA0, FirstChip), // Bolas e Cores
    (0x8351_496A, FirstChip), // Bolhas
    (0xC8E3_8178, FirstChip), // Bombeiros
    (0xC386_E835, FirstChip), // Cava-Cava
    (0xD260_006A, FirstChip), // Creature Capture
    (0x8B6C_D69C, FirstChip), // Dominó
    (0xAB5D_74A8, FirstChip), // Os Doze Trabalhos de Jongo
    (0x88C0_207F, FirstChip), // Fábrica de Chocolate
    (0xE2F0_FC48, FirstChip), // Memória Master
    (0x52D7_3C83, FirstChip), // Mina Terrestre
    (0x67F6_7844, FirstChip), // Minerador
    (0xCA54_24E6, FirstChip), // Palhaços
    (0xC92D_2101, FirstChip), // Senha
    (0x814C_08D1, FirstChip), // Sudoku
    (0xD72E_AEA6, FirstChip), // Tangram
    (0x89B7_9E77, Korean),    // Dodgeball King
    (0x97D0_3541, Korean),    // Sangokushi 3
    (0xA67F_2A5C, FourInOne), // 4 PAK All Action
    (0x36EB_CD6D, Serial),    // The Majors: Pro Baseball
    (0x2DA8_E943, Serial),    // Pro Yakyuu GG League
    (0xA1A1_9135, Serial),    // Pro Yakyuu GG League '94
    (0xBB38_CFD7, Serial),    // World Series Baseball
    (0x578A_8A38, Serial),    // World Series Baseball '95
];

pub fn is(crc32: u32, what: Trait) -> bool {
    GAMES.contains(&(crc32, what))
}

/// What a game is played with.
pub fn device(crc32: u32) -> Device {
    let mut devices = GAMES.iter().filter_map(|&(crc, what)| match what {
        With(device) if crc == crc32 => Some(device),
        _ => None,
    });
    devices.next().unwrap_or(Pad)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_is_listed_once_for_each_thing() {
        for (i, game) in GAMES.iter().enumerate() {
            assert!(!GAMES[..i].contains(game), "{game:X?}");
        }
        assert_eq!(
            (device(0x5359_762D), device(0x3159_17D4), device(1)),
            (LightPhaser, Paddle, Pad)
        );
    }
}
