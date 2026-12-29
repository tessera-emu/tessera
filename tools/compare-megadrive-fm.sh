#!/usr/bin/env bash
# Set the Genesis FM chip (systems/megadrive/src/ym2612.rs) beside the
# original it was ported from, Nuked-OPN2 built from its C, on fourteen
# scripts of register writes: every step's output and every read, for the
# YM2612 and the YM3438, then the same with the port's whole-sample path.
# 56 comparisons, each of which must say SAME. Run it after any change to
# ym2612.rs; it takes a minute or two, and isn't run in CI.
#
#   tools/compare-megadrive-fm.sh            # compare
#   tools/compare-megadrive-fm.sh bench      # the speed of both instead
#
# Nuked-OPN2 (LGPL-2.1-or-later) isn't kept in the repository: its two
# files are downloaded into test-roms/megadrive/nuked-opn2 (ignored by
# git), pinned by commit and SHA-256. Needs a C compiler (CC, or cc), perl,
# curl, cargo, and sha256sum (or shasum on macOS).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)
work=${TESSERA_MEGADRIVE_TEST_ROMS:-"$repo/test-roms/megadrive"}/nuked-opn2
commit=335747d78cb0abbc3b55b004e62dad9763140115
mkdir -p "$work/scripts" "$work/out"

sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}
fetch() { # name, SHA-256
  if [ ! -f "$work/$1" ] || [ "$(sha256 "$work/$1")" != "$2" ]; then
    curl -fsSL -o "$work/$1" "https://raw.githubusercontent.com/nukeykt/Nuked-OPN2/$commit/$1"
  fi
  if [ "$(sha256 "$work/$1")" != "$2" ]; then echo "$1 isn't the file that was pinned" >&2; exit 1; fi
}
fetch ym3438.c 8fa385546f0f2d1c975d097002af00cd729ae2ae097c068e9c883ce08ddf3a76
fetch ym3438.h 8e60e35f77049d0e600ad1a47bfc3dfc8b832483e614104473a83c1f33cd7189

"${CC:-cc}" -O2 -w -I "$work" -o "$work/harness" "$here/megadrive-fm/harness.c" "$work/ym3438.c"
(cd "$repo" && cargo build -q --release -p tessera-megadrive --example fm_compare)
rust=${CARGO_TARGET_DIR:-"$repo/target"}/release/examples/fm_compare

if [ "${1:-}" = bench ]; then
  for model in 0 1; do
    "$work/harness" $model bench 50000000
    "$rust" $model bench 50000000
    "$rust" $model bench 50000000 samples
  done
  exit
fi

perl "$here/megadrive-fm/gen.pl" "$work/scripts"
same=0; different=0
for model in 0 1; do
  for script in "$work"/scripts/*.bin; do
    name=$(basename "$script" .bin)
    c=$work/out/c.out; r=$work/out/rust.out
    "$work/harness" $model "$script" "$c" >/dev/null
    "$rust" $model "$script" "$r"
    if cmp -s "$c" "$r"; then steps=SAME; same=$((same + 1)); else steps=DIFFERENT; different=$((different + 1)); fi
    if whole=$("$rust" $model "$script" "$c" samples); then same=$((same + 1)); else different=$((different + 1)); fi
    echo "model $model $name: by step $steps; by sample $whole"
    rm -f "$c" "$r"
  done
done
echo "$same the same, $different different"
[ "$different" = 0 ]
