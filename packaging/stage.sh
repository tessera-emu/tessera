#!/usr/bin/env bash
# Lay out a built Tessera the way a platform expects it, for the release
# channel in TESSERA_CHANNEL (stable, beta, or dev by default; see
# docs/development/releases.md).
#
#   packaging/stage.sh linux <tessera binary> <out dir>
#     <out>/bin/<command>                       tessera, tessera-beta, tessera-dev
#     <out>/share/applications/<app id>.desktop
#     <out>/share/icons/hicolor/<size>/apps/<app id>.png (and scalable .svg)
#     <out>/share/metainfo/<app id>.metainfo.xml
#   A prefix: copy it into /usr, /usr/local or ~/.local, or into an AppDir.
#
#   packaging/stage.sh macos <tessera binary> <out dir>
#     <out>/<name>.app with Contents/Info.plist, MacOS/tessera and
#     Resources/tessera.icns
#
#   packaging/stage.sh licenses <desktop|android> <out dir>
#     <out>/LICENSE.txt (Tessera's, GPL-3.0) and THIRD-PARTY-LICENSES.txt:
#     the crates' licenses (cargo-about, about.toml) and those of the other
#     code and files built in. Needs cargo-about and fetched crates.
#
#   packaging/stage.sh set-version <version>
#     Writes a release's version (0.2.0, 0.2.0-beta.1, 0.2.0-rc.1) into
#     Cargo.toml, as the release workflow does from the tag.
#
#   packaging/stage.sh version
#     Prints the version, its numbers, and the build number Android's
#     versionCode and macOS's CFBundleVersion use.
#
# The version is the workspace's (Cargo.toml), which a release writes from
# its tag first.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/.." && pwd)"

channel="${TESSERA_CHANNEL:-dev}"
case "$channel" in
  stable) app_id="io.github.tessera_emu.Tessera";      name="Tessera";      command="tessera" ;;
  beta)   app_id="io.github.tessera_emu.Tessera.Beta"; name="Tessera Beta"; command="tessera-beta" ;;
  dev)    app_id="io.github.tessera_emu.Tessera.Dev";  name="Tessera Dev";  command="tessera-dev" ;;
  *) echo "TESSERA_CHANNEL is '$channel'; it can be stable, beta or dev" >&2; exit 1 ;;
esac

# The [workspace.package] version.
version="$(awk '/^\[workspace.package\]/ { w = 1; next } /^\[/ { w = 0 }
  w && /^version *=/ { gsub(/.*= *"|".*/, ""); print; exit }' "$repo/Cargo.toml")"
numbers="${version%%[-+]*}"
IFS=. read -r major minor patch <<< "$numbers"
# Where a build stands among those of one version, so builds always rise:
# a beta's number (1-49), a release candidate's plus 50, 99 for the
# release itself. Dev builds are 0; they never update a release.
pre="${version#"$numbers"}"
case "$channel/$pre" in
  stable/*) step=99 ;;
  beta/-beta.*) step="${pre#-beta.}" ;;
  beta/-rc.*) step=$((50 + ${pre#-rc.})) ;;
  *) step=0 ;;
esac
build=$((major * 1000000 + minor * 10000 + patch * 100 + step))

fill() {
  sed -e "s|@APP_ID@|$app_id|g" -e "s|@NAME@|$name|g" -e "s|@BIN@|$command|g" \
      -e "s|@VERSION@|$version|g" -e "s|@VERSION_NUMBERS@|$numbers|g" \
      -e "s|@BUILD_VERSION@|$numbers.$step|g" -e "s|@DATE@|$(date -u +%F)|g" "$1"
}

icons="$repo/assets/icons/$channel"

case "${1:-}" in
  set-version)
    new="${2:-}"
    if ! [[ "$new" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-(beta|rc)\.[0-9]+)?$ ]]; then
      echo "'$new' isn't a release version: 0.2.0, 0.2.0-beta.1 or 0.2.0-rc.1" >&2
      exit 1
    fi
    awk -v v="$new" '/^\[workspace.package\]/ { w = 1 } /^\[/ && !/^\[workspace.package\]/ { w = 0 }
      w && /^version *=/ { $0 = "version = \"" v "\"" } { print }' \
      "$repo/Cargo.toml" > "$repo/Cargo.toml.new"
    mv "$repo/Cargo.toml.new" "$repo/Cargo.toml"
    ;;
  version)
    echo "version=$version"
    echo "numbers=$numbers"
    echo "build=$build"
    ;;
  linux)
    binary="$2" out="$3"
    install -Dm755 "$binary" "$out/bin/$command"
    mkdir -p "$out/share/applications" "$out/share/metainfo"
    fill "$here/linux/tessera.desktop.in" > "$out/share/applications/$app_id.desktop"
    fill "$here/linux/tessera.metainfo.xml.in" > "$out/share/metainfo/$app_id.metainfo.xml"
    # hicolor's sizes; 1024 isn't one.
    for size in 16 24 32 48 64 128 256 512; do
      install -Dm644 "$icons/tessera-$size.png" \
        "$out/share/icons/hicolor/${size}x${size}/apps/$app_id.png"
    done
    install -Dm644 "$icons/tessera.svg" "$out/share/icons/hicolor/scalable/apps/$app_id.svg"
    ;;
  macos)
    binary="$2" out="$3"
    app="$out/$name.app/Contents"
    # macOS has BSD install, which has no -D: make the folders first.
    mkdir -p "$app/MacOS" "$app/Resources"
    install -m755 "$binary" "$app/MacOS/tessera"
    install -m644 "$icons/tessera.icns" "$app/Resources/tessera.icns"
    fill "$here/macos/Info.plist.in" > "$app/Info.plist"
    printf 'APPL????' > "$app/PkgInfo"
    ;;
  licenses)
    kind="$2" out="$3"
    case "$kind" in
      desktop)
        manifest=frontends/desktop/Cargo.toml
        targets="x86_64-pc-windows-msvc aarch64-pc-windows-msvc x86_64-unknown-linux-gnu
          aarch64-unknown-linux-gnu x86_64-apple-darwin aarch64-apple-darwin" ;;
      android)
        manifest=frontends/android/Cargo.toml
        targets="aarch64-linux-android" ;;
      *) echo "licenses: desktop or android, not '$kind'" >&2; exit 1 ;;
    esac
    mkdir -p "$out"
    cp "$repo/LICENSE" "$out/LICENSE.txt"
    file="$out/THIRD-PARTY-LICENSES.txt"
    args=()
    for target in $targets; do args+=(--target "$target"); done
    # The crates, from the locked and fetched dependencies (about.toml
    # lists the licenses accepted).
    (cd "$repo" && cargo about generate --frozen --fail -m "$manifest" "${args[@]}" \
      -o "$file" packaging/licenses/about.hbs)
    # Code built into crates from other projects' sources, under their own
    # licenses; build dependencies, which cargo-about doesn't follow, or
    # vendored inside a crate whose license is only its Rust part's.
    metadata="$(cd "$repo" && cargo metadata --format-version 1 --frozen \
      --manifest-path "$manifest" --filter-platform "${targets%% *}")"
    source_of() { # the crate's folder in cargo's registry
      local path
      path="$(grep -o "\"manifest_path\":\"[^\"]*[/\\\\]$1-[0-9][^\"]*\"" <<< "$metadata" | head -1 |
        sed 's/^"manifest_path":"//; s/"$//; s|\\\\|/|g')"
      [ -n "$path" ] && dirname "$path"
    }
    section() { # a title, then the files' text
      printf '\n%s\n%s\n' "--------------------------------------------------------------------------------" "$1"
      shift
      for f in "$@"; do printf '\n'; cat "$f"; done
    }
    {
      printf '\n%s\n%s\n\n%s\n' "================================================================================" \
        "Other parts" "Code and files Tessera includes that aren't Rust crates of their own."
      if [ "$kind" = desktop ]; then
        sdl="$(source_of sdl3-src)"
        section "SDL 3 (zlib License), built into Tessera; its HIDAPI code under HIDAPI's BSD license" \
          "$sdl/SDL/LICENSE.txt" "$sdl/SDL/src/hidapi/LICENSE-bsd.txt"
      fi
      section "SameBoy (Expat License): the Game Boy's pixel pipeline is a port of its, and other timing follows it" \
        "$here/licenses/sameboy.txt"
      section "DocBoy (MIT License): parts of the Game Boy's pixel pipeline follow it" \
        "$here/licenses/docboy.txt"
      section "mGBA (Mozilla Public License 2.0): the MBC7's EEPROM and the TAMA5 cartridge are ported from it, and the Game Boy Advance's cheats, link cable and cartridge extras follow it" \
        "$here/licenses/mgba.txt"
      section "OpenBIOS (MIT License), from PCSX-Redux: the PlayStation's BIOS when the player has none" \
        "$here/licenses/openbios.txt"
      section "ymfm (BSD-3-Clause): the Neo Geo's sound chip is a port of its" \
        "$here/licenses/ymfm.txt"
      section "MAME (these parts BSD-3-Clause): the Neo Geo's picture and CD drive follow its, and its cartridges' protection is a port of its" \
        "$here/licenses/mame.txt"
      section "Geolith (BSD-3-Clause): the Neo Geo's picture, clock and CD follow its, and how a .neo file's board is known" \
        "$here/licenses/geolith.txt"
      section "NeoCD (LGPL-3.0-or-later): the Neo Geo CD's board and drive follow it" \
        "$here/licenses/neocd.txt"
      section "Nuked-OPN2 (LGPL-2.1-or-later): the Genesis's FM sound chip is a port of it" \
        "$here/licenses/nuked-opn2.txt"
      section "snes_spc (LGPL-2.1-or-later): the Super Nintendo's sound chip follows it" \
        "$here/licenses/snes-spc.txt"
      section "emu2413 (MIT License): the Master System's FM sound chip, and the Famicom's VRC7, follow it" \
        "$here/licenses/emu2413.txt"
      section "ares (ISC License): the Super Nintendo's sound processor, Virtua Racing's chip and parts of the 32X follow it" \
        "$here/licenses/ares.txt"
      section "Emulators under the GNU General Public License that parts of Tessera come from" \
        "$here/licenses/gpl.txt"
      glslang="$(source_of glslang-sys)"
      section "glslang (BSD-3-Clause and others, as listed), built into librashader" \
        "$glslang/native/glslang/LICENSE.txt"
      cross="$(source_of spirv-cross-sys)"
      section "SPIRV-Cross (Apache-2.0; some headers MIT or the Khronos license), built into librashader" \
        "$cross/native/SPIRV-Cross/LICENSE" "$cross/native/SPIRV-Cross/LICENSES/MIT.txt" \
        "$cross/native/SPIRV-Cross/LICENSES/LicenseRef-KhronosFreeUse.txt"
      if [ "$kind" = android ]; then
        section "libc++, the LLVM project's C++ library, from the Android NDK (Apache-2.0 with LLVM Exceptions)" \
          "$here/licenses/apache-2.0-with-llvm-exception.txt"
      fi
      section "The fonts: Chakra Petch, Inter and Space Grotesk (SIL Open Font License 1.1)" \
        "$repo/crates/app/fonts/OFL-ChakraPetch.txt" "$repo/crates/app/fonts/OFL-Inter.txt" \
        "$repo/crates/app/fonts/OFL-SpaceGrotesk.txt"
      section "The bundled shaders, written into Tessera's shaders folder with their own notices" \
        "$repo/crates/app/shaders/CREDITS.md"
    } >> "$file"
    ;;
  *)
    sed -n '2,/^set -euo/p' "$0" | sed '$d; s/^# \{0,1\}//' >&2
    exit 1
    ;;
esac
