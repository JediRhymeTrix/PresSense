#!/bin/bash
# Validate a finished, explicitly enabled Apple Silicon candidate; do not run it.
set -euo pipefail
if [[ $# -ne 2 ]]; then
    echo 'Usage: check-macos-download-candidate.sh TARGET_DIRECTORY EXPECTED_SOURCE_SHA' >&2
    exit 2
fi
target_dir=$1
expected=$2
[[ $(uname -m) == arm64 && "$expected" =~ ^[0-9a-f]{40}$ ]]
[[ $(git rev-parse HEAD) == "$expected" ]]
echo "source=$expected runner=arm64 sdk=$(xcrun --sdk macosx --show-sdk-version)"
root="$target_dir/aarch64-apple-darwin/release"
for leaf in pressense-desktop pressensectl; do
    image="$root/$leaf"
    [[ -f "$image" && ! -L "$image" && $(xcrun lipo -archs "$image") == arm64 ]]
    shasum -a 256 "$image"
done
count=0
while IFS= read -r archive; do
    [[ ! -L "$archive" ]]
    symbols=$(xcrun nm -gU "$archive")
    grep -F ' _ps_fallback_mac_quarantine' <<< "$symbols"
    count=$((count + 1))
done < <(find "$root/build" -type f -name libpressense_mac_download_quarantine.a -print)
[[ $count == 1 ]]
links=$(xcrun otool -L "$root/pressense-desktop")
grep -F 'CoreServices.framework' <<< "$links"
grep -F 'Foundation.framework' <<< "$links"
if grep -Fq 'Sparkle.framework' <<< "$links"; then
    echo 'Unexpected Sparkle linkage in the manual download candidate' >&2
    exit 1
fi
