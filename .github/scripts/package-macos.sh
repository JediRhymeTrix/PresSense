#!/bin/bash
set -euo pipefail

package="$1"
app="$package/PresSense.app"
mkdir -p "$app/Contents/MacOS"
mv "$package/pressense" "$package/pressense-desktop" "$package/pressensectl" "$app/Contents/MacOS/"
cp desktop/resources/Info.plist "$app/Contents/Info.plist"
python3 .github/scripts/macos-bundle-identity.py stamp "$app/Contents/Info.plist"
icon_temp="$(mktemp -d)"
trap 'rm -rf "$icon_temp"' EXIT
mkdir -p "$icon_temp/PresSense.iconset" "$app/Contents/Resources"
cp "$package/eframe-LICENSE-MIT.txt" "$app/Contents/Resources/"
for size in 16 32 128 256 512; do
    for scale in 1 2; do
        pixels=$((size * scale))
        suffix=""
        if [[ "$scale" = "2" ]]; then suffix="@2x"; fi
        sips -z "$pixels" "$pixels" desktop/resources/pressense.png \
            --out "$icon_temp/PresSense.iconset/icon_${size}x${size}${suffix}.png" >/dev/null
    done
done
iconutil -c icns "$icon_temp/PresSense.iconset" -o "$app/Contents/Resources/PresSense.icns"
test -s "$app/Contents/Resources/PresSense.icns"
plutil -lint "$app/Contents/Info.plist" src/CameraUsage.plist
codesign --force --sign - --identifier local.pressense.control "$app/Contents/MacOS/pressensectl"
codesign --force --sign - --identifier local.pressense.agent "$app/Contents/MacOS/pressense"
if [[ -f "$package/pressense-tune" ]]; then
    mv "$package/pressense-tune" "$app/Contents/MacOS/"
    codesign --force --sign - --identifier local.pressense.tuning "$app/Contents/MacOS/pressense-tune"
fi
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
echo "Verified signatures for the macOS app and helper"
python3 - "$app" <<'PY'
import plistlib
import subprocess
import sys
from pathlib import Path

app = Path(sys.argv[1])
helper = app / "Contents/MacOS/pressense"
signature = subprocess.run(
    ["codesign", "--display", "--verbose=4", helper],
    capture_output=True, text=True, check=True,
).stderr
if "Identifier=local.pressense.agent" not in signature.splitlines():
    raise SystemExit(f"Unexpected helper signing identity:\n{signature}")

# Read the embedded plist from its Mach-O section without parsing a hex dump.
sections = subprocess.check_output(["otool", "-l", helper], text=True).split("\nSection\n")
for section in sections[1:]:
    fields = dict(line.split(maxsplit=1) for line in section.splitlines() if len(line.split()) == 2)
    if fields.get("sectname") == "__info_plist" and fields.get("segname") == "__TEXT":
        with helper.open("rb") as binary:
            binary.seek(int(fields["offset"]))
            identity = plistlib.loads(binary.read(int(fields["size"], 16)).rstrip(b"\x00"))
        break
else:
    raise SystemExit("Native camera helper is missing its embedded Info.plist")

for info, expected in (
    (identity, "local.pressense.agent"),
    (plistlib.loads((app / "Contents/Info.plist").read_bytes()), "local.pressense.desktop"),
):
    if info.get("CFBundleIdentifier") != expected or not info.get("NSCameraUsageDescription"):
        raise SystemExit(f"Missing camera usage description or identity for {expected}")
    print(f"Verified {expected} and its camera usage description")
PY
