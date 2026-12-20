#!/bin/sh
# Renders the PNG sizes and the Windows .ico from nearmc.svg (ImageMagick 7).
# The macOS .icns is made in the release workflow with iconutil.
set -e
cd "$(dirname "$0")"
for size in 16 24 32 48 64 128 256 512; do
  magick -background none -density 768 nearmc.svg -resize "${size}x${size}" -depth 8 "nearmc-$size.png"
done
magick nearmc-16.png nearmc-24.png nearmc-32.png nearmc-48.png nearmc-64.png nearmc-128.png nearmc-256.png nearmc.ico
