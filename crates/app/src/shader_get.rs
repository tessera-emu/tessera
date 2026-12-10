//! Getting presets from libretro/slang-shaders: the catalogue of those that
//! load, by folder, and downloading one with just the files it needs.

use std::collections::{BTreeMap, HashMap};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The slang-shaders commit the catalogue lists and downloads come from.
pub const COMMIT: &str = "04d615b86b236e391a12306cb5feefc68d408e3c";

/// Presets with more passes than this are marked heavy.
pub const HEAVY_PASSES: u32 = 8;

/// Every preset at [`COMMIT`] that librashader's Vulkan runtime loads, with
/// its passes and the bytes of all its files; `examples/shader_catalogue`
/// writes it.
const CATALOGUE: &str = include_str!("shader_catalogue.tsv");

/// A preset in the catalogue.
pub struct Entry {
    /// From the repository's root, `/`-separated.
    pub path: &'static str,
    pub passes: u32,
    /// Its files together.
    pub bytes: u64,
}

impl Entry {
    /// Its name in its folder, without `.slangp`.
    pub fn name(&self) -> &'static str {
        let file = self.path.rsplit('/').next().unwrap_or(self.path);
        file.strip_suffix(".slangp").unwrap_or(file)
    }

    pub fn heavy(&self) -> bool {
        self.passes > HEAVY_PASSES
    }
}

/// The presets that can be downloaded.
pub struct Catalogue {
    pub entries: Vec<Entry>,
}

/// What a folder of the catalogue holds.
#[derive(Debug, Default, PartialEq)]
pub struct Listing {
    /// Its folders (their paths from the root) with how many presets are
    /// in each, at any depth.
    pub folders: Vec<(String, usize)>,
    /// Its own presets (indices into the entries).
    pub presets: Vec<usize>,
}

impl Catalogue {
    pub fn load() -> Self {
        Self::parse(CATALOGUE)
    }

    fn parse(text: &'static str) -> Self {
        let entries: Vec<Entry> = text
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .filter_map(|l| {
                let mut f = l.split('\t');
                Some(Entry {
                    path: f.next()?,
                    passes: f.next()?.parse().ok()?,
                    bytes: f.next()?.parse().ok()?,
                })
            })
            .collect();
        Self { entries }
    }

    /// What the folder `dir` (`""` for the top) holds.
    pub fn listing(&self, dir: &str) -> Listing {
        let prefix = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        let mut folders: BTreeMap<&str, usize> = BTreeMap::new();
        let mut presets = Vec::new();
        for (i, e) in self.entries.iter().enumerate() {
            let Some(rest) = e.path.strip_prefix(prefix.as_str()) else {
                continue;
            };
            match rest.split_once('/') {
                Some((sub, _)) => *folders.entry(sub).or_default() += 1,
                None => presets.push(i),
            }
        }
        Listing {
            folders: folders
                .into_iter()
                .map(|(sub, n)| (format!("{prefix}{sub}"), n))
                .collect(),
            presets,
        }
    }
}

/// `a/b/../c` as `a/c`; `None` if it climbs out of the root or isn't a
/// plain relative path.
pub fn normalise(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for p in path.split(['/', '\\']) {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p if p.contains(':') => return None,
            p => parts.push(p),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Extensions of files a preset or shader can refer to.
const FILE_EXTENSIONS: &[&str] = &[
    "slang", "slangp", "glsl", "inc", "h", "hlsl", "png", "jpg", "jpeg", "bmp", "tga",
];

fn is_text(path: &str) -> bool {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "bmp" | "tga")
}

fn quoted(s: &str) -> Option<&str> {
    let s = s.trim_start().strip_prefix('"')?;
    s.split('"').next()
}

/// The files `text` (the file at `path`) refers to, as paths from the root:
/// a preset's passes, textures and `#reference`s, a shader's `#include`s.
pub fn references(path: &str, text: &str) -> Vec<String> {
    let dir = path.rsplit_once('/').map_or("", |(d, _)| d);
    let preset = path.to_ascii_lowercase().ends_with(".slangp");
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let target = if let Some(rest) = line.strip_prefix("#include") {
            quoted(rest)
        } else if let Some(rest) = line.strip_prefix("#reference") {
            quoted(rest)
        } else if preset && !line.starts_with('#') && !line.starts_with("//") {
            line.split_once('=').and_then(|(_, v)| {
                let v = v.trim();
                let v = quoted(v).unwrap_or_else(|| v.split([' ', '\t', '#']).next().unwrap_or(""));
                let ext = v.rsplit('.').next()?.to_ascii_lowercase();
                (v.contains('.') && FILE_EXTENSIONS.contains(&ext.as_str())).then_some(v)
            })
        } else {
            None
        };
        if let Some(t) = target.filter(|t| !t.is_empty())
            && let Some(p) = normalise(&format!("{dir}/{t}"))
            && !out.contains(&p)
        {
            out.push(p);
        }
    }
    out
}

/// Every file `preset` needs, it included, with their bytes; `read` gives a
/// file (`None` if it isn't there). Also the files referred to that aren't
/// there: some are only included under conditions that are never met.
pub fn needed(
    preset: &str,
    mut read: impl FnMut(&str) -> Option<Vec<u8>>,
) -> (BTreeMap<String, Vec<u8>>, Vec<String>) {
    let mut files = BTreeMap::new();
    let mut missing = Vec::new();
    let mut queue = vec![preset.to_string()];
    while let Some(path) = queue.pop() {
        if files.contains_key(&path) || missing.contains(&path) {
            continue;
        }
        let Some(bytes) = read(&path) else {
            missing.push(path);
            continue;
        };
        if is_text(&path) {
            queue.extend(references(&path, &String::from_utf8_lossy(&bytes)));
        }
        files.insert(path, bytes);
    }
    (files, missing)
}

/// A file's address at [`COMMIT`].
fn url(path: &str) -> String {
    let mut out = format!("https://raw.githubusercontent.com/libretro/slang-shaders/{COMMIT}/");
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

/// Download `preset` and the files it needs into `dir`, in the same folders
/// as upstream; the preset itself is written last, so it only shows once
/// all its files are there. Returns the bytes written.
pub fn download(preset: &str, dir: &Path) -> Result<u64, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout(Duration::from_secs(60))
        .user_agent(concat!("tessera/", env!("CARGO_PKG_VERSION")))
        .build();
    let mut failed: Option<String> = None;
    let (files, missing) = needed(preset, |path| {
        if failed.is_some() {
            return None;
        }
        match agent.get(&url(path)).call() {
            Ok(r) => {
                let mut bytes = Vec::new();
                match r.into_reader().read_to_end(&mut bytes) {
                    Ok(_) => Some(bytes),
                    Err(e) => {
                        failed = Some(format!("{path}: {e}"));
                        None
                    }
                }
            }
            Err(ureq::Error::Status(404, _)) => None,
            Err(e) => {
                log::warn!("shaders: {e}");
                failed = Some(match e {
                    ureq::Error::Status(code, _) => format!("GitHub answered {code} for {path}"),
                    ureq::Error::Transport(t) => match t.kind() {
                        ureq::ErrorKind::Dns | ureq::ErrorKind::ConnectionFailed => {
                            "no connection to GitHub; check the network".to_string()
                        }
                        ureq::ErrorKind::Io => "the connection to GitHub broke off".to_string(),
                        _ => t.to_string(),
                    },
                });
                None
            }
        }
    });
    if let Some(e) = failed {
        return Err(e);
    }
    let Some(top) = files.get(preset) else {
        return Err(format!("{preset} isn't in slang-shaders"));
    };
    for m in &missing {
        log::info!("shaders: {preset} refers to {m}, which isn't there");
    }
    let write = |path: &str, bytes: &[u8]| -> Result<(), String> {
        let file = dir.join(path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&file, bytes).map_err(|e| format!("{}: {e}", file.display()))
    };
    for (path, bytes) in files.iter().filter(|(p, _)| *p != preset) {
        write(path, bytes)?;
    }
    write(preset, top)?;
    Ok(files.values().map(|b| b.len() as u64).sum())
}

/// Where a download stands.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Getting,
    Done,
    Failed(String),
}

#[derive(Default)]
struct Shared {
    states: HashMap<String, State>,
    /// Downloads finished since [`Downloads::finished`] last looked.
    finished: Vec<(String, Result<u64, String>)>,
}

/// Downloads running in the background.
#[derive(Clone, Default)]
pub struct Downloads(Arc<Mutex<Shared>>);

impl Downloads {
    pub fn state(&self, preset: &str) -> Option<State> {
        self.0.lock().unwrap().states.get(preset).cloned()
    }

    /// Start getting `preset` into `dir`, unless it's on its way already.
    pub fn start(&self, preset: &str, dir: PathBuf) {
        let mut shared = self.0.lock().unwrap();
        if shared.states.get(preset) == Some(&State::Getting) {
            return;
        }
        shared.states.insert(preset.to_string(), State::Getting);
        let me = self.clone();
        let preset = preset.to_string();
        std::thread::spawn(move || {
            let result = download(&preset, &dir);
            let mut shared = me.0.lock().unwrap();
            let state = match &result {
                Ok(_) => State::Done,
                Err(e) => State::Failed(e.clone()),
            };
            shared.states.insert(preset.clone(), state);
            shared.finished.push((preset, result));
        });
    }

    /// The downloads finished since this was last called.
    pub fn finished(&self) -> Vec<(String, Result<u64, String>)> {
        std::mem::take(&mut self.0.lock().unwrap().finished)
    }
}

/// Bytes as KB or MB.
pub fn size(bytes: u64) -> String {
    if bytes < 1_000_000 {
        format!("{} KB", bytes.div_ceil(1000))
    } else {
        format!("{:.1} MB", bytes as f64 / 1e6)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_resolve_within_the_root() {
        assert_eq!(
            normalise("crt/shaders/../a.slang").as_deref(),
            Some("crt/a.slang")
        );
        assert_eq!(normalise("./x//y").as_deref(), Some("x/y"));
        assert_eq!(normalise("crt/../../etc/passwd"), None);
        assert_eq!(normalise("C:/x"), None);
    }

    #[test]
    fn presets_and_shaders_name_their_files() {
        let preset = "shaders = 2\n\
                      shader0 = \"shaders/a.slang\"\n\
                      shader1 = ../stock.slang # comment\n\
                      filter_linear0 = true\n\
                      textures = \"LUT;BG\"\n\
                      LUT = shaders/lut.png\n\
                      BG = \"../img/bg one.jpg\"\n\
                      #reference \"../base.slangp\"\n";
        assert_eq!(
            references("crt/x.slangp", preset),
            [
                "crt/shaders/a.slang",
                "stock.slang",
                "crt/shaders/lut.png",
                "img/bg one.jpg",
                "base.slangp"
            ]
        );
        let shader = "#version 450\n#include \"../inc/common.inc\"\n// #include \"off.h\"\n";
        assert_eq!(
            references("crt/shaders/a.slang", shader),
            ["crt/inc/common.inc"]
        );
    }

    #[test]
    fn needed_follows_references_and_notes_the_missing() {
        let files: HashMap<&str, &str> = [
            ("p/x.slangp", "shader0 = s/a.slang\n#reference \"y.slangp\""),
            ("p/y.slangp", "shader0 = s/b.slang"),
            (
                "p/s/a.slang",
                "#include \"common.inc\"\n#include \"gone.h\"",
            ),
            ("p/s/b.slang", "#include \"common.inc\""),
            ("p/s/common.inc", ""),
        ]
        .into();
        let (got, missing) = needed("p/x.slangp", |p| {
            files.get(p).map(|t| t.as_bytes().to_vec())
        });
        assert_eq!(got.len(), 5);
        assert_eq!(missing, ["p/s/gone.h"]);
    }

    #[test]
    fn the_catalogue_lists_folders_and_presets() {
        let c = Catalogue::load();
        assert!(c.entries.len() > 2000, "{}", c.entries.len());
        let top = c.listing("");
        assert!(
            top.folders.contains(&("handheld".to_string(), 78)),
            "{top:?}"
        );
        assert!(
            top.presets
                .iter()
                .any(|&i| c.entries[i].path == "nearest.slangp")
        );
        let crt = c.listing("crt");
        assert!(
            crt.presets
                .iter()
                .any(|&i| c.entries[i].name() == "crt-geom")
        );
        assert!(crt.folders.iter().all(|(d, _)| d.starts_with("crt/")));
        let bezel: usize = c.listing("bezel").folders.iter().map(|(_, n)| n).sum();
        assert_eq!(
            bezel + c.listing("bezel").presets.len(),
            top.folders.iter().find(|(d, _)| d == "bezel").unwrap().1
        );
        assert!(c.entries.iter().any(Entry::heavy));
    }

    #[test]
    fn urls_escape_odd_characters() {
        assert_eq!(
            url("a/fxaa+linear b.slangp"),
            format!(
                "https://raw.githubusercontent.com/libretro/slang-shaders/{COMMIT}/a/fxaa%2Blinear%20b.slangp"
            )
        );
    }
}
