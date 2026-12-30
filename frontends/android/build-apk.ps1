# Build the Android app, package it as an APK with the SDK's own tools
# (no Gradle), install it on the connected device and start it.
#
#   frontends/android/build-apk.ps1            # debug build
#   frontends/android/build-apk.ps1 -Release
#   frontends/android/build-apk.ps1 -NoRun     # build and package only
#   frontends/android/build-apk.ps1 -Licenses <folder>  # with LICENSE.txt and
#       THIRD-PARTY-LICENSES.txt (packaging/stage.sh licenses android) as
#       assets, as the release workflow builds it
#
# Needs ANDROID_HOME (SDK with build-tools and a platform), ANDROID_NDK_HOME,
# JDK 17+ (JAVA_HOME or on PATH), cargo-ndk and the aarch64-linux-android
# Rust target.
#
# Signs with Tessera's release key when TESSERA_ANDROID_KEYSTORE_FILE (a
# PKCS12 keystore, alias "tessera") and TESSERA_ANDROID_KEYSTORE_PASSWORD are
# set, as the release workflow does for a tag; the key was made once by
# make-release-key.sh and is kept in 1Password. Otherwise it signs with the
# standard debug keystore (~/.android/debug.keystore), creating it if it is
# missing.

param(
    [switch]$Release,
    [switch]$NoRun,
    [string]$Licenses
)
$ErrorActionPreference = 'Stop'

$here = $PSScriptRoot
$repo = Resolve-Path "$here\..\.."
$sdk = $env:ANDROID_HOME
if (-not $sdk) { $sdk = "$env:LOCALAPPDATA\Android\Sdk" }
if (-not $env:ANDROID_NDK_HOME) {
    $env:ANDROID_NDK_HOME = (Get-ChildItem "$sdk\ndk" -Directory | Sort-Object Name | Select-Object -Last 1).FullName
}
$env:ANDROID_HOME = $sdk
$env:ANDROID_NDK_ROOT = $env:ANDROID_NDK_HOME
$buildTools = (Get-ChildItem "$sdk\build-tools" -Directory | Sort-Object Name | Select-Object -Last 1).FullName
# Slint's build script dexes its Java helper with these build-tools too
# (otherwise it assumes a fixed version, which may not be installed).
$env:ANDROID_BUILD_TOOLS_VERSION = Split-Path $buildTools -Leaf
$platform = (Get-ChildItem "$sdk\platforms" -Directory | Sort-Object Name | Select-Object -Last 1).FullName
# Slint's build script (android-build crate) can't parse newer platform folder
# names such as "android-37.0", so point it at the jar directly.
$env:ANDROID_JAR = "$platform\android.jar"
$adb = "$sdk\platform-tools\adb.exe"
# Shells opened before the JDK was installed don't have JAVA_HOME yet.
if (-not $env:JAVA_HOME) {
    $env:JAVA_HOME = [Environment]::GetEnvironmentVariable('JAVA_HOME', 'User')
    if (-not $env:JAVA_HOME) { $env:JAVA_HOME = [Environment]::GetEnvironmentVariable('JAVA_HOME', 'Machine') }
}
if (-not $env:JAVA_HOME) { throw 'JAVA_HOME is not set; install JDK 17+' }
$env:JAVA_HOME = $env:JAVA_HOME.TrimEnd('\')
$env:Path = "$env:JAVA_HOME\bin;$env:Path"
$keytool = "$env:JAVA_HOME\bin\keytool.exe"

# The release channel (TESSERA_CHANNEL, which the Rust build reads too:
# stable, beta, or dev by default; see docs/development/releases.md) picks the app id,
# name and icons, so channels install side by side.
$channel = if ($env:TESSERA_CHANNEL) { $env:TESSERA_CHANNEL } else { "dev" }
$package, $label = switch ($channel) {
    "stable" { 'io.github.tessera_emu.tessera', 'Tessera' }
    "beta" { 'io.github.tessera_emu.tessera.beta', 'Tessera Beta' }
    "dev" { 'io.github.tessera_emu.tessera.dev', 'Tessera Dev' }
    default { throw "TESSERA_CHANNEL is '$channel'; it can be stable, beta or dev" }
}
# The activity keeps its Java package whatever the app id.
$activity = 'io.github.tessera_emu.tessera.TesseraActivity'
# The version is the workspace's; versionCode always rises, by the rule
# packaging/stage.sh uses: major, minor and patch in steps of 10^6, 10^4
# and 10^2, then a beta's number, a release candidate's plus 50, 99 for
# a release, 0 for dev builds.
$version = (Select-String -Path "$repo\Cargo.toml" -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$numbers = ($version -split '[-+]')[0]
$major, $minor, $patch = $numbers.Split('.') | ForEach-Object { [int]$_ }
$pre = $version.Substring($numbers.Length)
$step = if ($channel -eq 'stable') { 99 }
    elseif ($channel -eq 'beta' -and $pre -match '^-beta\.(\d+)$') { [int]$Matches[1] }
    elseif ($channel -eq 'beta' -and $pre -match '^-rc\.(\d+)$') { 50 + [int]$Matches[1] }
    else { 0 }
$versionCode = $major * 1000000 + $minor * 10000 + $patch * 100 + $step
$lib = 'libtessera_android.so'
$profile = if ($Release) { 'release' } else { 'debug' }
$out = "$repo\target\android-app"

# A release build is arranged around the code games run most, as recorded by
# tools/record-android-profile.sh (docs/development/performance.md). The
# recording only fits the Rust it was made with.
if ($Release) {
    $rust = ((rustc --version) -split ' ')[1]
    $recorded = "$here\pgo\$rust.profdata"
    if (Test-Path $recorded) {
        New-Item -ItemType Directory -Force "$repo\target" | Out-Null
        rustc -O "$here\pgo\rustc-wrapper.rs" -o "$repo\target\rustc-wrapper.exe"
        if ($LASTEXITCODE) { throw "rustc failed on rustc-wrapper.rs" }
        $env:RUSTC_WRAPPER = "$repo\target\rustc-wrapper.exe"
        $env:CARGO_ENCODED_RUSTFLAGS = "-Cprofile-use=$recorded"
    } else {
        Write-Host "== no recorded profile for Rust ${rust}: the games will run slower"
    }
}

Write-Host "== cargo ndk ($profile)"
$cargoArgs = @('ndk', '-t', 'arm64-v8a', '--platform', '29', 'build', '-p', 'tessera-android')
if ($Release) { $cargoArgs += '--release' }
Push-Location $repo
try { cargo @cargoArgs; if ($LASTEXITCODE) { throw "cargo ndk failed ($LASTEXITCODE)" } }
finally {
    Pop-Location
    # Not for the next build in this shell.
    if ($Release) { Remove-Item Env:RUSTC_WRAPPER, Env:CARGO_ENCODED_RUSTFLAGS -ErrorAction SilentlyContinue }
}

Write-Host "== package"
if (Test-Path $out) { Remove-Item $out -Recurse -Force }
New-Item -ItemType Directory -Force $out | Out-Null

# Android 15+ devices may use 16 KB memory pages; a library whose segments
# are aligned for 4 KB pages won't load there. NDK r28+ links for 16 KB by
# default; check, so an older NDK can't slip through.
# Where cargo put it: its own folder, if it was given one.
$built = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$repo\target" }
$so = "$built\aarch64-linux-android\$profile\$lib"
$readelf = "$env:ANDROID_NDK_HOME\toolchains\llvm\prebuilt\windows-x86_64\bin\llvm-readelf.exe"
$loads = & $readelf -lW $so | Select-String '^\s*LOAD\s'
if (-not $loads) { throw "llvm-readelf found no LOAD segments in $so" }
foreach ($l in $loads) {
    if ([Convert]::ToInt64(($l.Line -split '\s+')[-1], 16) -lt 0x4000) {
        throw "$lib is not aligned for 16 KB pages (use NDK r28 or newer): $($l.Line.Trim())"
    }
}

# The activity (java/): compiled against the platform and turned into dex.
$javaSrc = Get-ChildItem "$here\java" -Recurse -Filter *.java | ForEach-Object FullName
& "$env:JAVA_HOME\bin\javac.exe" --release 11 -nowarn -cp "$platform\android.jar" -d "$out\classes" $javaSrc
if ($LASTEXITCODE) { throw "javac failed" }
New-Item -ItemType Directory -Force "$out\dex" | Out-Null
$classes = Get-ChildItem "$out\classes" -Recurse -Filter *.class | ForEach-Object FullName
& "$buildTools\d8.bat" --release --min-api 29 --lib "$platform\android.jar" --output "$out\dex" $classes
if ($LASTEXITCODE) { throw "d8 failed" }
# The launcher icons in the channel's colors: PNGs at every density and
# the adaptive icon made of layers.
Remove-Item -Recurse -Force "$out\res" -ErrorAction SilentlyContinue
Copy-Item -Recurse "$repo\assets\icons\$channel\android" "$out\res"
& "$buildTools\aapt2.exe" compile --dir "$out\res" -o "$out\res.zip"
if ($LASTEXITCODE) { throw "aapt2 compile failed" }
# The manifest with the channel's name and the version; aapt2 renames the
# package to the app id and keeps the activity's class name whole.
$manifest = (Get-Content -Raw "$here\AndroidManifest.xml") `
    -replace 'android:label="Tessera"', "android:label=`"$label`"" `
    -replace 'android:versionCode="\d+"', "android:versionCode=`"$versionCode`"" `
    -replace 'android:versionName="[^"]*"', "android:versionName=`"$version`""
# Without a byte-order mark, which Windows PowerShell's Set-Content adds.
[IO.File]::WriteAllText("$out\AndroidManifest.xml", $manifest)
Write-Host "== $package $version ($versionCode)"
# The licenses, as assets in the APK, when given.
$assets = @()
Remove-Item -Recurse -Force "$out\assets" -ErrorAction SilentlyContinue
if ($Licenses) {
    New-Item -ItemType Directory -Force "$out\assets" | Out-Null
    Copy-Item "$Licenses\*.txt" "$out\assets"
    if (-not (Test-Path "$out\assets\THIRD-PARTY-LICENSES.txt")) { throw "no THIRD-PARTY-LICENSES.txt in $Licenses" }
    $assets = @("-A", "$out\assets")
}
& "$buildTools\aapt2.exe" link -o "$out\base.apk" --manifest "$out\AndroidManifest.xml" --rename-manifest-package $package -I "$platform\android.jar" "$out\res.zip" @assets
if ($LASTEXITCODE) { throw "aapt2 link failed" }

# Native libraries must be stored uncompressed, so Android can map them
# straight from the APK (extractNativeLibs=false); zipalign -P 16 then
# page-aligns them. (.NET's zip API in Windows PowerShell still deflates
# "NoCompression" entries, so use the JDK's jar tool with -0.)
New-Item -ItemType Directory -Force "$out\stage\lib\arm64-v8a" | Out-Null
Copy-Item $so "$out\stage\lib\arm64-v8a\$lib"
# The shader compilers (glslang, SPIRV-Cross) are C++ and need the NDK's
# shared C++ runtime beside the library.
$cxx = "$env:ANDROID_NDK_HOME\toolchains\llvm\prebuilt\windows-x86_64\sysroot\usr\lib\aarch64-linux-android\libc++_shared.so"
if (& $readelf -dW $so | Select-String 'libc\+\+_shared\.so') {
    if (-not (Test-Path $cxx)) { throw "the library needs libc++_shared.so, and it isn't at $cxx" }
    # The NDK's copy keeps its symbol tables: 8.9 MB, 1.3 MB without them.
    & "$env:ANDROID_NDK_HOME\toolchains\llvm\prebuilt\windows-x86_64\bin\llvm-strip.exe" --strip-unneeded `
        -o "$out\stage\lib\arm64-v8a\libc++_shared.so" $cxx
    if ($LASTEXITCODE) { throw "llvm-strip failed" }
}
& "$env:JAVA_HOME\bin\jar.exe" --update --no-compress --file "$out\base.apk" -C "$out\stage" lib
if ($LASTEXITCODE) { throw "adding the native library failed" }
& "$env:JAVA_HOME\bin\jar.exe" --update --file "$out\base.apk" -C "$out\dex" classes.dex
if ($LASTEXITCODE) { throw "adding the activity's dex failed" }

& "$buildTools\zipalign.exe" -f -P 16 4 "$out\base.apk" "$out\aligned.apk"
if ($LASTEXITCODE) { throw "zipalign failed" }
& "$buildTools\zipalign.exe" -c -P 16 4 "$out\aligned.apk"
if ($LASTEXITCODE) { throw "the native library is not page-aligned" }

if ($env:TESSERA_ANDROID_KEYSTORE_FILE) {
    if (-not $env:TESSERA_ANDROID_KEYSTORE_PASSWORD) { throw "TESSERA_ANDROID_KEYSTORE_PASSWORD isn't set" }
    Write-Host "== signing with the release key"
    # apksigner reads the password from the environment, so it's never on a
    # command line.
    & "$buildTools\apksigner.bat" sign --ks $env:TESSERA_ANDROID_KEYSTORE_FILE --ks-key-alias tessera `
        --ks-pass env:TESSERA_ANDROID_KEYSTORE_PASSWORD --out "$out\tessera.apk" "$out\aligned.apk"
    if ($LASTEXITCODE) { throw "apksigner failed" }
} else {
    $keystore = "$env:USERPROFILE\.android\debug.keystore"
    if (-not (Test-Path $keystore)) {
        Write-Host "== creating the debug keystore at $keystore"
        New-Item -ItemType Directory -Force (Split-Path $keystore) | Out-Null
        & $keytool -genkeypair -keystore $keystore -storepass android -alias androiddebugkey -keypass android `
            -keyalg RSA -keysize 2048 -validity 10000 -dname 'CN=Android Debug,O=Android,C=US'
        if ($LASTEXITCODE) { throw "keytool failed" }
    }
    & "$buildTools\apksigner.bat" sign --ks $keystore --ks-pass pass:android --out "$out\tessera.apk" "$out\aligned.apk"
    if ($LASTEXITCODE) { throw "apksigner failed" }
}
$size = (Get-Item "$out\tessera.apk").Length / 1MB
Write-Host ("== {0:N1} MB  {1}" -f $size, "$out\tessera.apk")

if ($NoRun) { return }
Write-Host "== install and start"
& $adb install -r "$out\tessera.apk"
if ($LASTEXITCODE) { throw "adb install failed" }
& $adb logcat -c
& $adb shell am start -n "$package/$activity"
Write-Host "Log: adb logcat -s tessera"
