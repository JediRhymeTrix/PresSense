#!/usr/bin/env bash
set -euo pipefail
[[ "$GITHUB_JOB" == publish-stock-first && "$GITHUB_REF_PROTECTED" == true && "$GITHUB_RUN_ATTEMPT" == 1 ]]
[[ "$STOCK_FIRST_EXPLICIT_OPT_IN" == true && "$ORDINARY_PUBLISH" == false ]]
[[ "${1:-}" == --stock-first-reviewed ]]

repo="$GITHUB_REPOSITORY"
tag="$RELEASE_TAG"
source_sha="$GITHUB_SHA"
if [[ "$repo" != "JediRhymeTrix/PresSense" || "$GITHUB_REF" != "refs/heads/main" ]] ||
   [[ "$(gh api "repos/$repo" --jq '.full_name == "JediRhymeTrix/PresSense" and (.visibility == "private" or .visibility == "public") and .default_branch == "main"')" != true ]]; then
  echo "A release requires JediRhymeTrix/PresSense and its default main branch" >&2
  exit 1
fi

# The measured Python origin retains one immutable readonly memfd per asset.
# This shell has no fallback to the runner's path-based scratch copies.
roster=$(python3 -B .github/scripts/prepare-stock-first-publication.py --stock-publish-roster)
[[ -n "$roster" ]]

title="PresSense $tag · Experimental preview"
release_api="repos/$repo/releases"
notes_prefix="$GITHUB_SERVER_URL/$repo/actions/runs/"
awk -v heading="## $tag" '$0 == heading { active=1; next } /^## / { active=0 } active' CHANGELOG.md > release-notes.md
printf '\n**Source commit:** `%s`\n\n[Hosted build and smoke tests](%s%s)\n' \
  "$source_sha" "$notes_prefix" "$GITHUB_RUN_ID" >> release-notes.md

find_release() {
  # Drafts can have an internal untagged name even when the edit form shows a version.
  gh api --paginate --slurp "$release_api?per_page=100" |
    jq -c --arg tag "$tag" --arg title "$title" '
      [.[][] | select(.tag_name == $tag or (.draft and .name == $title))]
      | if length == 0 then null elif length == 1 then .[0] else error("Ambiguous release or draft") end'
}

tag_commit() {
  local object="$1"
  while [[ "$(jq -r .type <<<"$object")" == tag ]]; do
    object=$(gh api "repos/$repo/git/tags/$(jq -r .sha <<<"$object")" --jq .object)
  done
  jq -er 'select(.type == "commit") | .sha' <<<"$object"
}

verify_assets() {
  python3 -B .github/scripts/prepare-stock-first-publication.py --stock-check-release "$id" "$2" <<<"$1"
}

if object=$(gh api "repos/$repo/git/ref/tags/$tag" --jq .object 2>&1); then
  echo "Stock FIRST tag already exists; refusing any release takeover." >&2; exit 1
elif [[ "$object" != *"HTTP 404"* ]]; then
  printf '%s\n' "$object" >&2
  exit 1
fi

release=$(find_release)
[[ "$release" == null ]] || { echo "Existing stock FIRST draft or prerelease refused." >&2; exit 1; }
python3 -B .github/scripts/stage-protected-stock-first.py --check-original-scope
release=$(gh api --method POST "$release_api" \
  -f "tag_name=$tag" -f "target_commitish=$source_sha" -f "name=$title" \
  -F body=@release-notes.md -F draft=true -F prerelease=true -f make_latest=false)
id=$(jq -er '.id | numbers' <<<"$release")
endpoint="$release_api/$id"

while IFS=$'\t' read -r name descriptor size hash; do
  [[ "$name" =~ ^[A-Za-z0-9._-]+$ && "$descriptor" =~ ^[1-9][0-9]*$ && "$size" =~ ^[1-9][0-9]*$ && "$hash" =~ ^[a-f0-9]{64}$ ]]
  file="/proc/self/fd/$descriptor"
  digest="sha256:$hash"
  asset=$(jq -c --arg name "$name" '[.assets[] | select(.name == $name)] | first // null' <<<"$release")
  if jq -e --arg digest "$digest" --argjson size "$size" '.state == "uploaded" and .digest == $digest and .size == $size' <<<"$asset" >/dev/null; then
    continue
  fi
  if [[ "$asset" != null ]]; then
    echo "Draft asset differs: $name. Review the draft before retrying." >&2
    exit 1
  fi
  python3 -B .github/scripts/stage-protected-stock-first.py --check-original-scope
  uploaded=$(curl --fail-with-body --silent --show-error \
    -H "Authorization: Bearer $GH_TOKEN" -H 'Content-Type: application/octet-stream' \
    -H 'Accept: application/vnd.github+json' --data-binary "@$file" \
    "https://uploads.github.com/repos/$repo/releases/$id/assets?name=$name")
  jq -e --arg name "$name" --arg digest "$digest" --argjson size "$size" \
    '.state == "uploaded" and .name == $name and .digest == $digest and .size == $size' <<<"$uploaded" >/dev/null ||
    { echo "Uploaded bytes could not be verified for $name" >&2; exit 1; }
done <<<"$roster"

# Corroborate the remote draft against the very same sealed evidence, not
# a regenerated manifest from mutable output files.
python3 -B .github/scripts/stage-protected-stock-first.py --check-original-scope
release=$(gh api "$endpoint")
verify_assets "$release" draft
release=$(gh api --method PATCH "$endpoint" -f "tag_name=$tag" -f "target_commitish=$source_sha" \
  -F draft=false -F prerelease=true -f make_latest=false)
jq -e --arg tag "$tag" '.immutable == true and .prerelease and (.draft | not) and .tag_name == $tag' <<<"$release" >/dev/null
test "$(tag_commit "$(gh api "repos/$repo/git/ref/tags/$tag" --jq .object)")" = "$source_sha"
verify_assets "$release" immutable
jq -r .html_url <<<"$release" >> "$GITHUB_STEP_SUMMARY"
