//! Discs as other programs keep them: a lone file of sectors (`.bin`,
//! `.img`, `.iso`), CloneCD's `.ccd` and `.img`, and Alcohol 120%'s `.mds`
//! and `.mdf`.

use std::io::{self, SeekFrom};

use tessera_core::disc::{self, DiscError, Track, TrackKind};

use super::ReadSeek;
use super::cue::{CueDisc, Placed};

const SYNC: [u8; 12] = [0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0];

fn bytes_at<const N: usize>(file: &mut dyn ReadSeek, at: u64) -> io::Result<Option<[u8; N]>> {
    let mut b = [0; N];
    file.seek(SeekFrom::Start(at))?;
    match file.read_exact(&mut b) {
        Ok(()) => Ok(Some(b)),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
        Err(e) => Err(e),
    }
}

/// The disc in a file of sectors with nothing to say how they're kept:
/// one data track. `None` if it isn't one, as any file can be a `.bin`.
pub fn lone(mut file: Box<dyn ReadSeek>) -> Result<Option<CueDisc>, DiscError> {
    let err = |e: io::Error| DiscError(format!("can't read the disc image: {e}"));
    let f = file.as_mut();
    // Whole sectors start with a sync; cooked ones are told by the volume
    // descriptor in sector 16.
    let volume = |f: &mut dyn ReadSeek, at| Ok(bytes_at::<6>(f, at).map_err(err)?.is_some_and(|b| &b == b"\x01CD001"));
    let whole = |f: &mut dyn ReadSeek, at| Ok::<_, DiscError>(bytes_at::<12>(f, at).map_err(err)? == Some(SYNC));
    let (size, stride) = if whole(f, 0)? {
        // With its subcode between them, if the second isn't right after.
        (2352, if !whole(f, 2352)? && whole(f, 2448)? { 2448 } else { 2352 })
    } else if volume(f, 16 * 2048)? {
        (2048, 2048)
    } else if volume(f, 16 * 2336 + 8)? {
        (2336, 2336)
    } else {
        return Ok(None);
    };
    let mode1 = size == 2352 && bytes_at::<16>(f, 0).map_err(err)?.is_some_and(|b| b[15] == 1);
    let kind = if mode1 { TrackKind::Mode1 } else { TrackKind::Mode2 };
    let length = (f.seek(SeekFrom::End(0)).map_err(err)? / stride) as u32;
    let track = Track { number: 1, kind, start: 0, pregap: 0, length };
    Ok(Some(CueDisc::of(vec![file], vec![Placed { track, file: 0, size, stride, at: 0, pregap_held: 0, swap: false }])))
}

/// The disc a `.ccd` sheet describes: whole sectors in `image`, from the
/// first track's start on.
pub fn clone_cd(sheet: &str, image: Box<dyn ReadSeek>) -> Result<CueDisc, DiscError> {
    // By track: its mode (0 is audio) and where its indexes 0 and 1 are.
    // A [TRACK n] section gives them; without those, the [Entry] of the
    // disc's table of contents does, whose Control has bit 2 for data.
    #[derive(Default)]
    struct Listed {
        number: i64,
        mode: Option<i64>,
        index0: Option<i64>,
        index1: Option<i64>,
    }
    let (mut tracks, mut entries): (Vec<Listed>, Vec<Listed>) = (Vec::new(), Vec::new());
    let mut section = String::new();
    for line in sheet.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.to_ascii_uppercase();
            if let Some(n) = section.strip_prefix("TRACK") {
                tracks.push(Listed { number: n.trim().parse().unwrap_or(0), ..Default::default() });
            } else if section.starts_with("ENTRY") {
                entries.push(Listed::default());
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        let number = match value.strip_prefix("0x").or(value.strip_prefix("0X")) {
            Some(hex) => i64::from_str_radix(hex, 16),
            None => value.parse(),
        };
        let Ok(v) = number else { continue };
        let key = key.trim().to_ascii_uppercase();
        if section.starts_with("TRACK") {
            let t = tracks.last_mut().expect("its section");
            match key.as_str() {
                "MODE" => t.mode = Some(v),
                "INDEX 0" => t.index0 = Some(v),
                "INDEX 1" => t.index1 = Some(v),
                _ => {}
            }
        } else if section.starts_with("ENTRY") {
            let t = entries.last_mut().expect("its section");
            match key.as_str() {
                "POINT" => t.number = v,
                "CONTROL" => t.mode = Some(if v & 4 != 0 { 2 } else { 0 }),
                "PLBA" => t.index1 = Some(v),
                _ => {}
            }
        }
    }
    let mut listed = if tracks.is_empty() { entries } else { tracks };
    listed.retain(|t| (1..=99).contains(&t.number) && t.index1.is_some_and(|i| i >= 0));
    listed.sort_by_key(|t| t.number);
    if listed.is_empty() {
        return Err(DiscError("the .ccd sheet lists no tracks".into()));
    }
    // The same as a cue sheet of one file.
    let time = |n: i64| format!("{:02}:{:02}:{:02}", n / 4500, n / 75 % 60, n % 75);
    let mut cue = String::from("FILE \"image\" BINARY\n");
    for t in &listed {
        let kind = match t.mode {
            Some(0) => "AUDIO",
            Some(1) => "MODE1/2352",
            _ => "MODE2/2352",
        };
        cue += &format!("TRACK {:02} {kind}\n", t.number);
        if let Some(i) = t.index0.filter(|i| *i >= 0) {
            cue += &format!("INDEX 00 {}\n", time(i));
        }
        cue += &format!("INDEX 01 {}\n", time(t.index1.expect("kept only with one")));
    }
    let mut image = Some(image);
    CueDisc::open(&cue, &mut |_| image.take().ok_or(io::ErrorKind::NotFound.into()))
}

/// The disc an `.mds` file (`mds`, whole) describes, its sectors in `image`.
pub fn alcohol(mds: &[u8], image: Box<dyn ReadSeek>) -> Result<CueDisc, DiscError> {
    let damaged = || DiscError("the .mds file is damaged".into());
    if !mds.starts_with(b"MEDIA DESCRIPTOR") {
        return Err(DiscError("it isn't an .mds file".into()));
    }
    // Version 2 is encrypted.
    if mds.get(0x10).is_none_or(|v| *v > 1) {
        return Err(DiscError("this version of .mds isn't supported".into()));
    }
    let get = |at: usize, n: usize| mds.get(at..at.checked_add(n)?).map(|b| b.iter().rev().fold(0u64, |a, b| a << 8 | *b as u64));
    let u8_at = |at| get(at, 1).ok_or_else(damaged);
    let u32_at = |at| get(at, 4).ok_or_else(damaged);
    let session = u32_at(0x50)? as usize;
    let blocks = u8_at(session + 0x0A)? as usize;
    let first = u32_at(session + 0x14)? as usize;
    let mut placed: Vec<Placed> = Vec::new();
    // Where the last track ends in the file.
    let mut held_to = 0u64;
    for i in 0..blocks {
        let b = first + i * 0x50;
        let point = u8_at(b + 4)?;
        // The lead-in's entries have others.
        if !(1..=99).contains(&point) {
            continue;
        }
        let kind = match u8_at(b)? & 7 {
            1 => TrackKind::Audio,
            2 => TrackKind::Mode1,
            _ => TrackKind::Mode2,
        };
        let subcode = if u8_at(b + 1)? != 0 { 96 } else { 0 };
        let stride = match get(b + 0x10, 2).ok_or_else(damaged)? {
            n @ (2048 | 2336 | 2352) if subcode == 0 => n,
            n @ (2144 | 2432 | 2448) if subcode != 0 => n,
            _ => 2352 + subcode,
        };
        let time = (u8_at(b + 9)? * 60 + u8_at(b + 10)?) * disc::SECTORS_PER_SECOND as u64 + u8_at(b + 11)?;
        let start = time.checked_sub(disc::LEAD_IN as u64).ok_or_else(damaged)? as u32;
        let extra = u32_at(b + 0x0C)? as usize;
        let (pregap, length) = (u32_at(extra)? as u32, u32_at(extra + 4)? as u32);
        let at = get(b + 0x28, 8).ok_or_else(damaged)?;
        let after = placed.last().map_or(0, |p| p.track.end());
        // Its gap is as long as it says, or as there's room for. The file
        // has it if the last track's end leaves room there too.
        let pregap = if placed.is_empty() { 0 } else { pregap.min(start.checked_sub(after).ok_or_else(damaged)?) };
        let pregap_held = (at.saturating_sub(held_to) / stride).min(pregap as u64) as u32;
        held_to = at + length as u64 * stride;
        let track = Track { number: point as u8, kind, start, pregap, length };
        placed.push(Placed { track, file: 0, size: stride - subcode, stride, at, pregap_held, swap: false });
    }
    if placed.is_empty() {
        return Err(DiscError("the .mds file lists no tracks".into()));
    }
    Ok(CueDisc::of(vec![image], placed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use tessera_core::Disc;
    use tessera_core::disc::SECTOR_BYTES;

    /// `n` whole sectors, each with its number in its data, `gap` bytes of
    /// subcode after each.
    fn sectors(n: u32, gap: usize) -> Vec<u8> {
        let mut out = Vec::new();
        let mut s = [0; SECTOR_BYTES];
        for i in 0..n {
            disc::cooked_sector(TrackKind::Mode2, i, &[if i == 16 { 1 } else { i as u8 }, b'C', b'D', b'0', b'0', b'1'], &mut s);
            out.extend(s);
            out.resize(out.len() + gap, 0xEE);
        }
        out
    }

    fn number(d: &mut CueDisc, n: u32) -> u8 {
        let mut s = [0; SECTOR_BYTES];
        d.read_sector(n, &mut s).unwrap();
        disc::user_data(&s).unwrap()[0]
    }

    #[test]
    fn a_lone_file_is_told_by_its_sectors() {
        let whole = sectors(20, 0);
        let cut = |from: usize, n: usize| whole.chunks(SECTOR_BYTES).flat_map(|s| s[from..from + n].to_vec()).collect::<Vec<u8>>();
        for image in [whole.clone(), sectors(20, 96), cut(24, 2048), cut(16, 2336)] {
            let size = image.len() / 20;
            let mut d = lone(Box::new(Cursor::new(image))).unwrap().expect("a disc");
            assert_eq!((d.lead_out(), number(&mut d, 19)), (20, 19), "sectors of {size}");
        }
        assert!(lone(Box::new(Cursor::new(vec![7; 100_000]))).unwrap().is_none());
        assert!(lone(Box::new(Cursor::new(vec![0; 10]))).unwrap().is_none());
    }

    #[test]
    fn a_ccd_sheet_with_its_tracks_or_only_the_discs_contents() {
        let entries = "[CloneCD]\nVersion=3\n[Entry 0]\nPoint=0xa2\nControl=0x00\nPLBA=20\n[Entry 1]\nPoint=0x01\nControl=0x04\nPLBA=0\n\
                       [Entry 2]\nPoint=0x02\nControl=0x00\nPLBA=12\n";
        let tracks = "[TRACK 1]\nMODE=2\nINDEX 1=0\n[TRACK 2]\nMODE=0\nINDEX 0=10\nINDEX 1=12\n";
        for (sheet, gap) in [(entries.to_string(), 0), (format!("{entries}{tracks}"), 2)] {
            let mut d = clone_cd(&sheet.replace('\n', "\r\n"), Box::new(Cursor::new(sectors(20, 0)))).unwrap();
            let t = d.tracks().to_vec();
            assert_eq!((t[0].kind, t[0].length), (TrackKind::Mode2, 12 - gap));
            assert_eq!((t[1].kind, t[1].start, t[1].pregap, t[1].length), (TrackKind::Audio, 12, gap, 8));
            assert_eq!(number(&mut d, 13), 13);
        }
        assert!(clone_cd("[CloneCD]\n", Box::new(Cursor::new(Vec::new()))).is_err());
    }

    #[test]
    fn an_mds_file_with_and_without_the_gap_and_subcode() {
        for (sub, held) in [(0u64, true), (96, false)] {
            let stride = 2352 + sub;
            let mut mds = b"MEDIA DESCRIPTOR\x01\x03".to_vec();
            mds.resize(0x400, 0);
            mds[0x50] = 0x58;
            mds[0x58 + 0x0A] = 3;
            mds[0x58 + 0x14] = 0x70;
            // The lead-in's first entry, then the tracks: 10 sectors, a gap
            // of 5, and 5 more.
            mds[0x74] = 0xA0;
            for (i, (mode, number, start, at, gap, length)) in
                [(0xAB, 1u8, 0u8, 0, 150u32, 10u32), (0xA9, 2, 15, if held { 15 } else { 10 }, 5, 5)].into_iter().enumerate()
            {
                let b = 0x70 + (i + 1) * 0x50;
                let extra = 0x200 + i * 8;
                mds[b] = mode;
                mds[b + 1] = if sub > 0 { 8 } else { 0 };
                mds[b + 4] = number;
                mds[b + 9..b + 12].copy_from_slice(&[0, 2, start]);
                mds[b + 0x0C..b + 0x10].copy_from_slice(&(extra as u32).to_le_bytes());
                mds[b + 0x10..b + 0x12].copy_from_slice(&(stride as u16).to_le_bytes());
                mds[b + 0x28..b + 0x30].copy_from_slice(&(at as u64 * stride).to_le_bytes());
                mds[extra..extra + 4].copy_from_slice(&gap.to_le_bytes());
                mds[extra + 4..extra + 8].copy_from_slice(&length.to_le_bytes());
            }
            let mut d = alcohol(&mds, Box::new(Cursor::new(sectors(20, sub as usize)))).unwrap();
            let t = d.tracks().to_vec();
            assert_eq!((t[0].kind, t[0].start, t[0].pregap, t[0].length), (TrackKind::Mode2, 0, 0, 10));
            assert_eq!((t[1].kind, t[1].start, t[1].pregap, t[1].length), (TrackKind::Audio, 15, 5, 5));
            assert_eq!((number(&mut d, 9), number(&mut d, 19)), if held { (9, 19) } else { (9, 14) });
            let mut s = [1; SECTOR_BYTES];
            d.read_sector(12, &mut s).unwrap();
            assert_eq!(disc::user_data(&s).map(|d| d[0]), held.then_some(12), "the gap");
            assert!(alcohol(&mds[..0x100], Box::new(Cursor::new(Vec::new()))).is_err());
        }
    }
}
