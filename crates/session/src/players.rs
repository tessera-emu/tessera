//! The people who play on this device, each with their own saves, favorites
//! and settings ([`Paths::for_player`]). The first player has the folders
//! Tessera always used, so with one player nothing moves.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::storage::{Paths, write_atomic};

/// The first player, who can't be removed: their saves are in Tessera's own
/// folders.
pub const FIRST: u32 = 0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Player {
    /// Names their folder, whatever they're called.
    pub id: u32,
    pub name: String,
    /// Their picture's color and shape, by place in the skin's lists.
    pub color: usize,
    pub picture: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Players {
    /// Ask who's playing at start, when there's more than one.
    pub ask: bool,
    /// Who plays now, or played last.
    pub current: u32,
    /// The next player's id: ids aren't used again.
    next: u32,
    pub players: Vec<Player>,
}

impl Default for Players {
    fn default() -> Self {
        let first = Player { id: FIRST, name: "Player 1".into(), color: 1, picture: 1 };
        Self { ask: true, current: FIRST, next: FIRST + 1, players: vec![first] }
    }
}

impl Players {
    /// The players kept at `path`; just the first if there's no file. One
    /// that can't be read is kept beside it as `.bad`.
    pub fn load(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        Self::read(&text).unwrap_or_else(|e| {
            log::error!("{}: {e}; kept as .bad", path.display());
            let _ = std::fs::rename(path, path.with_extension("toml.bad"));
            Self::default()
        })
    }

    /// The players in a file's `text`.
    pub fn read(text: &str) -> std::io::Result<Self> {
        let mut all: Self = toml::from_str(text).map_err(std::io::Error::other)?;
        if all.get(FIRST).is_none() {
            all.players.insert(0, Self::default().players.remove(0));
        }
        if all.get(all.current).is_none() {
            all.current = FIRST;
        }
        let used = all.players.iter().map(|p| p.id).max().unwrap_or(FIRST);
        all.next = all.next.max(used + 1);
        Ok(all)
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        write_atomic(path, text.as_bytes())
    }

    pub fn get(&self, id: u32) -> Option<&Player> {
        self.players.iter().find(|p| p.id == id)
    }

    /// More than one, so there's something to ask.
    pub fn several(&self) -> bool {
        self.players.len() > 1
    }

    /// Add a player. Returns their id.
    pub fn add(&mut self, name: String, color: usize, picture: usize) -> u32 {
        let id = self.next;
        self.next += 1;
        self.players.push(Player { id, name, color, picture });
        id
    }

    /// Remove a player and everything that's only theirs. Never the first,
    /// whose saves are Tessera's own. They stay if their files can't go.
    pub fn remove(&mut self, id: u32, shared: &Paths) -> std::io::Result<()> {
        if id == FIRST || self.get(id).is_none() {
            return Err(std::io::Error::other("the first player can't be removed"));
        }
        for dir in shared.player_folders(id) {
            match std::fs::remove_dir_all(&dir) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        self.players.retain(|p| p.id != id);
        if self.current == id {
            self.current = FIRST;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_player_has_their_own_folders() {
        let dir = tempfile::tempdir().unwrap();
        let shared = Paths::new(&dir.path().join("config"), &dir.path().join("data"));
        let mut all = Players::load(&shared.players);
        assert!(!all.several());
        assert_eq!(shared.for_player(FIRST).saves, shared.saves, "the first keeps today's folders");

        let robin = all.add("Robin".into(), 4, 0);
        let alex = all.add("Alex".into(), 6, 2);
        for id in [FIRST, robin, alex] {
            let p = shared.for_player(id);
            for f in [&p.saves.join("a.sav"), &p.states.join("a.auto.state"), &p.config_file, &p.played] {
                write_atomic(f, b"x").unwrap();
            }
            assert_eq!(p.library_cache, shared.library_cache, "the library is shared");
        }
        all.current = robin;
        all.save(&shared.players).unwrap();
        assert_eq!(Players::load(&shared.players), all);

        // Removing one takes their files and nobody else's.
        assert!(all.remove(FIRST, &shared).is_err());
        all.remove(robin, &shared).unwrap();
        assert_eq!(all.current, FIRST);
        let gone = shared.for_player(robin);
        assert!(!gone.saves.exists() && !gone.config_file.exists() && !gone.played.exists());
        for id in [FIRST, alex] {
            let p = shared.for_player(id);
            assert!(p.saves.join("a.sav").exists() && p.config_file.exists() && p.played.exists());
        }
        assert!(all.add("Kit".into(), 2, 3) > alex, "ids aren't used again");
    }

    #[test]
    fn a_broken_file_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("players.toml");
        std::fs::write(&path, "not toml = = =").unwrap();
        assert_eq!(Players::load(&path), Players::default());
        assert!(dir.path().join("players.toml.bad").exists());
    }
}
