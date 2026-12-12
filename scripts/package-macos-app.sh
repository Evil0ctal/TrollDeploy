#!/usr/bin/env bash
# Wrap the trolldeploy-gui Mach-O binary into "TrollDeploy GUI.app" so Finder
# double-click opens the window instead of a Terminal.
#
# Usage: scripts/package-macos-app.sh <binary-path> <output-dir> <version>
# Prints the resulting .app path on stdout.
set -euo pipefail

BIN="${1:?usage: $0 <binary-path> <output-dir> <version>}"
OUT="${2:?missing output dir}"
VERSION="${3:?missing version}"
VERSION="${VERSION#v}"
# CFBundleVersion must be dotted numerics: drop any prerelease suffix.
BUILD="${VERSION%%-*}"

APP="$OUT/TrollDeploy GUI.app"
EXE="trolldeploy-gui"

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/$EXE"
chmod 755 "$APP/Contents/MacOS/$EXE"
# Strip before signing; stripping afterwards would invalidate the signature.
strip "$APP/Contents/MacOS/$EXE" || true

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleExecutable</key><string>${EXE}</string>
  <key>CFBundleIdentifier</key><string>io.tikhub.trolldeploy.gui</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>TrollDeploy GUI</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${BUILD}</string>
  <key>LSMinimumSystemVersion</key><string>10.15</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSPrincipalClass</key><string>NSApplication</string>
</dict>
</plist>
PLIST
printf 'APPL????' > "$APP/Contents/PkgInfo"

if command -v plutil >/dev/null 2>&1; then
  plutil -lint "$APP/Contents/Info.plist" >&2
fi
# Ad-hoc sign: arm64 macOS refuses to run unsigned/modified binaries.
codesign --force --deep --sign - "$APP" >&2

echo "$APP"
