//! Embed the bundled shaders (`shaders/`) in the app: a list of every file
//! with its bytes, and a hash of them all that says when the set changed.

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
}
