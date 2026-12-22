#!/usr/bin/env bash
# Run by CI once a push to main passes its tests: when the push changed Cargo.toml's
# version, tags its commit and starts the build on that tag, which signs and publishes
# the release. Only the push that changed the version can release it, so a later merge
# never slips in. If this job fails, re-run it; a tag that already has a build is left alone.
# Needs GH_TOKEN, GITHUB_REPOSITORY, GITHUB_SHA and BEFORE (main before the push).
set -euo pipefail

version() { sed -n 's/^version = "\(.*\)"/\1/p' | head -1; }

git fetch --quiet --depth=1 origin "$BEFORE"
old=$(git show "$BEFORE:Cargo.toml" | version)
new=$(version < Cargo.toml)
if [[ $new == "$old" ]]; then
  echo "Still version $new: nothing to release."
  exit 0
fi
tag="v$new"

# "^{}" is the commit an annotated tag points at, listed after the tag itself.
at=$(git ls-remote --tags origin "refs/tags/$tag" "refs/tags/$tag^{}" | tail -1 | cut -f1)
if [[ -z $at ]]; then
  gh api "repos/$GITHUB_REPOSITORY/git/refs" -f ref="refs/tags/$tag" -f sha="$GITHUB_SHA" --silent
  echo "Tagged $GITHUB_SHA as $tag."
elif [[ $at != "$GITHUB_SHA" ]]; then
  echo "::error::$tag is already tagged at another commit, $at"
  exit 1
else
  # Tagged by hand, or by an earlier try at this job.
  runs=$(gh api "repos/$GITHUB_REPOSITORY/actions/workflows/build.yml/runs?branch=$tag" --jq .total_count)
  if [[ $runs != 0 ]]; then
    echo "$tag already has a build. If it failed, re-run that one."
    exit 0
  fi
fi

# A tag made with the workflow's own token doesn't start the tag build, so start it here.
gh workflow run build.yml --repo "$GITHUB_REPOSITORY" --ref "$tag"
echo "Started the $tag build, which publishes the release."
