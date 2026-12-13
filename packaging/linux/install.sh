#!/bin/sh
# Install Tessera from this folder, for one user or for everyone:
#
#   ./install.sh                   into ~/.local
#   sudo ./install.sh /usr/local   for everyone
#   ./install.sh --uninstall [prefix]
#
# It copies the command, the desktop entry (so Tessera is in the app
# menu), the icons and the AppStream metainfo, then refreshes the menu and
# icon caches.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
mode=install
if [ "${1:-}" = "--uninstall" ]; then
    mode=uninstall
    shift
fi
prefix=${1:-"$HOME/.local"}

cd "$here"
find bin share -type f | while read -r file; do
    target="$prefix/$file"
    if [ "$mode" = uninstall ]; then
        rm -f "$target"
        continue
    fi
    mkdir -p "$(dirname "$target")"
    cp "$file" "$target"
    case "$file" in
        bin/*) chmod 755 "$target" ;;
        # The menu runs the command by its full path, so it works when the
        # prefix's bin isn't on PATH (~/.local/bin often isn't).
        *.desktop)
            command=$(sed -n 's/^Exec=\([^ ]*\).*/\1/p' "$file")
            sed -i "s|^Exec=$command|Exec=$prefix/bin/$command|" "$target"
            chmod 644 "$target"
            ;;
        *) chmod 644 "$target" ;;
    esac
done

# Menus and icon themes notice new files on their own, but not always at
# once; these make them look now where the tools exist.
command -v update-desktop-database >/dev/null 2>&1 &&
    update-desktop-database -q "$prefix/share/applications" 2>/dev/null || true
command -v gtk-update-icon-cache >/dev/null 2>&1 &&
    gtk-update-icon-cache -q -t "$prefix/share/icons/hicolor" 2>/dev/null || true

if [ "$mode" = uninstall ]; then
    echo "Removed Tessera from $prefix. Its settings and saves stay in ~/.config/tessera and ~/.local/share/tessera."
else
    case "$prefix" in
        "$HOME/.local" | /usr/local | /usr) echo "Installed Tessera in $prefix. It's in the app menu now." ;;
        # Menus only read the folders in XDG_DATA_DIRS (and ~/.local/share).
        *) echo "Installed Tessera in $prefix. Run it as $prefix/bin/$(ls "$here/bin"); menus only show apps in ~/.local, /usr/local or /usr." ;;
    esac
fi
