#!/bin/sh
# Linux packages of nearmc: deb, rpm, Arch (pacman) and an AppImage.
#
#   packaging/linux/package.sh VERSION TUI_BINARY DESKTOP_BINARY OUT_DIR
#
# nfpm and appimagetool are fetched when they are not installed (CI).
set -eu
version=$1
tui=$(realpath "$2")
desktop=$(realpath "$3")
mkdir -p "$4"
out=$(realpath "$4")
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# deb, rpm, Arch with nfpm (checked against the release's checksums).
NFPM_VERSION=2.49.2
if command -v nfpm > /dev/null; then
  nfpm=nfpm
else
  file="nfpm_${NFPM_VERSION}_Linux_x86_64.tar.gz"
  base="https://github.com/goreleaser/nfpm/releases/download/v$NFPM_VERSION"
  curl -sSfL -o "$work/$file" "$base/$file"
  curl -sSfL -o "$work/checksums.txt" "$base/checksums.txt"
  (cd "$work" && grep " $file\$" checksums.txt | sha256sum -c -)
  tar xzf "$work/$file" -C "$work" nfpm
  nfpm="$work/nfpm"
fi
sed -e "s|@VERSION@|$version|" -e "s|@TUI@|$tui|" -e "s|@DESKTOP@|$desktop|" \
  -e "s|src: packaging/|src: $root/packaging/|" -e "s|src: LICENSE|src: $root/LICENSE|" \
  -e "s|src: README.md|src: $root/README.md|" packaging/linux/nfpm.yaml > "$work/nfpm.yaml"
for packager in deb rpm archlinux; do
  "$nfpm" package -f "$work/nfpm.yaml" -p "$packager" -t "$out/"
done

# The AppImage: the window, with the terminal program beside it.
app="$work/nearmc.AppDir"
id=io.github.clusk.nearmc
mkdir -p "$app/usr/bin" "$app/usr/share/applications" "$app/usr/share/metainfo" \
  "$app/usr/share/icons/hicolor/256x256/apps"
install -m 755 "$desktop" "$app/usr/bin/nearmc-desktop"
install -m 755 "$tui" "$app/usr/bin/nearmc"
cp packaging/linux/$id.desktop "$app/usr/share/applications/"
cp packaging/linux/$id.desktop "$app/"
cp packaging/linux/$id.metainfo.xml "$app/usr/share/metainfo/"
cp packaging/icons/nearmc-256.png "$app/usr/share/icons/hicolor/256x256/apps/$id.png"
cp packaging/icons/nearmc-256.png "$app/$id.png"
ln -s $id.png "$app/.DirIcon"
ln -s usr/bin/nearmc-desktop "$app/AppRun"
if command -v appimagetool > /dev/null; then
  appimagetool=appimagetool
else
  curl -sSfL -o "$work/appimagetool" \
    https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage
  chmod +x "$work/appimagetool"
  appimagetool="$work/appimagetool"
fi
ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$appimagetool" "$app" "$out/nearmc-v$version-x86_64.AppImage"
ls -l "$out"
