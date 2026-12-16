//! On Windows, put into tessera.exe what Explorer, the taskbar and Task
//! Manager read: the icon of the build's release channel
//! (`TESSERA_CHANNEL`: stable, beta, or dev by default; see
//! docs/development/releases.md), a version resource with the channel's name, and a
//! manifest (per-monitor DPI, UTF-8, long paths).
//!
//! On macOS, link clang's runtime library (see `macos_clang_runtime`).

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
    windows_resources(channel, &icon);
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        macos_clang_runtime();
    }
}

/// SDL's Objective-C code checks the running macOS with `@available`. Built
/// for an older macOS than the SDK's (`MACOSX_DEPLOYMENT_TARGET`, as
/// releases are), those checks call `__isPlatformVersionAtLeast` from
/// clang's runtime library, which rustc doesn't link on its own. The
/// library is universal, so one path serves both Mac architectures.
fn macos_clang_runtime() {
    let Ok(out) = std::process::Command::new("clang").arg("--print-resource-dir").output() else {
        println!("cargo:warning=clang not found: not linking its runtime library");
        return;
    };
    let dir = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let lib = std::path::Path::new(&dir).join("lib/darwin/libclang_rt.osx.a");
    if lib.exists() {
        println!("cargo:rustc-link-arg={}", lib.display());
    } else {
        println!("cargo:warning=no {}: not linking clang's runtime library", lib.display());
    }
}

/// The resource script and manifest, written for this build (they name
/// files by full path and carry the version) and compiled into the `.exe`.
#[cfg(windows)]
fn windows_resources(channel: &str, icon: &std::path::Path) {
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let path = |p: &std::path::Path| {
        let p = p.canonicalize().expect("a file the build wrote or the repo has");
        p.to_string_lossy()
            .trim_start_matches(r"\\?\")
            .replace('\\', "/")
    };
    let name = match channel {
        "stable" => "Tessera",
        "beta" => "Tessera Beta",
        _ => "Tessera Dev",
    };
    let version = env!("CARGO_PKG_VERSION");
    // Four numbers: the version without any pre-release part, then 0.
    let numbers: Vec<u16> = version
        .split(['-', '+'])
        .next()
        .unwrap()
        .split('.')
        .map(|n| n.parse().unwrap_or(0))
        .chain([0, 0, 0, 0])
        .take(4)
        .collect();
    let numbers = format!("{},{},{},{}", numbers[0], numbers[1], numbers[2], numbers[3]);

    let manifest = out.join("tessera.manifest");
    std::fs::write(&manifest, MANIFEST).unwrap();
    let rc = format!(
        r#"#pragma code_page(65001)
1 ICON "{icon}"
1 24 "{manifest}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEFLAGSMASK 0x3f
FILEFLAGS 0x0
FILEOS 0x40004
FILETYPE 0x1
FILESUBTYPE 0x0
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "Tessera"
            VALUE "FileDescription", "{name}"
            VALUE "FileVersion", "{version}"
            VALUE "InternalName", "tessera"
            VALUE "LegalCopyright", "Tessera contributors, GPL-3.0-or-later"
            VALUE "OriginalFilename", "tessera.exe"
            VALUE "ProductName", "{name}"
            VALUE "ProductVersion", "{version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#,
        icon = path(icon),
        manifest = path(&manifest),
    );
    let script = out.join("tessera.rc");
    std::fs::write(&script, rc).unwrap();
    embed_resource::compile(&script, embed_resource::NONE)
        .manifest_required()
        .unwrap();
}

/// Per-monitor DPI awareness (v2, so the window scales itself when moved
/// between monitors), UTF-8 as the code page for any narrow-string Windows
/// call, paths over 260 characters, Windows 10 and later, and the modern
/// common controls for the system's dialogs.
#[cfg(windows)]
const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
      <activeCodePage xmlns="http://schemas.microsoft.com/SMI/2019/WindowsSettings">UTF-8</activeCodePage>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    </windowsSettings>
  </application>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
</assembly>
"#;
