#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
# publish: tag and publish one build after its offline signature is verified.
# promote: point the stable channel at a published release.
# Inputs come from the environment. No signing key is used here.
set -euo pipefail
refuse() { echo "release refused: $*" >&2; exit 1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
printf '%s\n' "$RELEASE_PUBLIC_KEY" > "$work/key.pem"
check() { python3 -B Component/brrdfeeder/release/check.py "$work/key.pem" "$1"; }

case ${1:-} in
publish)
  [[ $RUN_ID =~ ^[0-9]+$ ]] || refuse 'the build run is a number'
  run=$(gh api "repos/$GH_REPO/actions/runs/$RUN_ID" \
    --jq '[.path, .event, .head_branch, .conclusion, .head_sha] | join(" ")')
  read -r path event branch result commit <<< "$run"
  [[ "$path $event $branch $result" == '.github/workflows/release.yml workflow_dispatch main success' ]] ||
    refuse "run $RUN_ID is not a successful release build of main"
  gh run download "$RUN_ID" --name brrdfeeder-arm64 --dir "$work/build"
  base64 -d <<< "$SIGNATURE" > "$work/build/manifest.sig" || refuse 'the signature is not base64'
  version=$(check "$work/build")
  tag=v$version
  refs=$(gh api "repos/$GH_REPO/git/matching-refs/tags/$tag" --jq '.[].ref')
  if grep -qxF "refs/tags/$tag" <<< "$refs"; then refuse "$tag exists already"; fi

  # Nothing is public until the uploaded copies pass the same check.
  gh release create "$tag" --draft --target "$commit" --title "$tag" --generate-notes "$work"/build/*
  gh release download "$tag" --dir "$work/uploaded"
  [[ $(check "$work/uploaded") == "$version" ]] || refuse 'uploaded files differ'
  object=$(gh api "repos/$GH_REPO/git/tags" -f tag="$tag" -f message="$tag" \
    -f object="$commit" -f type=commit --jq .sha)
  gh api "repos/$GH_REPO/git/refs" -f ref="refs/tags/$tag" -f sha="$object" --silent
  gh release edit "$tag" --draft=false --latest
  echo "Published $tag from $commit"
  ;;
promote)
  [[ $VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || refuse 'give a version such as 0.95.3'
  [[ $(gh release view "v$VERSION" --json isDraft --jq .isDraft) == false ]] || refuse "v$VERSION is not published"
  gh release download "v$VERSION" --dir "$work/release"
  [[ $(check "$work/release") == "$VERSION" ]] || refuse 'the files are of another version'
  files=("$work/release/manifest.json" "$work/release/manifest.sig")
  releases=$(gh api --paginate "repos/$GH_REPO/releases" --jq '.[].tag_name')
  if grep -qxF stable <<< "$releases"; then
    gh release upload stable --clobber "${files[@]}"
  else
    commit=$(gh api "repos/$GH_REPO/commits/v$VERSION" --jq .sha)
    # A prerelease does not replace GitHub's latest release.
    gh release create stable --target "$commit" --prerelease --title stable \
      --notes 'Promoted BRRDfeeder release' "${files[@]}"
  fi
  echo "The stable channel is now $VERSION"
  ;;
*) refuse 'usage: publish-release.sh publish|promote' ;;
esac
