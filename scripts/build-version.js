const { execFileSync } = require("node:child_process");
const { appendFileSync, readFileSync, writeFileSync } = require("node:fs");
const { resolve } = require("node:path");

const root = resolve(__dirname, "..");
const firstRelease = "0.6.17";
const mainRef = "refs/heads/main";
const tagPrefix = "refs/tags/v";

// Harus sama persis dengan push.paths-ignore di .github/workflows/ci.yml (diuji otomatis).
const IGNORED_PATHS = [
  "README.md",
  "PRIVACY.md",
  "LICENSE",
  "SECURITY.md",
  "CONTRIBUTING.md",
  "CODE_OF_CONDUCT.md",
  "ACCESSIBILITY.md",
  "docs/**",
  ".github/ISSUE_TEMPLATE/**",
  ".github/pull_request_template.md",
];

function gitPathExcludes() {
  return IGNORED_PATHS.map((p) => (p.includes("*") ? `:(exclude,glob)${p}` : `:(exclude)${p}`));
}

function git(...args) {
  return execFileSync("git", args, { cwd: root, encoding: "utf8" }).trim();
}

function tryGit(...args) {
  try {
    return execFileSync("git", args, { cwd: root, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim();
  } catch {
    return "";
  }
}

function compareSemver(a, b) {
  const pa = a.split(".").map(Number);
  const pb = b.split(".").map(Number);
  for (let i = 0; i < 3; i++) {
    if (pa[i] !== pb[i]) return pa[i] - pb[i];
  }
  return 0;
}

function parseSemverTag(tag) {
  const match = tag.match(/^v(\d+\.\d+\.\d+)$/);
  return match ? match[1] : null;
}

// Cari tag vX.Y.Z tepat di commit ini (build ulang dari commit yang sudah rilis).
function tagAtCommit(commit) {
  const tags = tryGit("tag", "--points-at", commit, "--list", "v[0-9]*.[0-9]*.[0-9]*")
    .split(/\r?\n/)
    .map(parseSemverTag)
    .filter(Boolean)
    .sort(compareSemver);
  return tags.at(-1) ?? null;
}

// Indeks semua tag rilis vX.Y.Z yang valid: commit -> tag dengan versi tertinggi di commit itu.
// Tag lain seperti v0.8.0-beta.1 diabaikan di sini, bukan menggagalkan pencarian.
function releaseTagIndex() {
  const out = tryGit("for-each-ref", "--format=%(refname:strip=2) %(objectname) %(*objectname)", "refs/tags");
  const index = new Map();
  for (const line of out.split(/\r?\n/).filter(Boolean)) {
    const [tag, object, peeled] = line.split(" ");
    const version = parseSemverTag(tag);
    if (!version) continue;
    const sha = peeled || object;
    const current = index.get(sha);
    if (!current || compareSemver(version, current.version) > 0) index.set(sha, { tag, version });
  }
  return index;
}

// Cari tag rilis vX.Y.Z terbaru yang bisa dicapai dari riwayat first-parent.
function latestReachableTag(commit) {
  const index = releaseTagIndex();
  if (!index.size) return null;
  for (const sha of git("rev-list", "--first-parent", commit).split(/\r?\n/)) {
    const hit = index.get(sha);
    if (hit) return hit;
  }
  return null;
}

// Judul PR tersimpan di baris pertama body merge commit ("Merge pull request #N from ...").
// Untuk squash merge atau push langsung, judulnya adalah subject commit.
function commitTitle(commit) {
  const [subject, firstBodyLine] = git("show", "-s", "--format=%s%n%b", commit).split(/\r?\n/, 2);
  return /^Merge pull request #\d+ from /.test(subject) && firstBodyLine?.trim()
    ? firstBodyLine.trim()
    : subject;
}

// Penanda [major] / [minor] / [patch] di judul PR menentukan bagian versi yang naik.
// Penanda [skip release] / [no release] / [skip ci] tidak menaikkan versi.
// Mendukung juga Conventional Commits (feat!: -> major, feat: -> minor, fix:/lainnya -> patch)
// supaya kontributor tidak perlu menghafal penanda khusus.
const bumpMarker = /\[(major|minor|patch)\]/i;
const skipReleaseMarker = /\[(skip release|no release|skip ci)\]/i;
const breakingCc = /^[a-z]+(?:\([^)]+\))?!:/i;
const featCc = /^feat(?:\([^)]+\))?:/i;

function bumpKind(title) {
  if (skipReleaseMarker.test(title)) return "none";
  const explicit = title.match(bumpMarker)?.[1].toLowerCase();
  if (explicit) return explicit;
  if (breakingCc.test(title)) return "major";
  if (featCc.test(title)) return "minor";
  return "patch";
}

function cleanTitle(title) {
  return title.replace(bumpMarker, " ").replace(skipReleaseMarker, " ").replace(/\s+/g, " ").trim();
}

function stepVersion(current, kind) {
  let [major, minor, patch] = current.split(".").map(Number);
  if (kind === "major") [major, minor, patch] = [major + 1, 0, 0];
  else if (kind === "minor") [minor, patch] = [minor + 1, 0];
  else if (kind === "patch") patch += 1;
  if (major > 255 || minor > 255 || patch > 65535) {
    throw new Error("Nomor versi melebihi batas versi MSI Windows.");
  }
  return [major, minor, patch].join(".");
}

// Hitung versi maju dari baseVersion untuk tiap commit baru sesudah tag/commit dasar.
function advanceCommits(baseVersion, commits) {
  let current = baseVersion;
  const out = [];
  for (const commit of commits) {
    const title = commitTitle(commit);
    const kind = bumpKind(title);
    if (kind === "none") continue;
    current = stepVersion(current, kind);
    out.push({ commit, title: cleanTitle(title), version: current });
  }
  return out;
}

// Fallback untuk repo tanpa tag vX.Y.Z: hitung dari commit pertama yang menambah skrip ini.
function numberFromFirstCommit(commit) {
  const firstCommit = git(
    "log", "--first-parent", "--diff-merges=first-parent", "--diff-filter=A",
    "--reverse", "--no-patch", "--format=%H", commit, "--", "scripts/build-version.js",
  ).split(/\r?\n/, 1)[0];
  if (!firstCommit) throw new Error("Commit awal versi otomatis tidak ditemukan.");
  const laterCommits = git(
    "rev-list", "--first-parent", "--reverse", firstCommit + ".." + commit, "--", ".", ...gitPathExcludes(),
  ).split(/\r?\n/).filter(Boolean);
  const firstEntry = { commit: firstCommit, title: cleanTitle(commitTitle(firstCommit)), version: firstRelease };
  return [firstEntry, ...advanceCommits(firstRelease, laterCommits)];
}

function buildVersion(ref, manifestVersion) {
  const isTag = ref.startsWith(tagPrefix);
  if (ref !== mainRef && !isTag) return { version: manifestVersion, commits: [], release: true };

  const commit = git("rev-parse", "HEAD");
  const onMain = ref === mainRef ||
    tryGit("rev-list", "--first-parent", "refs/remotes/origin/main").split(/\r?\n/).includes(commit);
  let version = manifestVersion;
  let commits = [];
  // Hanya commit yang benar-benar menaikkan versi (atau sudah bertag) boleh menerbitkan rilis.
  // Commit [skip release] memakai nomor versi lama dan tidak boleh menimpa installer-nya.
  let release = true;

  if (onMain) {
    const exact = tagAtCommit(commit);
    if (exact) {
      version = exact;
      commits = [{ commit, title: cleanTitle(commitTitle(commit)), version: exact }];
    } else {
      const base = latestReachableTag(commit);
      if (base) {
        const laterCommits = git(
          "rev-list", "--first-parent", "--reverse", base.tag + ".." + commit, "--", ".", ...gitPathExcludes(),
        ).split(/\r?\n/).filter(Boolean);
        commits = advanceCommits(base.version, laterCommits);
        version = commits.length ? commits.at(-1).version : base.version;
        release = commits.length > 0;
      } else {
        commits = numberFromFirstCommit(commit);
        version = commits.at(-1).version;
        release = commits.at(-1)?.commit === commit;
      }
    }
  }

  if (isTag && ref !== tagPrefix + version) {
    throw new Error("Tag " + ref.slice("refs/tags/".length) + " harus cocok dengan versi installer v" + version + ".");
  }
  return { version, commits, release };
}

// Pindahkan bagian "## Belum dirilis" ke heading versi rilis terbaru saat build rilis.
// Kalau kosong, heading "Belum dirilis" dibuang agar tidak tampil kosong di dalam aplikasi.
function promoteUnreleased(text, latestVersion, existing) {
  const unreleased = /^## Belum dirilis[ \t]*(?=\r?$)/m;
  const match = text.match(unreleased);
  if (!match) return text;
  const start = match.index;
  const afterHeading = start + match[0].length;
  const rest = text.slice(afterHeading);
  const nextHeading = rest.match(/\r?\n(?=## )/);
  const bodyEnd = nextHeading ? afterHeading + nextHeading.index : text.length;
  const body = text.slice(afterHeading, bodyEnd).trim();
  if (!body) {
    const tail = nextHeading ? text.slice(bodyEnd).replace(/^\r?\n/, "") : "";
    return text.slice(0, start) + tail;
  }
  if (existing.has(latestVersion)) return text;
  existing.add(latestVersion);
  return text.slice(0, start) + "## " + latestVersion + text.slice(afterHeading);
}

// Rotasi CHANGELOG.md secara permanen setelah rilis diterbitkan (dipanggil publish-release.sh).
function rotateChangelogFile(targetVersion) {
  const path = resolve(root, "CHANGELOG.md");
  const original = readFileSync(path, "utf8");
  const heading = /^## (\d+\.\d+\.\d+)[ \t]*\r?$/gm;
  const existing = new Set([...original.matchAll(heading)].map((match) => match[1]));
  const updated = promoteUnreleased(original, targetVersion, existing);
  if (updated !== original) {
    writeFileSync(path, updated);
    return true;
  }
  return false;
}

// Use the same commits that determine the installer version. Handwritten notes win.
function fillChangelog(commits) {
  if (!commits.length) return;
  const path = resolve(root, "CHANGELOG.md");
  const original = readFileSync(path, "utf8");
  const newline = original.includes("\r\n") ? "\r\n" : "\n";
  const heading = /^## (\d+\.\d+\.\d+)[ \t]*\r?$/gm;
  const existing = new Set([...original.matchAll(heading)].map((match) => match[1]));
  const text = promoteUnreleased(original, commits.at(-1).version, existing);
  const missing = commits.filter(({ version }) => !existing.has(version))
    .map(({ version, title }) => ({ version, notes: ["## " + version, "- " + title, "", ""].join(newline) }));
  if (!missing.length) {
    if (text !== original) writeFileSync(path, text);
    return;
  }
  const updated = text.replace(heading, (line, version) => {
    let notes = "";
    while (missing.at(-1)?.version.localeCompare(version, "en", { numeric: true }) > 0) {
      notes += missing.pop().notes;
    }
    return notes + line;
  });
  writeFileSync(path, missing.length
    ? updated.trimEnd() + newline.repeat(2) + missing.reverse().map(({ notes }) => notes).join("").trimEnd() + newline
    : updated);
}

function main() {
  if (process.argv[2] === "--rotate-changelog") {
    const targetVersion = process.argv[3];
    if (!targetVersion || !/^\d+\.\d+\.\d+$/.test(targetVersion)) {
      throw new Error("Pemakaian: node scripts/build-version.js --rotate-changelog <X.Y.Z>");
    }
    const changed = rotateChangelogFile(targetVersion);
    console.log(changed ? "CHANGELOG dipindahkan ke " + targetVersion : "CHANGELOG tidak berubah");
    return;
  }

  const sourceVersion = require("../src-tauri/tauri.conf.json").version;
  const { version, commits, release } = buildVersion(process.env.GITHUB_REF || "", sourceVersion);
  const versionFields = [
    ["package.json", /("version"\s*:\s*")([^"]+)(")/],
    ["src-tauri/tauri.conf.json", /("version"\s*:\s*")([^"]+)(")/],
    ["src-tauri/Cargo.toml", /^(version\s*=\s*")([^"]+)(")/m],
    ["src-tauri/Cargo.lock", /(^name = "gogojarvis"\r?\nversion = ")([^"]+)(")/m],
  ];
  const manifestUpdates = versionFields.map(([file, pattern]) => {
    const path = resolve(root, file);
    const contents = readFileSync(path, "utf8");
    if (contents.match(pattern)?.[2] !== sourceVersion) {
      throw new Error("Versi " + file + " tidak sama dengan versi tauri.conf.json.");
    }
    return [path, contents.replace(pattern, (_match, prefix, _previous, suffix) => prefix + version + suffix)];
  });
  if (release) fillChangelog(commits);
  if (version !== sourceVersion) {
    for (const [path, contents] of manifestUpdates) {
      writeFileSync(path, contents);
    }
  }
  if (process.env.GITHUB_OUTPUT) {
    appendFileSync(process.env.GITHUB_OUTPUT, "version=" + version + "\n");
    // Dibaca ci.yml: job publikasi dilewati supaya rilis lama tidak ditimpa build lain.
    if (!release) appendFileSync(process.env.GITHUB_OUTPUT, "release=false\n");
  }
  console.log("Versi installer " + version + (release ? "" : " (tanpa rilis baru)"));
}

module.exports = { IGNORED_PATHS, bumpKind, cleanTitle, promoteUnreleased, stepVersion };

if (require.main === module) {
  main();
}
