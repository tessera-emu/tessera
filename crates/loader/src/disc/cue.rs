//! `.cue` sheets and the `.bin` (or `.wav`) files they name.

use std::io::{self, SeekFrom};

use tessera_core::disc::{self, Disc, DiscError, SECTOR_BYTES, Track, TrackKind};

use super::ReadSeek;

/// A track as the sheet places it in a file.
pub(super) struct Placed {
    pub track: Track,
    pub file: usize,
    /// Bytes of a sector the file has: 2,352, 2,336 without its sync and
    /// header, or 2,048 for cooked data.
    pub size: u64,
    /// Bytes from one sector to the next: its subcode can be between.
    pub stride: u64,
    /// The file's byte where `track.start` is.
    pub at: u64,
    /// How many of the pregap's sectors the file holds, just before `at`.
    pub pregap_held: u32,
    /// Audio kept big-endian (a `MOTOROLA` file's).
    pub swap: bool,
}

/// How a FILE line says its file is kept.
#[derive(Clone, Copy, PartialEq)]
enum FileType {
    Binary,
    /// Raw, with audio big-endian.
    Motorola,
    Wave,
}

/// A disc from a cue sheet and its files, or any other kept as sectors in
/// plain files.
pub struct CueDisc {
    files: Vec<Box<dyn ReadSeek>>,
    placed: Vec<Placed>,
    tracks: Vec<Track>,
    /// For cooked sectors.
    data: Vec<u8>,
}

/// A line's time, `mm:ss:ff`, in sectors.
fn time(s: &str) -> Option<u32> {
    let mut p = s.split(':').map(str::parse::<u32>);
    let (m, s, f) = (p.next()?.ok()?, p.next()?.ok()?, p.next()?.ok()?);
    if s >= 60 || f >= disc::SECTORS_PER_SECOND {
        return None;
    }
    m.checked_mul(60)?.checked_add(s)?.checked_mul(disc::SECTORS_PER_SECOND)?.checked_add(f)
}

/// A FILE line's name: quoted, or up to the type.
fn file_name(rest: &str) -> Option<&str> {
    let rest = rest.trim();
    if let Some(q) = rest.strip_prefix('"') {
        return q.split('"').next();
    }
    rest.rsplit_once(char::is_whitespace).map(|(n, _)| n.trim())
}

/// Where a `.wav` file's samples are, and how many bytes of them: it has
/// to be sound as a disc has it.
fn wave_data(f: &mut dyn ReadSeek, length: u64) -> io::Result<Option<(u64, u64)>> {
    let mut head = [0u8; 12];
    f.seek(SeekFrom::Start(0))?;
    f.read_exact(&mut head)?;
    if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
        return Ok(None);
    }
    let mut at = 12;
    let mut fits = false;
    while at + 8 <= length {
        let mut chunk = [0u8; 8];
        f.seek(SeekFrom::Start(at))?;
        f.read_exact(&mut chunk)?;
        let size = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]) as u64;
        at += 8;
        match &chunk[..4] {
            b"fmt " if size >= 16 => {
                let mut fmt = [0u8; 16];
                f.read_exact(&mut fmt)?;
                let rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
                fits = fmt[2..4] == [2, 0] && rate == 44_100 && fmt[14..16] == [16, 0];
            }
            b"data" => return Ok(fits.then_some((at, size.min(length - at)))),
            _ => {}
        }
        // Chunks are padded to an even size.
        at += size + size % 2;
    }
    Ok(None)
}

/// A track as the sheet gives it, before it's placed.
struct Listed {
    number: u8,
    kind: TrackKind,
    size: u64,
    file: usize,
    index0: Option<u32>,
    index1: Option<u32>,
    /// Silence before it that no file holds (PREGAP).
    silence: u32,
    /// Silence after it (POSTGAP).
    after: u32,
}

impl CueDisc {
    /// The disc `sheet` describes, opening the files it names with `open`.
    pub fn open(sheet: &str, open: &mut dyn FnMut(&str) -> io::Result<Box<dyn ReadSeek>>) -> Result<Self, DiscError> {
        let bad = |line: &str| DiscError(format!("can't read the cue sheet's line {line:?}"));
        let mut names: Vec<(&str, FileType)> = Vec::new();
        let mut listed: Vec<Listed> = Vec::new();
        for line in sheet.lines().map(str::trim) {
            let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            match word.to_ascii_uppercase().as_str() {
                "FILE" => {
                    let kind = match rest.split_whitespace().last().unwrap_or("").to_ascii_uppercase().as_str() {
                        "MOTOROLA" => FileType::Motorola,
                        "WAVE" => FileType::Wave,
                        t @ ("MP3" | "AIFF" | "FLAC" | "OGG") => return Err(DiscError(format!("{t} tracks aren't supported"))),
                        _ => FileType::Binary,
                    };
                    names.push((file_name(rest).ok_or_else(|| bad(line))?, kind));
                }
                "TRACK" => {
                    let mut p = rest.split_whitespace();
                    let number = p.next().and_then(|n| n.parse().ok()).ok_or_else(|| bad(line))?;
                    let (kind, size) = match p.next().map(str::to_ascii_uppercase).as_deref() {
                        Some("AUDIO") => (TrackKind::Audio, 2352),
                        Some("MODE1/2352") => (TrackKind::Mode1, 2352),
                        Some("MODE2/2352" | "CDI/2352") => (TrackKind::Mode2, 2352),
                        Some("MODE1/2048") => (TrackKind::Mode1, 2048),
                        Some("MODE2/2048") => (TrackKind::Mode2, 2048),
                        Some("MODE2/2336" | "CDI/2336") => (TrackKind::Mode2, 2336),
                        _ => return Err(bad(line)),
                    };
                    let file = names.len().checked_sub(1).ok_or_else(|| bad(line))?;
                    listed.push(Listed { number, kind, size, file, index0: None, index1: None, silence: 0, after: 0 });
                }
                "INDEX" => {
                    let t = listed.last_mut().ok_or_else(|| bad(line))?;
                    let mut p = rest.split_whitespace();
                    let n: u32 = p.next().and_then(|n| n.parse().ok()).ok_or_else(|| bad(line))?;
                    let at = p.next().and_then(time).ok_or_else(|| bad(line))?;
                    match n {
                        0 => t.index0 = Some(at),
                        1 => t.index1 = Some(at),
                        _ => {}
                    }
                }
                "PREGAP" => listed.last_mut().ok_or_else(|| bad(line))?.silence = time(rest.trim()).ok_or_else(|| bad(line))?,
                "POSTGAP" => listed.last_mut().ok_or_else(|| bad(line))?.after = time(rest.trim()).ok_or_else(|| bad(line))?,
                _ => {}
            }
        }
        if listed.is_empty() {
            return Err(DiscError("the cue sheet lists no tracks".into()));
        }

        let mut files = Vec::new();
        // Where each file's sectors start and end, in bytes.
        let mut held = Vec::new();
        for (name, kind) in &names {
            let mut f = open(name).map_err(|e| DiscError(format!("can't open {name:?}, which the cue sheet names: {e}")))?;
            let err = |e: io::Error| DiscError(format!("{name}: {e}"));
            let length = f.seek(SeekFrom::End(0)).map_err(err)?;
            held.push(match kind {
                FileType::Wave => {
                    let (at, size) = wave_data(f.as_mut(), length)
                        .map_err(err)?
                        .ok_or_else(|| DiscError(format!("{name} isn't 44.1 kHz stereo sound in 16 bits")))?;
                    (at, at + size)
                }
                _ => (0, length),
            });
            files.push(f);
        }

        let mut placed: Vec<Placed> = Vec::new();
        let mut at_disc = 0u32;
        // The sheet's times count a file's sectors, which can differ in
        // size from track to track: the last track's first sector in the
        // file, its byte, and its sectors' size.
        let mut last: (usize, u64, u64, u64) = (usize::MAX, 0, 0, 0);
        for (i, t) in listed.iter().enumerate() {
            let index1 = t.index1.ok_or_else(|| DiscError(format!("track {} has no INDEX 01", t.number)))?;
            let pregap_held = t.index0.map_or(0, |i0| index1.saturating_sub(i0));
            let (file_start, file_end) = held[t.file];
            let first = (index1 - pregap_held) as u64;
            let first_byte = match last {
                (file, sector, byte, size) if file == t.file => {
                    let past = first.checked_sub(sector).ok_or_else(|| DiscError(format!("track {} starts before the one before it", t.number)))?;
                    byte + past * size
                }
                // Before a file's first track, if anything, more of its own.
                _ => file_start + first * t.size,
            };
            last = (t.file, first, first_byte, t.size);
            let at = first_byte + pregap_held as u64 * t.size;
            // It ends where the next track in the same file begins, or with
            // the file.
            let next = listed.get(i + 1).filter(|n| n.file == t.file);
            let end = match next {
                Some(n) => n.index0.or(n.index1).unwrap_or(index1) as u64,
                None => index1 as u64 + file_end.checked_sub(at).ok_or_else(|| DiscError(format!("track {} ends before it starts", t.number)))? / t.size,
            };
            let length = end.checked_sub(index1 as u64).ok_or_else(|| DiscError(format!("track {} ends before it starts", t.number)))? as u32;
            // The first track starts at 0 whatever gap a sheet gives it.
            let pregap = if i == 0 { 0 } else { t.silence + pregap_held };
            let start = at_disc + pregap;
            placed.push(Placed {
                track: Track { number: t.number, kind: t.kind, start, pregap, length },
                file: t.file,
                size: t.size,
                stride: t.size,
                at,
                pregap_held: if i == 0 { 0 } else { pregap_held },
                swap: t.kind == TrackKind::Audio && names[t.file].1 == FileType::Motorola,
            });
            at_disc = start + length + t.after;
        }
        Ok(Self::of(files, placed))
    }

    pub(super) fn of(files: Vec<Box<dyn ReadSeek>>, placed: Vec<Placed>) -> Self {
        let tracks = placed.iter().map(|p| p.track.clone()).collect();
        Self { files, placed, tracks, data: vec![0; 2048] }
    }
}

impl Disc for CueDisc {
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
        let at = p.at + (sector + back - p.track.start) as u64 * p.stride - back as u64 * p.stride;
        let file = &mut self.files[p.file];
        let read = |buf: &mut [u8], file: &mut Box<dyn ReadSeek>| -> io::Result<()> {
            file.seek(SeekFrom::Start(at))?;
            file.read_exact(buf)
        };
        let err = |e: io::Error| DiscError(format!("can't read sector {sector}: {e}"));
        match p.size {
            2352 => {
                read(out, file).map_err(err)?;
                if p.swap {
                    for pair in out.as_chunks_mut::<2>().0 {
                        pair.swap(0, 1);
                    }
                }
            }
            2336 => {
                read(&mut out[16..], file).map_err(err)?;
                disc::sector_header(p.track.kind, sector, out);
            }
            _ => {
                read(&mut self.data, file).map_err(err)?;
                disc::cooked_sector(p.track.kind, sector, &self.data, out);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// A file of `n` sectors, each filled with its number in that file.
    fn sectors(n: u8) -> Vec<u8> {
        (0..n).flat_map(|i| [i; SECTOR_BYTES]).collect()
    }

    fn open(sheet: &str, files: &[(&str, Vec<u8>)]) -> CueDisc {
        let files = files.to_vec();
        CueDisc::open(sheet, &mut |name| {
            let (_, data) = files.iter().find(|(n, _)| *n == name).ok_or(io::ErrorKind::NotFound)?;
            Ok(Box::new(Cursor::new(data.clone())) as Box<dyn ReadSeek>)
        })
        .unwrap()
    }

    fn first_byte(disc: &mut CueDisc, sector: u32) -> u8 {
        let mut s = [0xEE; SECTOR_BYTES];
        disc.read_sector(sector, &mut s).unwrap();
        s[100]
    }

    #[test]
    fn a_file_for_each_track_as_redump_has_them() {
        let sheet = "FILE \"Game (Track 1).bin\" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n\
                     FILE \"Game (Track 2).bin\" BINARY\n  TRACK 02 AUDIO\n    INDEX 00 00:00:00\n    INDEX 01 00:00:02\n";
        let mut d = open(sheet, &[("Game (Track 1).bin", sectors(10)), ("Game (Track 2).bin", sectors(6))]);
        let t = d.tracks().to_vec();
        assert_eq!((t[0].start, t[0].length, t[0].kind), (0, 10, TrackKind::Mode2));
        assert_eq!((t[1].start, t[1].pregap, t[1].length, t[1].kind), (12, 2, 4, TrackKind::Audio));
        assert_eq!(d.lead_out(), 16);
        assert_eq!(first_byte(&mut d, 9), 9);
        // The pregap, from the second file.
        assert_eq!(first_byte(&mut d, 10), 0);
        assert_eq!(first_byte(&mut d, 11), 1);
        assert_eq!(first_byte(&mut d, 12), 2);
        assert_eq!(first_byte(&mut d, 15), 5);
        assert!(d.read_sector(16, &mut [0; SECTOR_BYTES]).is_err());
    }

    #[test]
    fn one_file_with_every_track_and_a_silent_gap() {
        let sheet = "FILE game.bin BINARY\nTRACK 01 MODE2/2352\nINDEX 01 00:00:00\n\
                     TRACK 02 AUDIO\nPREGAP 00:00:03\nINDEX 01 00:00:08\n";
        let mut d = open(sheet, &[("game.bin", sectors(12))]);
        let t = d.tracks().to_vec();
        assert_eq!((t[0].start, t[0].length), (0, 8));
        assert_eq!((t[1].start, t[1].pregap, t[1].length), (11, 3, 4));
        assert_eq!(first_byte(&mut d, 7), 7);
        // Silence no file holds.
        assert_eq!(first_byte(&mut d, 8), 0);
        assert_eq!(first_byte(&mut d, 11), 8);
        assert_eq!(d.track_at(9).map(|t| t.number), Some(2));
    }

    #[test]
    fn cooked_data_gets_its_header() {
        let data: Vec<u8> = (0..3 * 2048).map(|i| (i / 2048) as u8 + 1).collect();
        let mut d = open("FILE \"x.iso\" BINARY\nTRACK 01 MODE1/2048\nINDEX 01 00:00:00\n", &[("x.iso", data)]);
        let mut s = [0; SECTOR_BYTES];
        d.read_sector(2, &mut s).unwrap();
        assert_eq!(disc::user_data(&s).map(|d| d[0]), Some(3));
    }

    #[test]
    fn data_without_its_header_and_audio_share_a_file() {
        // Two sectors of 2,336 bytes, then three of 2,352.
        let mut file: Vec<u8> = (0..2u8).flat_map(|i| [i + 1; 2336]).collect();
        file[0..8].copy_from_slice(&[0, 0, 8, 0, 0, 0, 8, 0]);
        file.extend((0..3u8).flat_map(|i| [i + 10; SECTOR_BYTES]));
        let sheet = "FILE \"x.bin\" BINARY\nTRACK 01 MODE2/2336\nINDEX 01 00:00:00\n\
                     TRACK 02 AUDIO\nINDEX 00 00:00:02\nINDEX 01 00:00:03\n";
        let mut d = open(sheet, &[("x.bin", file)]);
        let t = d.tracks().to_vec();
        assert_eq!((t[0].length, t[1].start, t[1].pregap, t[1].length), (2, 3, 1, 2));
        let mut s = [0; SECTOR_BYTES];
        d.read_sector(0, &mut s).unwrap();
        assert_eq!(s[..16], [0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 2, 0, 2]);
        assert_eq!(disc::user_data(&s).map(|d| (d.len(), d[0])), Some((2048, 1)));
        assert_eq!([2, 3, 4].map(|n| first_byte(&mut d, n)), [10, 11, 12]);
        assert!(d.read_sector(5, &mut s).is_err());
    }

    #[test]
    fn audio_from_a_wave_file_and_a_big_endian_one() {
        let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0\x44\xAC\0\0\x10\xB1\x02\0\x04\0\x10\0LIST\x03\0\0\0abc\0data".to_vec();
        wav.extend((2 * SECTOR_BYTES as u32).to_le_bytes());
        wav.extend(sectors(2));
        wav.extend(b"more");
        let sheet = "FILE \"a.wav\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n\
                     FILE \"b.bin\" MOTOROLA\nTRACK 02 AUDIO\nINDEX 01 00:00:00\n";
        let mut d = open(sheet, &[("a.wav", wav.clone()), ("b.bin", [1, 2].repeat(SECTOR_BYTES / 2))]);
        assert_eq!(d.lead_out(), 3);
        assert_eq!([0, 1, 2].map(|n| first_byte(&mut d, n)), [0, 1, 2]);

        // Another rate plays at the wrong speed, so it isn't taken.
        wav[24] = 0;
        let e = CueDisc::open(sheet, &mut |_| Ok(Box::new(Cursor::new(wav.clone())) as Box<dyn ReadSeek>)).err().unwrap();
        assert!(e.0.contains("a.wav"), "{e}");
    }

    #[test]
    fn a_missing_file_says_which() {
        let e = CueDisc::open("FILE \"gone.bin\" BINARY\nTRACK 01 MODE2/2352\nINDEX 01 00:00:00\n", &mut |_| {
            Err(io::ErrorKind::NotFound.into())
        })
        .err()
        .unwrap();
        assert!(e.0.contains("gone.bin"), "{e}");
    }
}
