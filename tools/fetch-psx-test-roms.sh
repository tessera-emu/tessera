#!/usr/bin/env bash
# Download the PlayStation test suites into test-roms/psx/ (ignored by git),
# for crates/cpu/tests/r3000.rs. Test files aren't redistributed with
# Tessera, and they run locally, not in CI (docs/systems/psx/README.md).
#
#   tools/fetch-psx-test-roms.sh            # into test-roms/psx
#   tools/fetch-psx-test-roms.sh <folder>   # somewhere else (TESSERA_PSX_TEST_ROMS)
#
# Each file is pinned by version and SHA-256; a changed file stops the script.
# Needs curl, unzip and sha256sum (or shasum on macOS).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
dest=${1:-"$here/../test-roms/psx"}

# name | URL | SHA-256
files=(
  # The R3000A single-step tests (MIT), generated from ares: 55 files of
  # 1,000 tests, one instruction each, in .json.bin form.
  "r3000.zip|https://github.com/SingleStepTests/r3000/archive/51e227447d0b93882a8f13c87c6cee72819efdd3.zip|175e674759140fd0c1019b90d78fced4e98ce6758b069739024d91b9c1168d4a"
  # JaCzekanski's ps1-tests (MIT), built: .exe programs, each with its
  # output on real hardware (psx.log) or a picture of VRAM.
  "ps1-tests.zip|https://github.com/JaCzekanski/ps1-tests/releases/download/build-158/tests.zip|5de0e82854c1a511697a7ade381c2d778ec4b2fff4a7d7ac79e8098c35eb859b"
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
rm -rf "$dest/r3000" "$dest/ps1-tests"
mkdir -p "$dest/r3000" "$dest/ps1-tests"
# This archive has one top folder; drop it.
unzip -q "$tmp/r3000.zip" -d "$tmp/r3000"
cp -R "$tmp"/r3000/*/. "$dest/r3000/"
unzip -q "$tmp/ps1-tests.zip" -d "$dest/ps1-tests"
echo "test files in $dest"
