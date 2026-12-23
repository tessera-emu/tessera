//! `.ecm` files: a disc image without what can be worked out again, each
//! data sector's error-detection and correction codes.
//!
//! After "ECM\0" it's a run of records, each a type and a count: bytes as
//! they are, or sectors with only their data. So where a byte of the image
//! is in the file isn't known before all the records ahead of it have been
//! seen: [`EcmFile`] notes them as far as it has to go. Written from Neill
//! Corlett's description of the format.

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::LazyLock;

use super::ReadSeek;

/// The bytes a record's unit takes in the file, and in the image, by its
/// type: a byte, a mode 1 sector, a mode 2 one from its subheader on
/// (form 1 or 2).
const UNITS: [(u64, u64); 4] = [(1, 1), (3 + 2048, 2352), (4 + 2048, 2336), (4 + 2324, 2336)];

struct Record {
    /// Where it starts in the image, and its data in the file.
    image: u64,
    file: u64,
    kind: u8,
}

/// The image in an `.ecm` file, read like any file.
pub struct EcmFile {
    file: Box<dyn ReadSeek>,
    records: Vec<Record>,
    /// Where the next record is in the file and in the image; none is left
    /// if `done`.
    next: (u64, u64),
    done: bool,
    /// A piece of the file the records are noted from, and where it's from.
    chunk: Vec<u8>,
    chunk_at: u64,
    /// The sector last rebuilt, and where it is in the image.
    sector: [u8; 2352],
    sector_at: Option<u64>,
    at: u64,
    /// Whether to say a length that's a little short rather than read the
    /// whole file to know it.
    guess: bool,
}

impl EcmFile {
    /// `guess`: seeking to the end gives a length that's a little short,
    /// at no cost. Knowing it takes reading the whole file.
    pub fn open(mut file: Box<dyn ReadSeek>, guess: bool) -> io::Result<Self> {
        let mut magic = [0; 4];
        file.seek(SeekFrom::Start(0))?;
        file.read_exact(&mut magic)?;
        if &magic != b"ECM\0" {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "it isn't an ECM file"));
        }
        Ok(Self {
            file,
            records: Vec::new(),
            next: (4, 0),
            done: false,
            chunk: Vec::new(),
            chunk_at: 0,
            sector: [0; 2352],
            sector_at: None,
            at: 0,
            guess,
        })
    }

    /// The file's byte at `at`, for noting records: they're passed in order.
    fn byte(&mut self, at: u64) -> io::Result<u8> {
        if at < self.chunk_at || at >= self.chunk_at + self.chunk.len() as u64 {
            self.chunk.clear();
            self.chunk_at = at;
            self.file.seek(SeekFrom::Start(at))?;
            self.file.by_ref().take(256 * 1024).read_to_end(&mut self.chunk)?;
        }
        self.chunk.get((at - self.chunk_at) as usize).copied().ok_or(io::ErrorKind::UnexpectedEof.into())
    }

    /// Notes the next record.
    fn note(&mut self) -> io::Result<()> {
        let (mut at, image) = self.next;
        let first = self.byte(at)?;
        at += 1;
        let kind = first & 3;
        // The count less one: 5 bits, then 7 more a byte while the top bit
        // says there's another.
        let (mut count, mut more, mut shift) = ((first >> 2 & 0x1F) as u64, first & 0x80 != 0, 5);
        while more {
            let b = self.byte(at)?;
            at += 1;
            if shift > 31 {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "the ECM file is damaged"));
            }
            count |= ((b & 0x7F) as u64) << shift;
            more = b & 0x80 != 0;
            shift += 7;
        }
        if count == 0xFFFF_FFFF {
            self.done = true;
            // Done with its piece of the file too.
            self.chunk = Vec::new();
            return Ok(());
        }
        let (packed, unpacked) = UNITS[kind as usize];
        self.records.push(Record { image, file: at, kind });
        self.next = (at + (count + 1) * packed, image + (count + 1) * unpacked);
        Ok(())
    }
}

impl Read for EcmFile {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while !self.done && self.next.1 <= self.at {
            self.note()?;
        }
        if self.at >= self.next.1 || out.is_empty() {
            return Ok(0);
        }
        let i = self.records.partition_point(|r| r.image <= self.at) - 1;
        let r = &self.records[i];
        let end = self.records.get(i + 1).map_or(self.next.1, |n| n.image);
        let (packed, unpacked) = UNITS[r.kind as usize];
        let past = self.at - r.image;
        let n = if r.kind == 0 {
            let n = (end - self.at).min(out.len() as u64) as usize;
            self.file.seek(SeekFrom::Start(r.file + past))?;
            self.file.read(&mut out[..n])?
        } else {
            let unit = past / unpacked;
            let start = r.image + unit * unpacked;
            let size = unpacked as usize;
            if self.sector_at != Some(start) {
                self.sector_at = None;
                let mut data = [0u8; 4 + 2324];
                self.file.seek(SeekFrom::Start(r.file + unit * packed))?;
                self.file.read_exact(&mut data[..packed as usize])?;
                rebuild(r.kind, &data, &mut self.sector);
                self.sector_at = Some(start);
            }
            // A mode 2 one is from its 17th byte on.
            let sector = &self.sector[2352 - size..];
            let from = (self.at - start) as usize;
            let n = (size - from).min(out.len());
            out[..n].copy_from_slice(&sector[from..from + n]);
            n
        };
        self.at += n as u64;
        Ok(n)
    }
}

impl Seek for EcmFile {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(n) => self.at.checked_add_signed(n),
            SeekFrom::End(n) => {
                let end = if self.guess {
                    self.file.seek(SeekFrom::End(0))?
                } else {
                    while !self.done {
                        self.note()?;
                    }
                    self.next.1
                };
                end.checked_add_signed(n)
            }
        };
        self.at = at.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

/// A sector from a record's unit: all of a mode 1 one, the last 2,336
/// bytes of a mode 2 one (its first 16 are left zero).
fn rebuild(kind: u8, data: &[u8], s: &mut [u8; 2352]) {
    s.fill(0);
    if kind == 1 {
        s[1..11].fill(0xFF);
        s[12..15].copy_from_slice(&data[..3]);
        s[15] = 1;
        s[16..16 + 2048].copy_from_slice(&data[3..3 + 2048]);
        let edc = edc(&s[..0x810]);
        s[0x810..0x814].copy_from_slice(&edc.to_le_bytes());
        correction(s);
        return;
    }
    // The subheader is there twice.
    s[16..20].copy_from_slice(&data[..4]);
    let end = if kind == 2 { 0x818 } else { 0x92C };
    s[20..end].copy_from_slice(&data[..end - 20]);
    let edc = edc(&s[16..end]);
    s[end..end + 4].copy_from_slice(&edc.to_le_bytes());
    if kind == 2 {
        // Worked out as if its time and mode were zero, as they are here.
        correction(s);
    }
}

/// The error-detection code of `data`: a CRC-32 with the polynomial
/// 0x8001801B, bits from the bottom.
fn edc(data: &[u8]) -> u32 {
    static TABLE: LazyLock<[u32; 256]> =
        LazyLock::new(|| std::array::from_fn(|i| (0..8).fold(i as u32, |e, _| e >> 1 ^ if e & 1 != 0 { 0xD801_8001 } else { 0 })));
    data.iter().fold(0, |e, b| e >> 8 ^ TABLE[(e as u8 ^ b) as usize])
}

/// A sector's error-correction codes, P then Q: Reed-Solomon over its
/// bytes from the 13th on, along columns and then diagonals.
fn correction(s: &mut [u8; 2352]) {
    /// Times 2 in the codes' field, and the inverse of times 3.
    static TABLES: LazyLock<([u8; 256], [u8; 256])> = LazyLock::new(|| {
        let double: [u8; 256] = std::array::from_fn(|i| (i << 1 ^ if i & 0x80 != 0 { 0x11D } else { 0 }) as u8);
        let mut third = [0; 256];
        for i in 0..256 {
            third[i ^ double[i] as usize] = i as u8;
        }
        (double, third)
    });
    let (double, third) = &*TABLES;
    for (count, length, step, along, to) in [(86, 24, 2, 86, 0x81C), (52, 43, 86, 88, 0x8C8)] {
        for i in 0..count {
            let mut at = (i >> 1) * step + (i & 1);
            let (mut a, mut b) = (0u8, 0u8);
            for _ in 0..length {
                let v = s[12 + at];
                at = (at + along) % (count * length);
                a = double[(a ^ v) as usize];
                b ^= v;
            }
            let a = third[(double[a as usize] ^ b) as usize];
            s[to + i] = a;
            s[to + count + i] = a ^ b;
        }
    }
}

/// Packs an image as an ECM file: for the tests, and for
/// `examples/convert.rs` to make some to try.
pub fn pack(image: &mut dyn Read, out: &mut dyn io::Write) -> io::Result<()> {
    fn record(out: &mut dyn io::Write, kind: u8, less_one: u32) -> io::Result<()> {
        let mut rest = less_one >> 5;
        let mut b = (less_one as u8 & 0x1F) << 2 | kind;
        while rest > 0 {
            out.write_all(&[b | 0x80])?;
            b = rest as u8 & 0x7F;
            rest >>= 7;
        }
        out.write_all(&[b])
    }
    out.write_all(b"ECM\0")?;
    let mut all = 0;
    // The records of one type put off so far, to be one.
    let mut held: (u8, u32, Vec<u8>) = (0, 0, Vec::new());
    fn put(out: &mut dyn io::Write, held: &mut (u8, u32, Vec<u8>), kind: u8, count: u32, data: &[u8]) -> io::Result<()> {
        if held.1 > 0 && (kind != held.0 || (count > 0 && held.2.len() > 1 << 20)) {
            record(out, held.0, held.1 - 1)?;
            out.write_all(&held.2)?;
            *held = (kind, 0, Vec::new());
        }
        held.0 = kind;
        held.1 += count;
        held.2.extend(data);
        Ok(())
    }
    loop {
        let mut s = Vec::with_capacity(2352);
        image.take(2352).read_to_end(&mut s)?;
        if s.is_empty() {
            break;
        }
        // The whole image's code, carried from sector to sector.
        all = s.iter().fold(all, |e, b| edc(&[e as u8 ^ b]) ^ e >> 8);
        let mut made = [0; 2352];
        let same = |kind: u8, data: &[u8], from: usize, made: &mut [u8; 2352]| {
            rebuild(kind, data, made);
            made[from..] == s[from..]
        };
        if s.len() == 2352 && s[15] == 1 && same(1, &s[12..15].iter().chain(&s[16..16 + 2048]).copied().collect::<Vec<_>>(), 0, &mut made) {
            put(out, &mut held, 1, 1, &s[12..15])?;
            put(out, &mut held, 1, 0, &s[16..16 + 2048])?;
        } else if s.len() == 2352 && same(2, &s[20..20 + 2052], 16, &mut made) {
            put(out, &mut held, 0, 16, &s[..16])?;
            put(out, &mut held, 2, 1, &s[20..20 + 2052])?;
        } else if s.len() == 2352 && same(3, &s[20..20 + 2328], 16, &mut made) {
            put(out, &mut held, 0, 16, &s[..16])?;
            put(out, &mut held, 3, 1, &s[20..20 + 2328])?;
        } else {
            put(out, &mut held, 0, s.len() as u32, &s)?;
        }
    }
    // A change of type lets the last ones go.
    let other = held.0 ^ 1;
    put(out, &mut held, other, 0, &[])?;
    record(out, 0, u32::MAX)?;
    out.write_all(&all.to_le_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use tessera_core::disc::{TrackKind, cooked_sector};

    /// Sectors of each kind and some bytes over, with their codes.
    fn image() -> Vec<u8> {
        let mut out = Vec::new();
        for n in 0..40u32 {
            let mut s = [0; 2352];
            let data: Vec<u8> = (0..2328u32).map(|i| ((i * (n + 3)) >> 3) as u8).collect();
            match n {
                0..10 => {
                    let time: Vec<u8> = [0, 2, n as u8].into_iter().chain(data).collect();
                    rebuild(1, &time, &mut s);
                }
                10..30 => {
                    rebuild(2 + (n % 2) as u8, &data, &mut s);
                    let mut head = [0; 2352];
                    cooked_sector(TrackKind::Mode2, n, &[], &mut head);
                    s[..16].copy_from_slice(&head[..16]);
                }
                _ => s[..2328].copy_from_slice(&data),
            }
            out.extend(s);
        }
        out.extend([1, 2, 3]);
        out
    }

    #[test]
    fn an_image_reads_back_from_anywhere() {
        let image = image();
        let mut packed = Vec::new();
        pack(&mut &image[..], &mut packed).unwrap();
        assert!(packed.len() < image.len() - 5500, "{} of {}", packed.len(), image.len());
        // The end of the records, and the whole image's code.
        assert_eq!(packed[packed.len() - 9..], [&[0xFC, 0xFF, 0xFF, 0xFF, 0x3F][..], &edc(&image).to_le_bytes()].concat());

        let mut f = EcmFile::open(Box::new(Cursor::new(packed.clone())), false).unwrap();
        // Before anything's noted past it, then the end, then back.
        for at in [50_000usize, 94_000, 5, 23_520 + 15, 0] {
            let mut b = vec![0; 3000.min(image.len() - at)];
            f.seek(SeekFrom::Start(at as u64)).unwrap();
            f.read_exact(&mut b).unwrap();
            assert!(b == image[at..at + b.len()], "from {at}");
        }
        assert_eq!(f.seek(SeekFrom::End(0)).unwrap(), image.len() as u64);
        assert_eq!(f.read(&mut [0; 10]).unwrap(), 0);
        f.rewind().unwrap();
        let mut all = Vec::new();
        f.read_to_end(&mut all).unwrap();
        assert!(all == image);

        // A guess at the length notes nothing.
        let mut f = EcmFile::open(Box::new(Cursor::new(packed)), true).unwrap();
        let guess = f.seek(SeekFrom::End(0)).unwrap();
        assert!(guess < image.len() as u64 && f.records.is_empty());
    }

    #[test]
    fn a_damaged_file_ends_in_an_error() {
        let mut packed = Vec::new();
        pack(&mut &image()[..], &mut packed).unwrap();
        packed.truncate(30_000);
        let mut f = EcmFile::open(Box::new(Cursor::new(packed)), false).unwrap();
        assert!(f.seek(SeekFrom::End(0)).is_err());
        assert!(EcmFile::open(Box::new(Cursor::new(b"nope".to_vec())), false).is_err());
    }
}
