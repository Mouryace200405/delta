#!/usr/bin/env bash
# Install Delta for the current user: the binary, the icons and the desktop entry.
#
# KDE resolves the window's icon from the app id "delta" (set in src/main.rs),
# which it matches to delta.desktop and, through `Icon=delta`, to the themed
# icons installed below. Without this the launcher, task manager and title bar
# fall back to a blank window icon, which is why the mark only looked right
# inside the app.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
prefix="${PREFIX:-$HOME/.local}"
data="${XDG_DATA_HOME:-$prefix/share}"
icons="$data/icons/hicolor"
apps="$data/applications"

cargo build --release --manifest-path "$root/Cargo.toml" -p delta-app

install -Dm755 "$root/target/release/delta" "$prefix/bin/delta"

# Clear every size this theme already has for us: an older design left behind
# at a size we no longer ship keeps winning KDE's size lookup.
rm -f "$icons"/*/apps/delta.png "$icons"/*/apps/delta.svg

# Both the vector and the raster sizes: KDE wants PNGs for menu and panel sizes.
install -Dm644 "$root/crates/delta-app/assets/logo.svg" \
    "$icons/scalable/apps/delta.svg"
for png in "$root"/crates/delta-app/assets/icons/delta-*.png; do
    [ -e "$png" ] || continue
    size="$(basename "$png" .png)"
    size="${size#delta-}"
    install -Dm644 "$png" "$icons/${size}x${size}/apps/delta.png"
done

# A hicolor theme without its index is invisible to some caches; borrow the
# system one when it is missing.
if [ ! -f "$icons/index.theme" ] && [ -f /usr/share/icons/hicolor/index.theme ]; then
    install -Dm644 /usr/share/icons/hicolor/index.theme "$icons/index.theme"
fi

# An absolute Exec keeps the entry working when ~/.local/bin is not on PATH.
mkdir -p "$apps"
sed "s|^Exec=delta|Exec=$prefix/bin/delta|" "$root/packaging/delta.desktop" \
    > "$apps/delta.desktop"
chmod 644 "$apps/delta.desktop"

# Refresh the caches so KDE picks the entry and its icon up right away.
if command -v update-desktop-database >/dev/null; then
    update-desktop-database "$apps" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null; then
    gtk-update-icon-cache -f -t "$icons" >/dev/null 2>&1 || true
fi
if command -v kbuildsycoca6 >/dev/null; then
    kbuildsycoca6 >/dev/null 2>&1 || true
elif command -v kbuildsycoca5 >/dev/null; then
    kbuildsycoca5 >/dev/null 2>&1 || true
fi

echo "Delta installed"
echo "  binary  $prefix/bin/delta"
echo "  icons   $icons/{scalable,16x16,…}/apps/delta.*"
echo "  entry   $apps/delta.desktop"
