#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
[[ $# == 3 || ( $# == 4 && $4 == --online ) ]] || exit 2
revision=$1
[[ "$revision" == "$(git -C "$root" rev-parse --verify HEAD)" && "$2" == /* && "$3" == /* ]] || exit 2
cache=$2
output=$3
shift 3
cd "$root/tools/contributor-snapshot"
GOTOOLCHAIN=local GOPROXY=off GOSUMDB=off go run . -revision "$revision" \
  -cache-dir "$cache" -fallback "$root/desktop/assets/contributors.snapshot" -output "$output" "$@"
