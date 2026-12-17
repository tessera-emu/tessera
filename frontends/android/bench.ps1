# Run Tessera's benchmark on the connected device (see crates/app/src/bench.rs)
# and print its results. Install the build to measure first, a release one
# for numbers worth keeping: build-apk.ps1 -Release.
#
#   frontends/android/bench.ps1            # 3,000 made-up games
#   frontends/android/bench.ps1 -Games 20
#
# The first run of a size writes its games on the device, and the first
# scan reads them all: both count in "library listed and read".

param(
    [int]$Games = 3000,
    [int]$TimeoutSeconds = 900
)
$ErrorActionPreference = 'Stop'

$sdk = $env:ANDROID_HOME
if (-not $sdk) { $sdk = "$env:LOCALAPPDATA\Android\Sdk" }
$adb = "$sdk\platform-tools\adb.exe"
# The app id of the channel build-apk.ps1 built (TESSERA_CHANNEL, dev by
# default).
$package = switch ($env:TESSERA_CHANNEL) {
    "stable" { 'io.github.tessera_emu.tessera' }
    "beta" { 'io.github.tessera_emu.tessera.beta' }
    default { 'io.github.tessera_emu.tessera.dev' }
}

# The app reads the size from files/bench in its external folder at launch,
# and removes the file.
& $adb shell am force-stop $package
& $adb shell "mkdir -p /sdcard/Android/data/$package/files && echo $Games > /sdcard/Android/data/$package/files/bench"
if ($LASTEXITCODE) { throw "adb could not write the bench file" }
& $adb logcat -c
& $adb shell am start -n "$package/io.github.tessera_emu.tessera.TesseraActivity" | Out-Null
Write-Host "Benchmark running with $Games games; this takes about a minute after the library is read."

$deadline = (Get-Date).AddSeconds($TimeoutSeconds)
while ((Get-Date) -lt $deadline) {
    Start-Sleep -Seconds 5
    $log = & $adb logcat -d -s tessera:I
    if ($log -match 'bench: results in|bench: .*results-.*\.md: ') {
        # Each line reads "... tessera_app::bench: bench: <text>": keep the text.
        $log | Select-String 'bench: ' | ForEach-Object {
            $_.Line -replace '^.*bench: ', ''
        } | Where-Object { $_ -notmatch '^results in|^writing ' }
        exit 0
    }
}
throw "no results after $TimeoutSeconds s: adb logcat -s tessera"
