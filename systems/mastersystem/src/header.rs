//! The sixteen bytes near the end of a game's first 32 KB that the
//! console's own ROM checks. Games sold only in Japan often have none:
//! nothing there looked for it.

/// What a game says of itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// The console it's for, as the header has it: 3 and 4 a Master System
    /// in Japan and elsewhere, 5 to 7 a Game Gear in Japan, elsewhere and
    /// anywhere.
    pub console: u8,
}

impl Header {
    pub fn parse(rom: &[u8]) -> Option<Header> {
        [0x7FF0, 0x3FF0, 0x1FF0].into_iter().find_map(|at| {
            let bytes = rom.get(at..at + 16)?;
            bytes.starts_with(b"TMR SEGA").then(|| Header {
                console: bytes[15] >> 4,
            })
        })
    }

    pub fn japanese(self) -> bool {
        matches!(self.console, 3 | 5)
    }
}

/// The game without what a copier put before it: 512 bytes.
pub fn without_copier(file: &[u8]) -> &[u8] {
    if file.len() % 0x2000 == 0x200 {
        &file[0x200..]
    } else {
        file
    }
}
