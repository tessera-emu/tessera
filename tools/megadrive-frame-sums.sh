#!/usr/bin/env bash
# Check that a change to the Genesis core left what it gives alone. Runs
# the test ROMs headless and takes, for each run, a sum of every frame's
# picture and memory and a sum of all its sound, then sets them beside the
# ones kept in tools/megadrive-frame-sums.txt. For work on speed, where
# nothing should change at all. It takes a minute or two, and isn't run in
# CI.
#
#   tools/megadrive-frame-sums.sh            # compare with the kept sums
#   tools/megadrive-frame-sums.sh record     # keep these sums instead, after a change that was meant
#
# The test ROMs come from tools/fetch-megadrive-test-roms.sh; a run whose
# ROM isn't there is skipped. With TESSERA_GENESIS_GAMES set to a folder of
# your own games, three of them are run too, by their No-Intro names, and
# their sums are kept in a file beside the test ROMs (ignored by git), so
# record them before the change. Each run's frames are left in
# test-roms/megadrive/frame-sums/<name>.sums, one line a frame, so a diff
# of two of those finds the frame where they part. The picture's sum is a
# coarse one (256 columns, five bits a color): this catches what goes
# wrong, not every wrong pixel. Needs cargo and sha1sum (or shasum).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)
roms=${TESSERA_MEGADRIVE_TEST_ROMS:-"$repo/test-roms/megadrive"}
games=${TESSERA_GENESIS_GAMES:-}
out=$roms/frame-sums
kept=$here/megadrive-frame-sums.txt
kept_games=$roms/frame-sums-games.txt
record=${1:-}
mkdir -p "$out"

(cd "$repo" && cargo build -q --release -p tessera-loader --example headless)
headless=${CARGO_TARGET_DIR:-"$repo/target"}/release/examples/headless

sha1() {
  if command -v sha1sum >/dev/null; then sha1sum "$1" | cut -d' ' -f1; else shasum "$1" | cut -d' ' -f1; fi
}

new=$(mktemp); new_games=$(mktemp)
trap 'rm -f "$new" "$new_games"' EXIT
same=0; different=0; skipped=0

run() { # list, name, file, frames, presses...
  local list=$1 name=$2 file=$3 frames=$4; shift 4
  if [ ! -f "$file" ]; then echo "$name: skipped, no $file"; skipped=$((skipped + 1)); return; fi
  "$headless" "$file" "$frames" "$@" --sums "$out/$name.sums" --wav "$out/$name.wav" >/dev/null 2>&1 \
    || { echo "$name: the run failed"; different=$((different + 1)); return; }
  local line
  line="$name $(sha1 "$out/$name.sums") $(sha1 "$out/$name.wav")"
  rm -f "$out/$name.wav"
  echo "$line" >> "$list"
  [ -n "$record" ] && return
  local from=$kept; [ "$list" = "$new_games" ] && from=$kept_games
  local was; was=$(grep "^$name " "$from" 2>/dev/null || true)
  if [ -z "$was" ]; then echo "$name: nothing kept to compare with"; skipped=$((skipped + 1))
  elif [ "$was" = "$line" ]; then echo "$name: same"; same=$((same + 1))
  else
    local what="the picture or memory"
    [ "$(echo "$was" | cut -d' ' -f2)" = "$(echo "$line" | cut -d' ' -f2)" ] && what="only the sound"
    echo "$name: DIFFERENT ($what)"; different=$((different + 1))
  fi
}

# Start, every 500 frames: Nemesis's test waits for it between its pages.
starts=(); for i in $(seq 1 21); do starts+=(--press "start@$((i * 500))"); done

run "$new" fifo "$roms/vdpfifotesting/VDPFIFOTesting.md" 11200 "${starts[@]}"
run "$new" mask32 "$roms/spritemasking/SpriteMaskingTestRom.md" 300
run "$new" mask40 "$roms/spritemasking/SpriteMaskingTestRom.md" 900 --press a@400
run "$new" basic "$roms/vdp-basic-tests/vdp-basic-tests.gen" 900 --press down@100 --press start@500
run "$new" od1 "$roms/overdrive/TiTAN - Overdrive (Rev1.1-106-Final) (Hardware).md" 5000
run "$new" s240 "$roms/240p-suite/240pSuite-1.21.md" 600 --press a@300
run "$new" t1536 "$roms/test1536/TEST1536.md" 300
run "$new" shadow "$roms/shadow-highlight/Shadow-Highlight Test Program #2 (PD).md" 300
run "$new" cram "$roms/cram-flicker/cram flicker.md" 300
run "$new" dcdma "$roms/direct-color-dma/Direct-Color-DMA.md" 300
if [ -n "$games" ]; then
  run "$new_games" g1 "$games/Sonic The Hedgehog (Japan, Europe, Korea) (En).7z" 2400 --press start@300
  run "$new_games" g2 "$games/Streets of Rage 2 (USA).7z" 2000 --press start@600 --press start@700
  run "$new_games" g3 "$games/Gunstar Heroes (USA).7z" 2000 --press start@600
fi

if [ -n "$record" ]; then
  { echo "# name, then the SHA-1 of its frames' sums and of its sound: tools/megadrive-frame-sums.sh"; cat "$new"; } > "$kept"
  [ -s "$new_games" ] && cp "$new_games" "$kept_games"
  echo "kept $(wc -l < "$new" | tr -d ' ') runs in $kept"
  exit
fi
echo "$same the same, $different different, $skipped skipped"
[ "$different" = 0 ]
