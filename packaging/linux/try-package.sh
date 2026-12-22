#!/bin/sh
# Install a package with a system's own package manager and start Tessera
# from it, on a virtual screen with a software Vulkan driver: a library the
# package forgot shows here. For a throwaway system, as root (the release
# workflow runs it in containers):
#
#   packaging/linux/try-package.sh <folder with one .deb, .rpm and .pkg.tar.zst>
set -eu
dir=$(cd "$1" && pwd)

# Tessera first, alone, so nothing the test needs can hide what it lacks.
if command -v apt-get >/dev/null; then
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -q
    apt-get install -yq --no-install-recommends "$dir"/*.deb
    name=$(dpkg-deb -f "$dir"/*.deb Package)
    files() { dpkg -L "$name"; }
    remove() { apt-get remove -yq "$name"; }
    extras="apt-get install -yq --no-install-recommends xvfb mesa-vulkan-drivers"
elif command -v dnf >/dev/null; then
    dnf install -yq --setopt=install_weak_deps=False "$dir"/*.rpm
    name=$(rpm -qp --qf '%{NAME}' "$dir"/*.rpm)
    files() { rpm -ql "$name"; }
    remove() { dnf remove -yq "$name"; }
    extras="dnf install -yq xorg-x11-server-Xvfb mesa-vulkan-drivers"
elif command -v zypper >/dev/null; then
    zypper --non-interactive --no-gpg-checks install --no-recommends "$dir"/*.rpm
    name=$(rpm -qp --qf '%{NAME}' "$dir"/*.rpm)
    files() { rpm -ql "$name"; }
    remove() { zypper --non-interactive remove "$name"; }
    extras="zypper --non-interactive install --no-recommends xorg-x11-server-Xvfb libvulkan_lvp"
elif command -v pacman >/dev/null; then
    pacman -Syu --noconfirm --noprogressbar
    pacman -U --noconfirm --noprogressbar "$dir"/*.pkg.tar.zst
    name=$(pacman -Qqp "$dir"/*.pkg.tar.zst)
    files() { pacman -Qlq "$name"; }
    remove() { pacman -R --noconfirm "$name"; }
    extras="pacman -S --noconfirm --noprogressbar xorg-server-xvfb vulkan-swrast"
else
    echo "no package manager this knows" >&2
    exit 1
fi

echo "== $name installed"
files | grep -E '/(bin|applications|metainfo)/.' || { echo "files are missing" >&2; exit 1; }
if ldd "/usr/bin/$name" | grep "not found"; then
    echo "libraries are missing" >&2
    exit 1
fi
# What it opens as it runs.
cache=$(PATH="$PATH:/sbin:/usr/sbin" ldconfig -p)
for lib in libvulkan.so.1 libasound.so.2 libxkbcommon.so.0 libxkbcommon-x11.so.0 libwayland-client.so.0 \
    libwayland-cursor.so.0 libX11.so.6 libX11-xcb.so.1 libxcb.so.1 libXcursor.so.1 libXi.so.6; do
    echo "$cache" | grep -q "$lib " || { echo "$lib is missing" >&2; exit 1; }
done

$extras
echo "== starting it"
log=$(mktemp)
status=0
Xvfb :99 -screen 0 1280x720x24 >/dev/null 2>&1 &
screen=$!
sleep 2
# Slint draws on a processor only when asked to, and there's no graphics
# card here.
export DISPLAY=:99 SLINT_WGPU_CPU=1
XDG_RUNTIME_DIR=$(mktemp -d)
TESSERA_HOME=$(mktemp -d)
export XDG_RUNTIME_DIR TESSERA_HOME
timeout 20 "$name" >"$log" 2>&1 || status=$?
kill "$screen"
cat "$log"
# Still running when its time was up, with its skin on the screen.
if [ "$status" != 124 ] || ! grep -q "skin BuiltIn compiled" "$log"; then
    echo "it didn't start (exit $status)" >&2
    exit 1
fi

remove
[ ! -e "/usr/bin/$name" ] || { echo "it's still there after removing it" >&2; exit 1; }
echo "== installed, started and removed"
