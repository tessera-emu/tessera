#!/usr/bin/env bash
# Download the NES test ROMs into test-roms/nes/ (ignored by git), for
# systems/nes/tests/test_roms.rs. Test ROMs aren't redistributed with
# Tessera, and they run locally, not in CI (docs/systems/nes/test-roms.md).
#
#   tools/fetch-nes-test-roms.sh            # into test-roms/nes
#   tools/fetch-nes-test-roms.sh <folder>   # somewhere else (TESSERA_NES_TEST_ROMS)
#
# Each file is pinned by commit and SHA-256; a changed file stops the script.
# Needs curl, unzip and sha256sum (or shasum on macOS).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
dest=${1:-"$here/../test-roms/nes"}

# name | URL | SHA-256
files=(
  # nestest with its log, Blargg's and others' ROMs (no license stated).
  "nes-test-roms.zip|https://github.com/christopherpow/nes-test-roms/archive/95d8f621ae55cee0d09b91519a8989ae0e64753b.zip|041a1c752449669b96669d29dda7809c32d0ff02804089840c18f1b8deda6962"
  # AccuracyCoin (MIT), one cartridge with a test for nearly every quirk.
  "AccuracyCoin.nes|https://raw.githubusercontent.com/100thCoin/AccuracyCoin/df7b38b3cdd68c6af34c898960e18c58094d6a39/AccuracyCoin.nes|305fb9f55abd66c819ec1a81d2fc2c883d719c8bbeeb3cee50363ad41ec1e6ad"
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
rm -rf "$dest/nes-test-roms" "$dest/accuracycoin"
mkdir -p "$dest/nes-test-roms" "$dest/accuracycoin"
# The archive has one top folder; drop it.
unzip -q "$tmp/nes-test-roms.zip" -d "$tmp/unzipped"
cp -R "$tmp"/unzipped/*/. "$dest/nes-test-roms/"
cp "$tmp/AccuracyCoin.nes" "$dest/accuracycoin/"
echo "test ROMs in $dest"
