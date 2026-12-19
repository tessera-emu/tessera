//! `.cue` sheets and the `.bin` files they name.

use std::io::{self, SeekFrom};

use tessera_core::disc::{self, Disc, DiscError, SECTOR_BYTES, Track, TrackKind};

use super::ReadSeek;

/// A track as the sheet places it in a file.
struct Placed {
    track: Track,
    file: usize,
    /// Bytes a sector takes in the file: 2,352, or 2,048 for cooked data.
    size: u64,
    /// The file's sector where `track.start` is.
    at: u64,
    /// How many of the pregap's sectors the file holds, just before `at`.
    pregap_held: u32,
}

/// A disc from a cue sheet and its files.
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
        let mut names: Vec<&str> = Vec::new();
        let mut listed: Vec<Listed> = Vec::new();
        for line in sheet.lines().map(str::trim) {
            let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            match word.to_ascii_uppercase().as_str() {
                "FILE" => names.push(file_name(rest).ok_or_else(|| bad(line))?),
                "TRACK" => {
                    let mut p = rest.split_whitespace();
                    let number = p.next().and_then(|n| n.parse().ok()).ok_or_else(|| bad(line))?;
                    let (kind, size) = match p.next().map(str::to_ascii_uppercase).as_deref() {
                        Some("AUDIO") => (TrackKind::Audio, 2352),
                        Some("MODE1/2352") => (TrackKind::Mode1, 2352),
                        Some("MODE2/2352") => (TrackKind::Mode2, 2352),
                        Some("MODE1/2048") => (TrackKind::Mode1, 2048),
                        Some("MODE2/2048" | "MODE2/2336") => {
                            return Err(DiscError(format!("tracks of {} aren't supported yet", rest.trim())));
                        }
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
        let mut lengths = Vec::new();
        for name in &names {
            let mut f = open(name).map_err(|e| DiscError(format!("can't open {name:?}, which the cue sheet names: {e}")))?;
            lengths.push(f.seek(SeekFrom::End(0)).map_err(|e| DiscError(format!("{name}: {e}")))?);
            files.push(f);
        }

        let mut placed: Vec<Placed> = Vec::new();
        let mut at_disc = 0u32;
        for (i, t) in listed.iter().enumerate() {
            let index1 = t.index1.ok_or_else(|| DiscError(format!("track {} has no INDEX 01", t.number)))?;
            let pregap_held = t.index0.map_or(0, |i0| index1.saturating_sub(i0));
            // It ends where the next track in the same file begins, or with
            // the file.
            let next = listed.get(i + 1).filter(|n| n.file == t.file);
            let end = match next {
                Some(n) => n.index0.or(n.index1).unwrap_or(index1) as u64,
                None => lengths[t.file] / t.size,
            };
            let length = end.checked_sub(index1 as u64).ok_or_else(|| DiscError(format!("track {} ends before it starts", t.number)))? as u32;
            // The first track starts at 0 whatever gap a sheet gives it.
            let pregap = if i == 0 { 0 } else { t.silence + pregap_held };
            let start = at_disc + pregap;
            placed.push(Placed {
                track: Track { number: t.number, kind: t.kind, start, pregap, length },
                file: t.file,
                size: t.size,
                at: index1 as u64,
                pregap_held: if i == 0 { 0 } else { pregap_held },
            });
            at_disc = start + length + t.after;
        }
        let tracks = placed.iter().map(|p| p.track.clone()).collect();
        Ok(Self { files, placed, tracks, data: vec![0; 2048] })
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
        let at = (p.at + (sector + back - p.track.start) as u64 - back as u64) * p.size;
        let file = &mut self.files[p.file];
        let read = |buf: &mut [u8], file: &mut Box<dyn ReadSeek>| -> io::Result<()> {
            file.seek(SeekFrom::Start(at))?;
            file.read_exact(buf)
        };
        let err = |e: io::Error| DiscError(format!("can't read sector {sector}: {e}"));
        if p.size == SECTOR_BYTES as u64 {
            read(out, file).map_err(err)
        } else {
            read(&mut self.data, file).map_err(err)?;
            disc::cooked_sector(p.track.kind, sector, &self.data, out);
            Ok(())
        }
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
    fn a_missing_file_says_which() {
        let e = CueDisc::open("FILE \"gone.bin\" BINARY\nTRACK 01 MODE2/2352\nINDEX 01 00:00:00\n", &mut |_| {
            Err(io::ErrorKind::NotFound.into())
        })
        .err()
        .unwrap();
        assert!(e.0.contains("gone.bin"), "{e}");
    }
}
