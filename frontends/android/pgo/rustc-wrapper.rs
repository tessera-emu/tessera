//! Runs rustc with `-C metadata` made from the crate's name and version, so
//! a function has the same symbol name in every build. A recorded profile
//! finds functions by those names, and cargo's own metadata changes with
//! Tessera's version, the machine it's built on and the flags.
//!
//! cargo starts it as `RUSTC_WRAPPER`: `rustc-wrapper <rustc> <arguments>`.
//! The build scripts compile it themselves (docs/development/performance.md).

use std::process::{Command, exit};

fn main() {
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    let var = |name| std::env::var(name).unwrap_or_default();
    let (name, mut version) = (var("CARGO_PKG_NAME"), var("CARGO_PKG_VERSION"));
    if name.starts_with("tessera") {
        version.clear();
    }
    for arg in &mut args {
        if arg.to_str().is_some_and(|a| a.starts_with("metadata=")) {
            *arg = format!("metadata={name}-{version}").into();
        }
    }
    let status = Command::new(&args[0]).args(&args[1..]).status().expect("rustc didn't start");
    exit(status.code().unwrap_or(1));
}
