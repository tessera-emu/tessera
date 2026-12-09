//! What the library shows: the games that pass the system filter and the
//! search, in grid or list view.

use crate::library::Entry;

/// The filter that lets everything through.
pub const ALL: &str = "All";
/// The filter for games whose system isn't known yet (zips, unopened).
pub const OTHER: &str = "Other";

#[derive(Debug, Default)]
pub struct Browse {
    /// The filter's choices: [`ALL`], then each system in the library, then
    /// [`OTHER`] if anything has no system.
    pub systems: Vec<String>,
    /// Index into `systems`.
    pub filter: usize,
    /// The search, as typed.
    pub query: String,
    /// The search field has the keyboard.
    pub searching: bool,
    /// The entries shown, as indices into the library, in display order.
    pub shown: Vec<usize>,
}

impl Browse {
    /// Work out the filter's choices and what's shown, after the library or
    /// the filter or search changed. The filter stays on the same system
    /// where it still exists.
    pub fn refresh(&mut self, entries: &[Entry]) {
        let current = self.systems.get(self.filter).cloned();
        let mut systems: Vec<String> = entries
            .iter()
            .map(|e| e.system)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect();
        systems.sort();
        systems.dedup();
        systems.insert(0, ALL.to_string());
        if entries.iter().any(|e| e.system.is_empty()) {
            systems.push(OTHER.to_string());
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
        self.shown = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| match system {
                ALL => true,
                OTHER => e.system.is_empty(),
                s => e.system == s,
            })
            .filter(|(_, e)| {
                let title = e.title.to_lowercase();
                words.iter().all(|w| title.contains(w.as_str()))
            })
            .map(|(i, _)| i)
            .collect();
    }

    /// The system filter choice after the current one, round to the first.
    pub fn next_filter(&self) -> usize {
        (self.filter + 1) % self.systems.len().max(1)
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
            name: String::new(),
            location: title.to_string(),
            title: title.to_string(),
            system,
        }
    }

    fn titles(b: &Browse, entries: &[Entry]) -> Vec<String> {
        b.shown.iter().map(|&i| entries[i].title.clone()).collect()
    }

    #[test]
    fn filter_and_search() {
        let entries = [
            entry("Super Mario Land", "Game Boy"),
            entry("Tetris", "Game Boy"),
            entry("Mario Golf", ""),
        ];
        let mut b = Browse::default();
        b.refresh(&entries);
        assert_eq!(b.systems, ["All", "Game Boy", "Other"]);
        assert_eq!(b.shown, [0, 1, 2]);

        b.query = "  MARIO ".into();
        b.refresh(&entries);
        assert_eq!(titles(&b, &entries), ["Super Mario Land", "Mario Golf"]);
        b.query = "land mario".into();
        b.refresh(&entries);
        assert_eq!(titles(&b, &entries), ["Super Mario Land"]);

        b.query.clear();
        b.filter = b.next_filter();
        b.refresh(&entries);
        assert_eq!(titles(&b, &entries), ["Super Mario Land", "Tetris"]);
        b.filter = b.next_filter();
        b.refresh(&entries);
        assert_eq!(titles(&b, &entries), ["Mario Golf"]);
        b.filter = b.next_filter();
        b.refresh(&entries);
        assert_eq!(b.filter, 0, "round to All");
    }

    #[test]
    fn jump_by_letter() {
        let entries: Vec<Entry> = ["10-Pin", "3D", "Asteroids", "Alleyway", "Batman", "Tetris"]
            .into_iter()
            .map(|t| entry(t, "Game Boy"))
            .collect();
        let mut b = Browse::default();
        b.refresh(&entries);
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
        b.refresh(&entries);
        b.filter = b.next_filter();
        b.refresh(&entries);
        assert_eq!(b.systems[b.filter], "Game Boy");
        // An unknown zip appears: "Other" is added, Game Boy stays chosen.
        entries.insert(0, entry("A zip", ""));
        b.refresh(&entries);
        assert_eq!(b.systems[b.filter], "Game Boy");
        assert_eq!(b.shown, [1]);
        // Its system goes away: back to All.
        entries.remove(1);
        b.refresh(&entries);
        assert_eq!(b.filter, 0);
        assert_eq!(b.shown, [0]);
    }
}
