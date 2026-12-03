#!/bin/bash
set -euo pipefail
version="$1"
arch="$2"
release="$3"
name="sooth-$version-macos-$arch"
root="dist/$name"
app="$root/sooth.app"
rm -rf "$root" "dist/$name.tar.gz"
mkdir -p "$app/Contents/MacOS/plugins" "$app/Contents/Resources"
cp "$release/sooth" "$release/sooth-mcp" "$release/sooth-asr-server" "$app/Contents/MacOS/"
cp "$release"/libsooth_*.dylib "$app/Contents/MacOS/plugins/"
git archive --format=tar.gz -o "$app/Contents/Resources/source.tar.gz" HEAD
sed "s/@VERSION@/$version/g" sooth/packaging/macos/Info.plist > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"
iconset="$(mktemp -d)/sooth.iconset"
mkdir -p "$iconset"
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" sooth/crates/sooth-app/assets/icon.png --out "$iconset/icon_${size}x${size}.png" > /dev/null
    sips -z $((size * 2)) $((size * 2)) sooth/crates/sooth-app/assets/icon.png --out "$iconset/icon_${size}x${size}@2x.png" > /dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/sooth.icns"
for binary in "$app"/Contents/MacOS/plugins/*.dylib "$app"/Contents/MacOS/sooth-mcp "$app"/Contents/MacOS/sooth-asr-server; do
    codesign --force --sign - "$binary"
done
codesign --force --sign - "$app"
codesign --verify --verbose "$app"
tar -C dist -czf "dist/$name.tar.gz" "$name"
(cd dist && shasum -a 256 "$name.tar.gz" > "$name.tar.gz.sha256")
