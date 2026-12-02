#!/usr/bin/env bash
set -euo pipefail

repo="$GITHUB_REPOSITORY"
tag="$RELEASE_TAG"
source_sha="$GITHUB_SHA"
if [[ "$repo" != "JediRhymeTrix/PresSense" || "$GITHUB_REF" != "refs/heads/main" ]] ||
   [[ "$(gh api "repos/$repo" --jq '.private and .visibility == "private"')" != true ]]; then
  echo "A release requires the private PresSense repository and its main branch" >&2
  exit 1
fi

mkdir -p release-output
for package in windows-x64.zip macos-arm64.tar.gz linux-x64.tar.gz esp32c3-super-mini.zip; do
  test -s "release-input/PresSense-$package"
  cp "release-input/PresSense-$package" "release-output/PresSense-$tag-$package"
done
cat > release-output/BUILDINFO.txt <<INFO
PresSense $tag (experimental prerelease)
Source commit: $source_sha
Source: $GITHUB_SERVER_URL/$repo/commit/$source_sha
Build and smoke tests: $GITHUB_SERVER_URL/$repo/actions/runs/$GITHUB_RUN_ID
Build attempt: $GITHUB_RUN_ATTEMPT
Desktop targets: Windows x64, macOS arm64, Linux x64
Firmware target: ESP32-C3 Super Mini (default USB bridge)
Signing: unsigned
Physical hardware validation: pending
INFO
(cd release-output && sha256sum BUILDINFO.txt PresSense-* > SHA256SUMS)
expected=$(printf '%s\n' release-output/* | sed 's|.*/||' | sort)

find_release() {
  gh api --paginate --slurp "repos/$repo/releases?per_page=100" |
    jq -c --arg tag "$tag" '[.[][] | select(.tag_name == $tag)] | if length == 0 then null else .[0] end'
}

verify_assets() {
  local release="$1"
  test "$(jq -r '.assets[] | select(.state == "uploaded" and .size > 0) | .name' <<<"$release" | sort)" = "$expected"
}

tag_sha() {
  gh api "repos/$repo/commits/$tag" --jq .sha
}

release=$(find_release)
if [[ "$release" == null ]]; then
  # An existing tag may be reused only if it points to this workflow's revision.
  if ref=$(gh api "repos/$repo/git/ref/tags/$tag" 2>&1); then
    test "$(tag_sha)" = "$source_sha"
  elif [[ "$ref" != *"HTTP 404"* ]]; then
    printf '%s\n' "$ref" >&2
    exit 1
  fi
  awk -v heading="## $tag" '$0 == heading { active=1; next } /^## / { active=0 } active' CHANGELOG.md > release-notes.md
  printf '\n**Source commit:** `%s`\n\n[Hosted build and smoke tests](%s/%s/actions/runs/%s)\n' \
    "$source_sha" "$GITHUB_SERVER_URL" "$repo" "$GITHUB_RUN_ID" >> release-notes.md
  gh release create "$tag" --repo "$repo" --target "$source_sha" --draft --prerelease --latest=false \
    --title "PresSense $tag · Experimental preview" --notes-file release-notes.md
  release=$(find_release)
fi

jq -e --arg sha "$source_sha" '.prerelease and .target_commitish == $sha' <<<"$release" >/dev/null
if [[ "$(jq -r .draft <<<"$release")" == false ]]; then
  test "$(tag_sha)" = "$source_sha"
  verify_assets "$release"
  printf 'Verified existing prerelease %s\n' "$tag"
  exit 0
fi

gh release upload "$tag" release-output/* --repo "$repo" --clobber
release=$(find_release)
verify_assets "$release"
for file in release-output/*; do
  digest="sha256:$(sha256sum "$file" | cut -d' ' -f1)"
  jq -e --arg name "${file##*/}" --arg digest "$digest" \
    'any(.assets[]; .name == $name and .digest == $digest)' <<<"$release" >/dev/null
done
gh release edit "$tag" --repo "$repo" --draft=false --prerelease --latest=false
test "$(tag_sha)" = "$source_sha"
release=$(find_release)
jq -e '.prerelease and (.draft | not)' <<<"$release" >/dev/null
verify_assets "$release"
jq -r .html_url <<<"$release" >> "$GITHUB_STEP_SUMMARY"
