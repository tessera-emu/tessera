//! What the library shows: the games that pass the system filter and the
//! search, in grid or list view.

use tessera_loader::GameSystem;

use crate::labels::Kind;
use crate::library::Entry;
use crate::played::Played;

/// One of the choices that narrow down the games shown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Filter {
    /// Everything.
    All,
    /// Games played before, the last played first.
    Recent,
    /// The user's favorites.
    Favorites,
    /// One kind of game, within a system.
    Kind(Kind),
    System(&'static GameSystem),
    /// Games whose system isn't known yet (zips, unopened).
    Other,
}

impl Filter {
    /// Its name, as the skin shows it.
    pub fn name(self) -> &'static str {
        match self {
            Filter::All => ALL,
            Filter::Recent => RECENT,
            Filter::Favorites => "Favorites",
            Filter::Kind(k) => k.plural(),
            Filter::System(s) => s.shown_name(),
            Filter::Other => "Other",
        }
    }
}

pub const ALL: &str = "All";
pub const RECENT: &str = "Recently played";

#[derive(Debug, Default)]
pub struct Browse {
    /// The choices: All, Recent and Favorites when they'd show anything,
    /// each system in the library, then Other if anything has no system.
    pub filters: Vec<Filter>,
    /// Index into `filters`.
    pub filter: usize,
    /// The search, as typed.
    pub query: String,
    /// The search field has the keyboard.
    pub searching: bool,
    /// The entries shown, as indices into the library, in display order.
    pub shown: Vec<usize>,
    /// One system's games only (picked from the systems), or every game.
    /// Within a system the filter's choices are All, Recently played,
    /// Favorites and the kinds of game there are, if there's more than one.
    pub system: Option<&'static GameSystem>,
    /// The kinds of game that pass the filter, and the one shown, if not
    /// all of them: a skin with places picks it beside the filter.
    pub kinds: Vec<Kind>,
    pub kind: Option<Kind>,
}

impl Browse {
    /// Choose `filter`, which the next refresh finds among the choices.
    pub fn pick(&mut self, filter: Filter) {
        self.filters = vec![filter];
        self.filter = 0;
        self.kind = None;
    }

    /// The kind after the current one: all, then each there is.
    pub fn next_kind(&self) -> Option<Kind> {
        match self.kind.and_then(|k| self.kinds.iter().position(|&x| x == k)) {
            None => self.kinds.first().copied(),
            Some(i) => self.kinds.get(i + 1).copied(),
        }
    }

    /// Work out the filter's choices and what's shown, after the library or
    /// the filter or search changed. The filter stays on the same system
    /// where it still exists.
    pub fn refresh(&mut self, entries: &[Entry], played: &Played) {
        let current = self.filters.get(self.filter).copied();
        let in_view = |e: &Entry| self.system.is_none() || e.system == self.system;
        let mut filters: Vec<Filter> = vec![Filter::All];
        if self.system.is_some() {
            // Within one system: its played games and favorites, if any.
            let (mut recent, mut favorite) = (false, false);
            for e in entries.iter().filter(|e| in_view(e)) {
                let stem = e.files_key();
                recent |= played.last_played(&stem).is_some();
                favorite |= played.is_favorite(&stem);
            }
            if recent {
                filters.push(Filter::Recent);
            }
            if favorite {
                filters.push(Filter::Favorites);
            }
            let has = |k: &Kind| entries.iter().any(|e| in_view(e) && e.kind == *k);
            let kinds: Vec<Kind> = Kind::ALL.into_iter().filter(has).collect();
            if kinds.len() > 1 {
                filters.extend(kinds.into_iter().map(Filter::Kind));
            }
        } else {
            if played.any_played() {
                filters.push(Filter::Recent);
            }
            if played.any_favorite() {
                filters.push(Filter::Favorites);
            }
            let mut systems: Vec<&'static GameSystem> = entries.iter().filter_map(|e| e.system).collect();
            systems.sort_by_key(|s| s.shown_name());
            systems.dedup();
            filters.extend(systems.into_iter().map(Filter::System));
            if entries.iter().any(|e| e.system.is_none()) {
                filters.push(Filter::Other);
            }
        }
        self.filter = current
            .and_then(|c| filters.iter().position(|f| *f == c))
            .unwrap_or(0);
        self.filters = filters;

        let filter = self.filters[self.filter];
        let words: Vec<String> = self
            .query
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        // Only worked out when needed: a few thousand of them.
        let stems: Vec<String> = if matches!(filter, Filter::Recent | Filter::Favorites) {
            entries.iter().map(Entry::files_key).collect()
        } else {
            Vec::new()
        };
        self.shown = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| in_view(e))
            .filter(|(i, e)| match filter {
                Filter::All => true,
                Filter::Recent => played.last_played(&stems[*i]).is_some(),
                Filter::Favorites => played.is_favorite(&stems[*i]),
                Filter::Kind(k) => e.kind == k,
                Filter::System(s) => e.system == Some(s),
                Filter::Other => e.system.is_none(),
            })
            .filter(|(_, e)| {
                let title = e.title.to_lowercase();
                words.iter().all(|w| title.contains(w.as_str()))
            })
            .map(|(i, _)| i)
            .collect();
        let has = |k: &Kind| self.shown.iter().any(|&i| entries[i].kind == *k);
        self.kinds = Kind::ALL.into_iter().filter(has).collect();
        self.kind = self.kind.filter(|k| self.kinds.len() > 1 && self.kinds.contains(k));
        if let Some(kind) = self.kind {
            self.shown.retain(|&i| entries[i].kind == kind);
        }
        if filter == Filter::Recent {
            self.shown
                .sort_by_key(|&i| std::cmp::Reverse(played.last_played(&stems[i])));
        } else if !words.is_empty() {
            // A game before the hacks of it.
            self.shown.sort_by_key(|&i| entries[i].kind != Kind::Original);
        }
    }

    /// The system filter choice after the current one, round to the first.
    pub fn next_filter(&self) -> usize {
        (self.filter + 1) % self.filters.len().max(1)
    }

    /// The filter before this one, wrapping to the last.
    pub fn prev_filter(&self) -> usize {
        let n = self.filters.len().max(1);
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

    fn names(b: &Browse) -> Vec<&'static str> {
        b.filters.iter().map(|f| f.name()).collect()
    }

    fn entry(title: &str, system: &'static str) -> Entry {
        Entry {
            name: format!("{title}.gb"),
            location: title.to_string(),
            title: title.to_string(),
            system: GameSystem::by_name(system),
            size: 0,
            modified: 0,
            id: None,
            kind: Kind::default(),
            label: String::new(),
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
            system: GameSystem::by_name("Game Boy"),
            ..Browse::default()
        };
        b.refresh(&entries, &Played::default());
        assert_eq!(names(&b), ["All"], "nothing played: All only");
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
        assert_eq!(names(&b), ["All", "Game Boy", "Other"]);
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
    fn kinds_of_game_within_a_system() {
        let mut entries = [entry("A Mario Hack", "Game Boy"), entry("Mario", "Game Boy")];
        let mut b = Browse {
            system: GameSystem::by_name("Game Boy"),
            ..Browse::default()
        };
        b.refresh(&entries, &Played::default());
        assert_eq!(names(&b), ["All"], "one kind: nothing to choose");
        entries[0].kind = Kind::Hack;
        b.refresh(&entries, &Played::default());
        assert_eq!(names(&b), ["All", "Originals", "Hacks"]);
        assert_eq!(b.shown, [0, 1], "by title");
        b.query = "mario".into();
        b.refresh(&entries, &Played::default());
        assert_eq!(b.shown, [1, 0], "a search has the original first");
        b.filter = 2;
        b.refresh(&entries, &Played::default());
        assert_eq!(b.shown, [0]);
        b.system = None;
        b.refresh(&entries, &Played::default());
        assert_eq!(names(&b), ["All", "Game Boy"]);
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
        assert_eq!(b.filters[b.filter].name(), "Game Boy");
        // An unknown zip appears: "Other" is added, Game Boy stays chosen.
        entries.insert(0, entry("A zip", ""));
        b.refresh(&entries, &Played::default());
        assert_eq!(b.filters[b.filter].name(), "Game Boy");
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
        assert_eq!(names(&b), [ALL, "Game Boy"], "nothing played or marked yet");

        played.started("gb/Gamma");
        played.started("gb/Alpha");
        played.toggle_favorite("gb/Beta");
        b.refresh(&entries, &played);
        assert_eq!(names(&b), [ALL, RECENT, "Favorites", "Game Boy"]);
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
        played.toggle_favorite("gb/Beta");
        b.refresh(&entries, &played);
        assert_eq!((b.filters[b.filter].name(), b.shown.len()), (ALL, 3));
    }
}
