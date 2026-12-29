#!/usr/bin/env bash
# Download the Genesis and Mega Drive tests into test-roms/megadrive/
# (ignored by git). Tests aren't redistributed with Tessera, and they run
# locally, not in CI.
#
#   tools/fetch-megadrive-test-roms.sh             # into test-roms/megadrive
#   tools/fetch-megadrive-test-roms.sh <folder>    # somewhere else (TESSERA_MEGADRIVE_TEST_ROMS)
#
# Both sets are large: about 200 MB and 290 MB to download. Each archive
# is pinned by commit and by SHA-256; a changed file stops the script.
# Needs curl, unzip and sha256sum (or shasum on macOS).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
dest=${1:-"$here/../test-roms/megadrive"}

# folder | URL | SHA-256
files=(
  # SingleStepTests' 680x0 (no license stated): every instruction of the 68000, a step at a time, with its bus accesses.
  "m68000-steps|https://github.com/SingleStepTests/680x0/archive/e0d5ece9670205cc84a0101081837deb446f86a3.zip|02e94fca3f8915175b545b47ffb4956ce9ae231a6d5bd4de2142247f8930b661"
  # SingleStepTests' Z80 (MIT): the same for the Z80, the undocumented instructions included.
  "z80-steps|https://github.com/SingleStepTests/z80/archive/ebe1875d48f374bcfd4b505d8eb8ee751568b5f7.zip|ae74b61c1d43076e38b05783c5a4126219d5771d2ac9b40fe114d9b56ced1fe5"
)

sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
for entry in "${files[@]}"; do
  IFS='|' read -r name url want <<<"$entry"
  echo "fetching $name"
  curl -fsSL -o "$tmp/$name.zip" "$url"
  got=$(sha256 "$tmp/$name.zip")
  if [ "$got" != "$want" ]; then
    echo "$name: SHA-256 is $got, expected $want; not using it" >&2
    exit 1
  fi
done

mkdir -p "$dest"
dest=$(cd "$dest" && pwd)
for entry in "${files[@]}"; do
  IFS='|' read -r name url want <<<"$entry"
  rm -rf "$dest/$name" "$tmp/unzipped"
  mkdir -p "$dest/$name" "$tmp/unzipped"
  unzip -qo "$tmp/$name.zip" -d "$tmp/unzipped"
  # An archive with one top folder and nothing else: drop the folder.
  set -- "$tmp"/unzipped/*
  if [ $# -eq 1 ] && [ -d "$1" ]; then
    cp -R "$1"/. "$dest/$name/"
  else
    cp -R "$tmp"/unzipped/. "$dest/$name/"
  fi
done
echo "tests in $dest"
