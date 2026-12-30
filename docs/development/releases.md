# Releases

How Tessera gets from a commit to something people install: the channels,
the icons that tell them apart, what each platform needs to feel native
(menus, taskbars, docks, launchers), and the CI that builds and publishes
it all. Written 2026-12-12 from the roadmap's 3.7 Distribution items, with
[Zorite](https://github.com/packetThrower/zorite)'s release workflow as the
reference (what it does well is kept; where it stops short is noted).

Steps 1 to 4 of [the order](#order) are built, and the betas come out this way
(`v0.1.0-beta.1` on 2026-12-14). Step 5 is partly done.

## Channels

| | Stable | Beta | Dev |
|---|---|---|---|
| Comes from | a tag `v0.2.0` | a tag `v0.2.0-beta.1` or `-rc.1` | any other build: local ones, and CI's test builds (the APK on each PR) |
| Version | `0.2.0` | `0.2.0-beta.1` | the repo's version and the commit, as About shows it now |
| GitHub release | latest | pre-release | none: Dev is never published |
| Icon | the mark as it is | an orange ring | a green ring |
| Name | Tessera | Tessera Beta | Tessera Dev |
| App id | `io.github.tessera_emu.Tessera` | `….Tessera.Beta` | `….Tessera.Dev` |

The channel is one build-time setting (`TESSERA_CHANNEL=stable|beta|dev`,
default `dev` for local builds), read by the build scripts and exposed to
the app. Each channel has its own app id, so all three can be installed
side by side, pinned separately on a taskbar or dock, and never update one
another. About shows it: "0.2.0-beta.1 (60ecf15) · Beta".

Like Zorite, a hyphen in the tag means pre-release, and the tag is the
version: CI writes it into `Cargo.toml` and `AndroidManifest.xml` at build
time, so the repo keeps one placeholder version.

On desktop the channels share one folder of settings, saves and library
(decided 2026-12-12): a beta is tried on the real library, progress
carries over either way, and a local build is what the maintainer plays
on day to day. On Android each application id has its own private
storage, so each channel has its own settings there; saves in a folder
the player picked are shared.

There is no published dev channel (decided 2026-12-12): Dev is what a
build is unless a release made it. A release-style build of an untagged
commit, to try the packaging, is the workflow's manual run.

## Icons per channel

The mark is a flat SVG (a dark rounded square with tiles), so a channel's
icon is the same SVG with a colored ring inset along the square's edge. Orange is the design's accent `#FF8A3D`,
green the counter's `#5EE0A0`. The ring is about 5% of the icon's width,
and never thinner than 1.6 px, so it still shows at 16 px.

Every size and format comes from `assets/icons/tessera.svg` through one
tool, `cargo run -p tessera-icons` (`tools/icons`: Rust and `resvg`, so it
runs anywhere without ImageMagick or Inkscape). It writes, for each
channel:

- PNGs at 16, 24, 32, 48, 64, 128, 256, 512 and 1024 px (Linux hicolor, the
  window icon, the Windows installer)
- `.ico` with 16–256 px (the Windows `.exe`)
- `.icns` (macOS, on Apple's grid: the square 824 of 1024 px; written by
  the tool itself, so no Mac is needed)
- Android: launcher PNGs per density
- Android's adaptive icon: the tiles as the foreground, the dark square
  with the ring (a circle, so every mask shape keeps it) as the
  background, and the tiles in one color for Android 13's themed icons
- a scalable SVG (Linux `scalable/apps`)

The outputs are committed (`assets/icons/<channel>/…`), so a local build
needs nothing extra, and CI checks they match the SVG
(`cargo run -p tessera-icons -- --check`). Steps 1 and 2 below are done: the
`.exe`, the window and the APK use their channel's icon (adaptive on
Android), and About says Beta or Dev.

## What each platform needs

### Windows (x64 and arm64)

- **No console window.** Release builds open one today (`main.rs` has no
  `windows_subsystem = "windows"`); keep it for debug builds.
- **The `.exe`'s icon** per channel (already embedded with `embed-resource`;
  it picks the channel's `.ico`) and a **version resource** (product name,
  version, copyright: what Explorer's Properties and Task Manager show).
- **A manifest**: per-monitor DPI awareness, UTF-8 code page, long paths.
- **AppUserModelID** set at start (`TesseraEmu.Tessera`, `.Beta`, `.Dev`),
  and the same id on the installer's Start menu shortcut, so pinned and
  running windows group under one taskbar button, per channel. (Zorite
  doesn't set one.)
- **Packages:** a portable zip, and a per-user installer (no admin prompt)
  with a Start menu shortcut and an uninstaller. Recommended: Inno Setup
  (one script, free, runs on the Windows runner). An `.msi` beside it
  (`packaging/windows/tessera.wxs`, WiX 3.14) installs for everyone on the
  PC, with an admin prompt: winget takes it, as Zorite's. Its version can
  only be numbers, so betas have none. winget itself comes later.
- **Signing:** unsigned builds get a SmartScreen warning until they gain
  reputation. Unsigned while in alpha; Azure Trusted Signing (about $10 a
  month) later.

### macOS (Apple silicon and Intel)

- **A `.app` bundle**: `Contents/MacOS/tessera`, `Contents/Resources/` with
  the `.icns`, and an `Info.plist` with the channel's bundle id and name,
  the version, `LSMinimumSystemVersion` (11.0), `NSHighResolutionCapable`,
  `LSApplicationCategoryType` `public.app-category.games`, and
  `GCSupportsControllerUserInteraction` (controllers in a game app).
- **One universal binary** (arm64 built natively, x86_64 cross-compiled,
  joined with `lipo`) rather than two downloads.
- **A `.dmg`** with the app and an Applications link, plus a zip.
- **Vulkan:** the app falls back to Metal through Slint when MoltenVK isn't
  installed. **Check** on a Mac before step 3: bundle MoltenVK in `Contents/Frameworks` (games
  keep the Vulkan path) or ship Metal-only (check the game pass and shaders
  on a Mac first).
- **Signing:** ad-hoc for now, as Zorite does. Gatekeeper then refuses
  the first launch of a downloaded copy ("Apple could not verify ..."),
  with no Open button since macOS 15: the user allows it once in System
  Settings > Privacy & Security > Open Anyway (the refusal was seen on
  macOS 27). Developer ID signing and notarization need the Apple
  Developer Program ($99 a year): later, with Windows signing.

### Linux (x86_64 and aarch64)

What makes an app show up properly in menus, docks and taskbars on GNOME,
KDE and the rest, on X11 and Wayland:

- **An app id the window carries.** Wayland compositors match a window to
  its menu entry and icon by the window's `app_id`; X11 uses `WM_CLASS`.
  Tessera sets neither today, so on Wayland a running Tessera shows a
  generic icon. Set both to the channel's app id (winit's
  `with_name(app_id, app_id)`), and keep setting the window icon for X11
  window managers that read `_NET_WM_ICON`.
- **A desktop entry** named `<app id>.desktop`: `Name`, `GenericName=Game
  emulator`, `Exec=tessera %f`, `Icon=<app id>`, `StartupWMClass=<app id>`,
  `Categories=Game;Emulator;`, `Keywords`, `MimeType` for Game Boy and
  Color ROMs (so "Open with Tessera" works), `PrefersNonDefaultGPU=true`.
- **Icons in the hicolor theme** at every size plus `scalable`, named by
  the app id. (Zorite ships only 512 px, which looks soft in small panels.)
- **AppStream metainfo** (`<app id>.metainfo.xml`): description, the
  screenshots in `docs/images/ui/`, release notes, content rating, and
  `<supports><control>gamepad</control>`. Software centers (GNOME
  Software, Discover) show this, and Flathub requires it.
- **Packages:**
  - **AppImage** first: one file, runs anywhere, with zsync update info
    (as Zorite does). Built on Ubuntu 22.04 so it runs on older glibc.
    An AppImage doesn't add itself to the menu: Tessera can offer "Add to
    the app menu" (Settings > About) that writes the desktop entry and
    icons into `~/.local/share`, and removes them again.
  - A `.tar.gz` with the binary, desktop entry, icons and metainfo laid
    out for `/usr` or `~/.local` (and an `install.sh`), for handhelds and
    distros where AppImage is awkward.
  - `.deb`, `.rpm` and an Arch package (`.pkg.tar.zst`), as Zorite has,
    for x86_64 and aarch64: `packaging/linux/packages.sh` makes the three
    with fpm from the same layout as the tar.gz, each with what Tessera
    needs to start in its system's own names. Every run that builds them
    also installs each on its systems (Debian 12, Ubuntu 22.04 and 24.04,
    Fedora, openSUSE Tumbleweed, Arch), starts Tessera on a virtual screen
    and removes it (`packaging/linux/try-package.sh`), and a release waits
    for that. They need glibc 2.35, so not RHEL 9 and its kin.
  - Later: Flathub (the best reach, its own review).
- **Runtime libraries:** SDL is static already. The rest come from the
  system: the Vulkan loader, fontconfig, libxkbcommon, Wayland and X11
  client libraries, D-Bus (file dialogs through the portal). The AppImage
  bundles none of the graphics stack.

### Android

- **A release signing key**, made once and kept in GitHub secrets (and
  backed up in 1Password: a lost key means users must uninstall to update).
  Only tag runs use it; everything else (forks, branches, PRs, local
  builds) signs with a debug key.
- **An application id per channel** (`io.github.tessera_emu.tessera`,
  `.beta`, `.dev`), with the channel's name and icons, so channels install
  side by side.
- **`versionCode`** derived from the version, always rising
  (`major·10⁶ + minor·10⁴ + patch·10² + pre-release step`), and
  `versionName` the version.
- **Launcher icons** at every density, adaptive and themed (see Icons).
- **The Android TV banner** (320×180) and leanback launcher entry from
  3.7, when Android TV lands.
- arm64 only for now; x86_64 later for Chromebooks and the emulator.

## The workflow

`.github/workflows/release.yml`, separate from `ci.yml`:

- **Triggers:** a tag `v0.2.0` (Stable) or `v0.2.0-beta.N` / `v0.2.0-rc.N`
  (Beta, a pre-release); any other pre-release tag fails. A manual run, or
  a pull request that changes the packaging, builds everything as Dev and
  publishes nothing (the files stay on the run page, named
  `tessera-0.1.0-dev.<commit>-…`). Merges to main don't release; `ci.yml`
  keeps testing them.
- **Version:** the tag's, written into `Cargo.toml` on each runner by
  `packaging/stage.sh set-version` after `cargo fetch --locked`, so the
  app, the packages and the build numbers all agree. Main stays at the
  version being worked on.
- **Gated on CI:** a tag or manual run calls `ci.yml` first, and every
  build needs it (pull requests already run it).
- **Jobs**, each uploading its files:

  | Job | Runner | Produces |
  |---|---|---|
  | Windows x64 | `windows-latest` | zip, installer, .msi (not for betas) |
  | Windows arm64 | `windows-11-arm` | zip, installer, .msi (not for betas) |
  | macOS | `macos-26` (x86_64 cross-compiled, joined with `lipo`) | universal `.app` in a dmg and a zip |
  | Linux x86_64 | `ubuntu-22.04` | AppImage + zsync, tar.gz, .deb, .rpm, Arch package |
  | Linux aarch64 | `ubuntu-22.04-arm` | AppImage + zsync, tar.gz, .deb, .rpm, Arch package |
  | Try Linux | containers | nothing: installs, starts and removes each package |
  | Android | `windows-latest` (the build script drives the SDK's Windows tools), with the Rust its [recorded profile](performance.md#the-recorded-profile-android) fits | APK |

- **Publish** (one job, the only one allowed to write): download every
  file, write `SHA256SUMS`, add GitHub build attestations (provenance
  anyone can check with `gh attestation verify`), write the notes, and
  create the release from the tag.
- **Release notes:** GitHub's generated list of what was merged since the
  last release. `CHANGELOG.md` says the same for the people who use it, a
  section a version; the workflow doesn't put it on top yet, as Zorite's
  does.
- **Names**, one pattern everywhere:
  `tessera-<version>-<os>-<arch>.<ext>` (`tessera-0.2.0-linux-x86_64.AppImage`,
  `tessera-0.2.0-windows-arm64-setup.exe`, `tessera-0.2.0-macos-universal.dmg`,
  `tessera-0.2.0-android-arm64.apk`); a beta's version names it
  (`tessera-0.2.0-beta.1-…`). The Linux tar.gz holds `install.sh`, which puts
  Tessera in the app menu for one user (`~/.local`) or everyone.
- **Hardening:** actions pinned by commit, write permission only on the
  publish job, `cargo fetch --locked` first, the release profile cached
  across tags, runs queued rather than cancelled.

## Also in this work

- **Binary size** (roadmap 3.7): `lto = "fat"`, `strip = true`, trim
  Slint's features, keep only the font weights used. Measure before and
  after; the skin interpreter question stays separate.
  Done in step 5: `strip = true` in the release profile, Slint's default
  features off (no OpenGL or software renderer, no tray, no winit on
  Android) and the APK's `libc++_shared.so` stripped: the APK went from
  57.6 to 39.0 MB and the Windows exe from 47.2 to 45.0 MB. Fat LTO was
  left out: its link ran over an hour and needed 17 GB of memory, more
  than GitHub's runners have. The fonts are already variable fonts or the
  weights in use, about 780 KB together.
- **Third-party licenses:** `cargo about` writes the dependencies' licenses
  into a file each package carries (GPL-3.0 needs the source offer too:
  the release links the tag's source).
  Done in step 5: `packaging/stage.sh licenses desktop|android <dir>`
  writes `LICENSE.txt` (Tessera's GPL-3.0, now also `LICENSE` in the
  repository) and `THIRD-PARTY-LICENSES.txt`: cargo-about's list for
  that app's targets (`about.toml` names the accepted licenses; a new one
  fails the release until it's checked), then the code built in from
  other projects (SDL with HIDAPI, glslang, SPIRV-Cross, Android's
  libc++), the fonts' OFL and the shaders' credits. The release
  workflow's `licenses` job makes both; the Windows zip and installer
  put them beside `tessera.exe`, the macOS app in `Contents/Resources`,
  the tar.gz at its top and the AppImage in `usr/share/doc/<command>`,
  and the APK as assets.
- **An update check:** like Zorite, ask GitHub for the newest release of
  the running channel and show a notice in About and on Home; never
  download on its own. The AppImage can update itself through zsync.
  Done in step 5 (`crates/app/src/update_check.rs`): one request to
  api.github.com per start, in the background; Stable looks at releases,
  Beta at releases and pre-releases, Dev doesn't check. Versions compare
  as the build numbers do (beta.N, then rc.N, then the release). Offline
  is the same as no update. General › Check for updates turns it off;
  `TESSERA_UPDATE_REPO=owner/name` points it at another repository, to
  try it before Tessera has releases.

## Order

1. **Channels and icons:** `TESSERA_CHANNEL`, the icon tool and its
   outputs, the channel in About, the window and `.exe` icons per channel.
2. **Native fit:** no console on Windows, version resource and
   AppUserModelID; the Linux app id, desktop entry, hicolor icons and
   metainfo; the macOS bundle layout and Info.plist; Android ids, icons
   and versionCode. Done (2026-12-13):
   - Windows: release builds have no console (`import-saves`,
     `export-saves` and `bench` attach to the terminal they run from); the
     `.exe` carries a version resource with the channel's name and a
     manifest; the taskbar id is set at start.
   - Linux: the window carries the channel's app id (Wayland `app_id`, X11
     `WM_CLASS`). `packaging/stage.sh linux` lays out the command
     (`tessera`, `tessera-beta`, `tessera-dev`), the desktop entry, hicolor
     icons and metainfo (`packaging/linux/`), which pass
     `desktop-file-validate` and `appstreamcli validate`.
   - Desktop: a game file on the command line starts at once, so the
     desktop entry's "Open with" works. Not on macOS yet: it hands files
     to an app through an event winit 0.30 doesn't pass on.
   - macOS: `packaging/stage.sh macos` makes the `.app` with its
     `Info.plist` (`packaging/macos/`); not yet tried on a Mac.
   - Android: the app id, name and icons follow the channel; the icons
     are adaptive (a round ring, since the launcher picks the mask's
     shape) with a themed layer; `versionCode` follows the version
     (`packaging/stage.sh version` prints it).
3. **The workflow** with the portable formats: Windows zip, macOS
   dmg/zip, Linux AppImage and tar.gz, Android APK; checksums,
   attestations, notes. Done (2026-12-13): `.github/workflows/release.yml`,
   as described above. Until step 4 the APK is signed with a key made on
   the runner, so each release's APK installs fresh rather than over the
   last; the macOS app is ad-hoc signed (Privacy & Security > Open
   Anyway the first time); Windows SmartScreen warns. Stable AppImages
   carry update information, so AppImageUpdate can update them. Tried
   before merging: the Windows x64 build, the Linux tar.gz and AppImage
   (Debian 12), the APK (Retroid), and the macOS app (Apple silicon).
4. **Installers and keys:** the Windows installer, the Android release
   key, "Add to the app menu" for the AppImage. Done (2026-12-13):
   - Windows: `packaging/windows/tessera.iss` (Inno Setup), built by the
     release workflow for x64 and arm64 as
     `tessera-<version>-windows-<arch>-setup.exe`. It installs per user
     into `%LOCALAPPDATA%\Programs\<name>` with no admin prompt, adds a
     Start menu shortcut carrying the channel's AppUserModelID and an
     uninstaller; each channel has its own installer id, so they sit side
     by side and a newer version installs over the older.
   - Android: `frontends/android/make-release-key.sh` makes the key once
     (on a Mac, with the 1Password CLI): a PKCS12 keystore, alias
     `tessera`, kept in the 1Password item "Tessera Android release key",
     and the GitHub secrets `TESSERA_ANDROID_KEYSTORE` and
     `TESSERA_ANDROID_KEYSTORE_PASSWORD`. `build-apk.ps1` signs with it
     when `TESSERA_ANDROID_KEYSTORE_FILE` and the password are set; the
     release workflow sets them only for a tag, so branch and pull request
     code never sees the key. Made 2026-12-13 (RSA 4096, valid 10,000
     days); its certificate's SHA-256 fingerprint, to check an APK with
     `apksigner verify --print-certs`:
     `A4:89:A0:99:A8:75:F6:66:EF:7B:7A:8A:11:82:A3:25:7D:D8:4A:93:CB:4C:56:30:79:9A:7B:95:82:99:3E:E7`.
   - Linux: Settings > About has an App menu row when running from an
     AppImage: it writes the channel's desktop entry (starting that
     AppImage, with `TryExec` so menus drop it if the file goes) and icons
     into `$XDG_DATA_HOME`, points it at another copy, or takes it out. If
     the AppImage an entry starts is gone (moved or deleted), the next one
     of the channel to start takes the entry over, so opening a moved
     AppImage once mends the menu.
5. **Later:** the update check, the third-party licenses file and binary
   size (done), then signing and notarization
   and winget / Flathub / F-Droid, which need a published release and, for
   signing, paid accounts. Homebrew and Scoop are done: `homebrew-tap` and
   `scoop-bucket` in the tessera-emu organization look for a new stable
   release every 6 hours and update themselves.

Each step is a PR, checked on Windows, a Linux desktop (GNOME on Wayland,
and X11), macOS, and the Retroid.
