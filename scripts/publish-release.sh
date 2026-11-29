#!/usr/bin/env bash
set -euo pipefail

version=$(node -p "require('./src-tauri/tauri.conf.json').version")
tag="v$version"
if [[ "$GITHUB_REF" == refs/tags/v* && "$GITHUB_REF_NAME" != "$tag" ]]; then
  echo "Tag $GITHUB_REF_NAME tidak sama dengan versi $tag di tauri.conf.json" >&2
  exit 1
fi

find_release() {
  local response
  if response=$(gh release view "$@" --json body,isDraft,tagName 2>&1); then
    printf '%s\n' "$response"
  elif [[ "$response" != 'release not found' ]]; then
    printf '%s\n' "$response" >&2
    return 1
  fi
}

# gh release view juga menemukan draft jika publikasi terputus saat upload.
release=$(find_release "$tag")
draft=false
if [[ -n "$release" ]]; then
  draft=$(jq -r '.isDraft' <<< "$release")
  previous_notes=$(jq -r '.body // ""' <<< "$release")
  previous_sha=$(sed -nE 's/^<!-- jarvis-build: ([0-9a-f]{40}) -->$/\1/p' <<< "$previous_notes" | tail -n 1)
  # Rilis dari workflow lama hanya punya tag sebagai acuan commit.
  previous_commit=$(git rev-parse --verify "${previous_sha:-refs/tags/$tag}^{commit}")
  if ! git merge-base --is-ancestor "$previous_commit" "$GITHUB_SHA"; then
    echo "Publikasi $tag dilewati. Rilis sudah mencatat commit $previous_commit."
    exit 0
  fi
fi

assets=(dist/*.exe dist/*.msi)
for asset in "${assets[@]}"; do
  [[ -f "$asset" ]] || { echo "Installer tidak ditemukan: $asset" >&2; exit 1; }
done
if [[ -f dist/latest.json ]]; then
  assets+=(dist/latest.json)
fi

notes_file=$(mktemp)
trap 'rm -f "$notes_file"' EXIT
node scripts/changelog-notes.js "$version" > "$notes_file"
if [[ ! -s "$notes_file" ]]; then
  if [[ -n "$release" ]]; then
    sed -E '/^<!-- jarvis-build: [0-9a-f]{40} -->$/d' <<< "$previous_notes" > "$notes_file"
  else
    gh api --method POST "repos/$GITHUB_REPOSITORY/releases/generate-notes" \
      -f tag_name="$tag" -f target_commitish="$GITHUB_SHA" --jq .body > "$notes_file"
  fi
fi
printf '\n<!-- jarvis-build: %s -->\n' "$GITHUB_SHA" >> "$notes_file"

if [[ -z "$release" || "$draft" == true ]]; then
  # Versi lama yang selesai belakangan tidak boleh menggantikan Latest.
  latest=true
  latest_release=$(find_release)
  if [[ -n "$latest_release" ]]; then
    latest_tag=$(jq -r '.tagName' <<< "$latest_release")
    latest_commit=$(git rev-parse --verify "refs/tags/$latest_tag^{commit}")
    if ! git merge-base --is-ancestor "$latest_commit" "$GITHUB_SHA"; then
      latest=false
    fi
  fi
fi

if [[ -n "$release" ]]; then
  # Simpan commit sebelum mengganti aset. Retry commit yang sama boleh melanjutkan upload.
  gh release edit "$tag" --notes-file "$notes_file"
  gh release upload "$tag" "${assets[@]}" --clobber
  if [[ "$draft" == true ]]; then
    gh release edit "$tag" --draft=false --latest="$latest"
  fi
else
  gh release create "$tag" "${assets[@]}" --target "$GITHUB_SHA" \
    --title "Jarvis $tag" --notes-file "$notes_file" --latest="$latest"
fi

# Pra-rilis lama "terbaru" diganti rilis bernomor versi.
gh release delete terbaru --cleanup-tag -y 2>/dev/null || true
