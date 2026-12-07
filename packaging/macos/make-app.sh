#!/usr/bin/env bash
# Wraps the host binary into Anywhere.app: a normal Mac app (no terminal),
# with the usage text macOS shows when asking for Screen Recording.
#
#   packaging/macos/make-app.sh [binary] [output dir]
#
# Signed with the certificate named in MACOS_SIGN_IDENTITY (the release
# build's own, see packaging/macos/make-cert.sh), else ad-hoc. macOS ties
# Screen Recording and Accessibility to that certificate, so every version
# signed with it keeps them. It is not an Apple Developer ID: macOS still asks
# the user to confirm the first launch (see docs/install-mac.md).
set -euo pipefail
cd "$(dirname "$0")/../.."
BIN="${1:-host/target/release/anywhere-host}"
OUT_DIR="${2:-dist}"
VERSION="$(grep -m1 '^version' host/Cargo.toml | cut -d'"' -f2)"
APP="$OUT_DIR/Anywhere.app"

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/Anywhere"
chmod +x "$APP/Contents/MacOS/Anywhere"
cp assets/icons/Anywhere.icns "$APP/Contents/Resources/Anywhere.icns"
# The bundle id keeps the app's first name (everywhere): macOS ties Screen
# Recording and Accessibility to it, and updates check it.
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Anywhere</string>
  <key>CFBundleDisplayName</key><string>Anywhere</string>
  <key>CFBundleIdentifier</key><string>io.github.mohamedzh4.everywhere</string>
  <key>CFBundleExecutable</key><string>Anywhere</string>
  <key>CFBundleIconFile</key><string>Anywhere</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSLocalNetworkUsageDescription</key>
  <string>Anywhere looks for the browser on this network, so a laptop or phone in the same place connects directly.</string>
  <key>NSScreenCaptureUsageDescription</key>
  <string>Anywhere shows this Mac's screen in your own browser when you connect from another computer.</string>
</dict>
</plist>
PLIST
codesign --force --sign "${MACOS_SIGN_IDENTITY:--}" "$APP"
echo "$APP"
