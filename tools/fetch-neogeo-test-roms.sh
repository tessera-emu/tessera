#!/usr/bin/env bash
# Download the Neo Geo's test program into test-roms/neogeo/ (ignored by
# git). It isn't redistributed with Tessera, and runs locally, not in CI.
#
#   tools/fetch-neogeo-test-roms.sh             # into test-roms/neogeo
#   tools/fetch-neogeo-test-roms.sh <folder>    # somewhere else (TESSERA_NEOGEO_TEST_ROMS)
#
# - The diagnostics BIOS by jwestfall, 0.19a02: what repairers put in a board
#   to find its fault. 40 KB, pinned by SHA-256. It states no license.
#
# The test also needs your own neogeo.zip in the same folder, for the board's
# text tiles and sound program, or its path in TESSERA_NEOGEO_BIOS.
#
# Needs curl, unzip and shasum.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
dest=${1:-"$here/../test-roms/neogeo"}
diag=https://www.mvs-scans.com/neogeo-diag-bios/19a02-master.zip
diag_sha=b8c0cec7597ac4c44d1691b6e5d5b140aaea94ec284a52fab093a6df7da5a73b

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

mkdir -p "$dest/diag"
curl -sfL "$diag" -o "$tmp/diag.zip"
echo "$diag_sha  $tmp/diag.zip" | shasum -a 256 -c - >/dev/null
unzip -qjo "$tmp/diag.zip" -d "$dest/diag"
echo "$(find "$dest/diag" -name '*.bin' | wc -l | tr -d ' ') programs in $(cd "$dest" && pwd)/diag"
