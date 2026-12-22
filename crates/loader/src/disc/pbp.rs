//! `.pbp` files (EBOOT.PBP): PlayStation discs packed for the PSP, one to
//! five to a file.
//!
//! A PBP is a header with the places of eight parts. The first is
//! `PARAM.SFO`, which has the game's title; the last, `DATA.PSAR`, has the
//! disc: its table of contents, a table of blocks, and the blocks, 16
//! sectors each, deflated on their own. Several discs are that many of
//! those, with a table of where each is before them. Everything is
//! little-endian. The ones Sony sold are encrypted, and aren't read.

use std::io::{self, Read, SeekFrom};
use std::sync::{Arc, Mutex};

use tessera_core::disc::{self, Disc, DiscError, SECTOR_BYTES, Track, TrackKind};

use super::ReadSeek;

/// Sectors to a block.
const BLOCK_SECTORS: u32 = 16;
const BLOCK_BYTES: usize = BLOCK_SECTORS as usize * SECTOR_BYTES;

/// Where things are in a disc's part of the file.
const DISC_TOC: u64 = 0x800;
const DISC_BLOCKS: u64 = 0x4000;
const DISC_DATA: u64 = 0x10_0000;

/// The most discs a file holds.
const MAX_DISCS: usize = 8;

type Shared = Arc<Mutex<Box<dyn ReadSeek>>>;

/// A disc in a PBP file.
pub struct PbpDisc {
    file: Shared,
    tracks: Vec<Track>,
    /// Where each block is in the file, and its bytes there: all of
    /// [`BLOCK_BYTES`] if it isn't compressed.
    blocks: Vec<(u64, usize)>,
    /// The block last inflated, and which it is.
    block: Vec<u8>,
    block_at: Option<u32>,
    packed: Vec<u8>,
}

fn err(e: io::Error) -> DiscError {
    DiscError(format!("can't read the PBP file: {e}"))
}

fn read_at(file: &mut dyn ReadSeek, at: u64, out: &mut [u8]) -> io::Result<()> {
    file.seek(SeekFrom::Start(at))?;
    file.read_exact(out)
}

fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// The header's places of the file's parts.
fn parts(file: &mut dyn ReadSeek) -> Result<[u32; 8], DiscError> {
    let mut head = [0u8; 0x28];
    read_at(file, 0, &mut head).map_err(err)?;
    if &head[..4] != b"\0PBP" {
        return Err(DiscError("it isn't a PBP file".into()));
    }
    Ok(std::array::from_fn(|i| le32(&head, 8 + i * 4)))
}

/// Whether the file has PlayStation discs: a PSP's own programs are PBP
/// files too.
pub fn is_playstation(file: &mut dyn ReadSeek) -> Result<bool, DiscError> {
    let psar = parts(file)?[7] as u64;
    let mut magic = [0u8; 8];
    // A PSP program's can be empty, at the file's end.
    Ok(read_at(file, psar, &mut magic).is_ok() && (&magic == b"PSISOIMG" || &magic == b"PSTITLEI"))
}

/// The game's title in the file's `PARAM.SFO`, if it has one.
pub fn title(file: &mut dyn ReadSeek) -> Option<String> {
    let [at, end, ..] = parts(file).ok()?;
    let mut sfo = Vec::new();
    file.seek(SeekFrom::Start(at as u64)).ok()?;
    // A few hundred bytes.
    file.take(end.checked_sub(at)?.min(64 * 1024) as u64).read_to_end(&mut sfo).ok()?;
    if sfo.len() < 20 || &sfo[..4] != b"\0PSF" {
        return None;
    }
    let (keys, values, count) = (le32(&sfo, 8) as usize, le32(&sfo, 12) as usize, le32(&sfo, 16) as usize);
    let text = |from: usize, most: usize| {
        let rest = sfo.get(from..)?;
        let rest = &rest[..rest.len().min(most)];
        Some(String::from_utf8_lossy(rest.split(|b| *b == 0).next()?).trim().to_string())
    };
    for entry in sfo[20..].as_chunks::<16>().0.iter().take(count) {
        let key = u16::from_le_bytes([entry[0], entry[1]]) as usize;
        if text(keys.checked_add(key)?, 64)? == "TITLE" {
            return text(values.checked_add(le32(entry, 12) as usize)?, le32(entry, 4) as usize).filter(|t| !t.is_empty());
        }
    }
    None
}

impl PbpDisc {
    /// The discs in `file`, in order, at least one.
    pub fn open(mut file: Box<dyn ReadSeek>) -> Result<Vec<Self>, DiscError> {
        let psar = parts(file.as_mut())?[7] as u64;
        let mut magic = [0u8; 12];
        read_at(file.as_mut(), psar, &mut magic).map_err(err)?;
        let mut at = vec![psar];
        if magic.starts_with(b"PSTITLEIMG") {
            let mut table = [0u8; MAX_DISCS * 4];
            read_at(file.as_mut(), psar + 0x200, &mut table).map_err(err)?;
            if table.starts_with(b"\0PGD") {
                return Err(encrypted());
            }
            at = (0..MAX_DISCS).map(|i| le32(&table, i * 4) as u64).take_while(|o| *o != 0).map(|o| psar + o).collect();
        }
        let file = Arc::new(Mutex::new(file));
        let discs = at.into_iter().map(|at| Self::open_at(&file, at)).collect::<Result<Vec<_>, _>>()?;
        if discs.is_empty() {
            return Err(DiscError("the PBP file has no discs".into()));
        }
        Ok(discs)
    }

    /// The disc whose part of the file is at `base`.
    fn open_at(shared: &Shared, base: u64) -> Result<Self, DiscError> {
        let mut file = shared.lock().unwrap();
        let mut magic = [0u8; 12];
        read_at(file.as_mut(), base, &mut magic).map_err(err)?;
        if !magic.starts_with(b"PSISOIMG") {
            return Err(DiscError("the PBP file isn't a PlayStation disc".into()));
        }
        let mut id = [0u8; 4];
        read_at(file.as_mut(), base + 0x400, &mut id).map_err(err)?;
        if &id == b"\0PGD" {
            return Err(encrypted());
        }

        // The table of blocks, up to one with no size.
        let mut table = vec![0u8; (DISC_DATA - DISC_BLOCKS) as usize];
        read_at(file.as_mut(), base + DISC_BLOCKS, &mut table).map_err(err)?;
        // The size is 16 bits, with a mark after it in some files.
        let blocks: Vec<(u64, usize)> = table
            .as_chunks::<32>()
            .0
            .iter()
            .map(|b| (base + DISC_DATA + le32(b, 0) as u64, (le32(b, 4) & 0xFFFF) as usize))
            .take_while(|b| b.1 != 0)
            .collect();
        if blocks.is_empty() || blocks.iter().any(|b| b.1 > BLOCK_BYTES) {
            return Err(DiscError("the PBP file's table of blocks is damaged".into()));
        }
        let held = blocks.len() as u32 * BLOCK_SECTORS;

        // The contents: ten bytes each, as a disc's lead-in has them, with
        // times in BCD. First the first track's number, the last's, and
        // where the lead-out is; then the tracks.
        let mut toc = [0u8; 10 * 102];
        read_at(file.as_mut(), base + DISC_TOC, &mut toc).map_err(err)?;
        drop(file);
        let bcd = |b: u8| (b >> 4) as u32 * 10 + (b & 0xF) as u32;
        let frames = |t: &[u8]| (bcd(t[0]) * 60 + bcd(t[1])) * disc::SECTORS_PER_SECOND + bcd(t[2]);
        let entry = |i: usize| &toc[i * 10..i * 10 + 10];
        let count = bcd(entry(1)[7]).clamp(1, 99) as usize;
        let end = frames(&entry(2)[7..]).checked_sub(disc::LEAD_IN).filter(|e| *e > 0).map_or(held, |e| e.min(held));

        // A track's start is its time on the disc, 2 s past its place in
        // the image. Its gap's isn't given alike by all that make these:
        // it's taken as a place in the image, as the first track's is.
        let mut tracks: Vec<Track> = Vec::new();
        for i in 0..count {
            let t = entry(3 + i);
            let start = if i == 0 { 0 } else { frames(&t[7..]).saturating_sub(disc::LEAD_IN) };
            let before = tracks.last().map_or(0, |p| p.start);
            if start >= end || (i > 0 && start <= before) {
                return Err(DiscError(format!("the PBP file's track {} is out of place", i + 1)));
            }
            let gap = if i == 0 { 0 } else { start.saturating_sub(frames(&t[3..])) };
            let pregap = if gap < start - before { gap } else { 0 };
            if let Some(p) = tracks.last_mut() {
                p.length = start - pregap - p.start;
            }
            let kind = if t[0] & 0x40 != 0 { TrackKind::Mode2 } else { TrackKind::Audio };
            tracks.push(Track { number: i as u8 + 1, kind, start, pregap, length: end - start });
        }
        Ok(Self { file: shared.clone(), tracks, blocks, block: vec![0; BLOCK_BYTES], block_at: None, packed: Vec::new() })
    }

    /// Block `n` into [`Self::block`].
    fn load(&mut self, n: u32) -> io::Result<()> {
        if self.block_at == Some(n) {
            return Ok(());
        }
        self.block_at = None;
        let (at, size) = *self.blocks.get(n as usize).ok_or(io::ErrorKind::UnexpectedEof)?;
        let mut file = self.file.lock().unwrap();
        if size == BLOCK_BYTES {
            read_at(file.as_mut(), at, &mut self.block)?;
        } else {
            self.packed.resize(size, 0);
            read_at(file.as_mut(), at, &mut self.packed)?;
            // The last block can be short of 16 sectors.
            self.block.fill(0);
            let mut from = flate2::read::DeflateDecoder::new(&self.packed[..]);
            let mut got = 0;
            while got < BLOCK_BYTES {
                match from.read(&mut self.block[got..])? {
                    0 => break,
                    n => got += n,
                }
            }
        }
        self.block_at = Some(n);
        Ok(())
    }
}

fn encrypted() -> DiscError {
    DiscError("the PBP file is encrypted, as the PlayStation Store's are, which isn't supported".into())
}

impl Disc for PbpDisc {
    fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    fn read_sector(&mut self, sector: u32, out: &mut [u8; SECTOR_BYTES]) -> Result<(), DiscError> {
        if sector >= self.lead_out() {
            return Err(DiscError(format!("sector {sector} is past the disc's end")));
        }
        self.load(sector / BLOCK_SECTORS).map_err(|e| DiscError(format!("can't read sector {sector}: {e}")))?;
        let at = (sector % BLOCK_SECTORS) as usize * SECTOR_BYTES;
        out.copy_from_slice(&self.block[at..at + SECTOR_BYTES]);
        Ok(())
    }
}

/// Packs discs as a PBP file: for the tests, and for `examples/pbp.rs` to
/// make some to try.
pub mod pack {
    use super::*;
    use std::io::{Seek, Write};

    /// `discs`, titled `title`, into `out`.
    pub fn write(title: &str, discs: &mut [Box<dyn Disc>], out: &mut (impl Write + Seek)) -> Result<(), DiscError> {
        let err = |e: io::Error| DiscError(e.to_string());
        let mut name = title.as_bytes().to_vec();
        name.push(0);
        let mut sfo = b"\0PSF\x01\x01\0\0".to_vec();
        for n in [36u32, 44, 1] {
            sfo.extend(n.to_le_bytes());
        }
        sfo.extend([0, 0, 4, 2]);
        for n in [name.len() as u32, name.len() as u32, 0] {
            sfo.extend(n.to_le_bytes());
        }
        sfo.extend(b"TITLE\0\0\0");
        sfo.extend(name);
        sfo.resize(sfo.len().next_multiple_of(4), 0);
        let end = 0x28 + sfo.len() as u32;
        let psar = 0x1_0000u32;
        let mut head = b"\0PBP\0\0\x01\0".to_vec();
        for p in [0x28, end, end, end, end, end, end, psar] {
            head.extend(p.to_le_bytes());
        }
        out.write_all(&head).and_then(|()| out.write_all(&sfo)).map_err(err)?;

        let several = discs.len() > 1;
        let mut base = psar as u64;
        let mut places = Vec::new();
        if several {
            base += 0x8000;
        }
        for d in discs.iter_mut() {
            places.push((base - psar as u64) as u32);
            base = write_disc(d.as_mut(), base, out)?.next_multiple_of(0x8000);
        }
        if several {
            out.seek(SeekFrom::Start(psar as u64)).map_err(err)?;
            out.write_all(b"PSTITLEIMG000000").map_err(err)?;
            out.seek(SeekFrom::Start(psar as u64 + 0x200)).map_err(err)?;
            for p in places {
                out.write_all(&p.to_le_bytes()).map_err(err)?;
            }
        }
        Ok(())
    }

    /// `d` at `base`; gives where it ends.
    fn write_disc(d: &mut dyn Disc, base: u64, out: &mut (impl Write + Seek)) -> Result<u64, DiscError> {
        let err = |e: io::Error| DiscError(e.to_string());
        let bcd = |n: u32| ((n / 10) << 4 | (n % 10)) as u8;
        let time = |n: u32| [bcd(n / 4500), bcd(n / 75 % 60), bcd(n % 75)];
        let tracks = d.tracks().to_vec();
        let end = d.lead_out();
        let mut toc = Vec::new();
        let count = bcd(tracks.len() as u32);
        let mut add = |kind: TrackKind, point: u8, gap: [u8; 3], start: [u8; 3]| {
            toc.extend([if kind == TrackKind::Audio { 0x01 } else { 0x41 }, 0, point]);
            toc.extend(gap);
            toc.push(0);
            toc.extend(start);
        };
        let (first, last) = (tracks[0].kind, tracks[tracks.len() - 1].kind);
        add(first, 0xA0, [0; 3], [1, 0x20, 0]);
        add(last, 0xA1, [0; 3], [count, 0, 0]);
        add(last, 0xA2, [0; 3], time(end + disc::LEAD_IN));
        for t in &tracks {
            add(t.kind, bcd(t.number as u32), time(t.start - t.pregap), time(t.start + disc::LEAD_IN));
        }

        let mut table = Vec::new();
        let mut at = 0u32;
        out.seek(SeekFrom::Start(base + DISC_DATA)).map_err(err)?;
        for n in 0..end.div_ceil(BLOCK_SECTORS) {
            let mut block = vec![0u8; BLOCK_BYTES];
            for (i, s) in block.as_chunks_mut::<SECTOR_BYTES>().0.iter_mut().enumerate() {
                let sector = n * BLOCK_SECTORS + i as u32;
                if sector < end {
                    d.read_sector(sector, s)?;
                }
            }
            let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
            let packed = z.write_all(&block).and_then(|()| z.finish()).map_err(err)?;
            let kept = if packed.len() < BLOCK_BYTES { &packed } else { &block };
            out.write_all(kept).map_err(err)?;
            table.extend(at.to_le_bytes());
            table.extend((kept.len() as u32).to_le_bytes());
            table.extend([0; 24]);
            at += kept.len() as u32;
        }
        for (place, bytes) in [(0, &b"PSISOIMG0000"[..]), (0x400, b"_SLUS_00000"), (DISC_TOC, &toc), (DISC_BLOCKS, &table)] {
            out.seek(SeekFrom::Start(base + place)).map_err(err)?;
            out.write_all(bytes).map_err(err)?;
        }
        Ok(base + DISC_DATA + at as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// A disc whose sectors are filled with noise from their number and
    /// `seed`, or a run of one byte, which compresses.
    struct Made(Vec<Track>, u8);

    impl Disc for Made {
        fn tracks(&self) -> &[Track] {
            &self.0
        }

        fn read_sector(&mut self, sector: u32, out: &mut [u8; SECTOR_BYTES]) -> Result<(), DiscError> {
            let mut x = sector.wrapping_mul(0x9E37_79B9) | 1;
            for b in out.iter_mut() {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                *b = if sector < 16 { x as u8 } else { sector as u8 ^ self.1 };
            }
            Ok(())
        }
    }

    fn made(seed: u8) -> Box<dyn Disc> {
        let t = |number, kind, start, pregap, length| Track { number, kind, start, pregap, length };
        Box::new(Made(vec![t(1, TrackKind::Mode2, 0, 0, 200), t(2, TrackKind::Audio, 350, 150, 40), t(3, TrackKind::Audio, 390, 0, 21)], seed))
    }

    fn packed(title: &str, discs: &mut [Box<dyn Disc>]) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        pack::write(title, discs, &mut out).unwrap();
        out.into_inner()
    }

    fn same(a: &mut dyn Disc, b: &mut dyn Disc) {
        assert_eq!(a.tracks(), b.tracks());
        let (mut x, mut y) = ([0; SECTOR_BYTES], [0; SECTOR_BYTES]);
        for n in (0..a.lead_out()).rev() {
            a.read_sector(n, &mut x).unwrap();
            b.read_sector(n, &mut y).unwrap();
            assert!(x == y, "sector {n}");
        }
        assert!(b.read_sector(a.lead_out(), &mut y).is_err());
    }

    #[test]
    fn a_disc_reads_back_with_its_tracks_and_title() {
        let mut file = Cursor::new(packed("A Game", &mut [made(0)]));
        assert_eq!(title(&mut file).as_deref(), Some("A Game"));
        let mut discs = PbpDisc::open(Box::new(file)).unwrap();
        assert_eq!(discs.len(), 1);
        same(made(0).as_mut(), &mut discs[0]);
        // The first block doesn't compress, and is kept as it is.
        assert_eq!(discs[0].blocks[0].1, BLOCK_BYTES);
        assert!(discs[0].blocks[1].1 < BLOCK_BYTES);
    }

    #[test]
    fn several_discs_in_a_file() {
        let mut discs = PbpDisc::open(Box::new(Cursor::new(packed("Two", &mut [made(1), made(2)])))).unwrap();
        assert_eq!(discs.len(), 2);
        same(made(1).as_mut(), &mut discs[0]);
        same(made(2).as_mut(), &mut discs[1]);
    }

    #[test]
    fn what_isnt_read_says_why() {
        let open = |b: Vec<u8>| PbpDisc::open(Box::new(Cursor::new(b))).err().unwrap().0;
        assert!(open(vec![0; 100]).contains("isn't a PBP"));
        let mut store = packed("A Game", &mut [made(0)]);
        store[0x1_0400..0x1_0404].copy_from_slice(b"\0PGD");
        assert!(open(store).contains("encrypted"));
        let mut psp = packed("A Game", &mut [made(0)]);
        psp[0x1_0000..0x1_0008].fill(0);
        assert!(open(psp).contains("isn't a PlayStation disc"));
        let mut cut = packed("A Game", &mut [made(0)]);
        cut.truncate(0x2_0000);
        assert!(open(cut).contains("can't read"));
    }
}
