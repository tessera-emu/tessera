#!/usr/bin/env bash
# Download the TurboGrafx-16's tests into test-roms/pcengine/ (ignored by
# git). Tests aren't redistributed with Tessera, and they run locally, not
# in CI.
#
#   tools/fetch-pcengine-test-roms.sh             # into test-roms/pcengine
#   tools/fetch-pcengine-test-roms.sh <folder>    # somewhere else (TESSERA_PCENGINE_TEST_ROMS)
#
# - SingleStepTests' huc6280 (MIT): every instruction of the processor, from
#   Mesen and not from a chip. About 75 MB to download and 186 MB on disk.
#   Pinned by commit, which git checks the files against.
# - The test cards by John Brandwood and others among HuC's examples (Boost),
#   as HuC's release has them built: how long the picture chip and the speech
#   chip take. 25 MB to download, for a few small files. Pinned by SHA-256.
#   HuC replaces its release now and then; then the pin has to be moved.
# - Turbo Tests by Ignacio Sanchez (MIT), Geargrafx's author: programs that
#   check a console's timing against what he measured on three of them. 8 MB
#   to download and 4 MB on disk, without the disc for the CD's tests.
#   Pinned by SHA-256.
#
# Needs git, curl, unzip and shasum.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
dest=${1:-"$here/../test-roms/pcengine"}
commit=4ce378e04e243437e6f74dfe76c3cb7c70e45bf1
huc=https://github.com/pce-devel/huc/releases/download/current/huc-2026-11-04-Darwin.zip
huc_sha=71946bc21f06a8151ac7f18de5bc8c361c708cbdc1c7073a800a54e5c90a5581
turbo=https://github.com/drhelius/turbo-tests/releases/download/1.1.4/turbo-tests-1.1.4.zip
turbo_sha=d7974174ef68c09444ba97d2af2aba1b346d86593e299be0e586af2b76508223

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

mkdir -p "$dest/steps" "$dest/cards" "$dest/turbo"
git -C "$tmp" init -q steps
git -C "$tmp/steps" fetch -q --depth 1 https://github.com/SingleStepTests/huc6280 "$commit"
git -C "$tmp/steps" checkout -q "$commit"
mv "$tmp"/steps/v1/*.json.bin "$tmp"/steps/LICENSE "$tmp"/steps/README.md "$tmp"/steps/transcode_json.py "$dest/steps/"
echo "$(find "$dest/steps" -name '*.json.bin' | wc -l | tr -d ' ') files in $(cd "$dest" && pwd)/steps"

curl -sfL "$huc" -o "$tmp/huc.zip"
echo "$huc_sha  $tmp/huc.zip" | shasum -a 256 -c - >/dev/null
unzip -qjo "$tmp/huc.zip" 'huc/examples/asm/elmer/*test/*.pce' huc/examples/huc/shmup/shmup.pce huc/examples/asm/elmer/LICENSE_1_0.txt -d "$dest/cards"
echo "$(find "$dest/cards" -name '*.pce' | wc -l | tr -d ' ') cards in $(cd "$dest" && pwd)/cards"

curl -sfL "$turbo" -o "$tmp/turbo.zip"
echo "$turbo_sha  $tmp/turbo.zip" | shasum -a 256 -c - >/dev/null
unzip -qo "$tmp/turbo.zip" -x 'cdrom/*' -d "$dest/turbo"
echo "$(find "$dest/turbo" -name '*.pce' -o -name '*.sgx' | wc -l | tr -d ' ') programs in $(cd "$dest" && pwd)/turbo"
