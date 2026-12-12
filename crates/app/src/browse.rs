//! What the library shows: the games that pass the system filter and the
//! search, in grid or list view.

use crate::library::Entry;
use crate::played::Played;

/// The filter that lets everything through.
pub const ALL: &str = "All";
/// The filter for games played before, the last played first.
pub const RECENT: &str = "Recently played";
/// The filter for the user's favorites.
pub const FAVORITES: &str = "Favorites";
/// The filter for games whose system isn't known yet (zips, unopened).
pub const OTHER: &str = "Other";

#[derive(Debug, Default)]
pub struct Browse {
    /// The filter's choices: [`ALL`], [`RECENT`] and [`FAVORITES`] when
    /// they'd show anything, each system in the library, then [`OTHER`] if
    /// anything has no system.
    pub systems: Vec<String>,
    /// Index into `systems`.
    pub filter: usize,
    /// The search, as typed.
    pub query: String,
    /// The search field has the keyboard.
    pub searching: bool,
    /// The entries shown, as indices into the library, in display order.
    pub shown: Vec<usize>,
    /// One system's games only (picked from the systems), or every game.
    /// Within a system the filter's choices are All, Recently played and
    /// Favorites.
    pub system: Option<String>,
}

impl Browse {
    /// Work out the filter's choices and what's shown, after the library or
    /// the filter or search changed. The filter stays on the same system
    /// where it still exists.
    pub fn refresh(&mut self, entries: &[Entry], played: &Played) {
        let current = self.systems.get(self.filter).cloned();
        let in_view = |e: &Entry| self.system.as_deref().is_none_or(|s| e.system == s);
        let mut systems: Vec<String> = Vec::new();
        if let Some(system) = &self.system {
            // Within one system: its played games and favorites, if any.
            let mine = entries.iter().filter(|e| e.system == system.as_str());
            let (mut recent, mut favorite) = (false, false);
            for e in mine {
                let stem = e.files_stem();
                recent |= played.last_played(&stem).is_some();
                favorite |= played.is_favorite(&stem);
            }
            systems.push(ALL.to_string());
            if recent {
                systems.push(RECENT.to_string());
            }
            if favorite {
                systems.push(FAVORITES.to_string());
            }
        } else {
            systems = entries
                .iter()
                .map(|e| e.system)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect();
            systems.sort();
            systems.dedup();
            if played.any_favorite() {
                systems.insert(0, FAVORITES.to_string());
            }
            if played.any_played() {
                systems.insert(0, RECENT.to_string());
            }
            systems.insert(0, ALL.to_string());
            if entries.iter().any(|e| e.system.is_empty()) {
                systems.push(OTHER.to_string());
            }
        }
        self.filter = current
            .and_then(|c| systems.iter().position(|s| *s == c))
            .unwrap_or(0);
        self.systems = systems;

        let system = self.systems[self.filter].as_str();
        let words: Vec<String> = self
            .query
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        // Only worked out when needed: a few thousand of them.
        let stems: Vec<String> = if matches!(system, RECENT | FAVORITES) {
            entries.iter().map(Entry::files_stem).collect()
        } else {
            Vec::new()
        };
        self.shown = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| in_view(e))
            .filter(|(i, e)| match system {
                ALL => true,
                RECENT => played.last_played(&stems[*i]).is_some(),
                FAVORITES => played.is_favorite(&stems[*i]),
                OTHER => e.system.is_empty(),
                s => e.system == s,
            })
            .filter(|(_, e)| {
                let title = e.title.to_lowercase();
                words.iter().all(|w| title.contains(w.as_str()))
            })
            .map(|(i, _)| i)
            .collect();
        if system == RECENT {
            self.shown
                .sort_by_key(|&i| std::cmp::Reverse(played.last_played(&stems[i])));
        }
    }

    /// The system filter choice after the current one, round to the first.
    pub fn next_filter(&self) -> usize {
        (self.filter + 1) % self.systems.len().max(1)
    }

    /// The filter before this one, wrapping to the last.
    pub fn prev_filter(&self) -> usize {
        let n = self.systems.len().max(1);
        (self.filter + n - 1) % n
    }

    /// Where a jump by letter from shown game `from` lands: forward, the
    /// first game of the next letter; back, the first of this letter, or of
    /// the one before when already there. Digits and symbols count as one
    /// letter, `#`.
    pub fn jump(&self, entries: &[Entry], from: usize, forward: bool) -> usize {
        let Some(last) = self.shown.len().checked_sub(1) else {
            return 0;
        };
        let letter = |p: usize| initial(&entries[self.shown[p]].title);
        let from = from.min(last);
        let group_start = |mut p: usize| {
            while p > 0 && letter(p - 1) == letter(p) {
                p -= 1;
            }
            p
        };
        if forward {
            (from + 1..=last)
                .find(|&p| letter(p) != letter(from))
                .unwrap_or(last)
        } else {
            match group_start(from) {
                start if start < from => start,
                0 => 0,
                start => group_start(start - 1),
            }
        }
    }
}

fn initial(title: &str) -> char {
    match title.chars().next() {
        Some(c) if c.is_alphabetic() => c.to_uppercase().next().unwrap_or(c),
        _ => '#',
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(title: &str, system: &'static str) -> Entry {
        Entry {
            name: format!("{title}.gb"),
            location: title.to_string(),
            title: title.to_string(),
            system,
            size: 0,
            modified: 0,
            id: None,
        }
    }

    fn titles(b: &Browse, entries: &[Entry]) -> Vec<String> {
        b.shown.iter().map(|&i| entries[i].title.clone()).collect()
    }

    #[test]
    fn one_systems_games() {
        let entries = [
            entry("Tetris", "Game Boy"),
            entry("Pokemon Gold", "Game Boy Color"),
            entry("Kirby", "Game Boy"),
        ];
        let mut b = Browse {
            system: Some("Game Boy".into()),
            ..Browse::default()
        };
        b.refresh(&entries, &Played::default());
        assert_eq!(b.systems, ["All"], "nothing played: All only");
        assert_eq!(titles(&b, &entries), ["Tetris", "Kirby"]);
        b.query = "kir".into();
        b.refresh(&entries, &Played::default());
        assert_eq!(titles(&b, &entries), ["Kirby"], "search within the system");
    }

    #[test]
    fn filter_and_search() {
        let entries = [
            entry("Super Mario Land", "Game Boy"),
            entry("Tetris", "Game Boy"),
            entry("Mario Golf", ""),
        ];
        let mut b = Browse::default();
        b.refresh(&entries, &Played::default());
        assert_eq!(b.systems, ["All", "Game Boy", "Other"]);
        assert_eq!(b.shown, [0, 1, 2]);

        b.query = "  MARIO ".into();
        b.refresh(&entries, &Played::default());
        assert_eq!(titles(&b, &entries), ["Super Mario Land", "Mario Golf"]);
        b.query = "land mario".into();
        b.refresh(&entries, &Played::default());
        assert_eq!(titles(&b, &entries), ["Super Mario Land"]);

        b.query.clear();
        b.filter = b.next_filter();
        b.refresh(&entries, &Played::default());
        assert_eq!(titles(&b, &entries), ["Super Mario Land", "Tetris"]);
        b.filter = b.next_filter();
        b.refresh(&entries, &Played::default());
        assert_eq!(titles(&b, &entries), ["Mario Golf"]);
        b.filter = b.next_filter();
        b.refresh(&entries, &Played::default());
        assert_eq!(b.filter, 0, "round to All");
        assert_eq!(b.prev_filter(), 2, "back round to the last");
        b.filter = 2;
        assert_eq!(b.prev_filter(), 1);
    }

    #[test]
    fn jump_by_letter() {
        let entries: Vec<Entry> = ["10-Pin", "3D", "Asteroids", "Alleyway", "Batman", "Tetris"]
            .into_iter()
            .map(|t| entry(t, "Game Boy"))
            .collect();
        let mut b = Browse::default();
        b.refresh(&entries, &Played::default());
        assert_eq!(b.jump(&entries, 0, true), 2, "# to A");
        assert_eq!(b.jump(&entries, 2, true), 4, "A to B");
        assert_eq!(b.jump(&entries, 5, true), 5, "stays at the end");
        assert_eq!(b.jump(&entries, 3, false), 2, "start of A");
        assert_eq!(b.jump(&entries, 2, false), 0, "start of #");
        assert_eq!(b.jump(&entries, 0, false), 0);
        assert_eq!(
            Browse::default().jump(&entries, 3, true),
            0,
            "nothing shown"
        );
    }

    #[test]
    fn filter_follows_its_system_when_the_library_changes() {
        let mut entries = vec![entry("Tetris", "Game Boy")];
        let mut b = Browse::default();
        b.refresh(&entries, &Played::default());
        b.filter = b.next_filter();
        b.refresh(&entries, &Played::default());
        assert_eq!(b.systems[b.filter], "Game Boy");
        // An unknown zip appears: "Other" is added, Game Boy stays chosen.
        entries.insert(0, entry("A zip", ""));
        b.refresh(&entries, &Played::default());
        assert_eq!(b.systems[b.filter], "Game Boy");
        assert_eq!(b.shown, [1]);
        // Its system goes away: back to All.
        entries.remove(1);
        b.refresh(&entries, &Played::default());
        assert_eq!(b.filter, 0);
        assert_eq!(b.shown, [0]);
    }

    #[test]
    fn recent_and_favorite_filters() {
        let entries = vec![
            entry("Alpha", "Game Boy"),
            entry("Beta", "Game Boy"),
            entry("Gamma", "Game Boy"),
        ];
        let mut played = Played::default();
        let mut b = Browse::default();
        b.refresh(&entries, &played);
        assert_eq!(b.systems, [ALL, "Game Boy"], "nothing played or marked yet");

        played.started("Gamma");
        played.started("Alpha");
        played.toggle_favorite("Beta");
        b.refresh(&entries, &played);
        assert_eq!(b.systems, [ALL, RECENT, FAVORITES, "Game Boy"]);
        b.filter = 1;
        b.refresh(&entries, &played);
        assert_eq!(
            titles(&b, &entries),
            ["Alpha", "Gamma"],
            "last played first"
        );
        b.filter = 2;
        b.refresh(&entries, &played);
        assert_eq!(titles(&b, &entries), ["Beta"]);

        // The last favorite gone, the filter goes back to everything.
        played.toggle_favorite("Beta");
        b.refresh(&entries, &played);
        assert_eq!((b.systems[b.filter].as_str(), b.shown.len()), (ALL, 3));
    }
}
