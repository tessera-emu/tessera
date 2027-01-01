//! Which Neo Geo cartridge an archive holds.
//!
//! A cartridge is in an archive as the chips it had, each a file, under a
//! short name (`mslug.zip`). It's known by the chips' CRC-32s, which a zip
//! lists in its directory, so nothing is unpacked to tell. What the games
//! are is from MAME's list (`tools/make-neogeo-list.py`).

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read, Seek};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};

use zip::result::ZipError;

/// An archive, whole in memory, so several threads can unpack from it.
pub type Archive<'a> = zip::ZipArchive<Cursor<&'a [u8]>>;

/// A cartridge as the list has it.
#[derive(Debug)]
pub struct Cartridge {
    /// MAME's short name: `mslug`.
    pub name: &'static str,
    /// The one it's a variant of, or empty. Its archive can leave out the
    /// chips that one has.
    pub parent: &'static str,
    /// What it's called, with what sets a variant apart as a tag:
    /// `Magician Lord (Home console)`.
    pub title: &'static str,
    /// The kind of board it has, or empty for the plain one.
    pub board: &'static str,
    /// Its chips' CRC-32s.
    chips: Vec<u32>,
    parts: Vec<Part>,
}

/// Where a chip, or a part of one, goes.
#[derive(Debug)]
struct Part {
    /// `P` the program, `S` the text, `M` the sound program (`MX`
    /// scrambled), `V1` and `V2` the samples, and `C` the sprites.
    area: &'static str,
    from: From,
    at: usize,
    size: usize,
    /// How many bytes go side by side, in how many: a chip's every byte in
    /// every second place, say. And whether its words are turned around.
    group: usize,
    every: usize,
    swapped: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum From {
    Chip(u32),
    /// More of the chip before.
    Same,
    /// No chip: a value all over.
    Fill(u8),
}

impl Part {
    fn of(line: &'static str) -> Part {
        let fields: Vec<&str> = line.split('\t').collect();
        let number = |s: &str| usize::from_str_radix(s, 16).expect("the list's numbers");
        let (group, every, swapped) = match fields[5] {
            "load16_byte" => (1, 2, false),
            "load32_byte" => (1, 4, false),
            "load16_word_swap" => (2, 2, true),
            "load32_word_swap" => (2, 4, true),
            _ => (1, 1, false),
        };
        Part {
            area: fields[1],
            from: match fields[5] {
                "continue" => From::Same,
                "fill" => From::Fill(number(fields[2].trim_start_matches("0x")) as u8),
                _ => From::Chip(number(fields[2]) as u32),
            },
            at: number(fields[3]),
            size: number(fields[4]),
            group,
            every,
            swapped,
        }
    }

    /// Where the `i`th byte goes.
    fn place(&self, i: usize) -> usize {
        let i = if self.swapped { i ^ 1 } else { i };
        self.at + i / self.group * self.every + i % self.group
    }

    /// Puts all of `from` in its places.
    fn put(&self, from: &[u8], to: &mut [u8]) {
        let to = to[self.at..].chunks_mut(self.every);
        match (self.group, self.swapped) {
            (1, _) => to.zip(from).for_each(|(to, byte)| to[0] = *byte),
            (_, true) => {
                for (to, from) in to.zip(from.as_chunks::<2>().0) {
                    [to[1], to[0]] = *from;
                }
            }
            _ => to.zip(from.chunks(self.group)).for_each(|(to, from)| to[..from.len()].copy_from_slice(from)),
        }
    }
}

static LIST: LazyLock<Vec<Cartridge>> = LazyLock::new(|| {
    let mut list: Vec<Cartridge> = Vec::new();
    for line in include_str!("neogeo.tsv").lines().filter(|l| !l.starts_with('#')) {
        let mut fields = line.split('\t');
        match (fields.next(), list.last_mut()) {
            // A chip of the last game: a part of one and a fill have no CRC.
            (Some(""), Some(game)) => {
                let mut part = Part::of(line);
                match (part.from, game.parts.last()) {
                    (From::Chip(crc), _) => game.chips.push(crc),
                    (From::Same, Some(last)) => (part.group, part.every, part.swapped) = (last.group, last.every, last.swapped),
                    _ => {}
                }
                game.parts.push(part);
            }
            (Some(name), _) => {
                let (parent, board, title) = (fields.next().unwrap(), fields.next().unwrap(), fields.next().unwrap());
                list.push(Cartridge { name, parent, title, board, chips: Vec::new(), parts: Vec::new() });
            }
            (None, _) => {}
        }
    }
    list
});

static BY_CHIP: LazyLock<HashMap<u32, Vec<usize>>> = LazyLock::new(|| {
    let mut by_chip: HashMap<u32, Vec<usize>> = HashMap::new();
    for (i, game) in LIST.iter().enumerate() {
        for crc in &game.chips {
            by_chip.entry(*crc).or_default().push(i);
        }
    }
    by_chip
});

/// The CRC-32s of the files in a zip, from its directory; `None` if it
/// isn't one.
pub fn chips(file: impl Read + Seek) -> Option<HashSet<u32>> {
    let mut zip = zip::ZipArchive::new(file).ok()?;
    (0..zip.len()).map(|i| zip.by_index_raw(i).ok().map(|f| f.crc32())).collect()
}

/// The cartridge whose chips `have` has, in an archive named `name`, and
/// whether some of them are left to its parent's archive. An archive with
/// several (a game and its variants) is the one it's named for, or else the
/// one the others are variants of.
pub fn find(name: &str, have: &HashSet<u32>) -> Option<(&'static Cartridge, bool)> {
    let stem = name.rsplit(['/', '\\']).next()?.rsplit_once('.').map_or(name, |(s, _)| s).to_ascii_lowercase();
    let maybe: HashSet<usize> = have.iter().filter_map(|c| BY_CHIP.get(c)).flatten().copied().collect();
    let whole = maybe.iter().filter(|i| LIST[**i].chips.iter().all(|c| have.contains(c)));
    // The list has a game before its variants.
    if let Some(i) = whole.min_by_key(|i| (LIST[**i].name != stem, !LIST[**i].parent.is_empty(), **i)) {
        return Some((&LIST[*i], false));
    }
    let part = maybe.iter().filter(|i| {
        let game = &LIST[**i];
        let Some(parent) = LIST.iter().find(|p| p.name == game.parent) else { return false };
        let (shared, own): (Vec<u32>, Vec<u32>) = game.chips.iter().partition(|c| parent.chips.contains(c));
        !shared.is_empty() && !own.is_empty() && own.iter().all(|c| have.contains(c))
    });
    part.min_by_key(|i| (LIST[**i].name != stem, **i)).map(|i| (&LIST[*i], true))
}

/// The cartridge as a `.neo` file has it, from the archives its chips are
/// in, each chip from the first that has it.
pub fn put_together(game: &Cartridge, archives: &[Archive]) -> Result<Vec<u8>, ZipError> {
    let chips = unpack(game, archives)?;
    // The order they have in the file, and where the header has their sizes.
    let areas = ["P", "S", "M", "V1", "V2", "C"];
    let of = |area: &'static str| game.parts.iter().filter(move |p| p.area.trim_end_matches('X') == area);
    let sizes = areas.map(|a| of(a).map(|p| p.place((p.size - 1) | 1) + 1).max().unwrap_or(0).next_multiple_of(2));
    let mut image = vec![0; tessera_neogeo::NEO_HEADER + sizes.iter().sum::<usize>()];
    let mut start = tessera_neogeo::NEO_HEADER;
    for (i, area) in areas.into_iter().enumerate() {
        image[4 + i * 4..8 + i * 4].copy_from_slice(&(sizes[i] as u32).to_le_bytes());
        let to = &mut image[start..start + sizes[i]];
        start += sizes[i];
        let (mut chip, mut done) = (&[][..], 0);
        for part in of(area) {
            match part.from {
                From::Chip(crc) => {
                    chip = &chips[&crc];
                    done = 0;
                }
                From::Same => {}
                From::Fill(value) => {
                    to[part.at..part.at + part.size].fill(value);
                    continue;
                }
            }
            let from = chip.get(done..done + part.size).ok_or(ZipError::FileNotFound)?;
            done += part.size;
            part.put(from, to);
        }
        // The file has the program as its chips do: words low byte first.
        if area == "P" {
            to.as_chunks_mut::<2>().0.iter_mut().for_each(|w| w.swap(0, 1));
        }
    }
    image[..4].copy_from_slice(b"NEO\x01");
    // The file has everything as the console sees it, not as the chips do.
    if !tessera_neogeo::put_right(&mut image, game.board) {
        return Err(ZipError::InvalidArchive("the chips aren't what this board has".into()));
    }
    // The number SNK gave the game, which is in its program.
    if sizes[0] > 0x10A {
        image.copy_within(0x1108..0x110A, 40);
    }
    Ok(image)
}

/// The game's chips by their CRC-32s, unpacked by as many threads as there
/// are processor cores: it's most of what loading a game takes.
fn unpack(game: &Cartridge, archives: &[Archive]) -> Result<HashMap<u32, Vec<u8>>, ZipError> {
    let wanted: HashSet<u32> = game.parts.iter().filter_map(|p| if let From::Chip(crc) = p.from { Some(crc) } else { None }).collect();
    let wanted: Vec<u32> = wanted.into_iter().collect();
    let (next, done) = (AtomicUsize::new(0), Mutex::new(Ok(HashMap::new())));
    let work = || {
        let mut archives = archives.to_vec();
        while let Some(crc) = wanted.get(next.fetch_add(1, Ordering::Relaxed)) {
            let chip = read(*crc, &mut archives);
            let mut done = done.lock().unwrap();
            match (chip, &mut *done) {
                (Ok(chip), Ok(all)) => drop(all.insert(*crc, chip)),
                (Err(e), Ok(_)) => *done = Err(e),
                _ => {}
            }
        }
    };
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(wanted.len());
    std::thread::scope(|scope| (0..workers).for_each(|_| drop(scope.spawn(work))));
    done.into_inner().unwrap()
}

/// The file with the CRC-32 `crc`.
fn read(crc: u32, archives: &mut [Archive]) -> Result<Vec<u8>, ZipError> {
    for zip in archives {
        for i in 0..zip.len() {
            if zip.by_index_raw(i)?.crc32() == crc {
                let mut file = zip.by_index(i)?;
                let mut data = Vec::with_capacity(file.size().min(0x100_0000) as usize);
                file.read_to_end(&mut data)?;
                return Ok(data);
            }
        }
    }
    Err(ZipError::FileNotFound)
}

/// Whether `have`, with a parent's archive's chips added, is all of `game`.
pub fn is_whole(game: &Cartridge, have: &HashSet<u32>) -> bool {
    game.chips.iter().all(|c| have.contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(name: &str) -> HashSet<u32> {
        LIST.iter().find(|g| g.name == name).unwrap().chips.iter().copied().collect()
    }

    #[test]
    fn every_game_is_told_from_the_rest_by_its_chips() {
        assert!(LIST.len() > 270);
        for game in LIST.iter() {
            assert!(!game.chips.is_empty() && !game.title.is_empty(), "{}", game.name);
            assert!(game.parent.is_empty() || LIST.iter().any(|p| p.name == game.parent), "{}", game.name);
            let have = of(game.name);
            let (found, part) = find(&format!("{}.zip", game.name), &have).unwrap();
            assert_eq!((found.name, part), (game.name, false));
            // Under another name too, or a game that has the very same chips.
            let (renamed, _) = find("Renamed.zip", &have).unwrap();
            assert!(is_whole(renamed, &have), "{}", game.name);
        }
        assert_eq!(find("Renamed.zip", &of("mslug")).unwrap().0.title, "Metal Slug - Super Vehicle-001");
    }

    #[test]
    fn chips_are_put_where_their_board_has_them() {
        let part = |line: &'static str| Part::of(line);
        let places = |p: &Part| (0..6).map(|i| p.place(i)).collect::<Vec<_>>();
        assert_eq!(places(&part("\tC\t32ea98e1\t1\t80000\tload16_byte")), [1, 3, 5, 7, 9, 11]);
        assert_eq!(places(&part("\tP\td0466792\t2\t400000\tload32_word_swap")), [3, 2, 7, 6, 11, 10]);
        for line in ["\tC\t1\t3\t8\tload16_byte", "\tP\t1\t2\t8\tload32_word_swap", "\tP\t1\t4\t8\tload16_word_swap", "\tV1\t1\t1\t8\tload"] {
            let (part, mut to, mut same) = (part(line), [0; 40], [0; 40]);
            part.put(b"abcdefgh", &mut to);
            (0..8).for_each(|i| same[part.place(i)] = b"abcdefgh"[i]);
            assert_eq!(to, same, "{line}");
        }
        let game = Cartridge {
            name: "x",
            parent: "",
            title: "X",
            board: "",
            chips: Vec::new(),
            parts: vec![
                Part { size: 4, ..part("\tP\t0\t0\t4\tload16_word_swap") },
                Part { from: From::Chip(crc32fast::hash(b"abcdefgh")), ..part("\tC\t0\t0\t2\tload16_byte") },
                Part { from: From::Same, ..part("\tC\t0\t8\t6\tload16_byte") },
                part("\tS\t7\t0\t4\tfill"),
            ],
        };
        let mut buf = Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut buf);
        for data in [&b"abcdefgh"[..], b""] {
            zip.start_file(format!("{}", data.len()), zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut zip, data).unwrap();
        }
        // The program's chip has the CRC-32 of nothing, 0, and is too short.
        zip.finish().unwrap();
        let bytes = buf.into_inner();
        let zips = [zip::ZipArchive::new(Cursor::new(&bytes[..])).unwrap()];
        assert!(put_together(&game, &zips).is_err());
        let game = Cartridge { parts: game.parts.into_iter().filter(|p| p.area != "P").collect(), ..game };
        let image = put_together(&game, &zips).unwrap();
        assert_eq!(image[4..28], [0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 20, 0, 0, 0]);
        assert_eq!(image[0x1000..], *b"\x07\x07\x07\x07a\0b\0\0\0\0\0c\0d\0e\0f\0g\0h\0");
    }

    #[test]
    fn a_variant_can_leave_chips_to_its_parent() {
        let (parent, all) = (of("maglord"), of("maglordh"));
        let own: HashSet<u32> = all.difference(&parent).copied().collect();
        assert!(!own.is_empty() && own.len() < all.len());
        let (found, part) = find("maglordh.zip", &own).unwrap();
        assert_eq!((found.name, found.parent, part), ("maglordh", "maglord", true));
        assert!(!is_whole(found, &own));
        // Both in one archive: the one it's named for, or the parent.
        let both: HashSet<u32> = all.union(&parent).copied().collect();
        assert_eq!(find("maglordh.zip", &both).unwrap().0.name, "maglordh");
        assert_eq!(find("Magician Lord.zip", &both).unwrap().0.name, "maglord");
        // Something else, and a game with a chip missing.
        assert!(find("x.zip", &HashSet::from([1, 2, 3])).is_none());
        let mut less = of("mslug");
        let gone = *less.iter().next().unwrap();
        less.remove(&gone);
        assert!(find("mslug.zip", &less).is_none());
    }
}
