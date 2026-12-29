#!/usr/bin/env bash
# Build every app image from the one source drawing:
# crates/delta-app/assets/logo.svg.
#
#   packaging/icons.sh
#
# It writes the desktop icon sizes used by the app and packaging, and the
# Android launcher icons for every screen density. Run it again after changing
# logo.svg.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
src="$root/crates/delta-app/assets/logo.svg"
desktop="$root/crates/delta-app/assets/icons"
android="$root/crates/delta-android/res"

# Rasterise the SVG at `size` x `size` pixels into `out`.
render() {
    local size="$1" out="$2"
    mkdir -p "$(dirname "$out")"
    if command -v magick >/dev/null 2>&1; then
        magick -background none -density 600 "$src" \
            -resize "${size}x${size}" "PNG32:$out"
    elif command -v rsvg-convert >/dev/null 2>&1; then
        rsvg-convert -w "$size" -h "$size" -o "$out" "$src"
    elif command -v inkscape >/dev/null 2>&1; then
        inkscape "$src" --export-type=png --export-filename="$out" \
            --export-width="$size" --export-height="$size"
    elif command -v convert >/dev/null 2>&1; then
        convert -background none -density 600 "$src" \
            -resize "${size}x${size}" "PNG32:$out"
    else
        echo "error: need ImageMagick (magick), rsvg-convert or inkscape" >&2
        exit 1
    fi
}

# Desktop app icons: the sizes named in assets/icons and packaging.
for size in 16 22 24 32 48 64 96 128 256 512; do
    render "$size" "$desktop/delta-$size.png"
    echo "  desktop  delta-$size.png"
done

# Android launcher icons, one per screen density (48dp base).
render 48 "$android/mipmap-mdpi/ic_launcher.png"
render 72 "$android/mipmap-hdpi/ic_launcher.png"
render 96 "$android/mipmap-xhdpi/ic_launcher.png"
render 144 "$android/mipmap-xxhdpi/ic_launcher.png"
render 192 "$android/mipmap-xxxhdpi/ic_launcher.png"
echo "  android  ic_launcher.png (mdpi..xxxhdpi)"

echo "App images are ready:"
echo "  $desktop"
echo "  $android"
