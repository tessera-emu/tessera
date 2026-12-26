#!/usr/bin/env bash
# Download the Super Nintendo test ROMs into test-roms/snes/ (ignored by
# git). Test ROMs aren't redistributed with Tessera, and they run locally,
# not in CI.
#
#   tools/fetch-snes-test-roms.sh                # into test-roms/snes
#   tools/fetch-snes-test-roms.sh <folder>       # somewhere else (TESSERA_SNES_TEST_ROMS)
#   tools/fetch-snes-test-roms.sh --cpu-steps    # the 65C816's single steps too: a 475 MB download
#   tools/fetch-snes-test-roms.sh --more         # PeterLemon's ROMs too: a 260 MB download
#
# Each archive is pinned by commit or release and by SHA-256; a changed
# file stops the script. Needs curl, unzip and sha256sum (or shasum on
# macOS).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
steps=
more=
dest=
for arg in "$@"; do
  case $arg in
    --cpu-steps) steps=1 ;;
    --more) more=1 ;;
    *) dest=$arg ;;
  esac
done
dest=${dest:-"$here/../test-roms/snes"}

# folder | URL | SHA-256
files=(
  # SingleStepTests' SPC700 (MIT): every instruction of the sound processor, a step at a time.
  "spc700-steps|https://github.com/SingleStepTests/spc700/archive/67d15f492b2740964abd4efd1229e0ec9c342228.zip|46729b72547226768c5585c61fc6016d702a9d2b6f3d6e9c508feee8c5b358ad"
  # gilyon's snes-tests (MIT), release 1.4, built: both processors, run on the console itself.
  "snes-tests|https://github.com/gilyon/snes-tests/releases/download/v1.4/snes-tests.zip|c3a39e15a9f3789fe143e54dfa035c988204576eafacf97df8ff3546a917c5e9"
  # undisbeliever's snes-test-roms (Zlib), the built release of 2021-02-17: HDMA, DMA and brightness glitches.
  "undisbeliever|https://github.com/undisbeliever/snes-test-roms/releases/download/v20210217/snes-test-roms-20210217.zip|00945927bee494317663accaeb21d854b6cdfef674813e6c119877a8eeacb1c4"
  # The same, as source: the tests written since, which have to be built, and what each expects.
  "undisbeliever-src|https://github.com/undisbeliever/snes-test-roms/archive/ac6ef8006809c0ff5dabc8ff137a4623967697fe.zip|29df957d60d9e751a2fe062e55ad901d43db1bcf8b078abcccbabce9a19fe23e"
)
if [ -n "$steps" ]; then
  # SingleStepTests' 65816 (MIT): every instruction in both modes.
  files+=("65816-steps|https://github.com/SingleStepTests/65816/archive/307c63f5673c8c6b861c52f71ddb89212a227480.zip|a8b8630b03ae4a88766d3d715e47361ea51bd683efc5c5aadcf9384a30bfdb15")
fi
if [ -n "$more" ]; then
  # PeterLemon's SNES ROMs (no license stated): the processors, the picture, HDMA, the Super FX.
  files+=("peterlemon|https://github.com/PeterLemon/SNES/archive/350b394e86ec5d62f600b5cbf64cdce3721bb6ef.zip|a9814f2f9f130d9d3ebe204c0470bd0a4272f30575bb6869f343b2ed09e5b749")
fi

sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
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
  mkdir -p "$dest/$name" "$tmp/unzipped"
  unzip -qo "$tmp/$name.zip" -d "$tmp/unzipped"
  # An archive with one top folder and nothing else: drop the folder.
  set -- "$tmp"/unzipped/*
  if [ $# -eq 1 ] && [ -d "$1" ]; then
    cp -R "$1"/. "$dest/$name/"
  else
    cp -R "$tmp"/unzipped/. "$dest/$name/"
  fi
done
echo "test ROMs in $dest"
