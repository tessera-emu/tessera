//! What kind of game each one in the library is (a hack, a translation,
//! homebrew), and what tells two with the same title apart: from the tags in
//! its file's name (No-Intro's and GoodTools') and the folder it's in.

use std::collections::HashMap;

use crate::library::Entry;

/// The library's filter choices within a system.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A game as it was sold, or was going to be (prototypes and demos).
    #[default]
    Original,
    Hack,
    Translation,
    Homebrew,
}

impl Kind {
    pub const ALL: [Kind; 4] = [
        Kind::Original,
        Kind::Hack,
        Kind::Translation,
        Kind::Homebrew,
    ];

    /// The filter's name.
    pub fn plural(self) -> &'static str {
        match self {
            Kind::Original => "Originals",
            Kind::Hack => "Hacks",
            Kind::Translation => "Translations",
            Kind::Homebrew => "Homebrew",
        }
    }
}

/// What a name's tags and folder say.
#[derive(Default)]
struct Found {
    kind: Kind,
    /// "Hack", "Translation · English", "Prototype"; empty for a plain game.
    label: String,
    /// The rest of the tags, in words: what may tell it from its namesakes.
    parts: Vec<String>,
}

/// Fill in each entry's kind and label. A game's version or region is only
/// in its label where another one shares its title.
pub fn label(entries: &mut [Entry]) {
    let found: Vec<Found> = entries.iter().map(read).collect();
    let mut namesakes: HashMap<(String, &str, &str), Vec<usize>> = HashMap::new();
    for (i, (e, f)) in entries.iter().zip(&found).enumerate() {
        namesakes
            .entry((e.title.to_lowercase(), e.system_name(), &f.label))
            .or_default()
            .push(i);
    }
    let mut labels: Vec<String> = found.iter().map(|f| f.label.clone()).collect();
    for same in namesakes.values().filter(|s| s.len() > 1) {
        for &i in same {
            let differs = |p: &&String| !same.iter().all(|&j| found[j].parts.contains(p));
            for part in found[i].parts.iter().filter(differs) {
                if !labels[i].is_empty() {
                    labels[i].push_str(" · ");
                }
                labels[i].push_str(part);
            }
        }
    }
    for ((e, f), label) in entries.iter_mut().zip(found).zip(labels) {
        e.kind = f.kind;
        e.label = label;
    }
}

fn read(e: &Entry) -> Found {
    let mut tags = tags(&e.name);
    // A zip's own name may say less than the file in it.
    if tags.is_empty()
        && let Some(id) = &e.id
    {
        tags = self::tags(&id.file_name);
        if let Some(title) = e.system.and_then(|s| crate::library::listed_title(&e.name, s, id)) {
            tags = self::tags(title);
        }
    }
    let mut f = Found::default();
    let folder = folder_kind(&e.location);
    let mut language = None;
    let mut stage = "";
    let mut languages = None;
    for (square, tag) in tags {
        let lower = tag.to_lowercase();
        if square {
            let rest = &tag[tag.chars().next().map_or(0, char::len_utf8)..];
            let number = rest.trim_start_matches(|c: char| !c.is_ascii_digit());
            match lower.chars().next() {
                Some('t') if rest.starts_with(['+', '-']) => {
                    f.kind = Kind::Translation;
                    let (name, by) = translation(&rest[1..]);
                    language = language.or(name);
                    f.parts.extend(by);
                }
                // [h1], [hFFE]: not the "[Hokkaido]" of a title.
                Some('h') if short(rest) => {
                    if f.kind == Kind::Original {
                        f.kind = Kind::Hack;
                    }
                    f.parts.push(tag.to_string());
                }
                Some(code @ ('a' | 'b' | 'f' | 'o' | 'p' | 't')) if short(rest) => {
                    let word = match code {
                        'a' => "Alternate",
                        'b' => "Bad dump",
                        'f' => "Fixed",
                        'o' => "Overdump",
                        'p' => "Pirate",
                        _ => "Trainer",
                    };
                    f.parts
                        .push(format!("{word} {number}").trim_end().to_string());
                }
                // Verified, or for a Super Game Boy or in color.
                _ if matches!(tag, "!" | "S" | "C") => {}
                _ => f.parts.push(tag.to_string()),
            }
        } else if lower == "hack" || lower.ends_with(" hack") {
            if f.kind == Kind::Original {
                f.kind = Kind::Hack;
            }
            // Of what: "SMB3 PRG1".
            f.parts.extend(
                Some(tag[..tag.len() - 4].trim_end().to_string()).filter(|of| !of.is_empty()),
            );
        } else if tag == "PD" || lower == "homebrew" || lower == "aftermarket" {
            f.kind = Kind::Homebrew;
        } else if lower.starts_with("proto") || lower.starts_with("beta") {
            stage = "Prototype";
            f.parts.push(tag.to_string());
        } else if lower == "demo"
            || lower.starts_with("demo ")
            || lower == "sample"
            || lower == "kiosk"
        {
            stage = "Demo";
            f.parts.push(tag.to_string());
        } else if tag.split(',').all(|l| {
            l.len() == 2
                && l.starts_with(|c: char| c.is_ascii_uppercase())
                && l.ends_with(|c: char| c.is_ascii_lowercase())
        }) {
            languages = Some(tag.to_string());
        } else if lower.starts_with("disc ")
            || ["sgb enhanced", "gb compatible"]
                .iter()
                .any(|h| lower.starts_with(h))
        {
            // In the title already, or what it runs on.
        } else {
            if folder == Some(Kind::Translation) && language.is_none() {
                language = LANGUAGES.iter().map(|l| l.1).find(|l| *l == tag);
            }
            f.parts.push(region(tag).unwrap_or(tag).to_string());
        }
    }
    let disc = e.region();
    if !disc.is_empty() && !f.parts.iter().any(|p| p.contains(disc)) {
        f.parts.insert(0, disc.to_string());
    }
    f.parts.extend(languages);
    if let (Kind::Original, Some(kind)) = (f.kind, folder) {
        f.kind = kind;
    }
    f.label = match (f.kind, language) {
        (Kind::Original, _) => stage.to_string(),
        (Kind::Hack, _) => "Hack".to_string(),
        (Kind::Homebrew, _) => "Homebrew".to_string(),
        (Kind::Translation, None) => "Translation".to_string(),
        (Kind::Translation, Some(l)) => {
            f.parts.retain(|p| p != l);
            format!("Translation · {l}")
        }
    };
    f
}

/// What follows the letter of a GoodTools tag: nothing, a number, or a few
/// capitals and digits (`FFE`, `M02`).
fn short(rest: &str) -> bool {
    rest.len() <= 4
        && rest
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// The tags in a file's name, and whether each was in square brackets.
fn tags(name: &str) -> Vec<(bool, &str)> {
    let mut found = Vec::new();
    let mut rest = name;
    while let Some(at) = rest.find(['(', '[']) {
        let square = rest.as_bytes()[at] == b'[';
        rest = &rest[at + 1..];
        let Some(end) = rest.find(if square { ']' } else { ')' }) else {
            break;
        };
        let tag = rest[..end].trim();
        if !tag.is_empty() {
            found.push((square, tag));
        }
        rest = &rest[end + 1..];
    }
    found
}

/// The language and the rest of `Eng1.00_KingMike`, from `[T+Eng1.00_KingMike]`.
fn translation(tag: &str) -> (Option<&'static str>, Option<String>) {
    let code: String = tag
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_lowercase();
    let known = LANGUAGES.iter().find(|(codes, _)| {
        codes.iter().any(|c| {
            if c.len() == 2 {
                code == *c
            } else {
                code.starts_with(c)
            }
        })
    });
    let Some((codes, name)) = known else {
        return (None, Some(tag.replace('_', " ")));
    };
    // `Swed`, `Port`: the language's own letters go with it, `EngBeta`'s don't.
    let shared = code
        .bytes()
        .zip(name.to_lowercase().bytes())
        .take_while(|(a, b)| a == b)
        .count();
    let used = codes
        .iter()
        .filter(|c| code.starts_with(*c))
        .map(|c| c.len())
        .max()
        .unwrap_or(0)
        .max(shared);
    let by = tag[used..].replace('_', " ").trim().to_string();
    (Some(name), Some(by).filter(|b| !b.is_empty()))
}

const LANGUAGES: &[(&[&str], &str)] = &[
    (&["eng", "en"], "English"),
    (&["spa", "es"], "Spanish"),
    (&["fre", "fra", "fr"], "French"),
    (&["ger", "deu", "de"], "German"),
    (&["ita", "it"], "Italian"),
    (&["por", "bra", "pt"], "Portuguese"),
    (&["rus", "ru"], "Russian"),
    (&["chi", "zh"], "Chinese"),
    (&["kor", "ko"], "Korean"),
    (&["jap", "jpn", "ja"], "Japanese"),
    (&["dut", "nl"], "Dutch"),
    (&["swe", "sv"], "Swedish"),
    (&["nor", "no"], "Norwegian"),
    (&["dan", "da"], "Danish"),
    (&["fin", "fi"], "Finnish"),
    (&["pol", "pl"], "Polish"),
    (&["cze", "cs"], "Czech"),
    (&["hun", "hu"], "Hungarian"),
    (&["gre", "el"], "Greek"),
    (&["tur", "tr"], "Turkish"),
    (&["cat", "ca"], "Catalan"),
    (&["ara", "ar"], "Arabic"),
];

/// GoodTools' letters for where a game was sold.
fn region(tag: &str) -> Option<&'static str> {
    Some(match tag {
        "U" => "USA",
        "J" => "Japan",
        "E" => "Europe",
        "W" => "World",
        "UE" => "USA, Europe",
        "JU" => "Japan, USA",
        "JE" => "Japan, Europe",
        "JUE" => "World",
        "G" => "Germany",
        "F" => "France",
        "S" => "Spain",
        "I" => "Italy",
        "A" => "Australia",
        "K" => "Korea",
        _ => return None,
    })
}

/// What the folder a file is in, or the one that's in, says: `nes/Hacks/`.
/// `location` is a path or an Android document's address, whose slashes are
/// `%2F`.
fn folder_kind(location: &str) -> Option<Kind> {
    let location = location
        .to_lowercase()
        .replace("%2f", "/")
        .replace('\\', "/");
    location.rsplit('/').skip(1).take(2).find_map(|folder| {
        // "ROM Hacks", as it is or as "rom%20hacks".
        Some(
            match folder
                .rsplit([' ', '-', '_'])
                .next()?
                .rsplit("%20")
                .next()?
            {
                "hacks" | "romhacks" => Kind::Hack,
                "translations" | "translation" | "translated" => Kind::Translation,
                "homebrew" | "homebrews" => Kind::Homebrew,
                _ => return None,
            },
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(files: &[&str]) -> Vec<(Kind, String)> {
        let mut entries: Vec<Entry> = files
            .iter()
            .map(|location| {
                let name = location
                    .replace("%2F", "/")
                    .rsplit('/')
                    .next()
                    .unwrap()
                    .to_string();
                Entry {
                    title: crate::library::file_title(&name).unwrap(),
                    name,
                    location: location.to_string(),
                    system: None,
                    size: 0,
                    modified: 0,
                    id: None,
                    kind: Kind::default(),
                    label: String::new(),
                }
            })
            .collect();
        label(&mut entries);
        entries.into_iter().map(|e| (e.kind, e.label)).collect()
    }

    fn one(file: &str) -> (Kind, String) {
        labels(&[file]).remove(0)
    }

    #[test]
    fn a_games_kind_is_in_its_tags_or_its_folder() {
        use Kind::*;
        for (file, kind, label) in [
            ("/r/nes/Super Mario Bros. 3 (USA) (Rev 1).nes", Original, ""),
            ("/r/gb/Aladdin (U) [S][!].gb", Original, ""),
            (
                "/r/nes/Hacks/Evil Super Mario Bros 3 (SMB3 PRG1 Hack).nes",
                Hack,
                "Hack",
            ),
            ("/r/gb/Tetris (W) [h1].gb", Hack, "Hack"),
            ("/r/nes/Some Game [hFFE].nes", Hack, "Hack"),
            (
                "content://x/tree/4A21%3AROMs/document/4A21%3AROMs%2Fnes%2FHacks%2FPlain.nes",
                Hack,
                "Hack",
            ),
            ("/r/nes/ROM Hacks/Sonic/Plain.nes", Hack, "Hack"),
            (
                "/r/nes/Crystalis [T-Swed].nes",
                Translation,
                "Translation · Swedish",
            ),
            (
                "/r/nes/Mother [T+Eng1.00_KingMike].nes",
                Translation,
                "Translation · English",
            ),
            (
                "/r/nes/Mother [T-En by X v1.0].nes",
                Translation,
                "Translation · English",
            ),
            (
                "/r/nes/Translations/Contra (Polish).nes",
                Translation,
                "Translation · Polish",
            ),
            ("/r/nes/Translations/Contra.nes", Translation, "Translation"),
            // A hacked copy of a translation is still one.
            (
                "/r/nes/Contra [T+Chi][h1].nes",
                Translation,
                "Translation · Chinese",
            ),
            ("/r/gb/Rogue (PD) [C].gb", Homebrew, "Homebrew"),
            ("/r/gbc/Homebrew/Plain.gbc", Homebrew, "Homebrew"),
            (
                "/r/nes/Bio Force Ape (Japan) (Proto).nes",
                Original,
                "Prototype",
            ),
            ("/r/nes/Game (USA) (Beta 1).nes", Original, "Prototype"),
            ("/r/psx/Game (Demo).chd", Original, "Demo"),
            // Only the two folders nearest the game.
            ("/homebrew/roms/nes/usa/Tetris.nes", Original, ""),
            ("/r/nes/Hacks.nes", Original, ""),
        ] {
            assert_eq!(one(file), (kind, label.to_string()), "{file}");
        }
    }

    #[test]
    fn games_with_the_same_title_say_what_differs() {
        let of = |files: &[&str]| labels(files).into_iter().map(|l| l.1).collect::<Vec<_>>();
        assert_eq!(
            of(&["Zelda (USA).nes", "Zelda (USA) (Rev 1).nes"]),
            ["", "Rev 1"]
        );
        assert_eq!(
            of(&["Zelda (U) [!].nes", "Zelda (J).nes", "Metroid (U).nes"]),
            ["USA", "Japan", ""]
        );
        assert_eq!(
            of(&["Zelda (En,Fr) (Europe).nes", "Zelda (En) (Europe).nes"]),
            ["En,Fr", "En"]
        );
        assert_eq!(
            of(&["Zelda (USA) (SGB Enhanced).gb", "Zelda (USA) [t1].gb"]),
            ["", "Trainer 1"]
        );
        assert_eq!(
            of(&["Punk (SMB3 Hack).nes", "Punk (SMB1 Hack) [a1].nes"]),
            ["Hack · SMB3", "Hack · SMB1 · Alternate 1"]
        );
        // A hack doesn't make the original need more than its title.
        assert_eq!(of(&["Zelda (USA).nes", "Zelda (Hack).nes"]), ["", "Hack"]);
        assert_eq!(
            of(&["Mother [T+Eng1.00_KingMike].nes", "Mother [T-EngBeta].nes"]),
            [
                "Translation · English · 1.00 KingMike",
                "Translation · English · Beta"
            ]
        );
    }
}
