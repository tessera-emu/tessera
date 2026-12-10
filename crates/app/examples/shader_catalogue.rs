//! Write the catalogue of presets the shader browser offers
//! (`src/shader_catalogue.tsv`): those `slang_compat` found to load, from a
//! checkout of libretro/slang-shaders at `shader_get::COMMIT`, with their
//! passes and the bytes of all the files they need.
//!
//! cargo run -p tessera-app --example shader_catalogue -- <checkout> <results.tsv>... > crates/app/src/shader_catalogue.tsv

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::process::Command;

use librashader::presets::{ShaderFeatures, ShaderPreset};
use tessera_app::shader_get::{self, COMMIT};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (root, results) = args
        .split_first()
        .expect("usage: <checkout> <results.tsv>...");
    let root = Path::new(root);
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .output()
            .expect("git");
        String::from_utf8(out.stdout).expect("git's output")
    };
    assert_eq!(
        git(&["rev-parse", "HEAD"]).trim(),
        COMMIT,
        "check out shader_get::COMMIT"
    );

    // Sizes from git, as the checkout's images may be placeholders.
    let sizes: HashMap<String, u64> = git(&["ls-tree", "-r", "-l", "HEAD"])
        .lines()
        .filter_map(|l| {
            let (meta, path) = l.split_once('\t')?;
            Some((
                path.to_string(),
                meta.split_whitespace().nth(3)?.parse().ok()?,
            ))
        })
        .collect();

    let mut ok = BTreeSet::new();
    for file in results {
        for line in std::fs::read_to_string(file)
            .expect("a results file")
            .lines()
        {
            let mut f = line.split('\t');
            if let (Some(preset), Some("ok")) = (f.next(), f.next()) {
                ok.insert(preset.replace('\\', "/"));
            }
        }
    }

    let features = ShaderFeatures::ORIGINAL_ASPECT_UNIFORMS | ShaderFeatures::FRAMETIME_UNIFORMS;
    println!(
        "# libretro/slang-shaders at {COMMIT}: the presets that load, their passes, and the bytes of their files."
    );
    println!("# Written by examples/shader_catalogue.");
    for preset in ok {
        let Ok(parsed) = ShaderPreset::try_parse(root.join(&preset), features) else {
            eprintln!("skipped {preset}: doesn't parse");
            continue;
        };
        let (files, _) = shader_get::needed(&preset, |p| std::fs::read(root.join(p)).ok());
        let bytes: u64 = files.keys().filter_map(|f| sizes.get(f)).sum();
        println!("{preset}\t{}\t{bytes}", parsed.passes.len());
    }
}
