# Installing Tessera

Which file to download for your computer, handheld or phone, and what to
expect the first time it starts. Everything is on the
[releases page](https://github.com/tessera-emu/tessera/releases/latest),
under Assets. `<version>` below is the release's number, such as `0.1.0`.

Tessera is free, and comes with no games. Desktop computers need a graphics
driver with Vulkan, which current ones have; Macs use Metal.
[What Tessera needs](requirements.md) has the oldest version of each
operating system and the hardware each console asks for.

## Windows

| Your PC | Download |
|---|---|
| Most PCs (Intel or AMD) | `tessera-<version>-windows-x64-setup.exe` |
| Windows on ARM (Snapdragon) | `tessera-<version>-windows-arm64-setup.exe` |

The installer is for one user, and doesn't ask for an admin. Two others,
for either kind of PC:

- **`.msi`** installs for everyone on the PC, and asks for an admin.
- **`.zip`** isn't installed: unpack it anywhere and start `tessera.exe`.

**With [Scoop](https://scoop.sh)** instead of a download:

```powershell
scoop bucket add tessera-emu https://github.com/tessera-emu/scoop-bucket
scoop install tessera
```

**The first time,** Windows may say it protected your PC, as Tessera isn't
signed yet. Choose **More info**, then **Run anyway**.

## macOS

Download `tessera-<version>-macos-universal.dmg`, open it, and drag Tessera
to Applications. It runs on Apple silicon and Intel, on macOS 11 or later.

**The first time,** macOS refuses to open it, as Tessera isn't notarized by
Apple yet. Close the message, open **System Settings › Privacy & Security**,
and choose **Open Anyway** next to Tessera. It only asks once for each
version you download.

**With [Homebrew](https://brew.sh)** instead of a download, which also skips
that message:

```sh
brew tap tessera-emu/tap
brew trust tessera-emu/tap
brew install --cask tessera
```

## Linux

Use `x86_64` for Intel and AMD, and `aarch64` for ARM.

| Your system | Download | Install it with |
|---|---|---|
| Debian 12, Ubuntu 22.04, Mint 21, or later | `.deb` | `sudo apt install ./tessera-*.deb` |
| Fedora | `.rpm` | `sudo dnf install ./tessera-*.rpm` |
| openSUSE Tumbleweed | `.rpm` | `sudo zypper --no-gpg-checks install ./tessera-*.rpm` |
| Arch and those based on it | `.pkg.tar.zst` | `sudo pacman -U tessera-*.pkg.tar.zst` |
| Anything else | `.AppImage` | Nothing: make it executable and start it |

Run the command in the folder you downloaded to. All of them need glibc
2.35 or later, so Tessera doesn't run on RHEL 9 and its relatives.

**The AppImage** can add itself to the app menu: Settings › About › App
menu.

**The `.tar.gz`** is for systems where none of those fit. Unpack it and run
`./install.sh` for yourself, or `sudo ./install.sh /usr/local` for everyone.
`./install.sh --uninstall` takes it out again.

## Android

Download `tessera-<version>-android-arm64.apk` on the device and open it.
Android asks you to allow installs from your browser or file manager the
first time. It needs Android 10 or later and a 64-bit ARM processor, as
nearly every phone and handheld of the last few years has.

## Updating

Tessera asks GitHub once at each start whether there's a newer version, and
says so on Home and in Settings › About. It never downloads one by itself.
To update, install the new file the same way: your settings, saves and
library stay. General › Check for updates turns the check off.

With Homebrew, run `brew upgrade --cask tessera`; with Scoop, `scoop update
tessera`. They get a new version within 6 hours or so of its release.

## Betas

Betas are on the [releases page](https://github.com/tessera-emu/tessera/releases)
too, marked Pre-release. They install beside the normal version with their
own icon, and on a computer they share its settings, saves and library. On
Android a beta has its own.

## Checking a download

Each release has a `SHA256SUMS` file with every download's checksum, and
GitHub can confirm that its own servers built a file from Tessera's source:

```sh
gh attestation verify tessera-<version>-linux-x86_64.AppImage --repo tessera-emu/tessera
```

Next: [getting started](getting-started.md).
