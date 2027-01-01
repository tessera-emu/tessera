//! Disc images: opening them as a [`Disc`], and telling what's on one
//! without reading it all.

use std::collections::BTreeSet;
use std::io::{self, Read, Seek};

use tessera_core::disc::{self, Disc, DiscError, SECTOR_BYTES, TrackKind};

mod chd;
mod cue;
pub mod ecm;
mod image;
pub mod pbp;
pub use chd::ChdDisc;
pub use cue::CueDisc;
pub use pbp::PbpDisc;

/// A file read in pieces.
pub trait ReadSeek: Read + Seek + Send {}

impl<T: Read + Seek + Send> ReadSeek for T {}

/// Opens a file beside the one being read, by its name: the `.bin` files a
/// `.cue` sheet names.
pub type Beside<'a> = dyn FnMut(&str) -> io::Result<Box<dyn ReadSeek>> + 'a;

/// The extensions of disc images, lower case; and of playlists of a
/// game's discs (`.m3u`).
pub const DISC_EXTENSIONS: [&str; 6] = ["cue", "chd", "pbp", "m3u", "ccd", "mds"];

/// The extensions of files that can be a disc image, or part of one, or
/// anything else.
pub const LOOSE_EXTENSIONS: [&str; 4] = ["bin", "img", "iso", "ecm"];

fn extension(name: &str) -> Option<String> {
    name.rsplit_once('.').map(|(_, x)| x.to_ascii_lowercase())
}

/// Whether `name` is a disc image's, by its extension, or could be
/// ([`is_loose`]).
pub fn is_disc(name: &str) -> bool {
    extension(name).is_some_and(|x| DISC_EXTENSIONS.contains(&x.as_str())) || is_loose(name)
}

/// Whether `name` has the extension of a disc image with nothing to say so
/// (`.bin`): only opening it tells whether it's one.
pub fn is_loose(name: &str) -> bool {
    match extension(name).as_deref() {
        // Of a disc image: other files are packed so too.
        Some("ecm") => extension(&name[..name.len() - 4]).is_some_and(|x| x != "ecm" && LOOSE_EXTENSIONS.contains(&x.as_str())),
        Some(x) => LOOSE_EXTENSIONS.contains(&x),
        None => false,
    }
}

fn is_pbp(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".pbp")
}

/// `name` without the `.ecm` a disc image is packed with: what a game's
/// title and saves go by.
pub fn unpacked_name(name: &str) -> &str {
    if is_loose(name) && extension(name).as_deref() == Some("ecm") { &name[..name.len() - 4] } else { name }
}

/// The disc in `file`, named `name`: a playlist's or a `.pbp` file's
/// first. A cue sheet's files are opened with `beside`.
pub fn open(name: &str, file: Box<dyn ReadSeek>, beside: &mut Beside) -> Result<Box<dyn Disc>, DiscError> {
    opened(name, file, beside, false)?.ok_or_else(|| DiscError(format!("{name} isn't a disc image")))
}

/// [`open`] to see what's on the disc, not to play it: the length of one in
/// an `.ecm` file is a little short, as knowing it takes reading it whole.
/// `None` if a file that could be anything ([`is_loose`]) isn't a disc.
pub fn peek(name: &str, file: Box<dyn ReadSeek>, beside: &mut Beside) -> Result<Option<Box<dyn Disc>>, DiscError> {
    opened(name, file, beside, true)
}

/// The image in an `.ecm` file, for any other `file` itself.
fn unpacked(name: &str, file: Box<dyn ReadSeek>, peek: bool) -> io::Result<Box<dyn ReadSeek>> {
    if extension(name).as_deref() == Some("ecm") { Ok(Box::new(ecm::EcmFile::open(file, peek)?)) } else { Ok(file) }
}

fn opened(name: &str, file: Box<dyn ReadSeek>, beside: &mut Beside, peek: bool) -> Result<Option<Box<dyn Disc>>, DiscError> {
    // A file a sheet names can be packed since: `Game.bin.ecm`.
    let beside: &mut Beside = &mut |n: &str| match beside(n) {
        Ok(f) => unpacked(n, f, peek),
        Err(e) if is_loose(n) => {
            let n = format!("{n}.ecm");
            beside(&n).map_or(Err(e), |f| unpacked(&n, f, peek))
        }
        Err(e) => Err(e),
    };
    if is_loose(name) {
        let file = unpacked(name, file, peek).map_err(|e| DiscError(format!("can't read {name}: {e}")))?;
        return Ok(image::lone(file)?.map(|d| Box::new(d) as Box<dyn Disc>));
    }
    known(name, file, beside).map(Some)
}

/// The disc in a file whose extension says what it is.
fn known(name: &str, mut file: Box<dyn ReadSeek>, beside: &mut Beside) -> Result<Box<dyn Disc>, DiscError> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".chd") {
        return Ok(Box::new(ChdDisc::open(file)?));
    }
    if is_pbp(name) {
        return Ok(Box::new(PbpDisc::open(file)?.swap_remove(0)));
    }
    // The sectors of these are beside them, under the same name.
    let mut image = |extension: &str| {
        let stem = &name[..name.len() - 4];
        // As the system tells names apart by case or not.
        beside(&format!("{stem}.{extension}"))
            .or_else(|e| beside(&format!("{stem}.{}", extension.to_ascii_uppercase())).map_err(|_| e))
            .map_err(|e| DiscError(format!("can't open {stem}.{extension}: {e}")))
    };
    if lower.ends_with(".mds") {
        // A few hundred bytes for each track.
        let mut mds = Vec::new();
        file.by_ref().take(1 << 20).read_to_end(&mut mds).map_err(|e| DiscError(format!("can't read {name}: {e}")))?;
        return Ok(Box::new(image::alcohol(&mds, image("mdf")?)?));
    }
    let text = read_text(file)?;
    if lower.ends_with(".ccd") {
        return Ok(Box::new(image::clone_cd(&text, image("img")?)?));
    }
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

/// The discs of the game in `file`, named `name`: a playlist's; a `.pbp`
/// file's, if it has several; or for a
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
    let own: Box<dyn Disc> = if is_pbp(name) {
        let mut discs = PbpDisc::open(file)?;
        if discs.len() > 1 {
            let stem = &name[..name.len() - 4];
            let names = (1..=discs.len()).map(|k| format!("Disc {k}")).collect();
            let discs = discs.into_iter().enumerate().map(|(i, d)| with_sbi(&format!("{stem} (Disc {}).pbp", i + 1), Box::new(d), beside)).collect();
            return Ok(DiscSet { discs, names, first: 0 });
        }
        Box::new(discs.swap_remove(0))
    } else {
        open(name, file, beside)?
    };
    let own = with_sbi(name, own, beside);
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

/// The files in an ISO 9660 disc's root folder, each with the sector it
/// starts at and its length, from its volume descriptor. `data` reads a
/// sector.
fn root_files(pvd: &[u8], data: &mut dyn FnMut(u32) -> Result<Option<Vec<u8>>, DiscError>) -> Result<Vec<(String, u32, u32)>, DiscError> {
    let le = |b: &[u8], at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    let (root, root_size) = (le(pvd, 156 + 2), le(pvd, 156 + 10));
    let mut files: Vec<(String, u32, u32)> = Vec::new();
    for n in 0..root_size.div_ceil(2048).min(16) {
        let Some(dir) = data(root + n)? else {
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
    Ok(files)
}

/// Whether `disc` is a Neo Geo CD's: its root folder has the list of what
/// the console loads first.
pub fn neo_geo(disc: &mut dyn Disc) -> Result<bool, DiscError> {
    let Some(first) = disc.tracks().first().filter(|t| t.kind != TrackKind::Audio).cloned() else {
        return Ok(false);
    };
    let mut sector = [0u8; SECTOR_BYTES];
    let mut data = |n: u32| -> Result<Option<Vec<u8>>, DiscError> {
        if n >= first.end() {
            return Ok(None);
        }
        disc.read_sector(n, &mut sector)?;
        Ok(disc::user_data(&sector).map(<[u8]>::to_vec))
    };
    let Some(pvd) = data(16)?.filter(|d| d.starts_with(b"\x01CD001")) else {
        return Ok(false);
    };
    Ok(root_files(&pvd, &mut data)?.iter().any(|f| f.0 == "IPL.TXT"))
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
    let files = root_files(&pvd, &mut |n| data(disc, n))?;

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

/// Whether `disc` is a PC Engine's or TurboGrafx-CD's: the second sector of
/// its first track that isn't music says so, or the seventeenth for one of
/// Games Express's.
pub fn pc_engine(disc: &mut dyn Disc) -> Result<bool, DiscError> {
    let Some(start) = disc.tracks().iter().find(|t| t.kind != TrackKind::Audio && t.length > 1).map(|t| t.start) else {
        return Ok(false);
    };
    let mut sector = [0u8; SECTOR_BYTES];
    disc.read_sector(start + 1, &mut sector)?;
    if disc::user_data(&sector).is_some_and(tessera_pcengine::is_cd) {
        return Ok(true);
    }
    let at = tessera_pcengine::GAMES_EXPRESS_SECTOR;
    if start != 0 || disc.lead_out() <= at {
        return Ok(false);
    }
    disc.read_sector(at, &mut sector)?;
    Ok(disc::user_data(&sector).is_some_and(tessera_pcengine::is_games_express))
}

/// What a Sega CD disc says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegaCdDisc {
    /// The title in its header, which is laid out as a Genesis cartridge's.
    pub title: String,
    /// The product code: `T-93175`, `MK-4432`.
    pub serial: String,
    /// The region whose consoles start it; empty if none's would.
    pub region: &'static str,
}

/// Whether `disc` is a Sega CD game's, and if so its title, product code
/// and region. All of it is in the first sector. A disc of music counts,
/// and says nothing of itself: the BIOS has a player for it.
pub fn sega_cd(disc: &mut dyn Disc) -> Result<Option<SegaCdDisc>, DiscError> {
    match disc.tracks().first() {
        None => return Ok(None),
        Some(t) if t.kind == TrackKind::Audio => return Ok(Some(SegaCdDisc { title: String::new(), serial: String::new(), region: "" })),
        Some(_) => {}
    }
    let mut sector = [0u8; SECTOR_BYTES];
    disc.read_sector(0, &mut sector)?;
    let Some(data) = disc::user_data(&sector).filter(|d| d.starts_with(b"SEGADISCSYSTEM")) else {
        return Ok(None);
    };
    let Some(header) = tessera_megadrive::Header::parse(data) else {
        return Ok(None);
    };
    // Every disc starts with the license screen's program, which is its
    // region's own: a console compares it with the one in its BIOS and
    // starts no other. This byte of it differs between the three. The
    // header's own region letters are often wrong.
    let region = match data[0x20B] {
        0x7A => "USA",
        0x64 => "Europe",
        0xA1 => "Japan",
        _ => "",
    };
    Ok(Some(SegaCdDisc { serial: header.product().to_string(), title: header.title, region }))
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
    fn a_neo_geo_cd_is_known_by_its_list_of_files() {
        assert!(neo_geo(&mut Image::new("", &[("ABS.TXT", b""), ("IPL.TXT", b"FIX.FIX,0,0\r\n")])).unwrap());
        let mut other = Image::new("Amer  ica", &[("SYSTEM.CNF", b"BOOT = cdrom:\\SLUS_005.94;1")]);
        assert!(!neo_geo(&mut other).unwrap());
        assert_eq!(playstation(&mut other).unwrap().unwrap().serial, "SLUS-00594");
    }

    /// A PC Engine disc as a `.bin` has it: ten sectors of music, then the
    /// game's track.
    pub fn pc_engine_image() -> Vec<u8> {
        let mut out = vec![0u8; 10 * SECTOR_BYTES];
        for i in 0..20u32 {
            let mut data = vec![0u8; 2048];
            if i == 1 {
                data[0x20..0x37].copy_from_slice(b"PC Engine CD-ROM SYSTEM");
            }
            let mut s = [0u8; SECTOR_BYTES];
            disc::cooked_sector(TrackKind::Mode1, 10 + i, &data, &mut s);
            out.extend_from_slice(&s);
        }
        out
    }

    /// One of Games Express's.
    pub fn games_express_image() -> Vec<u8> {
        let mut out = Vec::new();
        for i in 0..20u32 {
            let data: &[u8] = if i == 16 { b"\x01CD001\x01\x00HACKER CD ROM SYSTEM    " } else { &[] };
            let mut s = [0u8; SECTOR_BYTES];
            disc::cooked_sector(TrackKind::Mode1, i, data, &mut s);
            out.extend_from_slice(&s);
        }
        out
    }

    /// A Sega CD disc's first sectors, with `region` as its license
    /// program's telling byte.
    pub fn sega_cd_image(region: u8) -> Vec<Vec<u8>> {
        let mut s = vec![vec![0u8; 2048]; 20];
        let mut put = |at: usize, text: &[u8]| s[0][at..at + text.len()].copy_from_slice(text);
        put(0, b"SEGADISCSYSTEM  ");
        put(0x100, b"SEGA GENESIS    ");
        put(0x120, &[b' '; 0x60]);
        put(0x150, b"TEST   GAME");
        put(0x180, b"GM T-93175 -00");
        put(0x1F0, b"J");
        put(0x20B, &[region]);
        s
    }

    #[test]
    fn a_sega_cd_disc_says_what_it_is() {
        let disc = |sectors: Vec<Vec<u8>>, kind| {
            let track = Track { number: 1, kind, start: 0, pregap: 0, length: sectors.len() as u32 };
            Image(sectors, vec![track])
        };
        // The license program, not the header's J, says the region.
        for (byte, region) in [(0x7A, "USA"), (0x64, "Europe"), (0xA1, "Japan"), (0, "")] {
            let mut d = disc(sega_cd_image(byte), TrackKind::Mode2);
            assert_eq!(sega_cd(&mut d).unwrap(), Some(SegaCdDisc { title: "TEST GAME".into(), serial: "T-93175".into(), region }));
            assert_eq!(playstation(&mut d).unwrap(), None);
        }
        assert_eq!(sega_cd(&mut disc(vec![vec![0; 2048]; 20], TrackKind::Mode2)).unwrap(), None);
        // A music CD, for the BIOS's player.
        assert_eq!(sega_cd(&mut disc(vec![vec![0; 2352]; 20], TrackKind::Audio)).unwrap(), Some(SegaCdDisc { title: String::new(), serial: String::new(), region: "" }));
        assert_eq!(sega_cd(&mut Image::new("Amer  ica", &[("SYSTEM.CNF", b"BOOT = cdrom:\\SLUS_005.94;1\r\n")])).unwrap(), None);
    }

    /// Whole sectors of a PlayStation disc, as a `.bin` has them.
    fn whole_image() -> Vec<u8> {
        let mut d = Image::new("Amer  ica", &[("SYSTEM.CNF", b"BOOT = cdrom:\\SLUS_005.94;1\r\n")]);
        let mut s = [0; SECTOR_BYTES];
        (0..d.lead_out())
            .flat_map(|n| {
                d.read_sector(n, &mut s).unwrap();
                s
            })
            .collect()
    }

    #[test]
    fn every_kind_of_file_opens_as_its_disc() {
        let image = whole_image();
        let mut packed = Vec::new();
        ecm::pack(&mut &image[..], &mut packed).unwrap();
        let sheet = |n: &str| format!("FILE \"{n}\" BINARY\nTRACK 01 MODE2/2352\nINDEX 01 00:00:00\n").into_bytes();
        let files = [
            ("Game.bin", image.clone()),
            ("Game.img.ecm", packed.clone()),
            ("Packed.bin.ecm", packed),
            // Its file has been packed since.
            ("Packed.cue", sheet("Packed.bin")),
            ("Clone.ccd", b"[TRACK 1]\nMODE=2\nINDEX 1=0\n".to_vec()),
            ("Clone.IMG", image),
            ("notes.bin", vec![7; 3_000_000]),
        ];
        let mut beside = |n: &str| -> io::Result<Box<dyn ReadSeek>> {
            let (_, data) = files.iter().find(|f| f.0 == n).ok_or(io::ErrorKind::NotFound)?;
            Ok(Box::new(io::Cursor::new(data.clone())))
        };
        for name in ["Game.bin", "Game.img.ecm", "Packed.cue", "Clone.ccd"] {
            assert!(is_disc(name));
            for look in [true, false] {
                let file = beside(name).unwrap();
                let mut d = if look { peek(name, file, &mut beside).unwrap().unwrap() } else { open(name, file, &mut beside).unwrap() };
                assert_eq!(playstation(d.as_mut()).unwrap().unwrap().serial, "SLUS-00594", "{name}");
                assert!(look || d.lead_out() == 28, "{name}");
            }
        }
        let file = beside("notes.bin").unwrap();
        assert!(peek("notes.bin", file, &mut beside).unwrap().is_none());
        assert!(is_loose("a.BIN") && is_loose("a.iso.ecm") && !is_loose("a.txt.ecm") && !is_loose("a.cue") && !is_disc("bin"));
        assert_eq!(["Game (USA).bin.ecm", "Game.bin", "a.txt.ecm"].map(unpacked_name), ["Game (USA).bin", "Game.bin", "a.txt.ecm"]);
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
