#!/bin/bash
set -euo pipefail

package="$1"
app="$package/PresSense.app"
mkdir -p "$app/Contents/MacOS"
mv "$package/pressense" "$package/pressense-desktop" "$app/Contents/MacOS/"
cp desktop/resources/Info.plist "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist" src/CameraUsage.plist
codesign --force --sign - --identifier local.pressense.agent "$app/Contents/MacOS/pressense"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
test "$(plutil -extract CFBundleIdentifier raw "$app/Contents/Info.plist")" = local.pressense.desktop
test -n "$(plutil -extract NSCameraUsageDescription raw "$app/Contents/Info.plist")"
codesign -dv "$app/Contents/MacOS/pressense" 2>&1 | sed -n '/^Identifier=local\.pressense\.agent$/p' | grep -q .
otool -X -s __TEXT __info_plist "$app/Contents/MacOS/pressense" | xxd -r -p | plutil -extract NSCameraUsageDescription raw -o - - | grep -q PresSense
