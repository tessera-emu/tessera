//! Disc images: opening them as a [`Disc`], and telling what's on one
//! without reading it all.

use std::collections::BTreeSet;
use std::io::{self, Read, Seek};

use tessera_core::disc::{self, Disc, DiscError, SECTOR_BYTES, TrackKind};

mod chd;
mod cue;
pub use chd::ChdDisc;
pub use cue::CueDisc;

/// A file read in pieces.
pub trait ReadSeek: Read + Seek + Send {}

impl<T: Read + Seek + Send> ReadSeek for T {}

/// Opens a file beside the one being read, by its name: the `.bin` files a
/// `.cue` sheet names.
pub type Beside<'a> = dyn FnMut(&str) -> io::Result<Box<dyn ReadSeek>> + 'a;

/// The extensions of disc images, lower case; and of playlists of a
/// game's discs (`.m3u`).
pub const DISC_EXTENSIONS: [&str; 3] = ["cue", "chd", "m3u"];

/// Whether `name` is a disc image's, by its extension.
pub fn is_disc(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    DISC_EXTENSIONS.iter().any(|e| lower.rsplit_once('.').is_some_and(|(_, x)| x == *e))
}

/// The disc in `file`, named `name`: a playlist's first. A cue sheet's
/// files are opened with `beside`.
pub fn open(name: &str, file: Box<dyn ReadSeek>, beside: &mut Beside) -> Result<Box<dyn Disc>, DiscError> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".chd") {
        return Ok(Box::new(ChdDisc::open(file)?));
    }
    let text = read_text(file)?;
    if lower.ends_with(".m3u") {
        let first = playlist(&text).into_iter().next().ok_or_else(|| DiscError(format!("{name} lists no disc")))?;
        return open_listed(&first, beside);
    }
    Ok(Box::new(CueDisc::open(&text, beside)?))
}

/// A cue sheet's or a playlist's text: a few lines, so anything much
/// longer isn't one.
fn read_text(file: Box<dyn ReadSeek>) -> Result<String, DiscError> {
    let mut text = Vec::new();
    file.take(64 * 1024).read_to_end(&mut text).map_err(|e| DiscError(format!("can't read the sheet: {e}")))?;
    Ok(String::from_utf8_lossy(&text).into_owned())
}

/// A disc a playlist names, which may be in a folder beside it
/// (`Discs/Game (Disc 1).cue`): its cue sheet's files are beside it there.
fn open_listed(name: &str, beside: &mut Beside) -> Result<Box<dyn Disc>, DiscError> {
    let file = beside(name).map_err(|e| DiscError(format!("can't open {name}: {e}")))?;
    let dir = &name[..name.rfind(['/', '\\']).map_or(0, |i| i + 1)];
    open(name, file, &mut |other: &str| beside(&format!("{dir}{other}")))
}

/// The discs an `.m3u` playlist lists: a name a line, `#` lines skipped.
pub fn playlist(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_string).collect()
}

/// The disc number in a name (`Game (USA) (Disc 2).chd`: 2), and where
/// its tag is.
pub fn disc_number(name: &str) -> Option<(u32, std::ops::Range<usize>)> {
    let mut from = 0;
    while let Some(i) = name[from..].find("(Disc ") {
        let start = from + i;
        let digits = name[start + 6..].bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 && name[start + 6 + digits..].starts_with(')') {
            return Some((name[start + 6..start + 6 + digits].parse().ok()?, start..start + 7 + digits));
        }
        from = start + 1;
    }
    None
}

/// A game's discs, in order, with a name for each (`Disc 2`) and which
/// one to start with.
pub struct DiscSet {
    pub discs: Vec<Box<dyn Disc>>,
    pub names: Vec<String>,
    pub first: usize,
}

/// The discs of the game in `file`, named `name`: a playlist's; or for a
/// disc named `(Disc N)`, it and the others beside it named alike but for
/// the number; or just it. The set starts at `file`'s disc (a playlist's
/// first).
pub fn open_set(name: &str, file: Box<dyn ReadSeek>, beside: &mut Beside) -> Result<DiscSet, DiscError> {
    let label = |n: &str| match disc_number(n) {
        Some((k, _)) => format!("Disc {k}"),
        None => n.rsplit(['/', '\\']).next().unwrap_or(n).rsplit_once('.').map_or(n, |(stem, _)| stem).to_string(),
    };
    if name.to_ascii_lowercase().ends_with(".m3u") {
        let listed = playlist(&read_text(file)?);
        if listed.is_empty() {
            return Err(DiscError(format!("{name} lists no disc")));
        }
        let discs = listed.iter().map(|n| Ok(with_sbi(n, open_listed(n, beside)?, beside))).collect::<Result<_, DiscError>>()?;
        return Ok(DiscSet { discs, names: listed.iter().map(|n| label(n)).collect(), first: 0 });
    }
    let own = with_sbi(name, open(name, file, beside)?, beside);
    let Some((number, tag)) = disc_number(name) else {
        return Ok(DiscSet { discs: vec![own], names: vec![label(name)], first: 0 });
    };
    let (mut discs, mut names, mut own) = (Vec::new(), Vec::new(), Some(own));
    // Up to the first number past this one's that isn't there.
    for k in 1..=20 {
        let other = format!("{}(Disc {k}){}", &name[..tag.start], &name[tag.end..]);
        let disc = if k == number {
            own.take()
        } else {
            match beside(&other) {
                Ok(f) => Some(with_sbi(&other, open(&other, f, beside)?, beside)),
                Err(_) if k > number => break,
                Err(_) => None,
            }
        };
        if let Some(d) = disc {
            discs.push(d);
            names.push(label(&other));
        }
    }
    let first = names.iter().position(|n| *n == format!("Disc {number}")).unwrap_or(0);
    Ok(DiscSet { discs, names, first })
}

/// `disc`, named `name`, with the LibCrypt marks of the `.sbi` file beside
/// it, if there is one: named as the disc (`Game (Europe).sbi`, as
/// DuckStation finds them), or as redump names them, by the serial
/// (`SLES_022.07.sbi`). Without one, a protected disc plays as a copy.
pub fn with_sbi(name: &str, mut disc: Box<dyn Disc>, beside: &mut Beside) -> Box<dyn Disc> {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let folder = &name[..name.rfind(['/', '\\']).map_or(0, |i| i + 1)];
    let mut names = vec![format!("{stem}.sbi")];
    if let Ok(Some(ps)) = playstation(disc.as_mut())
        && let Some((prefix, number)) = ps.serial.split_once('-')
        && number.len() == 5
    {
        // SLES-02207: SLES_022.07.sbi.
        names.push(format!("{folder}{prefix}_{}.{}.sbi", &number[..3], &number[3..]));
        names.push(format!("{folder}{}.sbi", ps.serial));
    }
    for n in names {
        let Ok(mut file) = beside(&n) else { continue };
        let mut data = Vec::new();
        if file.by_ref().take(64 * 1024).read_to_end(&mut data).is_ok()
            && let Some(damaged) = sbi_sectors(&data)
        {
            return Box::new(Protected { disc, damaged });
        }
    }
    disc
}

/// The sectors a `.sbi` file lists: after "SBI\0", for each, its place in
/// minutes, seconds and frames (BCD), a type, and the subchannel Q it has
/// (10 bytes for type 1, 3 for the others).
fn sbi_sectors(data: &[u8]) -> Option<BTreeSet<u32>> {
    let rest = data.strip_prefix(b"SBI\0")?;
    let bcd = |b: u8| (b >> 4) as u32 * 10 + (b & 0xF) as u32;
    let mut sectors = BTreeSet::new();
    let mut at = 0;
    while at < rest.len() {
        let [m, s, f, kind] = *rest.get(at..at + 4)? else { return None };
        at += 4 + match kind {
            1 => 10,
            2 | 3 => 3,
            _ => return None,
        };
        sectors.insert(disc::sector_at(bcd(m), bcd(s), bcd(f))?);
    }
    (at == rest.len()).then_some(sectors)
}

/// A disc and its LibCrypt marks ([`with_sbi`]).
struct Protected {
    disc: Box<dyn Disc>,
    damaged: BTreeSet<u32>,
}

impl Disc for Protected {
    fn tracks(&self) -> &[tessera_core::Track] {
        self.disc.tracks()
    }

    fn read_sector(&mut self, sector: u32, out: &mut [u8; SECTOR_BYTES]) -> Result<(), DiscError> {
        self.disc.read_sector(sector, out)
    }

    fn lead_out(&self) -> u32 {
        self.disc.lead_out()
    }

    fn track_at(&self, sector: u32) -> Option<&tessera_core::Track> {
        self.disc.track_at(sector)
    }

    fn subq_damaged(&self, sector: u32) -> bool {
        self.damaged.contains(&sector)
    }
}

/// The regions a disc can say it's for.
pub const REGIONS: [&str; 3] = ["USA", "Europe", "Japan"];

/// What a PlayStation disc says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayStationDisc {
    /// The serial the game's boot file is named with, as it's printed on
    /// the case: `SLUS-00594`. Empty for the few early discs that boot
    /// `PSX.EXE` instead.
    pub serial: String,
    /// Where it was sold: `USA` (with Canada), `Europe` or `Japan`; empty
    /// if the disc doesn't say.
    pub region: &'static str,
}

/// Whether `disc` is a PlayStation game's, and if so its serial and
/// region. Reads a handful of sectors: the license, the volume descriptor,
/// the root folder and `SYSTEM.CNF`.
pub fn playstation(disc: &mut dyn Disc) -> Result<Option<PlayStationDisc>, DiscError> {
    let Some(first) = disc.tracks().first().filter(|t| t.kind != TrackKind::Audio).cloned() else {
        return Ok(None);
    };
    let mut sector = [0u8; SECTOR_BYTES];
    let mut data = |disc: &mut dyn Disc, n: u32| -> Result<Option<Vec<u8>>, DiscError> {
        if n >= first.end() {
            return Ok(None);
        }
        disc.read_sector(n, &mut sector)?;
        Ok(disc::user_data(&sector).map(<[u8]>::to_vec))
    };

    // The license text the boot ROM checks for: "Licensed by Sony Computer
    // Entertainment Amer ica", "Euro pe" or "Inc." (Japan), with spaces.
    let license: String = data(disc, 4)?.unwrap_or_default().iter().filter(|b| b.is_ascii_graphic()).map(|&b| b as char).collect();
    let licensed = license.find("SonyComputerEntertainment").map(|at| &license[at + 25..]);
    let license_region = match licensed {
        Some(r) if r.starts_with("Amer") => "USA",
        Some(r) if r.starts_with("Euro") => "Europe",
        Some(r) if r.starts_with("Inc") => "Japan",
        _ => "",
    };

    // ISO 9660: the primary volume descriptor, then its root folder.
    let Some(pvd) = data(disc, 16)? else {
        return Ok(None);
    };
    if &pvd[..6] != b"\x01CD001" {
        return Ok(licensed.map(|_| PlayStationDisc { serial: String::new(), region: license_region }));
    }
    let le = |b: &[u8], at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    let (root, root_size) = (le(&pvd, 156 + 2), le(&pvd, 156 + 10));
    let mut files: Vec<(String, u32, u32)> = Vec::new();
    for n in 0..root_size.div_ceil(2048).min(16) {
        let Some(dir) = data(disc, root + n)? else {
            break;
        };
        let mut at = 0;
        while at + 33 < dir.len() && dir[at] != 0 {
            let len = dir[at] as usize;
            let name_len = dir[at + 32] as usize;
            if at + 33 + name_len <= dir.len() {
                let name = String::from_utf8_lossy(&dir[at + 33..at + 33 + name_len]).to_ascii_uppercase();
                let name = name.split(';').next().unwrap_or("").to_string();
                files.push((name, le(&dir, at + 2), le(&dir, at + 10)));
            }
            at += len.max(1);
        }
    }

    let mut serial = String::new();
    if let Some((_, at, size)) = files.iter().find(|f| f.0 == "SYSTEM.CNF") {
        let mut text = Vec::new();
        for n in 0..size.div_ceil(2048).min(4) {
            if let Some(d) = data(disc, at + n)? {
                text.extend_from_slice(&d);
            }
        }
        text.truncate(*size as usize);
        serial = boot_serial(&String::from_utf8_lossy(&text)).unwrap_or_default();
    } else if !files.iter().any(|f| f.0 == "PSX.EXE") && licensed.is_none() {
        return Ok(None);
    }
    let region = if license_region.is_empty() { serial_region(&serial) } else { license_region };
    Ok(Some(PlayStationDisc { serial, region }))
}

/// The serial in `SYSTEM.CNF`'s `BOOT = cdrom:\SLUS_005.94;1` line:
/// `SLUS-00594`.
fn boot_serial(cnf: &str) -> Option<String> {
    let line = cnf.lines().find(|l| l.trim_start().to_ascii_uppercase().starts_with("BOOT"))?;
    let path = line.split_once('=')?.1.trim();
    let file = path.rsplit(['\\', '/', ':']).next()?.split(';').next()?.trim();
    let serial: String = file.chars().filter(|c| *c != '.').map(|c| if c == '_' { '-' } else { c.to_ascii_uppercase() }).collect();
    (!serial.is_empty()).then_some(serial)
}

/// The region a serial's prefix stands for: `SLUS` and `SCUS` are the USA's.
fn serial_region(serial: &str) -> &'static str {
    match serial.get(2..4) {
        Some("US") => "USA",
        Some("ES" | "ED") => "Europe",
        Some("PS" | "PM") => "Japan",
        _ => "",
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use tessera_core::Track;

    /// A Mode 2 disc of ISO 9660 sectors, as `playstation` reads them.
    pub struct Image(pub Vec<Vec<u8>>, Vec<Track>);

    impl Image {
        /// A disc with `files` in its root folder, licensed for `region`
        /// ("Amer  ica", say) unless that's empty.
        pub fn new(license: &str, files: &[(&str, &[u8])]) -> Self {
            let mut s = vec![vec![0u8; 2048]; 28];
            let text = format!("          Licensed  by          Sony Computer Entertainment {license}");
            if !license.is_empty() {
                s[4][..text.len()].copy_from_slice(text.as_bytes());
            }
            s[16][..6].copy_from_slice(b"\x01CD001");
            s[16][158..162].copy_from_slice(&22u32.to_le_bytes());
            s[16][166..170].copy_from_slice(&2048u32.to_le_bytes());
            let mut at = 0;
            for (i, (name, data)) in files.iter().enumerate() {
                let sector = 23 + i as u32;
                let name = format!("{name};1");
                let len = 33 + name.len() + (name.len() + 1) % 2;
                let r = &mut s[22][at..at + len];
                r[0] = len as u8;
                r[2..6].copy_from_slice(&sector.to_le_bytes());
                r[10..14].copy_from_slice(&(data.len() as u32).to_le_bytes());
                r[32] = name.len() as u8;
                r[33..33 + name.len()].copy_from_slice(name.as_bytes());
                s[sector as usize][..data.len()].copy_from_slice(data);
                at += len;
            }
            let track = Track { number: 1, kind: TrackKind::Mode2, start: 0, pregap: 0, length: s.len() as u32 };
            Self(s, vec![track])
        }
    }

    impl Disc for Image {
        fn tracks(&self) -> &[Track] {
            &self.1
        }

        fn read_sector(&mut self, sector: u32, out: &mut [u8; SECTOR_BYTES]) -> Result<(), DiscError> {
            let data = self.0.get(sector as usize).ok_or_else(|| DiscError("past the end".into()))?;
            disc::cooked_sector(TrackKind::Mode2, sector, data, out);
            Ok(())
        }
    }

    #[test]
    fn a_sbi_file_marks_its_sectors_on_the_disc() {
        // Two entries, as redump's: 03:13:10 with type 1's Q, 00:02:05 type 3.
        let mut sbi = b"SBI\0".to_vec();
        sbi.extend([0x03, 0x13, 0x10, 1, 0x41, 1, 1, 3, 0x13, 0x10, 0, 3, 0x53, 0x10]);
        sbi.extend([0x00, 0x02, 0x05, 3, 0, 0, 0]);
        assert_eq!(sbi_sectors(&sbi), Some(BTreeSet::from([(3 * 60 + 13) * 75 + 10 - 150, 5])));
        assert_eq!(sbi_sectors(&sbi[..sbi.len() - 1]), None, "cut short");

        // Found by the serial, as redump names it, beside the disc.
        let cnf = b"BOOT = cdrom:\\SLES_022.07;1\r\n";
        let disc: Box<dyn Disc> = Box::new(Image::new("Euro pe", &[("SYSTEM.CNF", cnf)]));
        let mut beside = |n: &str| -> io::Result<Box<dyn ReadSeek>> {
            match n {
                "SLES_022.07.sbi" => Ok(Box::new(io::Cursor::new(sbi.clone()))),
                _ => Err(io::ErrorKind::NotFound.into()),
            }
        };
        let disc = with_sbi("Game (Europe).chd", disc, &mut beside);
        assert!(disc.subq_damaged(5) && !disc.subq_damaged(6));
    }

    #[test]
    fn a_playstation_disc_gives_its_serial_and_region() {
        let cnf = b"BOOT = cdrom:\\SLUS_005.94;1\r\nTCB = 4\r\nEVENT = 10\r\nSTACK = 801FFFF0\r\n";
        let mut d = Image::new("Amer  ica", &[("SYSTEM.CNF", cnf), ("SLUS_005.94", b"PS-X EXE")]);
        assert_eq!(playstation(&mut d).unwrap(), Some(PlayStationDisc { serial: "SLUS-00594".into(), region: "USA" }));

        // The serial's prefix, when the license doesn't say.
        let mut d = Image::new("", &[("SYSTEM.CNF", b"BOOT=cdrom:SCES_003.44;1")]);
        assert_eq!(playstation(&mut d).unwrap(), Some(PlayStationDisc { serial: "SCES-00344".into(), region: "Europe" }));

        let mut d = Image::new("Inc.", &[("PSX.EXE", b"PS-X EXE")]);
        assert_eq!(playstation(&mut d).unwrap(), Some(PlayStationDisc { serial: String::new(), region: "Japan" }));
    }

    #[test]
    fn other_discs_are_not_playstation_games() {
        assert_eq!(playstation(&mut Image::new("", &[("README.TXT", b"hello")])).unwrap(), None);
        let mut audio = Image::new("", &[]);
        audio.1[0].kind = TrackKind::Audio;
        assert_eq!(playstation(&mut audio).unwrap(), None);
    }

    #[test]
    fn boot_lines_as_discs_have_them() {
        assert_eq!(boot_serial("BOOT=cdrom:\\EXE\\SLPS_011.23;1").as_deref(), Some("SLPS-01123"));
        assert_eq!(boot_serial("boot = cdrom:\\\\SCUS_944.55;1").as_deref(), Some("SCUS-94455"));
        assert_eq!(boot_serial("TCB=4"), None);
        assert_eq!(serial_region("SLPM-86000"), "Japan");
    }
}
