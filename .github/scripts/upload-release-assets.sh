#!/usr/bin/env bash
set -euo pipefail

repo="$1"
tag="$2"
shift 2

for file in "$@"; do
  name="$(basename "$file")"
  local_sha="$(sha256sum "$file" | cut -d' ' -f1)"
  remote_digest="$(gh release view "$tag" --repo "$repo" --json assets \
    --jq ".assets[] | select(.name == \"$name\") | (.digest // \"present\")")"

  if [ -z "$remote_digest" ]; then
    gh release upload "$tag" "$file" --repo "$repo"
    continue
  fi

  if [ "$remote_digest" = "present" ]; then
    probe="$(mktemp -d)"
    gh release download "$tag" --repo "$repo" --pattern "$name" --dir "$probe"
    remote_sha="$(sha256sum "$probe/$name" | cut -d' ' -f1)"
    rm -rf "$probe"
  else
    remote_sha="${remote_digest#sha256:}"
  fi

  if [ "$remote_sha" = "$local_sha" ]; then
    echo "Skipping $name: already published with the same sha256"
  else
    echo "::error::$name is already published on $tag with a different sha256 (remote $remote_sha, local $local_sha)"
    exit 1
  fi
done
