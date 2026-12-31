//! What the user played and marked: when each game was last played, and
//! their favorites. Kept by the system and name the game's saves use
//! ([`Entry::files_key`](crate::library::Entry::files_key)), so it
//! follows a game whose folder moves (on Android, picking a folder again
//! changes every game's location).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// The first line of the file. Change it when the format changes.
const VERSION: &str = "tessera played 1";

#[derive(Debug, Default)]
pub struct Played {
    /// Where it's kept; `None` to keep it only in memory.
    path: Option<PathBuf>,
    games: HashMap<String, Record>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Record {
    /// When it was last started, in milliseconds since 1970; 0 if never.
    last: u64,
    favorite: bool,
    /// How long it's been played, in seconds.
    time: u64,
}

impl Played {
    /// What's kept at `path`; nothing yet if there's no file (or it's of
    /// another version).
    pub fn load(path: &Path) -> Self {
        Self {
            path: Some(path.to_path_buf()),
            games: Self::read(&std::fs::read_to_string(path).unwrap_or_default()),
        }
    }

    fn read(text: &str) -> HashMap<String, Record> {
        let mut lines = text.lines();
        if lines.next() == Some(VERSION) {
            lines
                .filter_map(|line| {
                    let mut f = line.split('\t');
                    let stem = f.next()?.to_string();
                    let last = f.next()?.parse().ok()?;
                    let favorite = f.next()? == "1";
                    // Not in files from before it was counted.
                    let time = f.next().and_then(|t| t.parse().ok()).unwrap_or(0);
                    Some((
                        stem,
                        Record {
                            last,
                            favorite,
                            time,
                        },
                    ))
                })
                .collect()
        } else {
            HashMap::new()
        }
    }

    /// Add what's kept at `from` to what's kept at `to`: the history
    /// follows the saves to another folder.
    pub fn add_file(from: &Path, to: &Path) -> std::io::Result<()> {
        if from == to || !from.exists() {
            return Ok(());
        }
        let mut both = Self::load(to);
        for (stem, r) in Self::load(from).games {
            let record = both.games.entry(stem).or_default();
            // The same in both: one is a copy of the other.
            if *record == r {
                continue;
            }
            record.last = record.last.max(r.last);
            record.favorite |= r.favorite;
            record.time += r.time;
        }
        both.write(to)
    }

    /// Add what was played at `from` since it was `before` to what's kept
    /// at `to`.
    pub fn add_since(before: &str, from: &Path, to: &Path) -> std::io::Result<()> {
        let before = Self::read(before);
        let mut now = Self::load(from).games;
        before
            .keys()
            .for_each(|stem| _ = now.entry(stem.clone()).or_default());
        let mut both = Self::load(to);
        let mut any = false;
        for (stem, r) in now {
            let was = before.get(&stem).copied().unwrap_or_default();
            if r == was {
                continue;
            }
            any = true;
            let record = both.games.entry(stem).or_default();
            record.last = record.last.max(r.last);
            record.time += r.time.saturating_sub(was.time);
            if r.favorite != was.favorite {
                record.favorite = r.favorite;
            }
        }
        if any { both.write(to) } else { Ok(()) }
    }

    /// Give the games kept by name alone, as they were before each system
    /// had its own, the keys `keys` has for the name, if any. The first gets
    /// the time played, and with `true` it's the only one that was. Whether
    /// any had some.
    pub fn give_systems(&mut self, keys: impl Fn(&str) -> (Vec<String>, bool)) -> bool {
        let old: Vec<String> = self
            .games
            .keys()
            .filter(|k| !k.contains('/'))
            .cloned()
            .collect();
        let mut any = false;
        for name in old {
            let (keys, sure) = keys(&name);
            if keys.is_empty() {
                continue;
            }
            let r = self.games.remove(&name).unwrap_or_default();
            for (i, key) in keys.into_iter().enumerate() {
                let to = self.games.entry(key).or_default();
                to.favorite |= r.favorite;
                if i == 0 || !sure {
                    to.last = to.last.max(r.last);
                }
                if i == 0 {
                    to.time += r.time;
                }
            }
            any = true;
        }
        if any {
            self.save();
        }
        any
    }

    /// When the game was last started (milliseconds since 1970).
    pub fn last_played(&self, stem: &str) -> Option<u64> {
        self.games.get(stem).map(|r| r.last).filter(|&t| t > 0)
    }

    pub fn is_favorite(&self, stem: &str) -> bool {
        self.games.get(stem).is_some_and(|r| r.favorite)
    }

    pub fn any_played(&self) -> bool {
        self.games.values().any(|r| r.last > 0)
    }

    pub fn any_favorite(&self) -> bool {
        self.games.values().any(|r| r.favorite)
    }

    /// The game started last.
    pub fn most_recent(&self) -> Option<&str> {
        self.games
            .iter()
            .filter(|(_, r)| r.last > 0)
            .max_by_key(|(_, r)| r.last)
            .map(|(s, _)| s.as_str())
    }

    /// Note that the game was just started.
    pub fn started(&mut self, stem: &str) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        // Later than every game so far, even within the same millisecond, so
        // the order of starts is kept.
        let newest = self.games.values().map(|r| r.last).max().unwrap_or(0);
        let record = self.games.entry(stem.to_string()).or_default();
        record.last = now.max(newest + 1);
        self.save();
    }

    /// Note that the game was played for `seconds` more.
    pub fn add_time(&mut self, stem: &str, seconds: u64) {
        self.games.entry(stem.to_string()).or_default().time += seconds;
        self.save();
    }

    /// How long all games have been played, in seconds.
    pub fn total_time(&self) -> u64 {
        self.games.values().map(|r| r.time).sum()
    }

    pub fn favorites(&self) -> usize {
        self.games.values().filter(|r| r.favorite).count()
    }

    /// Mark or unmark the game as a favorite. True if it now is one.
    pub fn toggle_favorite(&mut self, stem: &str) -> bool {
        let record = self.games.entry(stem.to_string()).or_default();
        record.favorite = !record.favorite;
        let now = record.favorite;
        self.save();
        now
    }

    fn save(&self) {
        if let Some(path) = &self.path
            && let Err(e) = self.write(path)
        {
            log::warn!("cannot save {}: {e}", path.display());
        }
    }

    fn write(&self, path: &Path) -> std::io::Result<()> {
        let mut text = format!("{VERSION}\n");
        for (stem, r) in &self.games {
            if r.last > 0 || r.favorite {
                text += &format!("{stem}\t{}\t{}\t{}\n", r.last, u8::from(r.favorite), r.time);
            }
        }
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| tessera_session::storage::write_atomic(path, text.as_bytes()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_devices_histories_become_one() {
        let dir = std::env::temp_dir().join(format!("tessera-played-move-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (from, to) = (dir.join("a.tsv"), dir.join("card/b.tsv"));
        std::fs::create_dir_all(dir.join("card")).unwrap();
        std::fs::write(
            &from,
            format!("{VERSION}\nTetris\t5\t1\t60\nKirby\t7\t0\t10\n"),
        )
        .unwrap();
        std::fs::write(
            &to,
            format!("{VERSION}\nTetris\t9\t0\t30\nZelda\t8\t1\t20\n"),
        )
        .unwrap();
        Played::add_file(&from, &to).unwrap();
        // Never onto itself.
        Played::add_file(&to, &to).unwrap();
        let p = Played::load(&to);
        assert_eq!(
            (
                p.last_played("Tetris"),
                p.last_played("Kirby"),
                p.total_time()
            ),
            (Some(9), Some(7), 120)
        );
        assert!(p.is_favorite("Tetris") && p.is_favorite("Zelda"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn kept_between_runs() {
        let dir = std::env::temp_dir().join(format!("tessera-played-{}", std::process::id()));
        let path = dir.join("played.tsv");
        let mut p = Played::load(&path);
        assert!(!p.any_played() && !p.any_favorite());
        p.started("Tetris");
        p.started("Dr. Mario");
        p.add_time("Tetris", 90);
        p.add_time("Tetris", 30);
        assert!(p.toggle_favorite("Tetris"));
        assert!(p.toggle_favorite("Kirby"));
        assert!(!p.toggle_favorite("Kirby"));

        let p = Played::load(&path);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(p.most_recent(), Some("Dr. Mario"));
        assert!(p.last_played("Tetris") < p.last_played("Dr. Mario"));
        assert!(p.is_favorite("Tetris") && !p.is_favorite("Kirby"));
        assert_eq!(p.last_played("Kirby"), None);
        assert_eq!((p.total_time(), p.favorites()), (120, 1));

        // A file from before times were counted.
        let old =
            std::env::temp_dir().join(format!("tessera-played-old-{}.tsv", std::process::id()));
        std::fs::write(&old, format!("{VERSION}\nTetris\t5\t1\n")).unwrap();
        let p = Played::load(&old);
        std::fs::remove_file(&old).unwrap();
        assert_eq!((p.last_played("Tetris"), p.total_time()), (Some(5), 0));
    }
}
