//! Embed the bundled shaders (`shaders/`) in the app: a list of every file
//! with its bytes, and a hash of them all that says when the set changed.
//! Also note the git commit the app is built from, for About, and the
//! release channel the build is for.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir)
        .expect("the shaders folder")
        .flatten()
    {
        let p = e.path();
        if p.is_dir() {
            files(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("shaders");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut all = Vec::new();
    files(&root, &mut all);
    all.sort();

    // FNV-1a over each file's path and bytes.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for b in bytes {
            hash ^= u64::from(*b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    };
    let mut list = String::new();
    for path in &all {
        println!("cargo:rerun-if-changed={}", path.display());
        let rel = path
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        feed(rel.as_bytes());
        feed(&std::fs::read(path).expect("a shader file"));
        writeln!(
            list,
            "    ({rel:?}, include_bytes!({:?})),",
            path.display().to_string()
        )
        .unwrap();
    }
    let code = format!(
        "/// The bundled shaders: path in the shaders folder, and bytes.\n\
         pub const FILES: &[(&str, &[u8])] = &[\n{list}];\n\
         /// Changes when any of them does.\n\
         pub const VERSION: &str = \"{hash:016x}\";\n"
    );
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("bundled_shaders.rs");
    std::fs::write(out, code).unwrap();
    commit();
    channel();
}

/// `TESSERA_COMMIT` (the short hash, with "+" for uncommitted changes) and
/// `TESSERA_COMMIT_DATE` (YYYY-MM-DD), empty outside a git checkout. A
/// release (Stable or Beta) never gets the "+": the release workflow sets
/// the version in Cargo.toml and Cargo.lock before it builds, and that is
/// the only change it makes.
fn commit() {
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default()
    };
    let mut hash = git(&["rev-parse", "--short=7", "HEAD"]);
    let date = git(&["log", "-1", "--format=%cs"]);
    let release = matches!(
        std::env::var("TESSERA_CHANNEL").as_deref(),
        Ok("stable" | "beta")
    );
    if !hash.is_empty()
        && !release
        && !git(&["status", "--porcelain", "--untracked-files=no"]).is_empty()
    {
        hash.push('+');
    }
    println!("cargo:rustc-env=TESSERA_COMMIT={hash}");
    println!("cargo:rustc-env=TESSERA_COMMIT_DATE={date}");
    // Again when HEAD moves or the branch it's on does.
    let dir = git(&["rev-parse", "--absolute-git-dir"]);
    if !dir.is_empty() {
        let dir = Path::new(&dir);
        println!("cargo:rerun-if-changed={}", dir.join("HEAD").display());
        println!("cargo:rerun-if-changed={}", dir.join("index").display());
        let head = git(&["symbolic-ref", "-q", "HEAD"]);
        if !head.is_empty() {
            println!("cargo:rerun-if-changed={}", dir.join(head).display());
        }
    }
}

/// `TESSERA_CHANNEL`: `stable` or `beta` for a release, `dev` (the default)
/// for every other build. See docs/development/releases.md.
fn channel() {
    println!("cargo:rerun-if-env-changed=TESSERA_CHANNEL");
    let channel = std::env::var("TESSERA_CHANNEL").unwrap_or_default();
    let channel = match channel.as_str() {
        "" => "dev",
        c @ ("stable" | "beta" | "dev") => c,
        other => panic!("TESSERA_CHANNEL is {other:?}; it can be stable, beta or dev"),
    };
    println!("cargo:rustc-env=TESSERA_CHANNEL={channel}");
}
