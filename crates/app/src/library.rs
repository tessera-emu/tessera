//! The game library: every recognised game file in a list of folders.
//!
//! A first cut: no thumbnails, no watching, no database. Those come with the
//! library milestone.

use std::path::{Path, PathBuf};
use std::time::Instant;

/// One game in the library.
pub struct Entry {
    pub path: PathBuf,
    pub title: String,
    pub system: &'static str,
}

/// Every game file directly inside `dirs`, sorted by title. Missing folders
/// are skipped; unreadable ones are logged.
pub fn scan(dirs: &[PathBuf]) -> Vec<Entry> {
    let start = Instant::now();
    let mut entries = Vec::new();
    for dir in dirs {
        let read = match std::fs::read_dir(dir) {
            Ok(r) => r,
            Err(e) => {
                if dir.exists() {
                    log::warn!("cannot read {}: {e}", dir.display());
                }
                continue;
            }
        };
        for path in read.flatten().map(|e| e.path()).filter(|p| p.is_file()) {
            if let Some(entry) = probe(&path) {
                entries.push(entry);
            }
        }
    }
    entries.sort_by_key(|e| e.title.to_lowercase());
    log::info!(
        "library: {} games in {:.2}s",
        entries.len(),
        start.elapsed().as_secs_f64()
    );
    entries
}

/// An entry for `path` if its name looks like a game. Zip files are listed
/// as they are; what's inside is checked when the game is opened.
fn probe(path: &Path) -> Option<Entry> {
    let name = path.file_name()?.to_str()?;
    let system = match tessera_loader::SystemKind::from_file_name(name) {
        Some(tessera_loader::SystemKind::GameBoy) => "Game Boy",
        None if name.to_lowercase().ends_with(".zip") => "",
        None => return None,
    };
    let stem = Path::new(name).file_stem()?.to_str()?;
    Some(Entry {
        path: path.to_path_buf(),
        title: clean_title(stem),
        system,
    })
}

/// "Aladdin (U) [S][!]" → "Aladdin": drop No-Intro/GoodTools tags.
fn clean_title(stem: &str) -> String {
    let cut = stem.find(['(', '[']).unwrap_or(stem.len());
    let t = stem[..cut].trim();
    if t.is_empty() {
        stem.to_string()
    } else {
        t.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_lose_tags() {
        assert_eq!(clean_title("Aladdin (U) [S][!]"), "Aladdin");
        assert_eq!(clean_title("libbet"), "libbet");
        assert_eq!(clean_title("[BIOS]"), "[BIOS]");
    }

    #[test]
    fn only_games_are_listed() {
        let dir = std::env::temp_dir().join(format!("tessera-app-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["b game (U).gb", "a game.zip", "notes.txt"] {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        let titles: Vec<String> = scan(std::slice::from_ref(&dir))
            .into_iter()
            .map(|e| e.title)
            .collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(titles, ["a game", "b game"]);
    }
}
