#!/bin/bash
# bundle.sh program... : makes SideTune.app out of one program, or one for each kind of Mac.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
rm -rf SideTune.app SideTune.iconset
mkdir -p SideTune.app/Contents/MacOS SideTune.app/Contents/Resources SideTune.iconset
sed "s/VERSION/$version/" mac/Info.plist > SideTune.app/Contents/Info.plist
lipo -create -output SideTune.app/Contents/MacOS/SideTune "$@"
for size in 16 32 128 256; do
  sips -z $size $size assets/logo.png --out SideTune.iconset/icon_${size}x$size.png > /dev/null
  sips -z $((size * 2)) $((size * 2)) assets/logo.png --out SideTune.iconset/icon_${size}x$size@2x.png > /dev/null
done
iconutil -c icns -o SideTune.app/Contents/Resources/SideTune.icns SideTune.iconset
rm -r SideTune.iconset
# Not by a developer Apple knows, but Macs with Apple's own chips don't open an app without any.
codesign --force --sign - SideTune.app
codesign --verify --strict SideTune.app
