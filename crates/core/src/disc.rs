//! A game disc, as a system reads it: tracks of 2,352-byte sectors.
//!
//! The frontend opens the disc image (`.cue`/`.bin`, `.chd`, `.pbp`) and hands the
//! system a [`Disc`]; the system only ever asks for sectors, so it never
//! touches files.

use std::fmt;

/// The bytes of a sector as it is on the disc: sync, header and data for
/// a data sector, 588 stereo samples for audio.
pub const SECTOR_BYTES: usize = 2352;

/// Sectors a second at normal speed: the "frames" of a disc's minutes,
/// seconds and frames.
pub const SECTORS_PER_SECOND: u32 = 75;

/// The sectors before the first track's start: 2 s of lead-in, which is
/// why the start of the first track is at 00:02:00.
pub const LEAD_IN: u32 = 150;

/// What a track holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackKind {
    Audio,
    /// Data sectors with 2,048 bytes each.
    Mode1,
    /// Data sectors with a subheader: 2,048 bytes (form 1) or 2,324 (form 2).
    Mode2,
}

/// A track on a disc.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub number: u8,
    pub kind: TrackKind,
    /// The sector its index 1 is at, counted from the first track's start
    /// (sector 0, at 00:02:00).
    pub start: u32,
    /// The sectors before `start` that belong to it (its index 0): the gap
    /// a player skips. They read as silence or as the image has them.
    pub pregap: u32,
    /// Its sectors from `start`.
    pub length: u32,
}

impl Track {
    /// The sector after its last.
    pub fn end(&self) -> u32 {
        self.start + self.length
    }
}

/// Why a sector couldn't be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscError(pub String);

impl fmt::Display for DiscError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DiscError {}

/// A disc a system reads.
pub trait Disc: Send {
    /// Its tracks, in order, at least one.
    fn tracks(&self) -> &[Track];

    /// Sector `sector` (see [`Track::start`]) into `out`. A sector in a
    /// track's pregap that the image doesn't hold reads as zeros; one past
    /// the last track is an error.
    fn read_sector(&mut self, sector: u32, out: &mut [u8; SECTOR_BYTES]) -> Result<(), DiscError>;

    /// The sector after the last track's last: where the lead-out starts.
    fn lead_out(&self) -> u32 {
        self.tracks().last().map_or(0, Track::end)
    }

    /// The track `sector` is in, pregap included.
    fn track_at(&self, sector: u32) -> Option<&Track> {
        self.tracks().iter().find(|t| sector + t.pregap >= t.start && sector < t.end())
    }

    /// Whether `sector`'s subchannel Q (where the head is) fails its check,
    /// so the drive can't read it: LibCrypt's marks on protected PlayStation
    /// discs, which a `.sbi` file lists since images don't keep them.
    fn subq_damaged(&self, _sector: u32) -> bool {
        false
    }
}

/// Minutes, seconds and frames for `sector`, as a disc's headers and
/// table of contents give them (the lead-in included).
pub fn msf(sector: u32) -> (u8, u8, u8) {
    let at = sector + LEAD_IN;
    let s = at / SECTORS_PER_SECOND;
    ((s / 60) as u8, (s % 60) as u8, (at % SECTORS_PER_SECOND) as u8)
}

/// The sector minutes, seconds and frames stand for; `None` before the
/// first track's start.
pub fn sector_at(m: u32, s: u32, f: u32) -> Option<u32> {
    ((m * 60 + s) * SECTORS_PER_SECOND + f).checked_sub(LEAD_IN)
}

/// The 2,048 bytes of data in a data sector, by the mode in its header;
/// `None` for an audio sector or a mode 2 form 2 one.
pub fn user_data(sector: &[u8; SECTOR_BYTES]) -> Option<&[u8]> {
    const SYNC: [u8; 12] = [0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0];
    if sector[..12] != SYNC {
        return None;
    }
    match sector[15] {
        1 => Some(&sector[16..16 + 2048]),
        // Form 2 is bit 5 of the subheader's submode.
        2 if sector[18] & 0x20 == 0 => Some(&sector[24..24 + 2048]),
        _ => None,
    }
}

/// A data sector's 2,048 bytes of data as a whole sector: sync, header,
/// and for mode 2 a form 1 subheader. The error-correction bytes are left
/// zero; nothing Tessera runs checks them.
pub fn cooked_sector(kind: TrackKind, sector: u32, data: &[u8], out: &mut [u8; SECTOR_BYTES]) {
    out.fill(0);
    sector_header(kind, sector, out);
    let at = match kind {
        TrackKind::Mode2 => {
            // Subheader twice: file 0, channel 0, submode data, no coding.
            out[16..24].copy_from_slice(&[0, 0, 8, 0, 0, 0, 8, 0]);
            24
        }
        _ => 16,
    };
    let n = data.len().min(2048);
    out[at..at + n].copy_from_slice(&data[..n]);
}

/// The first 16 bytes of a data sector, which some images leave out: its
/// sync, its time and its mode.
pub fn sector_header(kind: TrackKind, sector: u32, out: &mut [u8; SECTOR_BYTES]) {
    let bcd = |n: u8| (n / 10) << 4 | (n % 10);
    let (m, s, f) = msf(sector);
    out[0] = 0;
    out[1..11].fill(0xFF);
    out[11] = 0;
    out[12..16].copy_from_slice(&[bcd(m), bcd(s), bcd(f), if kind == TrackKind::Mode2 { 2 } else { 1 }]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sectors_and_times() {
        assert_eq!(msf(0), (0, 2, 0));
        assert_eq!(msf(16), (0, 2, 16));
        assert_eq!(msf(4350), (1, 0, 0));
        assert_eq!(sector_at(0, 2, 0), Some(0));
        assert_eq!(sector_at(1, 0, 0), Some(4350));
        assert_eq!(sector_at(0, 1, 74), None);
    }

    #[test]
    fn cooked_sectors_read_back() {
        let data: Vec<u8> = (0..2048).map(|i| i as u8).collect();
        let mut s = [0; SECTOR_BYTES];
        for kind in [TrackKind::Mode1, TrackKind::Mode2] {
            cooked_sector(kind, 16, &data, &mut s);
            assert_eq!(user_data(&s), Some(&data[..]), "{kind:?}");
            assert_eq!(s[12..15], [0x00, 0x02, 0x16], "the time, in BCD");
        }
        assert_eq!(user_data(&[0; SECTOR_BYTES]), None, "audio");
    }
}
