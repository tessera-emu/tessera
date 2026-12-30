#!/usr/bin/env bash
# Download the 32X's tests into test-roms/sega32x/ (ignored by git). Tests
# aren't redistributed with Tessera, and they run locally, not in CI.
#
#   tools/fetch-sega32x-test-roms.sh             # into test-roms/sega32x
#   tools/fetch-sega32x-test-roms.sh <folder>    # somewhere else (TESSERA_SEGA32X_TEST_ROMS)
#
# SingleStepTests' sh4 (MIT): every instruction of the SH-4, 500 cases of
# each, from Reicast's interpreter and not from a chip. Only the files of
# the instructions the SH-2 has too are fetched, 140 of 233, 53 MB.
# Pinned by commit, which git checks the files against. Needs git.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
dest=${1:-"$here/../test-roms/sega32x"}
commit=48975cb1a9569abb5a0cba587013ea54edf79100

# What the SH-2 lacks: the floating point (1111...), the second register
# bank, SSR, SPC, SGR, DBR, FPUL and FPSCR, the cache's and the TLB's
# instructions, CLRS and SETS, and the shifts by a register.
lacks='^(1111|0000000000111000|0000000001[01]11000|0000000001001000|0000nnnn(00110010|01000010|00111010|01011010|01101010|11111010|1[01][01][01]0011|1mmm0010)|0100mmmm(00110111|00111110|01000111|01001110|0101[01][01]10|0110[01][01]10|1111[01][01]10|1nnn0111|1nnn1110)|0100nnnn(0011001[01]|01000011|01010010|01100010|11110010|1mmm0011|mmmm110[01]))'

git=$(mktemp -d)
trap 'rm -rf "$git"' EXIT
git -C "$git" init -q
git -C "$git" fetch -q --depth 1 --filter=blob:none https://github.com/SingleStepTests/sh4 "$commit"
git -C "$git" remote add origin https://github.com/SingleStepTests/sh4
git -C "$git" config remote.origin.promisor true
git -C "$git" config remote.origin.partialclonefilter blob:none
files=$(git -C "$git" ls-tree --name-only "$commit" | grep '\.json\.bin$' | grep -Ev "$lacks")
mkdir -p "$dest/sh4-steps"
# shellcheck disable=SC2086
git -C "$git" checkout -q "$commit" -- LICENSE README.md transcode_json.py $files
mv "$git"/*.json.bin "$git"/LICENSE "$git"/README.md "$git"/transcode_json.py "$dest/sh4-steps/"
echo "$(echo "$files" | wc -l | tr -d ' ') files in $(cd "$dest" && pwd)/sh4-steps"
