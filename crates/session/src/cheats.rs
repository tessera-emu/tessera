//! A game's cheats: a RetroArch cheat file (`.cht`) named after the game,
//! so files made for RetroArch work as they are.
//!
//! ```text
//! cheats = 1
//!
//! cheat0_desc = "Infinite lives"
//! cheat0_code = "010238CD+010339CD"
//! cheat0_enable = true
//! ```

use std::collections::BTreeMap;
use std::path::Path;

/// One cheat: a name, its codes (joined with `+`) and whether it's on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cheat {
    pub name: String,
    pub code: String,
    pub on: bool,
    /// RetroArch's other settings for it, written back as they were.
    other: Vec<(String, String)>,
}

impl Cheat {
    pub fn new(name: &str, code: &str) -> Self {
        Self { name: name.trim().into(), code: code.trim().into(), on: true, other: Vec::new() }
    }

    /// Its codes, one by one.
    pub fn codes(&self) -> impl Iterator<Item = &str> {
        self.code.split(['+', ',', ';', '\n']).map(str::trim).filter(|c| !c.is_empty())
    }
}

/// Read a cheat file's text.
pub fn parse(text: &str) -> Result<Vec<Cheat>, String> {
    let mut count = None;
    let mut cheats: BTreeMap<usize, Cheat> = BTreeMap::new();
    for line in text.trim_start_matches('\u{FEFF}').lines() {
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim());
        let value = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(value);
        if key == "cheats" {
            count = value.parse::<usize>().ok();
            continue;
        }
        let Some((n, field)) = key.strip_prefix("cheat").and_then(|k| k.split_once('_')) else { continue };
        let Ok(n) = n.parse() else { continue };
        let cheat = cheats.entry(n).or_default();
        match field {
            "desc" => cheat.name = value.into(),
            "code" => cheat.code = value.into(),
            "enable" => cheat.on = matches!(value, "true" | "1"),
            _ => cheat.other.push((field.into(), value.into())),
        }
    }
    let count = count.ok_or("it isn't a cheat file")?;
    Ok(cheats.into_iter().filter(|&(n, _)| n < count).map(|(_, c)| c).collect())
}

/// The file's text for `cheats`.
pub fn format(cheats: &[Cheat]) -> String {
    use std::fmt::Write;
    // The format has no way to write a quote or a line break in a value.
    let clean = |s: &str| s.replace('"', "'").replace(['\r', '\n'], " ");
    let mut out = format!("cheats = {}\n", cheats.len());
    for (n, c) in cheats.iter().enumerate() {
        let _ = write!(
            out,
            "\ncheat{n}_desc = \"{}\"\ncheat{n}_code = \"{}\"\ncheat{n}_enable = {}\n",
            clean(&c.name),
            clean(&c.codes().collect::<Vec<_>>().join("+")),
            c.on
        );
        for (field, value) in &c.other {
            let _ = writeln!(out, "cheat{n}_{field} = \"{}\"", clean(value));
        }
    }
    out
}

/// The cheats in `path`; none if there's no such file.
pub fn read(path: &Path) -> Result<Vec<Cheat>, String> {
    match std::fs::read(path) {
        Ok(data) => parse(&String::from_utf8_lossy(&data)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retroarch_files_read_and_write_back() {
        let text = "cheats = 2\n\ncheat0_desc = \"Infinite lives\"\ncheat0_code = \"010238CD+010339CD\"\ncheat0_enable = false\n\
                    cheat0_handler = \"0\"\n\ncheat1_desc = \"Moon jump\"\ncheat1_code = \"3E2-34E-D0D\"\ncheat1_enable = true\n";
        let cheats = parse(text).unwrap();
        assert_eq!(cheats.len(), 2);
        assert_eq!(cheats[0].name, "Infinite lives");
        assert_eq!(cheats[0].codes().collect::<Vec<_>>(), ["010238CD", "010339CD"]);
        assert!(!cheats[0].on && cheats[1].on);
        assert_eq!(parse(&format(&cheats)), Ok(cheats));
    }

    #[test]
    fn entries_stay_in_number_order_and_within_the_count() {
        let text = "cheats = 11\r\ncheat10_desc = \"k\"\r\ncheat2_desc = \"c\"\r\ncheat11_desc = \"past the end\"\r\n";
        let names: Vec<_> = parse(text).unwrap().into_iter().map(|c| c.name).collect();
        assert_eq!(names, ["c", "k"]);
    }

    #[test]
    fn other_files_are_refused() {
        assert!(parse("<html>a page = \"saved by mistake\"</html>").is_err());
        assert!(parse("").is_err());
    }

    #[test]
    fn a_name_with_quotes_stays_readable() {
        let cheats = [Cheat::new("The \"real\" ending", " 010238CD ")];
        assert_eq!(parse(&format(&cheats)).unwrap()[0].name, "The 'real' ending");
    }
}
