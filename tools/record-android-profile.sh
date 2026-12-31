#!/usr/bin/env bash
# Record which code the emulation runs most, on the connected Android device,
# for release builds to be arranged around (docs/development/performance.md).
# Writes frontends/android/pgo/<rustc version>.profdata, to be committed.
#
#   tools/record-android-profile.sh /storage/<card>/ROMs
#
# The folder is the device's, with a folder of games for each system. The
# games below are the ones recorded; one that isn't there is left out, but
# every system needs one. The Sega CD's BIOS (bios_CD_U.bin) is looked for in
# a BIOS folder beside the games'. Takes about two minutes. Needs what build-apk.sh
# needs, and an llvm-profdata as new as rustc's LLVM: rustup's
# llvm-tools component, or the one in LLVM_PROFDATA.
set -euo pipefail
[ $# = 1 ] || { sed -n '2,16p' "$0" >&2; exit 2; }
games=$1

repo=$(cd "$(dirname "$0")/.." && pwd)
pgo=$repo/frontends/android/pgo
target=$repo/target/pgo
device=/data/local/tmp/tessera-pgo
version=$(rustc --version | cut -d' ' -f2)
host=$(rustc -vV | sed -n 's/^host: //p')
profdata=${LLVM_PROFDATA:-$(rustc --print sysroot)/lib/rustlib/$host/bin/llvm-profdata}
[ -x "$profdata" ] || { echo "no llvm-profdata: rustup component add llvm-tools, or set LLVM_PROFDATA" >&2; exit 1; }
default_sdk=$([ "$(uname)" = Darwin ] && echo ~/Library/Android/sdk || echo ~/Android/Sdk)
export ANDROID_HOME=${ANDROID_HOME:-$default_sdk}
export ANDROID_NDK_HOME=${ANDROID_NDK_HOME:-$(ls -d "$ANDROID_HOME"/ndk/*/ | sort -V | tail -1 | sed 's:/$::')}
adb=$(command -v adb || echo "$ANDROID_HOME/platform-tools/adb")

echo "== build, counting"
mkdir -p "$target"
rustc -O "$pgo/rustc-wrapper.rs" -o "$target/rustc-wrapper"
(cd "$repo" && RUSTC_WRAPPER=$target/rustc-wrapper RUSTFLAGS="-Cprofile-generate=$device/counts" CARGO_TARGET_DIR=$target \
    cargo ndk -t arm64-v8a --platform 29 build --release -p tessera-loader --example headless)

echo "== play"
"$adb" shell "rm -rf $device && mkdir -p $device"
"$adb" push "$target/aarch64-linux-android/release/examples/headless" "$device/" >/dev/null
# The device's shell reads this: a system's folder, then the start of a
# game's file name. The special chips each have one, since their code is
# theirs alone.
"$adb" shell "cd $device && sh -s '$games'" <<'DEVICE' | tee "$target/played"
presses=
for f in 60 260 460 660 860 1060; do presses="$presses --press start@$f --press b@$((f + 100))"; done
for f in $(seq 1100 12 1600); do presses="$presses --press right@$f"; done
missing=
extra=
games=$1
play() {
    system=$1; shift
    any=
    for name in "$@"; do
        for file in "$games/$system/$name"*; do
            [ -f "$file" ] || { echo "not here: $system/$name"; break; }
            ./headless "$file" 1600 $presses $extra </dev/null >"out-$system" 2>&1 && any=1 && grep fps "out-$system" | sed "s|^|$name: |" || { echo "didn't run: $file"; tail -2 "out-$system"; }
            break
        done
    done
    [ -n "$any" ] || missing="$missing $system"
}
{
    play gbc "Wario Land 3" "Pokemon - Crystal"
    play nes "Super Mario Bros. 3" "Castlevania III" "Mega Man 2"
    play sg-1000 "Bank Panic"
    play mastersystem "Wonder Boy III" "Phantasy Star"
    play gamegear "GG Aleste (" "Sonic The Hedgehog"
    [ -z "$missing" ] || echo "NONE:$missing"
} &
{
    play gba "Advance Wars" "Castlevania - Aria of Sorrow" "Pokemon - Emerald"
    play genesis "Streets of Rage 2" "Ristar" "Sonic The Hedgehog 2" "Virtua Racing"
    [ -z "$missing" ] || echo "NONE:$missing"
} &
{
    play sega32x "Doom" "Virtua Racing Deluxe" "Knuckles"
    extra="--bios ${games%/*}/BIOS/bios_CD_U.bin"
    play segacd "Sonic CD" "Final Fight CD" "Silpheed"
    [ -z "$missing" ] || echo "NONE:$missing"
} &
{
    play snes "Super Mario World" "Super Metroid" "Super Mario Kart" "Super Mario World 2" "Star Fox (" "Kirby Super Star"
    play psx "Mega Man X4" "Spyro the Dragon" "Tekken 3" "Crash Bandicoot (USA)"
    [ -z "$missing" ] || echo "NONE:$missing"
} &
wait
DEVICE
if grep -q '^NONE:' "$target/played"; then
    echo "a system above has no game that ran, so nothing was written" >&2
    exit 1
fi

echo "== write"
rm -rf "$target/counts"
"$adb" pull "$device/counts" "$target/" >/dev/null
"$adb" shell rm -rf "$device"
rm -f "$pgo"/*.profdata
# Sparse: code no game above reached is compiled as usual, not as if it
# never ran.
"$profdata" merge --sparse -o "$pgo/$version.profdata" "$target"/counts/*.profraw
ls -l "$pgo/$version.profdata"
