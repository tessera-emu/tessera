#!/usr/bin/env bash
# Set what Tessera does to the Neo Geo's scrambled cartridges
# (systems/neogeo/src/scramble.rs) beside the original it was ported from,
# MAME's own code, for every kind of board, on random chips of the sizes the
# games have. Each must say SAME. Run it after any change there; it takes
# about half a minute, and isn't run in CI.
#
# MAME's files (BSD-3-Clause) aren't kept in the repository: they're
# downloaded into test-roms/neogeo/mame (ignored by git), pinned by commit and
# SHA-256. Needs a C++ compiler (CXX, or c++), curl, cargo, and sha256sum (or
# shasum on macOS).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)
work=${TESSERA_NEOGEO_TEST_ROMS:-"$repo/test-roms/neogeo"}/mame
commit=954def46685cd0276671138fbd032036b1a771fb
mkdir -p "$work"

sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}
while read -r sum name; do
  if [ ! -f "$work/$name" ] || [ "$(sha256 "$work/$name")" != "$sum" ]; then
    curl -fsSL -o "$work/$name" "https://raw.githubusercontent.com/mamedev/mame/$commit/src/devices/bus/neogeo/$name"
  fi
  if [ "$(sha256 "$work/$name")" != "$sum" ]; then echo "$name isn't the file that was pinned" >&2; exit 1; fi
done <<'SUMS'
f6b618e70a1e6dcdcbbed1ee9c3fbc352dd195a895baf2fbb2e22ee413e3bf84 prot_cmc.cpp
928fdf1f6c546d57dd3f69b6bf02d413ba6d95f84dba442b65a66321bdcf29ca prot_cmc.h
2805e6b2e3fb76ff8ae9ef28d897670613d134941afbeec4476d8d652c0a6ed0 prot_kof2k2.cpp
e5611551c7de3c0fda7079a6f9c2bdf899c4030631a72ea4bb166986f8d0a3bc prot_kof2k2.h
7237f7eb85dae951498c29c66fa3aac410caf5f0d58365b85297402def74566a prot_kof98.cpp
2e334c6b5f616181548444ae1af504628de43c8a133a3472a4e1799d26531ebc prot_kof98.h
c9b0aa2e24d39476cc9c860455dfaec8795741338d0964fb88e41807cd5804bc prot_pcm2.cpp
07d7867b3440f70f7ea29fdf756aa65acb6674dc550aa007b1564cf9ce44c7b6 prot_pcm2.h
3bf2b2e1e57395abb04c2c42dc724b6792f09177e11c9fdff99b825f36ba9dd0 prot_pvc.cpp
c40f67ba69b0204087ee199ead05525c49854579f99ea5fe9cefaba878e4f625 prot_pvc.h
962abca66518878b0839521f368d1802c9600a6944255d3a8916e65d0b5d1f0d prot_sma.cpp
ae37f1050cbc7c35220b24c3bd3d3a15fca75c31e49fd832d00c12fc71abb444 prot_sma.h
SUMS

"${CXX:-c++}" -std=c++17 -O2 -w -I "$here/neogeo-boards" -I "$work" -o "$work/harness" "$here/neogeo-boards/harness.cpp" "$work"/prot_*.cpp
(cd "$repo" && cargo build -q --release -p tessera-neogeo --example board_compare)
rust=${CARGO_TARGET_DIR:-"$repo/target"}/release/examples/board_compare

compare() { # board and sizes
  read -ra args <<< "$1"
  if cmp <("$work/harness" "${args[@]}") <("$rust" "${args[@]}"); then echo "SAME ${args[0]}"; else echo "DIFFERENT ${args[0]}"; fi
}
export -f compare
export work rust
# The program, text, sound program, samples and sprites.
results=$(tr '\n' '\0' <<'BOARDS' | xargs -0 -n 1 -P 4 bash -c 'compare "$1"' _ | sort
cmc42_zupapa 100000 20000 20000 200000 1000000
rom_kof98 600000 40000 40000 1000000 4000000
sma_kof99 900000 20000 20000 e00000 4000000
cmc42_kof99k 500000 20000 20000 e00000 4000000
cmc42_ganryu 200000 20000 20000 400000 1000000
sma_garou 900000 80000 40000 1000000 4000000
sma_garouh 900000 80000 40000 1000000 4000000
cmc42_s1945p 500000 20000 20000 1000000 4000000
cmc42_preisle2 500000 20000 20000 600000 3000000
sma_mslug3 900000 80000 80000 1000000 4000000
sma_mslug3a 900000 80000 80000 1000000 4000000
cmc42_mslug3h 500000 80000 80000 1000000 4000000
sma_kof2k 900000 80000 80000 1000000 4000000
cmc50_kof2000n 500000 80000 80000 1000000 4000000
cmc42_bangbead 200000 20000 20000 500000 1000000
cmc42_nitd 100000 20000 80000 400000 1000000
cmc42_sengoku3 200000 20000 80000 e00000 2000000
cmc50_kof2001 500000 20000 80000 1000000 4000000
pcm2_mslug4 500000 80000 80000 1000000 3000000
pcm2_rotd 800000 20000 80000 1000000 4000000
k2k2_kof2k2 500000 20000 80000 1000000 4000000
k2k2_matrim 500000 80000 80000 1000000 4000000
pcm2_pnyaa 100000 20000 80000 400000 1000000
pvc_mslug5 800000 20000 80000 1000000 4000000
pvc_svc 800000 80000 80000 1000000 4000000
k2k2_samsh5 800000 20000 80000 1000000 4000000
pvc_kf2k3 900000 80000 80000 1000000 4000000
pvc_kf2k3h 900000 80000 80000 1000000 4000000
k2k2_sams5s 800000 20000 80000 1000000 4000000
cmc50_jockeygp 200000 20000 80000 200000 1000000
pcm2_ms4p 500000 40000 80000 1000000 3000000
k2k2_kf2k2p 500000 40000 80000 1000000 4000000
BOARDS
)
echo "$results"
! grep -qv ^SAME <<< "$results"
