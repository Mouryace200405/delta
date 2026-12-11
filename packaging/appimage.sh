#!/usr/bin/env bash
# Build a single-file AppImage of the desktop app.
#
# The binary is self-contained apart from the system's GL and X/Wayland
# libraries, so the AppDir just holds it, the desktop entry and the icons.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
out="${OUT:-$root/dist}"
tools="${TOOLS:-$HOME/.cache/delta-build}"
appdir="$tools/Delta.AppDir"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)"

mkdir -p "$out" "$tools"

cargo build --release --manifest-path "$root/Cargo.toml" -p delta-app

tool="$tools/appimagetool-x86_64.AppImage"
if [ ! -x "$tool" ]; then
    echo "fetching appimagetool"
    curl -fsSL -o "$tool" \
        https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage
    chmod +x "$tool"
fi

rm -rf "$appdir"
mkdir -p "$appdir/usr/bin" "$appdir/usr/share/applications" \
    "$appdir/usr/share/icons/hicolor/scalable/apps"

install -Dm755 "$root/target/release/delta" "$appdir/usr/bin/delta"
install -Dm644 "$root/crates/delta-app/assets/logo.svg" \
    "$appdir/usr/share/icons/hicolor/scalable/apps/delta.svg"
install -Dm644 "$root/crates/delta-app/assets/icons/delta-256.png" \
    "$appdir/delta.png"
# The entry inside the image points at the image's own binary.
sed 's|^Exec=.*|Exec=delta|' "$root/packaging/delta.desktop" \
    > "$appdir/delta.desktop"
cp "$appdir/delta.desktop" "$appdir/usr/share/applications/delta.desktop"

cat > "$appdir/AppRun" <<'EOF'
#!/bin/sh
here="$(dirname "$(readlink -f "$0")")"
exec "$here/usr/bin/delta" "$@"
EOF
chmod +x "$appdir/AppRun"

# FUSE is often unavailable in a container, so run the tool from an unpacked
# copy. The image itself is still a normal AppImage.
if (cd "$tools" && "$tool" --appimage-extract >/dev/null 2>&1); then
    runner="$tools/squashfs-root/AppRun"
else
    runner="$tool"
fi

ARCH=x86_64 "$runner" --no-appstream "$appdir" "$out/Delta-$version-x86_64.AppImage"

echo "Delta AppImage"
echo "  file    $out/Delta-$version-x86_64.AppImage"
echo "  size    $(du -h "$out/Delta-$version-x86_64.AppImage" | cut -f1)"
