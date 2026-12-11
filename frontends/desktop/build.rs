//! On Windows, put the app icon in tessera.exe.

fn main() {
    println!("cargo:rerun-if-changed=tessera.rc");
    println!("cargo:rerun-if-changed=../../assets/icons/tessera.ico");
    #[cfg(windows)]
    embed_resource::compile("tessera.rc", embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
