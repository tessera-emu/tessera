#!/usr/bin/env bash
# Set the Neo Geo's sound chip (systems/neogeo/src/ym2610.rs and its three
# parts) beside the original it was ported from, ymfm built from its C++, on
# 24 scripts of register writes: every sample and every read. Each must say
# SAME. Run it after any change to the chip; it takes a few seconds, and
# isn't run in CI.
#
# ymfm (BSD-3-Clause) isn't kept in the repository: its files are downloaded
# into test-roms/neogeo/ymfm (ignored by git), pinned by commit and SHA-256.
# Needs a C++ compiler (CXX, or c++), python3, curl, cargo, and sha256sum
# (or shasum on macOS).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)
work=${TESSERA_NEOGEO_TEST_ROMS:-"$repo/test-roms/neogeo"}/ymfm
commit=52955dc5d1f6cd709569d3493bfea954a8addb05
mkdir -p "$work/scripts"

sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}
while read -r sum name; do
  if [ ! -f "$work/$name" ] || [ "$(sha256 "$work/$name")" != "$sum" ]; then
    curl -fsSL -o "$work/$name" "https://raw.githubusercontent.com/aaronsgiles/ymfm/$commit/src/$name"
  fi
  if [ "$(sha256 "$work/$name")" != "$sum" ]; then echo "$name isn't the file that was pinned" >&2; exit 1; fi
done <<'SUMS'
1dc2f269c2a9e2e938aa827efbb3845bbc05339eddb2c5d88e2a3da2ac97befd ymfm.h
d2767f26790d4ff68b6ef3c472d21de4838effbbe7cad4dc36f0b374c2b6359a ymfm_adpcm.cpp
c53cf56e113fbe4cb9d915eab82264be2f4386f0eb90bead51b76eea5637c143 ymfm_adpcm.h
378acb8adedcb22bc88820eb66460e2033f264550eea8f00a03d5c67635a3c4f ymfm_fm.h
94f04cfdc5b737454768fe2f59f5e3155f3a69e35fa28d716e1699ad486a51a7 ymfm_fm.ipp
5dc345397c00c86e8313ba682e502f6fa8a0bf9998b11d406659481087d233ec ymfm_opn.cpp
420e1958c2b4da9637f983427877cc43eff9fc54f1417ff08b2c2f1bedf281eb ymfm_opn.h
73a3028a77f13f3769b7705079659eb8325431a67b8164ded25e12f324f42bfd ymfm_ssg.cpp
27966b0887fe98f2d06a96be2776c911107e2f2a13a64f9a349e1ffc19cf7584 ymfm_ssg.h
SUMS

"${CXX:-c++}" -std=c++14 -O2 -w -I "$work" -o "$work/harness" "$here/neogeo-sound/harness.cpp" "$work"/ymfm_*.cpp
(cd "$repo" && cargo build -q --release -p tessera-neogeo --example sound_compare)
rust=${CARGO_TARGET_DIR:-"$repo/target"}/release/examples/sound_compare
python3 "$here/neogeo-sound/scripts.py" "$work/scripts"

compare() { # script
  if cmp <("$work/harness" "$1" /dev/stdout) <("$rust" "$1"); then echo "SAME $(basename "$1")"; else echo "DIFFERENT $(basename "$1")"; fi
}
export -f compare
export work rust
results=$(printf '%s\0' "$work"/scripts/*.bin | xargs -0 -n 1 -P 4 bash -c 'compare "$1"' _ | sort)
echo "$results"
[ "$(grep -c ^SAME <<< "$results")" = 24 ]
