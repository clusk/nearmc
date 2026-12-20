#!/bin/sh
# The menu entry, AppStream data and icons as they lie under /usr/share:
#
#   packaging/linux/stage-share.sh DIR
#
# The Linux archive carries them in share/ (cp -r share ~/.local/).
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
id=io.github.clusk.nearmc
dir=$1
mkdir -p "$dir/applications" "$dir/metainfo" "$dir/icons/hicolor/scalable/apps"
cp "$root/packaging/linux/$id.desktop" "$dir/applications/"
cp "$root/packaging/linux/$id.metainfo.xml" "$dir/metainfo/"
cp "$root/packaging/icons/nearmc.svg" "$dir/icons/hicolor/scalable/apps/$id.svg"
for size in 16 32 48 64 128 256; do
  mkdir -p "$dir/icons/hicolor/${size}x$size/apps"
  cp "$root/packaging/icons/nearmc-$size.png" "$dir/icons/hicolor/${size}x$size/apps/$id.png"
done
