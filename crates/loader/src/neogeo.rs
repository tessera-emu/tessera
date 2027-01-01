//! Which Neo Geo cartridge an archive holds.
//!
//! A cartridge is in an archive as the chips it had, each a file, under a
//! short name (`mslug.zip`). It's known by the chips' CRC-32s, which a zip
//! lists in its directory, so nothing is unpacked to tell. What the games
//! are is from MAME's list (`tools/make-neogeo-list.py`).

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek};
use std::sync::LazyLock;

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
    /// Its chips' CRC-32s.
    chips: Vec<u32>,
}

static LIST: LazyLock<Vec<Cartridge>> = LazyLock::new(|| {
    let mut list: Vec<Cartridge> = Vec::new();
    for line in include_str!("neogeo.tsv").lines().filter(|l| !l.starts_with('#')) {
        let mut fields = line.split('\t');
        match (fields.next(), list.last_mut()) {
            // A chip of the last game: a part of one and a fill have no CRC.
            (Some(""), Some(game)) => {
                if let Some(crc) = fields.nth(1).filter(|c| c.len() == 8) {
                    game.chips.push(u32::from_str_radix(crc, 16).expect("the list's CRCs"));
                }
            }
            (Some(name), _) => {
                let (parent, _board, title) = (fields.next().unwrap(), fields.next(), fields.next().unwrap());
                list.push(Cartridge { name, parent, title, chips: Vec::new() });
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
