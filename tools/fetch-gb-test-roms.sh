#!/usr/bin/env bash
# Download the Game Boy test-ROM suites into test-roms/gb/ (ignored by git),
# for systems/gb/tests/test_roms.rs. Test ROMs aren't redistributed with
# Tessera, and they run locally, not in CI (docs/gb-test-roms.md).
#
#   tools/fetch-gb-test-roms.sh            # into test-roms/gb
#   tools/fetch-gb-test-roms.sh <folder>   # somewhere else (TESSERA_GB_TEST_ROMS)
#
# Each file is pinned by version and SHA-256; a changed file stops the script.
# Needs curl, unzip and sha256sum (or shasum on macOS).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
dest=${1:-"$here/../test-roms/gb"}

# name | URL | SHA-256
files=(
  # Blargg's test ROMs, as gathered in retrio/gb-test-roms (cpu_instrs,
  # instr_timing, mem_timing, halt_bug, dmg_sound, oam_bug and others).
  "blargg.zip|https://github.com/retrio/gb-test-roms/archive/c240dd7d700e5c0b00a7bbba52b53e4ee67b5f15.zip|051264df1cca5a5fdce298289f53c960a6fab83e9d052c89d4091f298f757335"
  # The Mooneye Test Suite, prebuilt (MIT).
  "mooneye.zip|https://gekkio.fi/files/mooneye-test-suite/mts-20260714-0944-31510e1/mts-20260714-0944-31510e1.zip|18aa29462dfe1fcd32a2cb3621733abdc72410074918b9245aa99a6920f7d3f2"
  # dmg-acid2 and cgb-acid2 (MIT), each with its reference screenshot.
  "dmg-acid2.gb|https://github.com/mattcurrie/dmg-acid2/releases/download/v1.0/dmg-acid2.gb|464e14b7d42e7feea0b7ede42be7071dc88913f75b9ffa444299424b63d1dff1"
  "dmg-acid2.png|https://raw.githubusercontent.com/mattcurrie/dmg-acid2/dc2295408f881637ff69f784d8d93f3d2db30181/img/reference-dmg.png|ca966d50895c7efef05838590d148c2cbfd7fba57dab986f25b35b4da71abb57"
  "cgb-acid2.gbc|https://github.com/mattcurrie/cgb-acid2/releases/download/v1.1/cgb-acid2.gbc|197fb0bcec544f0400527fc707e0a94f55435974986e6986b424ace5de81720e"
  "cgb-acid2.png|https://raw.githubusercontent.com/mattcurrie/cgb-acid2/fa5b7f86d6fb599f79e55169494d981a7af75a31/img/reference.png|9ea9c262c5383353e77d715d021a0f7c5ccbe438f88082cb225756e50c4fdf01"
)

sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
for entry in "${files[@]}"; do
  IFS='|' read -r name url want <<<"$entry"
  echo "fetching $name"
  curl -fsSL -o "$tmp/$name" "$url"
  got=$(sha256 "$tmp/$name")
  if [ "$got" != "$want" ]; then
    echo "$name: SHA-256 is $got, expected $want; not using it" >&2
    exit 1
  fi
done

mkdir -p "$dest"
dest=$(cd "$dest" && pwd)
rm -rf "$dest/blargg" "$dest/mooneye" "$dest/acid2"
mkdir -p "$dest/blargg" "$dest/mooneye" "$dest/acid2"
# Each archive has one top folder; drop it.
unzip -q "$tmp/blargg.zip" -d "$tmp/blargg"
cp -R "$tmp"/blargg/*/. "$dest/blargg/"
unzip -q "$tmp/mooneye.zip" -d "$tmp/mooneye"
cp -R "$tmp"/mooneye/*/. "$dest/mooneye/"
cp "$tmp"/dmg-acid2.gb "$tmp"/dmg-acid2.png "$tmp"/cgb-acid2.gbc "$tmp"/cgb-acid2.png "$dest/acid2/"
echo "test ROMs in $dest"
