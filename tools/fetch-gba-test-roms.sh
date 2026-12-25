#!/usr/bin/env bash
# Download the Game Boy Advance test ROMs into test-roms/gba/ (ignored by
# git). Test ROMs aren't redistributed with Tessera, and they run locally,
# not in CI.
#
#   tools/fetch-gba-test-roms.sh                 # into test-roms/gba
#   tools/fetch-gba-test-roms.sh <folder>        # somewhere else (TESSERA_GBA_TEST_ROMS)
#   tools/fetch-gba-test-roms.sh --cpu-steps     # the CPU's single steps too: a 400 MB download, 900 MB unpacked
#
# Each archive is pinned by commit and SHA-256; a changed file stops the
# script. Needs curl, unzip and sha256sum (or shasum on macOS).
#
# Not here: mGBA's suite (MIT), which its repository has only as source and
# has to be built with devkitARM, and Nintendo's own AGS aging cartridge,
# which isn't fetched at all.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
steps=
dest=
for arg in "$@"; do
  case $arg in
    --cpu-steps) steps=1 ;;
    *) dest=$arg ;;
  esac
done
dest=${dest:-"$here/../test-roms/gba"}

# folder | URL | SHA-256
files=(
  # jsmolka's gba-tests (MIT): the CPU in both instruction sets, memory, the BIOS calls, save types.
  "gba-tests|https://github.com/jsmolka/gba-tests/archive/a7113b67e63f83a9b321696ddd7042ccfad6c881.zip|a3cfa223de6df5460837a37ac4547468a6150d860ecd29e7591f2387f3157c8e"
  # NanoBoyAdvance's hardware tests (BSD-3-Clause): timing of the picture, interrupts, timers, DMA.
  "hw-test|https://github.com/nba-emu/hw-test/archive/3932a0e54dbb5d94b84798d2d5e462e080b95599.zip|6805fd2ec0b32b0703e1a3b83bd8b33ea9815f7ef8004287da0b498e7b53a45b"
  # ARMWrestler, with destoer's fixes (no license stated).
  "armwrestler|https://github.com/destoer/armwrestler-gba-fixed/archive/802e55ad61b421f4bbbc6f74f96aa4e5df4d630f.zip|379200a7c3c0e5c46cf915a65527462773e136aefbaa5f155947187b36d14461"
  # FuzzARM (GPL-3.0): random instructions with the answers a console gives.
  "fuzzarm|https://github.com/DenSinH/FuzzARM/archive/a675329cd57da48e3e406216ba2d79dd7e09ee20.zip|289870c6a46a5f40538667bd6d778768feee80a3931cf549df2726afb8a178cb"
)
if [ -n "$steps" ]; then
  # SingleStepTests' ARM7TDMI (MIT): every instruction, a step at a time.
  files+=("arm7tdmi-steps|https://github.com/SingleStepTests/ARM7TDMI/archive/e3097d88d428752736b949d94c094d5da50f0db6.zip|11d7b0223615781d95c47c724e5a7baf6253e9279e079d29b2dcb57d21a572ac")
fi

# path under the folder | URL | SHA-256: single ROMs, fetched after the archives.
singles=(
  # NanoBoyAdvance's hardware tests have moved to Codeberg, and gained this
  # one there: a timer that counts in the cycle before it loads.
  "hw-test/timer/tick-before-reload/tick-before-reload.gba|https://codeberg.org/nba-emu/hw-test/raw/commit/fbc99140e06f083c0a47612467cfbb02470e56dc/timer/tick-before-reload/tick-before-reload.gba|d4b872ff07839e898c123a69b871f3a98f60af322be18dedc03f352e5f627499"
)

sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
for entry in "${files[@]}"; do
  IFS='|' read -r name url want <<<"$entry"
  if [ -z "$want" ]; then
    echo "$name: no SHA-256 is pinned for it yet; not fetching anything" >&2
    exit 1
  fi
done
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
  mkdir -p "$dest/$name"
  # Each archive has one top folder; drop it. -o: one has two files whose
  # names differ only in case, which Windows and macOS take for the same.
  unzip -qo "$tmp/$name.zip" -d "$tmp/unzipped"
  cp -R "$tmp"/unzipped/*/. "$dest/$name/"
done
for entry in "${singles[@]}"; do
  IFS='|' read -r path url want <<<"$entry"
  echo "fetching $path"
  curl -fsSL -o "$tmp/single" "$url"
  got=$(sha256 "$tmp/single")
  if [ "$got" != "$want" ]; then
    echo "$path: SHA-256 is $got, expected $want; not using it" >&2
    exit 1
  fi
  mkdir -p "$dest/$(dirname "$path")"
  mv "$tmp/single" "$dest/$path"
done
echo "test ROMs in $dest"
