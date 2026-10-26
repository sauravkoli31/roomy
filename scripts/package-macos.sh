#!/usr/bin/env bash
# Package a roomy binary as "Roomy.app" inside a compressed .dmg.
#
# Usage: scripts/package-macos.sh <binary> <version> <out-dir>
#
# <binary> is usually a universal (arm64 + x86_64) binary made with lipo.
# Writes <out-dir>/Roomy.app and <out-dir>/roomy-<version>-macos-universal.dmg.
# The app is ad-hoc signed (no Developer ID), which Apple Silicon requires to run it.
set -euo pipefail

if [ "$#" -ne 3 ]; then
    echo "usage: $0 <binary> <version> <out-dir>" >&2
    exit 2
fi

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
binary="$1"
version="$2"
mkdir -p "$3"
out="$(cd "$3" && pwd)"

[ -f "$binary" ] || { echo "binary not found: $binary" >&2; exit 1; }

app="$out/Roomy.app"
dmg="$out/roomy-$version-macos-universal.dmg"

echo "==> Building $app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$binary" "$app/Contents/MacOS/roomy"
chmod 755 "$app/Contents/MacOS/roomy"
cp "$repo/assets/icons/roomy.icns" "$app/Contents/Resources/roomy.icns"
# The Geist fonts are compiled into the binary; the OFL requires its text to travel with it.
cp "$repo/assets/fonts/OFL.txt" "$app/Contents/Resources/OFL.txt"

cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>Roomy</string>
    <key>CFBundleDisplayName</key>
    <string>Roomy</string>
    <key>CFBundleIdentifier</key>
    <string>com.sauravkoli.roomy</string>
    <key>CFBundleExecutable</key>
    <string>roomy</string>
    <key>CFBundleIconFile</key>
    <string>roomy</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleShortVersionString</key>
    <string>$version</string>
    <key>CFBundleVersion</key>
    <string>$version</string>
    <key>LSMinimumSystemVersion</key>
    <string>11.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.utilities</string>
</dict>
</plist>
EOF
plutil -lint "$app/Contents/Info.plist" >/dev/null

echo "==> Signing (ad hoc)"
codesign --force --deep -s - "$app"

echo "==> Building $dmg"
staging="$(mktemp -d)"
trap 'rm -rf "$staging"' EXIT
cp -R "$app" "$staging/"
ln -s /Applications "$staging/Applications"
rm -f "$dmg"
hdiutil create -volname "Roomy" -srcfolder "$staging" -fs HFS+ -format UDZO -ov "$dmg" >/dev/null

echo "Built:"
echo "  $app"
echo "  $dmg"
