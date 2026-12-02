#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=scripts/release-helpers.sh
source "$SCRIPT_DIR/release-helpers.sh"

repo="${GITHUB_REPOSITORY:?GITHUB_REPOSITORY belum disetel}"
target_version_raw="${TARGET_VERSION:-}"
extra_notes="${EXTRA_NOTES:-}"
cleanup_old_drafts="${CLEANUP_OLD_DRAFTS:-true}"
set_latest="${SET_LATEST:-true}"

tmp_dir=$(mktemp -d)
notes_file=$(mktemp)
trap 'rm -rf "$tmp_dir" "$notes_file"' EXIT

write_summary() {
  if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
    cat >> "$GITHUB_STEP_SUMMARY"
  else
    cat >/dev/null
  fi
}

fail_with_summary() {
  local message="$1"
  echo "::error::$message" >&2
  write_summary <<EOF
## Pengiriman Notif Update Gagal

$message
EOF
  exit 1
}

semver_lt() {
  local a="$1" b="$2"
  local a1 a2 a3 b1 b2 b3
  IFS=. read -r a1 a2 a3 <<< "$a"
  IFS=. read -r b1 b2 b3 <<< "$b"
  for pair in "$a1:$b1" "$a2:$b2" "$a3:$b3"; do
    local x=${pair%%:*} y=${pair#*:}
    if ((10#$x < 10#$y)); then
      return 0
    elif ((10#$x > 10#$y)); then
      return 1
    fi
  done
  return 1
}

validate_release_assets() {
  local release_json="$1" tag="$2" version="$3"
  local latest_api_url
  printf '%s\n' "$release_json" > "$tmp_dir/release.json"
  # Asset draft di API GitHub masih memakai URL sementara "untagged-...", jadi validasi harus
  # mencocokkan nama .exe yang terunggah dengan URL target rilis final di latest.json.
  latest_api_url=$(jq -r '[.assets[] | select(.name == "latest.json" and (.state // "uploaded") == "uploaded")] | .[0].apiUrl // ""' "$tmp_dir/release.json")
  if [[ -z "$latest_api_url" ]]; then
    echo "::warning::Aset latest.json pada $tag belum berstatus uploaded." >&2
    return 1
  fi

  rm -f "$tmp_dir/latest.json"
  if ! gh api -H "Accept: application/octet-stream" "$latest_api_url" > "$tmp_dir/latest.json"; then
    echo "::warning::Gagal mengunduh latest.json dari $tag." >&2
    return 1
  fi

  node - "$tmp_dir/release.json" "$tmp_dir/latest.json" "$repo" "$tag" "$version" <<'EOF'
const fs = require("node:fs");

const [releasePath, manifestPath, repo, tag, version] = process.argv.slice(2);
const release = JSON.parse(fs.readFileSync(releasePath, "utf8"));
const manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));

const baseUrl = `https://github.com/${repo}/releases/download/${tag}/`;
const uploadedExeUrls = new Set(
  (release.assets || [])
    .filter((a) => typeof a?.name === "string" && a.name.endsWith(".exe") && (a.state ?? "uploaded") === "uploaded")
    .map((a) => `${baseUrl}${encodeURIComponent(a.name)}`),
);

if (!uploadedExeUrls.size) {
  console.error(`Tidak ada aset .exe berstatus uploaded pada ${tag}.`);
  process.exit(1);
}
if (manifest.version !== version) {
  console.error(`Versi latest.json (${manifest.version}) tidak cocok dengan ${version}.`);
  process.exit(1);
}

const platforms = manifest.platforms && typeof manifest.platforms === "object" ? Object.values(manifest.platforms) : [];
const winUrl = manifest.platforms?.["windows-x86_64"]?.url || "";
if (!uploadedExeUrls.has(winUrl)) {
  console.error(`URL windows-x86_64 (${winUrl}) tidak cocok dengan aset .exe yang diunggah untuk ${tag}.`);
  process.exit(1);
}
const allValid = platforms.length > 0 && platforms.every(
  (p) => uploadedExeUrls.has(p?.url) && typeof p?.signature === "string" && p.signature.length > 0,
);
if (!allValid) {
  console.error(`Platform URL atau signature di latest.json pada ${tag} tidak valid.`);
  process.exit(1);
}
EOF
}

latest_release_json=$(find_release)
latest_published_tag=""
if [[ -n "$latest_release_json" ]]; then
  latest_published_tag=$(jq -r '.tagName // ""' <<< "$latest_release_json")
fi
releases_list=$(gh release list --limit 100 --json createdAt,isDraft,isLatest,name,publishedAt,tagName)

trimmed_target=$(TARGET_VERSION_RAW="$target_version_raw" node -e 'process.stdout.write((process.env.TARGET_VERSION_RAW || "").trim())')

tag=""
version=""
release_json=""
target_sha=""

if [[ -n "$trimmed_target" ]]; then
  version="${trimmed_target#v}"
  version="${version#V}"
  if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    fail_with_summary "Format versi \`$trimmed_target\` tidak valid. Gunakan format semver seperti \`0.15.2\`."
  fi
  tag="v$version"
  release_json=$(find_release "$tag")
  if [[ -z "$release_json" ]]; then
    fail_with_summary "Rilis \`$tag\` belum ditemukan di GitHub Releases. Pastikan workflow **CI** sudah selesai membuat draft untuk versi tersebut."
  fi
  body=$(jq -r '.body // ""' <<< "$release_json")
  if [[ -n $(release_marker pending-build "$body") ]]; then
    fail_with_summary "Draft \`$tag\` masih memiliki upload yang belum selesai. Jalankan ulang job publikasi pada workflow **CI** terlebih dahulu."
  fi
  if ! target_sha=$(release_commit "$release_json" 2>/dev/null); then
    fail_with_summary "Commit target untuk rilis \`$tag\` tidak dapat diverifikasi di repositori."
  fi
  if ! validate_release_assets "$release_json" "$tag" "$version"; then
    fail_with_summary "Aset rilis \`$tag\` belum lengkap atau tidak valid (harus memuat installer \`.exe\` dan \`latest.json\` yang cocok dengan \`$version\`)."
  fi
else
  mapfile -t draft_tags < <(
    jq -r '.[] | select(.isDraft == true) | .tagName' <<< "$releases_list" |
      grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' |
      sed 's/^v//' |
      sort -t. -k1,1nr -k2,2nr -k3,3nr |
      sed 's/^/v/' || true
  )

  for cand_tag in "${draft_tags[@]}"; do
    cand_json=$(find_release "$cand_tag")
    [[ -n "$cand_json" ]] || continue
    cand_body=$(jq -r '.body // ""' <<< "$cand_json")
    if [[ -n $(release_marker pending-build "$cand_body") ]]; then
      echo "::warning::Melewati draft $cand_tag karena upload sebelumnya belum selesai."
      continue
    fi
    if ! cand_sha=$(release_commit "$cand_json" 2>/dev/null); then
      echo "::warning::Melewati draft $cand_tag karena commit target tidak ditemukan."
      continue
    fi
    if [[ "$set_latest" == true ]] && ! git merge-base --is-ancestor "$cand_sha" refs/remotes/origin/main; then
      echo "::warning::Melewati draft $cand_tag karena commit $cand_sha bukan bagian dari cabang main."
      continue
    fi
    cand_ver="${cand_tag#v}"
    if validate_release_assets "$cand_json" "$cand_tag" "$cand_ver"; then
      tag="$cand_tag"
      version="$cand_ver"
      release_json="$cand_json"
      target_sha="$cand_sha"
      break
    fi
    echo "::warning::Melewati draft $cand_tag karena installer .exe / latest.json tidak valid."
  done

  if [[ -z "$tag" ]]; then
    fail_with_summary "Belum ada draft rilis siap kirim di GitHub Releases. Pastikan workflow **CI** untuk commit terbaru di cabang \`main\` sudah selesai hijau sehingga draft installer (\`.exe\` + \`latest.json\`) tersedia."
  fi
fi

if [[ "$set_latest" == true ]]; then
  if ! git merge-base --is-ancestor "$target_sha" refs/remotes/origin/main; then
    fail_with_summary "Commit \`$target_sha\` untuk rilis \`$tag\` bukan bagian dari cabang \`main\`, sehingga tidak boleh dijadikan \`Latest\` untuk auto-update user."
  fi
  if [[ -n "$latest_published_tag" && "$latest_published_tag" != "$tag" ]]; then
    latest_ver="${latest_published_tag#v}"
    if [[ "$latest_ver" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] && semver_lt "$version" "$latest_ver"; then
      fail_with_summary "Versi \`$tag\` lebih rendah daripada rilis \`Latest\` saat ini (\`$latest_published_tag\`). Batalkan agar versi user tidak turun."
    fi
    if ! latest_published_sha=$(release_commit "$latest_release_json" 2>/dev/null); then
      fail_with_summary "Commit untuk rilis \`Latest\` saat ini (\`$latest_published_tag\`) tidak dapat diverifikasi. Batalkan demi keamanan saluran update."
    fi
    if ! git merge-base --is-ancestor "$latest_published_sha" "$target_sha"; then
      fail_with_summary "Rilis \`$tag\` (\`${target_sha:0:7}\`) lebih lama daripada rilis \`Latest\` saat ini (\`$latest_published_tag\`). Batalkan agar versi user tidak turun."
    fi
  fi
fi

prev_tag=""
if git rev-parse --verify --quiet --end-of-options "$target_sha~1^{commit}" >/dev/null; then
  prev_tag=$(
    git tag --merged "$target_sha~1" --sort=-v:refname 2>/dev/null |
      grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' |
      head -n 1 || true
  )
fi

trimmed_extra=$(EXTRA_NOTES="$extra_notes" node -e 'process.stdout.write((process.env.EXTRA_NOTES || "").trim())')
manual_notes=$(node "$SCRIPT_DIR/changelog-notes.js" "$version" "${prev_tag#v}" || true)

generated_notes=""
if [[ -n "$prev_tag" ]]; then
  generated_notes=$(
    gh api --method POST "repos/$repo/releases/generate-notes" \
      -f tag_name="$tag" -f target_commitish="$target_sha" -f previous_tag_name="$prev_tag" \
      --jq .body 2>/dev/null || true
  )
else
  generated_notes=$(
    gh api --method POST "repos/$repo/releases/generate-notes" \
      -f tag_name="$tag" -f target_commitish="$target_sha" \
      --jq .body 2>/dev/null || true
  )
fi

{
  if [[ -n "$trimmed_extra" ]]; then
    printf '### Catatan Update\n\n%s\n\n' "$trimmed_extra"
  fi
  if [[ -n "$manual_notes" ]]; then
    printf '%s\n\n' "$manual_notes"
  fi
  if [[ -n "$generated_notes" ]]; then
    printf '%s\n' "$generated_notes"
  fi
} > "$notes_file"

if [[ ! -s "$notes_file" ]]; then
  jq -r '.body // ""' <<< "$release_json" |
    sed -E '/^<!-- jarvis-(pending-)?build: [0-9a-f]{40} -->$/d' > "$notes_file"
fi
printf '\n<!-- jarvis-build: %s -->\n' "$target_sha" >> "$notes_file"

is_draft=$(jq -r '.isDraft' <<< "$release_json")
if [[ "$is_draft" == true ]]; then
  gh release edit "$tag" --target "$target_sha" --draft=false --latest="$set_latest" \
    --title "GogoJarvis $tag" --notes-file "$notes_file"
else
  edit_opts=(--title "GogoJarvis $tag" --notes-file "$notes_file")
  if [[ "$set_latest" == true ]]; then
    edit_opts+=(--latest=true)
  fi
  gh release edit "$tag" "${edit_opts[@]}"
fi

cleaned_count=0
if [[ "$cleanup_old_drafts" == true && "$set_latest" == true ]]; then
  mapfile -t remaining_drafts < <(
    jq -r '.[] | select(.isDraft == true) | .tagName' <<< "$releases_list" |
      grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' || true
  )
  for old_tag in "${remaining_drafts[@]}"; do
    [[ "$old_tag" == "$tag" ]] && continue
    if semver_lt "${old_tag#v}" "$version"; then
      old_json=$(find_release "$old_tag")
      if [[ -n "$old_json" ]]; then
        if [[ $(jq -r '.isDraft' <<< "$old_json") != true ]]; then
          echo "::warning::Draft $old_tag dilewati saat pembersihan karena sudah dipublikasikan."
          continue
        fi
        old_body=$(jq -r '.body // ""' <<< "$old_json")
        if [[ -n $(release_marker pending-build "$old_body") ]]; then
          echo "::warning::Draft $old_tag dilewati saat pembersihan karena upload CI masih tertunda."
          continue
        fi
      fi
      if gh release delete "$old_tag" --yes; then
        cleaned_count=$((cleaned_count + 1))
      fi
    fi
  done
fi

release_url=$(gh release view "$tag" --json url --jq .url 2>/dev/null || printf 'https://github.com/%s/releases/tag/%s' "$repo" "$tag")

if [[ "$set_latest" == true ]]; then
  notif_status="Aktif (\`releases/latest/download/latest.json\` sekarang mengarah ke \`$tag\` — aplikasi GogoJarvis user akan memunculkan notifikasi update)"
else
  notif_status="Tidak disetel sebagai \`Latest\` (rilis dipublikasikan tanpa mengaktifkan popup auto-update ke user)"
fi

echo "Notif update $tag selesai dipublikasikan: $release_url"
write_summary <<EOF
## Notif Update Berhasil Dikirim

- **Versi:** \`$tag\`
- **Commit:** \`${target_sha:0:7}\`
- **Status notifikasi app:** $notif_status
- **Rilis sebelumnya:** ${prev_tag:+\`$prev_tag\`}${prev_tag:-_(awal)_}
- **Draft lama dibersihkan:** $cleaned_count
- **Halaman Rilis:** $release_url
EOF
