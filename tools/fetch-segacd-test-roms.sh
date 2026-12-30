#!/usr/bin/env bash
# Download the Sega CD tests into test-roms/segacd/ (ignored by git). Tests
# aren't redistributed with Tessera, and they run locally, not in CI.
#
#   tools/fetch-segacd-test-roms.sh             # into test-roms/segacd
#   tools/fetch-segacd-test-roms.sh <folder>    # somewhere else
#
# Each file is pinned by commit and SHA-256; a changed file stops the
# script. Needs curl and sha256sum (or shasum on macOS).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
dest=${1:-"$here/../test-roms/segacd"}

# file | URL | SHA-256
files=(
  # Krikzz's mcd-verificator (GPL-3.0 at this commit; its repository is MIT now): the drive, its controller, the memory, the interrupts and the sound chip against a real console. It runs from a cartridge or in the BIOS's place. Taken out of the repository in May 2026, so it comes from the last commit that had it.
  "mcd-verificator.bin|https://raw.githubusercontent.com/krikzz/MEGA-PRO/20c883bc043da2cfed0a5c3a1c93275140283504/mcd-verificator/mcd-verificator.bin|8433a0b54f1752714d177038fd772554737cbb2e7993ebe67b3878b895366d17"
)

sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

mkdir -p "$dest"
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
  mv "$tmp/$name" "$dest/$name"
done
echo "tests in $(cd "$dest" && pwd)"
