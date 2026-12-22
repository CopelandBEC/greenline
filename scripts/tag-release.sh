#!/usr/bin/env bash
# Run by CI once main passes its tests: when Cargo.toml's version has no tag yet, tags
# the commit and starts the build on that tag, which signs and publishes the release.
# Safe to run again: a version already tagged is left alone, apart from a re-run on the
# tagged commit itself, which starts the build if nothing was published.
# Needs GH_TOKEN, GITHUB_REPOSITORY and GITHUB_SHA.
set -euo pipefail

v=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[[ $v =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]] || { echo "::error::Unexpected version '$v' in Cargo.toml"; exit 1; }
tag="v$v"
repo="repos/$GITHUB_REPOSITORY"

# Prints the commit a tag points at, or nothing if there's no such tag. Any other failure stops the script.
tagged() {
  git ls-remote --tags origin "refs/tags/$tag" "refs/tags/$tag^{}" | tail -1 | cut -f1
}

at=$(tagged)
if [[ -n $at && $at != "$GITHUB_SHA" ]]; then
  echo "$tag is already tagged at $at: nothing to release."
  exit 0
fi

if [[ -z $at ]]; then
  # A release needs its version everywhere and its own notes.
  fail=0
  check() { grep -qF -- "$2" "$1" || { echo "::error file=$1::Releasing $tag, but $1 doesn't say '$2'"; fail=1; }; }
  check greenline.rc "\"FileVersion\", \"$v\""
  check greenline.rc "\"ProductVersion\", \"$v\""
  check docs/release-notes.md "Greenline-$v-setup.exe"
  [[ $fail == 0 ]] || exit 1

  if ! gh api "$repo/git/refs" -f ref="refs/tags/$tag" -f sha="$GITHUB_SHA" --silent; then
    # Another run on main may have got there first; that run starts the build.
    at=$(tagged)
    [[ -n $at ]] || { echo "::error::Couldn't create $tag"; exit 1; }
    echo "$tag was just tagged at $at by another run."
    exit 0
  fi
  echo "Tagged $GITHUB_SHA as $tag."
elif gh release view "$tag" --repo "$GITHUB_REPOSITORY" --json url --jq .url; then
  echo "$tag is already published."
  exit 0
fi

# A tag made with the workflow's own token doesn't start the tag build, so start it here.
gh workflow run build.yml --repo "$GITHUB_REPOSITORY" --ref "$tag"
echo "Started the $tag build, which publishes the release."
