#!/usr/bin/env bash
# build-apk.ps1 for macOS and Linux: build the Android app, package it as an
# APK with the SDK's own tools (no Gradle), install it on the connected
# device and start it.
#
#   frontends/android/build-apk.sh             # debug build
#   frontends/android/build-apk.sh --release
#   frontends/android/build-apk.sh --no-run    # build and package only
#
# Needs ANDROID_HOME (default ~/Library/Android/sdk on macOS, ~/Android/Sdk
# on Linux) with build-tools, a platform and an NDK, JDK 17+, cargo-ndk and
# the aarch64-linux-android Rust target. Signs with the debug keystore; the
# release workflow's signing and licenses stay in build-apk.ps1.
set -euo pipefail

release=0 run=1
for a in "$@"; do
    case $a in
        --release) release=1 ;;
        --no-run) run=0 ;;
        *) echo "unknown option $a" >&2; exit 2 ;;
    esac
done

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
default_sdk=$([ "$(uname)" = Darwin ] && echo ~/Library/Android/sdk || echo ~/Android/Sdk)
export ANDROID_HOME=${ANDROID_HOME:-$default_sdk}
latest() { ls -d "$1"/*/ | sort -V | tail -1 | sed 's:/$::'; }
export ANDROID_NDK_HOME=${ANDROID_NDK_HOME:-$(latest "$ANDROID_HOME/ndk")}
export ANDROID_NDK_ROOT=$ANDROID_NDK_HOME
build_tools=$(latest "$ANDROID_HOME/build-tools")
export ANDROID_BUILD_TOOLS_VERSION=$(basename "$build_tools")
platform=$(latest "$ANDROID_HOME/platforms")
export ANDROID_JAR=$platform/android.jar
llvm=$(echo "$ANDROID_NDK_HOME"/toolchains/llvm/prebuilt/*)
if [ -z "${JAVA_HOME:-}" ] && [ -x /usr/libexec/java_home ]; then export JAVA_HOME=$(/usr/libexec/java_home); fi
java_bin=${JAVA_HOME:+$JAVA_HOME/bin/}

channel=${TESSERA_CHANNEL:-dev}
case $channel in
    stable) package=io.github.tessera_emu.tessera label=Tessera ;;
    beta) package=io.github.tessera_emu.tessera.beta label="Tessera Beta" ;;
    dev) package=io.github.tessera_emu.tessera.dev label="Tessera Dev" ;;
    *) echo "TESSERA_CHANNEL is '$channel'; it can be stable, beta or dev" >&2; exit 1 ;;
esac
activity=io.github.tessera_emu.tessera.TesseraActivity
# versionCode as build-apk.ps1 counts it.
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$repo/Cargo.toml" | head -1)
numbers=${version%%[-+]*}
pre=${version#"$numbers"}
IFS=. read -r major minor patch <<<"$numbers"
step=0
if [ "$channel" = stable ]; then step=99
elif [ "$channel" = beta ] && [[ $pre =~ ^-beta\.([0-9]+)$ ]]; then step=${BASH_REMATCH[1]}
elif [ "$channel" = beta ] && [[ $pre =~ ^-rc\.([0-9]+)$ ]]; then step=$((50 + BASH_REMATCH[1]))
fi
version_code=$((major * 1000000 + minor * 10000 + patch * 100 + step))
lib=libtessera_android.so
profile=$([ $release = 1 ] && echo release || echo debug)
out=$repo/target/android-app

# A release build is arranged around the code games run most, as recorded by
# tools/record-android-profile.sh (docs/development/performance.md). The
# recording only fits the Rust it was made with.
if [ $release = 1 ]; then
    rust=$(rustc --version | cut -d' ' -f2)
    recorded=$here/pgo/$rust.profdata
    if [ -f "$recorded" ]; then
        mkdir -p "$repo/target"
        rustc -O "$here/pgo/rustc-wrapper.rs" -o "$repo/target/rustc-wrapper"
        export RUSTC_WRAPPER=$repo/target/rustc-wrapper
        export CARGO_ENCODED_RUSTFLAGS="-Cprofile-use=$recorded"
    else
        echo "== no recorded profile for Rust $rust: the games will run slower"
    fi
fi

echo "== cargo ndk ($profile)"
(cd "$repo" && cargo ndk -t arm64-v8a --platform 29 build -p tessera-android $([ $release = 1 ] && echo --release))

echo "== package"
rm -rf "$out" && mkdir -p "$out"
# Where cargo put it: its own folder, if it was given one.
so=${CARGO_TARGET_DIR:-$repo/target}/aarch64-linux-android/$profile/$lib
# 16 KB pages (Android 15+): every LOAD segment aligned to 0x4000 or more.
aligns=$("$llvm/bin/llvm-readelf" -lW "$so" | awk '$1 == "LOAD" { print $NF }')
[ -n "$aligns" ] || { echo "llvm-readelf found no LOAD segments in $so" >&2; exit 1; }
for a in $aligns; do
    ((a >= 0x4000)) || { echo "$lib is not aligned for 16 KB pages (use NDK r28 or newer)" >&2; exit 1; }
done

find "$here/java" -name '*.java' -print0 | xargs -0 "${java_bin}javac" --release 11 -nowarn -cp "$ANDROID_JAR" -d "$out/classes"
mkdir -p "$out/dex"
find "$out/classes" -name '*.class' -print0 | xargs -0 "$build_tools/d8" --release --min-api 29 --lib "$ANDROID_JAR" --output "$out/dex"
cp -R "$repo/assets/icons/$channel/android" "$out/res"
"$build_tools/aapt2" compile --dir "$out/res" -o "$out/res.zip"
sed -e "s/android:label=\"Tessera\"/android:label=\"$label\"/" \
    -e "s/android:versionCode=\"[0-9]*\"/android:versionCode=\"$version_code\"/" \
    -e "s/android:versionName=\"[^\"]*\"/android:versionName=\"$version\"/" \
    "$here/AndroidManifest.xml" >"$out/AndroidManifest.xml"
echo "== $package $version ($version_code)"
"$build_tools/aapt2" link -o "$out/base.apk" --manifest "$out/AndroidManifest.xml" --rename-manifest-package "$package" -I "$ANDROID_JAR" "$out/res.zip"

# Native libraries stored uncompressed, then page-aligned by zipalign.
mkdir -p "$out/stage/lib/arm64-v8a"
cp "$so" "$out/stage/lib/arm64-v8a/$lib"
if "$llvm/bin/llvm-readelf" -dW "$so" | grep -q 'libc++_shared\.so'; then
    "$llvm/bin/llvm-strip" --strip-unneeded -o "$out/stage/lib/arm64-v8a/libc++_shared.so" \
        "$llvm/sysroot/usr/lib/aarch64-linux-android/libc++_shared.so"
fi
"${java_bin}jar" --update --no-compress --file "$out/base.apk" -C "$out/stage" lib
"${java_bin}jar" --update --file "$out/base.apk" -C "$out/dex" classes.dex
"$build_tools/zipalign" -f -P 16 4 "$out/base.apk" "$out/aligned.apk"
"$build_tools/zipalign" -c -P 16 4 "$out/aligned.apk"

keystore=~/.android/debug.keystore
if [ ! -f "$keystore" ]; then
    echo "== creating the debug keystore at $keystore"
    mkdir -p ~/.android
    "${java_bin}keytool" -genkeypair -keystore "$keystore" -storepass android -alias androiddebugkey -keypass android \
        -keyalg RSA -keysize 2048 -validity 10000 -dname 'CN=Android Debug,O=Android,C=US'
fi
"$build_tools/apksigner" sign --ks "$keystore" --ks-pass pass:android --out "$out/tessera.apk" "$out/aligned.apk"
echo "== $(du -m "$out/tessera.apk" | cut -f1) MB  $out/tessera.apk"

[ $run = 1 ] || exit 0
echo "== install and start"
adb install -r "$out/tessera.apk"
adb logcat -c
adb shell am start -n "$package/$activity"
echo "Log: adb logcat -s tessera"
