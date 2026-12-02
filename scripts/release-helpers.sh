#!/usr/bin/env bash
# Helper bersama untuk skrip publikasi rilis GitHub Releases.

find_release() {
  local response
  if response=$(gh release view "$@" --json assets,body,isDraft,tagName,targetCommitish,url 2>&1); then
    printf '%s\n' "$response"
  elif [[ "$response" != 'release not found' ]]; then
    printf '%s\n' "$response" >&2
    return 1
  fi
}

release_marker() {
  sed -nE "s/^<!-- jarvis-$1: ([0-9a-f]{40}) -->$/\1/p" <<< "$2" | tail -n 1
}

release_commit() {
  local release_info="$1" ref
  ref=$(release_marker build "$(jq -r '.body // ""' <<< "$release_info")")
  if [[ -z "$ref" ]]; then
    if [[ $(jq -r '.isDraft' <<< "$release_info") == true ]]; then
      # Draft lama mungkin belum punya tag. Target-nya bisa berupa SHA atau nama cabang.
      ref=$(jq -er '.targetCommitish | select(. != "")' <<< "$release_info")
      if git show-ref --verify --quiet "refs/remotes/origin/$ref"; then
        ref="refs/remotes/origin/$ref"
      fi
    else
      ref="refs/tags/$(jq -r '.tagName' <<< "$release_info")"
    fi
  fi
  git rev-parse --verify --end-of-options "$ref^{commit}"
}
