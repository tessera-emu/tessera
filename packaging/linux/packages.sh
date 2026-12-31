#!/usr/bin/env bash
# The packages Linux package managers install, from one folder laid out as
# the system will have it (packaging/stage.sh linux <binary> <root>/usr):
#
#   packaging/linux/packages.sh <root> <x86_64|aarch64> <out>
#     <out>.deb          Debian, Ubuntu, Mint, Pop!_OS
#     <out>.rpm          Fedora, openSUSE
#     <out>.pkg.tar.zst  Arch, Manjaro, EndeavourOS
#
# Needs fpm (a Ruby gem), rpmbuild (Debian's `rpm`) and bsdtar (Debian's
# `libarchive-tools`). Each channel is a package of its own (tessera,
# tessera-beta, tessera-dev), so they install side by side.
#
# What each depends on is what Tessera needs to start: the libraries it's
# linked to, and those it opens as it runs (X11 and Wayland through winit,
# Vulkan, and ALSA for SDL, which is built in). The three lists say the
# same in each system's own names: keep them together. The release workflow
# installs every package on its own systems and starts it.
set -euo pipefail

root="$1" arch="$2" out="$3"
here="$(cd "$(dirname "$0")" && pwd)"
name="$(ls "$root/usr/bin")"
version="$("$here/../stage.sh" version | sed -n 's/^version=//p')"
mkdir -p "$(dirname "$out")"
chmod -R a+rX "$root"

common=(
  -s dir -C "$root" --force --log warn
  --name "$name" --iteration 1 --architecture "$arch"
  --license GPL-3.0-or-later --category games
  --url https://github.com/tessera-emu/tessera
  --vendor "Tessera contributors"
  --maintainer "Tessera contributors <https://github.com/tessera-emu/tessera>"
  --description "Emulator for Game Boy, NES, Super Nintendo, Genesis and PlayStation games
A library of your games, played with a controller, a keyboard or a touch
screen, with save states, rewind and shaders. It comes with no games."
)

# A beta comes before its release: `~` says so to dpkg and rpm. Arch has no
# such mark, but reads 0.2.0beta.1 as older than 0.2.0.
# Ubuntu 24.04 calls ALSA libasound2t64, and gives an OSS library with no
# libasound.so.2 to a package that asks for libasound2 first.
fpm "${common[@]}" -t deb --version "${version/-/\~}" --package "$out.deb" \
  --deb-no-default-config-files \
  --depends 'libc6 (>= 2.35)' --depends libstdc++6 --depends libgcc-s1 \
  --depends libfontconfig1 --depends libvulkan1 \
  --depends 'libasound2t64 | libasound2' \
  --depends libxkbcommon0 --depends libxkbcommon-x11-0 \
  --depends libwayland-client0 --depends libwayland-cursor0 \
  --depends libx11-6 --depends libx11-xcb1 --depends libxcb1 \
  --depends libxcursor1 --depends libxi6 \
  --deb-recommends mesa-vulkan-drivers --deb-recommends xdg-desktop-portal \
  usr

# By library, as every rpm distribution names its packages differently.
# "()(64bit)" is part of the name they provide on 64-bit systems.
rpm_depends=()
for lib in libstdc++.so.6 libgcc_s.so.1 libfontconfig.so.1 libvulkan.so.1 libasound.so.2 \
  libxkbcommon.so.0 libxkbcommon-x11.so.0 libwayland-client.so.0 libwayland-cursor.so.0 \
  libX11.so.6 libX11-xcb.so.1 libxcb.so.1 libXcursor.so.1 libXi.so.6; do
  rpm_depends+=(--depends "$lib()(64bit)")
done
fpm "${common[@]}" -t rpm --version "${version/-/\~}" --package "$out.rpm" \
  --rpm-os linux --depends 'libc.so.6(GLIBC_2.35)(64bit)' "${rpm_depends[@]}" \
  --rpm-tag 'Recommends: mesa-vulkan-drivers' --rpm-tag 'Recommends: xdg-desktop-portal' \
  usr

arch_depends=()
for package in glibc gcc-libs fontconfig vulkan-icd-loader alsa-lib libxkbcommon libxkbcommon-x11 \
  wayland libx11 libxcb libxcursor libxi; do
  arch_depends+=(--depends "$package")
done
fpm "${common[@]}" -t pacman --version "${version/-/}" --package "$out.pkg.tar.zst" \
  "${arch_depends[@]}" \
  --pacman-optional-depends 'vulkan-driver: to draw with your graphics card' \
  --pacman-optional-depends 'xdg-desktop-portal: file dialogs' \
  usr

ls -l "$out".*
