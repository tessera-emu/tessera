//! Writes a disc in another format, to try Tessera's reading of it, and
//! checks what it reads back against the disc it was made from.
//!
//!     cargo run --release -p tessera-loader --example convert -- <out> <disc>...
//!
//! The extension of `out` says which: `.pbp` (several discs go in one),
//! `.bin`, `.iso` (2,048 bytes a sector: a disc of data only, and what isn't
//! a file's is lost), `.ccd` and `.mds` (with subcode, left zero) with their
//! images, or `.ecm` after `.bin` or `.iso`. Those with no table of
//! contents read back as one track.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;

use tessera_core::disc::{self as discs, Disc, SECTOR_BYTES, Track, TrackKind};
use tessera_loader::{ReadSeek, disc};

fn open(path: &Path) -> std::io::Result<Box<dyn ReadSeek>> {
    Ok(Box::new(BufReader::new(File::open(path)?)))
}

fn disc_at(path: &Path) -> Box<dyn Disc> {
    let mut beside = |n: &str| open(&path.with_file_name(n));
    disc::open(&path.file_name().unwrap().to_string_lossy(), open(path).expect("disc"), &mut beside).expect("disc")
}

/// `d`'s sectors as a file: whole ones, or only their data.
struct Sectors<'a> {
    disc: &'a mut dyn Disc,
    next: u32,
    left: Vec<u8>,
    cooked: bool,
}

impl Read for Sectors<'_> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.left.is_empty() && self.next < self.disc.lead_out() {
            let mut s = [0; SECTOR_BYTES];
            self.disc.read_sector(self.next, &mut s).map_err(|e| std::io::Error::other(e.0))?;
            self.left = if self.cooked { s[24..24 + 2048].to_vec() } else { s.to_vec() };
            self.next += 1;
        }
        let n = self.left.len().min(out.len());
        out[..n].copy_from_slice(&self.left[..n]);
        self.left.drain(..n);
        Ok(n)
    }
}

fn image(d: &mut dyn Disc, cooked: bool, path: &Path) {
    let mut w = BufWriter::new(File::create(path).unwrap());
    std::io::copy(&mut BufReader::with_capacity(SECTOR_BYTES * 16, Sectors { disc: d, next: 0, left: Vec::new(), cooked }), &mut w).unwrap();
    w.flush().unwrap();
}

fn ccd(tracks: &[Track], end: u32) -> String {
    let mut s = String::from("[CloneCD]\r\nVersion=3\r\n");
    let mut entry = |n: usize, point: u32, control: u32, at: u32| {
        s += &format!("[Entry {n}]\r\nSession=1\r\nPoint=0x{point:02x}\r\nADR=0x01\r\nControl=0x{control:02x}\r\nPLBA={at}\r\n");
    };
    entry(0, 0xA2, 0, end);
    for (i, t) in tracks.iter().enumerate() {
        entry(i + 1, t.number as u32, if t.kind == TrackKind::Audio { 0 } else { 4 }, t.start);
    }
    for t in tracks {
        s += &format!("[TRACK {}]\r\nMODE={}\r\n", t.number, [0, 1, 2][t.kind as usize]);
        if t.pregap > 0 {
            s += &format!("INDEX 0={}\r\n", t.start - t.pregap);
        }
        s += &format!("INDEX 1={}\r\n", t.start);
    }
    s
}

/// An `.mds` for sectors of 2,448 bytes, gaps included.
fn mds(tracks: &[Track], end: u32) -> Vec<u8> {
    let mut b = b"MEDIA DESCRIPTOR\x01\x03".to_vec();
    let blocks = tracks.len() + 1;
    let extra = 0x70 + blocks * 0x50;
    b.resize(extra + blocks * 8, 0);
    let mut put = |at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
    let time = |n: u32| {
        let (m, s, f) = discs::msf(n);
        [m, s, f]
    };
    put(0x14, &[1, 0]);
    put(0x50, &0x58u32.to_le_bytes());
    put(0x58 + 8, &[1, 0, blocks as u8, 1]);
    put(0x58 + 0x14, &0x70u32.to_le_bytes());
    put(0x70 + 4, &[0xA2, 0, 0, 0, 0]);
    put(0x70 + 9, &time(end));
    for (i, t) in tracks.iter().enumerate() {
        let (at, extra) = (0x70 + (i + 1) * 0x50, extra + (i + 1) * 8);
        put(at, &[if t.kind == TrackKind::Audio { 0xA9 } else { 0xAB }, 8, if t.kind == TrackKind::Audio { 0x10 } else { 0x14 }, 0, t.number]);
        put(at + 9, &time(t.start));
        put(at + 0x0C, &(extra as u32).to_le_bytes());
        put(at + 0x10, &2448u16.to_le_bytes());
        put(at + 0x24, &t.start.to_le_bytes());
        put(at + 0x28, &(t.start as u64 * 2448).to_le_bytes());
        put(extra, &if i == 0 { 150 } else { t.pregap }.to_le_bytes());
        put(extra + 4, &t.length.to_le_bytes());
    }
    b
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [out, paths @ ..] = &args[..] else { panic!("a file to write and the discs") };
    let out = Path::new(out);
    let mut from: Vec<Box<dyn Disc>> = paths.iter().map(|p| disc_at(Path::new(p))).collect();
    let (tracks, end) = (from[0].tracks().to_vec(), from[0].lead_out());
    let kind = out.extension().expect("an extension").to_string_lossy().to_lowercase();
    let (mut cooked, mut table) = (false, true);
    match kind.as_str() {
        "pbp" => {
            let mut w = BufWriter::new(File::create(out).expect("the file to write"));
            disc::pbp::pack::write(&out.file_stem().unwrap().to_string_lossy(), &mut from, &mut w).expect("packing");
            w.flush().expect("writing");
        }
        "bin" | "iso" => {
            (cooked, table) = (kind == "iso", false);
            image(from[0].as_mut(), cooked, out);
        }
        "ecm" => {
            table = false;
            cooked = out.to_string_lossy().to_lowercase().ends_with(".iso.ecm");
            let mut w = BufWriter::new(File::create(out).unwrap());
            let mut r = BufReader::with_capacity(SECTOR_BYTES * 16, Sectors { disc: from[0].as_mut(), next: 0, left: Vec::new(), cooked });
            disc::ecm::pack(&mut r, &mut w).unwrap();
            w.flush().unwrap();
        }
        "ccd" => {
            std::fs::write(out, ccd(&tracks, end)).unwrap();
            image(from[0].as_mut(), false, &out.with_extension("img"));
        }
        "mds" => {
            std::fs::write(out, mds(&tracks, end)).unwrap();
            let mut w = BufWriter::new(File::create(out.with_extension("mdf")).unwrap());
            let mut s = [0; SECTOR_BYTES];
            for n in 0..end {
                from[0].read_sector(n, &mut s).unwrap();
                w.write_all(&s).and_then(|()| w.write_all(&[0; 96])).unwrap();
            }
            w.flush().unwrap();
        }
        _ => panic!("can't write .{kind}"),
    }

    let made: Vec<Box<dyn Disc>> = if kind == "pbp" {
        disc::PbpDisc::open(open(out).unwrap()).expect("the file made").into_iter().map(|d| Box::new(d) as Box<dyn Disc>).collect()
    } else {
        vec![disc_at(out)]
    };
    assert_eq!(made.len(), if kind == "pbp" { from.len() } else { 1 });
    let (mut a, mut b) = ([0; SECTOR_BYTES], [0; SECTOR_BYTES]);
    for (i, (mut made, disc)) in made.into_iter().zip(&mut from).enumerate() {
        if table {
            assert_eq!(made.tracks(), disc.tracks(), "disc {}", i + 1);
        }
        assert_eq!(made.lead_out(), disc.lead_out());
        for n in 0..disc.lead_out() {
            disc.read_sector(n, &mut a).unwrap();
            made.read_sector(n, &mut b).unwrap();
            assert!(if cooked { a[24..24 + 2048] == b[24..24 + 2048] } else { a == b }, "disc {}, sector {n}", i + 1);
        }
        println!("{}: disc {}: {} tracks, {} sectors, all the same", out.file_name().unwrap().to_string_lossy(), i + 1, made.tracks().len(), disc.lead_out());
    }
}
