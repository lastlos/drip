#!/bin/sh
# DRIP AppImage'ını üretir: dist/DRIP-<sürüm>-x86_64.AppImage
# Gerekenler: cargo, appimagetool (PATH'te ya da APPIMAGETOOL=/yol).
set -eu
cd "$(dirname "$0")/.."

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)"
ARCH="$(uname -m)"
TOOL="${APPIMAGETOOL:-appimagetool}"
APPDIR="target/appimage/DRIP.AppDir"

cargo build --release --locked --features gui

rm -rf "$APPDIR"
install -Dm755 target/release/drip "$APPDIR/usr/bin/drip"
install -Dm755 target/release/drip-gui "$APPDIR/usr/bin/drip-gui"
install -Dm755 packaging/AppRun "$APPDIR/AppRun"
install -Dm644 packaging/drip.desktop "$APPDIR/drip.desktop"
install -Dm644 packaging/drip.desktop "$APPDIR/usr/share/applications/drip.desktop"
install -Dm644 assets/drip-icon-256.png "$APPDIR/drip.png"
for s in 16 32 48 64 128 256; do
    install -Dm644 "assets/drip-icon-$s.png" "$APPDIR/usr/share/icons/hicolor/${s}x${s}/apps/drip.png"
done
install -Dm644 assets/drip-icon.svg "$APPDIR/usr/share/icons/hicolor/scalable/apps/drip.svg"
ln -sf drip.png "$APPDIR/.DirIcon"

mkdir -p dist
ARCH="$ARCH" "$TOOL" --no-appstream "$APPDIR" "dist/DRIP-$VERSION-$ARCH.AppImage"
echo "dist/DRIP-$VERSION-$ARCH.AppImage"
