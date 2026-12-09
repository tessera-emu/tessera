//! What the user played and marked: when each game was last played, and
//! their favourites. Kept by the name the game's saves use
//! ([`Entry::files_stem`](crate::library::Entry::files_stem)), so it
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
    favourite: bool,
}

impl Played {
    /// What's kept at `path`; nothing yet if there's no file (or it's of
    /// another version).
    pub fn load(path: &Path) -> Self {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let mut lines = text.lines();
        let games = if lines.next() == Some(VERSION) {
            lines
                .filter_map(|line| {
                    let mut f = line.split('\t');
                    let stem = f.next()?.to_string();
                    let last = f.next()?.parse().ok()?;
                    let favourite = f.next()? == "1";
                    Some((stem, Record { last, favourite }))
                })
                .collect()
        } else {
            HashMap::new()
        };
        Self {
            path: Some(path.to_path_buf()),
            games,
        }
    }

    /// When the game was last started (milliseconds since 1970).
    pub fn last_played(&self, stem: &str) -> Option<u64> {
        self.games.get(stem).map(|r| r.last).filter(|&t| t > 0)
    }

    pub fn is_favourite(&self, stem: &str) -> bool {
        self.games.get(stem).is_some_and(|r| r.favourite)
    }

    pub fn any_played(&self) -> bool {
        self.games.values().any(|r| r.last > 0)
    }

    pub fn any_favourite(&self) -> bool {
        self.games.values().any(|r| r.favourite)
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

    /// Mark or unmark the game as a favourite. True if it now is one.
    pub fn toggle_favourite(&mut self, stem: &str) -> bool {
        let record = self.games.entry(stem.to_string()).or_default();
        record.favourite = !record.favourite;
        let now = record.favourite;
        self.save();
        now
    }

    fn save(&self) {
        let Some(path) = &self.path else {
            return;
        };
        let mut text = format!("{VERSION}\n");
        for (stem, r) in &self.games {
            if r.last > 0 || r.favourite {
                text += &format!("{stem}\t{}\t{}\n", r.last, u8::from(r.favourite));
            }
        }
        let result = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| tessera_session::storage::write_atomic(path, text.as_bytes()));
        if let Err(e) = result {
            log::warn!("cannot save {}: {e}", path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_between_runs() {
        let dir = std::env::temp_dir().join(format!("tessera-played-{}", std::process::id()));
        let path = dir.join("played.tsv");
        let mut p = Played::load(&path);
        assert!(!p.any_played() && !p.any_favourite());
        p.started("Tetris");
        p.started("Dr. Mario");
        assert!(p.toggle_favourite("Tetris"));
        assert!(p.toggle_favourite("Kirby"));
        assert!(!p.toggle_favourite("Kirby"));

        let p = Played::load(&path);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(p.most_recent(), Some("Dr. Mario"));
        assert!(p.last_played("Tetris") < p.last_played("Dr. Mario"));
        assert!(p.is_favourite("Tetris") && !p.is_favourite("Kirby"));
        assert_eq!(p.last_played("Kirby"), None);
    }
}
