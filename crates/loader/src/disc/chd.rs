//! CHD files ("compressed hunks of data"), MAME's format, which most
//! disc-based systems' collections use.
//!
//! A CD image in one is a run of 2,448-byte frames (a sector and its 96
//! bytes of subcode), a few frames to a hunk that's compressed on its own,
//! so any sector is a hunk's decompression away. Its tracks are in the
//! metadata, one `CHT2` (or older `CHTR`) entry each. Laid out as MAME's
//! `cdrom_file` does (`src/lib/util/cdrom.cpp`).

use chd::Chd;
use chd::metadata::{KnownMetadata, Metadata};

use tessera_core::disc::{self, Disc, DiscError, SECTOR_BYTES, Track, TrackKind};

use super::ReadSeek;

/// A sector and its subcode, as a CD image in a CHD keeps each.
const FRAME_BYTES: usize = 2448;

/// Each track's frames are padded to a multiple of this in the file.
const TRACK_PADDING: u32 = 4;

struct Placed {
    track: Track,
    /// The CHD frame where `track.start` is.
    at: u32,
    /// How many of the pregap's sectors the file holds, just before `at`.
    pregap_held: u32,
    /// Bytes of each frame that are the sector's: 2,352, 2,336 without its
    /// sync and header, or 2,048 cooked.
    data: usize,
    /// Audio is kept big-endian.
    swap: bool,
}

/// A disc in a CHD file.
pub struct ChdDisc {
    chd: Chd<Box<dyn ReadSeek>>,
    placed: Vec<Placed>,
    tracks: Vec<Track>,
    frames_per_hunk: u32,
    /// The hunk last decompressed, and which it is.
    hunk: Vec<u8>,
    hunk_at: Option<u32>,
    compressed: Vec<u8>,
}

fn err(e: chd::Error) -> DiscError {
    DiscError(format!("can't read the CHD file: {e}"))
}

/// A metadata entry's `KEY:value` fields.
fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.split_whitespace().find_map(|f| f.strip_prefix(key)?.strip_prefix(':'))
}

/// A track type's kind and the bytes of each frame that are the sector's.
fn kind(name: &str) -> Option<(TrackKind, usize)> {
    Some(match name {
        "AUDIO" => (TrackKind::Audio, 2352),
        "MODE1_RAW" => (TrackKind::Mode1, 2352),
        "MODE2_RAW" | "CDI/2352" => (TrackKind::Mode2, 2352),
        "MODE1" | "MODE1/2048" => (TrackKind::Mode1, 2048),
        "MODE2_FORM1" | "MODE2/2048" => (TrackKind::Mode2, 2048),
        "MODE2" | "MODE2/2336" | "MODE2_FORM_MIX" => (TrackKind::Mode2, 2336),
        _ => return None,
    })
}

impl ChdDisc {
    pub fn open(file: Box<dyn ReadSeek>) -> Result<Self, DiscError> {
        let mut chd = Chd::open(file, None).map_err(|e| match e {
            chd::Error::RequiresParent => DiscError("the CHD file needs a parent, which isn't supported".into()),
            e => err(e),
        })?;
        let hunk_bytes = chd.header().hunk_size();
        let unit = chd.header().unit_bytes();
        if unit as usize != FRAME_BYTES || hunk_bytes % unit != 0 {
            return Err(DiscError("the CHD file isn't a CD image".into()));
        }
        let metadata: Vec<Metadata> = chd.metadata_refs().try_into().map_err(err)?;
        let mut entries: Vec<(u32, String)> = metadata
            .into_iter()
            .filter(|m| m.metatag == KnownMetadata::CdRomTrack2 as u32 || m.metatag == KnownMetadata::CdRomTrack as u32)
            .map(|m| {
                let text = String::from_utf8_lossy(&m.value).trim_end_matches('\0').to_string();
                (field(&text, "TRACK").and_then(|n| n.parse().ok()).unwrap_or(0), text)
            })
            .collect();
        if entries.is_empty() {
            return Err(DiscError("the CHD file isn't a CD image".into()));
        }
        entries.sort_by_key(|e| e.0);

        let mut placed: Vec<Placed> = Vec::new();
        let (mut logical, mut frame) = (0u32, 0u32);
        for (i, (number, text)) in entries.iter().enumerate() {
            let bad = || DiscError(format!("can't read the CHD file's track {number}: {text:?}"));
            let type_name = field(text, "TYPE").ok_or_else(bad)?;
            let (kind, data) = kind(type_name).ok_or_else(|| DiscError(format!("tracks of {type_name} aren't supported yet")))?;
            let frames: u32 = field(text, "FRAMES").and_then(|n| n.parse().ok()).ok_or_else(bad)?;
            let pregap: u32 = field(text, "PREGAP").and_then(|n| n.parse().ok()).unwrap_or(0);
            let postgap: u32 = field(text, "POSTGAP").and_then(|n| n.parse().ok()).unwrap_or(0);
            // A pregap the file holds has a type starting with V, and is
            // counted in `frames`.
            let held = field(text, "PGTYPE").is_some_and(|t| t.starts_with('V'));
            let (pregap_held, length) = if held { (pregap, frames.checked_sub(pregap).ok_or_else(bad)?) } else { (0, frames) };
            // The first track starts at 0 whatever gap it's given.
            let (pregap, pregap_held) = if i == 0 { (0, 0) } else { (pregap, pregap_held) };
            let start = logical + pregap;
            placed.push(Placed {
                track: Track { number: *number as u8, kind, start, pregap, length },
                at: frame + if held { frames - length } else { 0 },
                pregap_held,
                data,
                swap: kind == TrackKind::Audio,
            });
            logical = start + length + postgap;
            frame += frames.div_ceil(TRACK_PADDING) * TRACK_PADDING;
        }
        let tracks = placed.iter().map(|p| p.track.clone()).collect();
        let hunk = chd.get_hunksized_buffer();
        Ok(Self { chd, placed, tracks, frames_per_hunk: hunk_bytes / unit, hunk, hunk_at: None, compressed: Vec::new() })
    }
}

impl Disc for ChdDisc {
    fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    fn read_sector(&mut self, sector: u32, out: &mut [u8; SECTOR_BYTES]) -> Result<(), DiscError> {
        let p = self
            .placed
            .iter()
            .find(|p| sector + p.track.pregap >= p.track.start && sector < p.track.end())
            .ok_or_else(|| DiscError(format!("sector {sector} is past the disc's end")))?;
        let back = p.track.start.saturating_sub(sector);
        if back > p.pregap_held {
            out.fill(0);
            return Ok(());
        }
        let frame = p.at + (sector + back - p.track.start) - back;
        let hunk = frame / self.frames_per_hunk;
        if self.hunk_at != Some(hunk) {
            self.hunk_at = None;
            let mut h = self.chd.hunk(hunk).map_err(err)?;
            h.read_hunk_in(&mut self.compressed, &mut self.hunk).map_err(err)?;
            self.hunk_at = Some(hunk);
        }
        let at = (frame % self.frames_per_hunk) as usize * FRAME_BYTES;
        let bytes = &self.hunk[at..at + p.data];
        if p.data == SECTOR_BYTES {
            out.copy_from_slice(bytes);
            if p.swap {
                for pair in out.as_chunks_mut::<2>().0 {
                    pair.swap(0, 1);
                }
            }
        } else if p.data == 2336 {
            out[16..].copy_from_slice(bytes);
            disc::sector_header(p.track.kind, sector, out);
        } else {
            disc::cooked_sector(p.track.kind, sector, bytes, out);
        }
        Ok(())
    }
}
