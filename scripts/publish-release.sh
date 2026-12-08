#!/usr/bin/env bash
set -euo pipefail

version=${RELEASE_VERSION:?Versi installer belum diberikan}
tag="v$version"
if [[ "$GITHUB_REF" == refs/tags/v* && "$GITHUB_REF_NAME" != "$tag" ]]; then
  echo "Tag $GITHUB_REF_NAME tidak sama dengan versi installer $tag" >&2
  exit 1
fi

find_release() {
  local response
  if response=$(gh release view "$@" --json assets,body,isDraft,tagName,targetCommitish 2>&1); then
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

# gh release view juga menemukan draft jika publikasi terputus saat upload.
release=$(find_release "$tag")
draft=false
if [[ -n "$release" ]]; then
  draft=$(jq -r '.isDraft' <<< "$release")
  previous_notes=$(jq -r '.body // ""' <<< "$release")
  pending_sha=$(release_marker pending-build "$previous_notes")
  if [[ -n "$pending_sha" ]]; then
    previous_commit=$(git rev-parse --verify "$pending_sha^{commit}")
  else
    previous_commit=$(release_commit "$release")
  fi
  if ! git merge-base --is-ancestor "$previous_commit" "$GITHUB_SHA"; then
    if [[ -n "$pending_sha" ]]; then
      echo "::error::Upload $tag untuk commit $pending_sha belum selesai. Jalankan ulang job publikasi commit tersebut."
      exit 1
    fi
    echo "Publikasi $tag dilewati. Rilis sudah mencatat commit $previous_commit."
    exit 0
  fi
  if [[ -z "$pending_sha" && "$draft" != true && "$previous_commit" != "$GITHUB_SHA" ]]; then
    # Satu versi hanya boleh berisi build dari commit yang tercatat di rilisnya.
    echo "Publikasi $tag dilewati. Rilis sudah memuat build commit $previous_commit, bukan $GITHUB_SHA."
    exit 0
  fi
  previous_notes=$(sed -E '/^<!-- jarvis-pending-build: [0-9a-f]{40} -->$/d' <<< "$previous_notes")
fi

assets=(dist/*.exe)
for asset in "${assets[@]}"; do
  [[ -f "$asset" ]] || { echo "Installer tidak ditemukan: $asset" >&2; exit 1; }
done
if [[ -f dist/SHA256SUMS.txt ]]; then
  (cd dist && sha256sum -c SHA256SUMS.txt)
fi
extra_assets=()
[[ -f dist/latest.json ]] && extra_assets+=(dist/latest.json)
[[ -f dist/SHA256SUMS.txt ]] && extra_assets+=(dist/SHA256SUMS.txt)
if [[ -f dist/latest.json && $(jq -r '.version' dist/latest.json) != "$version" ]]; then
  echo "Versi latest.json tidak sama dengan versi installer $version." >&2
  exit 1
fi
if [[ -n "$release" && ! -f dist/latest.json ]] &&
  [[ $(jq -r '[.assets[]?.name == "latest.json"] | any' <<< "$release") == true ]]; then
  echo "::error::Rilis $tag sudah memiliki latest.json bertanda tangan; menolak menimpa installer dengan build tanpa latest.json."
  exit 1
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

latest=false
# Hanya build bertanda tangan dari riwayat main (memiliki latest.json) yang boleh menjadi Latest.
if [[ -f dist/latest.json ]] && git merge-base --is-ancestor "$GITHUB_SHA" refs/remotes/origin/main; then
  latest=true
  latest_release=$(find_release)
  if [[ -n "$latest_release" ]]; then
    latest_commit=$(release_commit "$latest_release")
    if ! git merge-base --is-ancestor "$latest_commit" "$GITHUB_SHA"; then
      latest=false
    fi
  fi
fi

if [[ -n "$release" ]]; then
  # Tahan build lama selama penggantian aset. Update catatan akhir setelah semua upload selesai.
  printf '%s\n\n<!-- jarvis-pending-build: %s -->\n' "$previous_notes" "$GITHUB_SHA" |
    gh release edit "$tag" --notes-file -
  if ! gh release upload "$tag" "${assets[@]}" ${extra_assets[@]+"${extra_assets[@]}"} --clobber; then
    echo "::error::Upload $tag terhenti. Jalankan ulang job publikasi untuk commit $GITHUB_SHA."
    exit 1
  fi
  publish_options=()
  if [[ "$draft" == true ]]; then
    publish_options=(--target "$GITHUB_SHA" --draft=false --latest="$latest")
  elif [[ "$latest" == true ]]; then
    publish_options=(--latest)
  fi
  gh release edit "$tag" "${publish_options[@]}" --notes-file "$notes_file"
else
  assets+=(${extra_assets[@]+"${extra_assets[@]}"})
  gh release create "$tag" "${assets[@]}" --target "$GITHUB_SHA" \
    --title "GogoJarvis $tag" --notes-file "$notes_file" --latest="$latest"
fi

# Pra-rilis lama "terbaru" diganti rilis bernomor versi.
if [[ "$latest" == true ]]; then
  gh release delete terbaru --cleanup-tag -y 2>/dev/null || true
fi
