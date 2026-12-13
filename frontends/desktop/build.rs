//! On Windows, put the app icon of the build's release channel in
//! tessera.exe (`TESSERA_CHANNEL`: stable, beta, or dev by default; see
//! docs/releases.md).

fn main() {
    println!("cargo:rerun-if-env-changed=TESSERA_CHANNEL");
    let channel = std::env::var("TESSERA_CHANNEL").unwrap_or_default();
    let channel = match channel.as_str() {
        "" => "dev",
        c @ ("stable" | "beta" | "dev") => c,
        other => panic!("TESSERA_CHANNEL is {other:?}; it can be stable, beta or dev"),
    };
    let icon = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/icons")
        .join(channel)
        .join("tessera.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    #[cfg(windows)]
    {
        // The resource script names the icon by its full path, so it's
        // written for this build rather than kept in the repo.
        let icon = icon.canonicalize().expect("the channel's tessera.ico");
        let path = icon.to_string_lossy().replace('\\', "/");
        let path = path.trim_start_matches("//?/");
        let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("tessera.rc");
        std::fs::write(&out, format!("1 ICON \"{path}\"\n")).unwrap();
        embed_resource::compile(&out, embed_resource::NONE)
            .manifest_optional()
            .unwrap();
    }
}
