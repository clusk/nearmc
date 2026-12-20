#!/bin/sh
# macOS: nearmc.app (the window, with the terminal program inside) in a dmg.
#
#   packaging/macos/package.sh VERSION DESKTOP_BINARY TUI_BINARY OUT_DIR
#
# The app is signed ad hoc only (no Developer ID): Apple Silicon needs a
# signature to run at all, and Gatekeeper asks before the first start of a
# downloaded copy (System Settings → Privacy & Security → Open Anyway).
set -eu
version=$1
desktop=$2
tui=$3
mkdir -p "$4"
out=$(cd "$4" && pwd)
root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

app="$work/dmg/nearmc.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 755 "$desktop" "$app/Contents/MacOS/nearmc-desktop"
install -m 755 "$tui" "$app/Contents/MacOS/nearmc"
sed "s/@VERSION@/$version/g" "$root/packaging/macos/Info.plist" > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"

# The icon from the PNG sizes.
icons="$work/nearmc.iconset"
mkdir "$icons"
for size in 16 32 128 256 512; do
  cp "$root/packaging/icons/nearmc-$size.png" "$icons/icon_${size}x${size}.png"
done
cp "$root/packaging/icons/nearmc-32.png" "$icons/icon_16x16@2x.png"
cp "$root/packaging/icons/nearmc-64.png" "$icons/icon_32x32@2x.png"
cp "$root/packaging/icons/nearmc-256.png" "$icons/icon_128x128@2x.png"
cp "$root/packaging/icons/nearmc-512.png" "$icons/icon_256x256@2x.png"
iconutil -c icns -o "$app/Contents/Resources/nearmc.icns" "$icons"

codesign --force --deep -s - "$app"
codesign --verify --deep --strict "$app"

ln -s /Applications "$work/dmg/Applications"
dmg="$out/nearmc-v$version-universal-apple-darwin.dmg"
hdiutil create -volname nearmc -srcfolder "$work/dmg" -ov -format UDZO "$dmg"
ls -l "$out"
