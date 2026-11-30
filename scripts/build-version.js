const { execFileSync } = require("node:child_process");
const { appendFileSync, readFileSync, writeFileSync } = require("node:fs");
const { resolve } = require("node:path");

const root = resolve(__dirname, "..");
const firstRelease = "0.6.17";
const mainRef = "refs/heads/main";
const tagPrefix = "refs/tags/v";

function git(...args) {
  return execFileSync("git", args, { cwd: root, encoding: "utf8" }).trim();
}

function buildVersion(ref, manifestVersion) {
  const isTag = ref.startsWith(tagPrefix);
  if (ref !== mainRef && !isTag) return { version: manifestVersion, commits: [] };

  const commit = git("rev-parse", "HEAD");
  const onMain = ref === mainRef ||
    git("rev-list", "--first-parent", "refs/remotes/origin/main").split(/\r?\n/).includes(commit);
  let version = manifestVersion;
  let commits = [];
  if (onMain) {
    // Versi pertama jatuh pada merge yang memasukkan skrip ini ke main.
    const firstCommit = git(
      "log", "--first-parent", "--diff-merges=first-parent", "--diff-filter=A",
      "--reverse", "--no-patch", "--format=%H", commit, "--", "scripts/build-version.js",
    ).split(/\r?\n/, 1)[0];
    if (!firstCommit) throw new Error("Commit awal versi otomatis tidak ditemukan.");
    // Samakan pengecualian ini dengan push.paths-ignore di .github/workflows/ci.yml.
    const laterCommits = git(
      "rev-list", "--first-parent", "--reverse", firstCommit + ".." + commit, "--", ".",
      ":(exclude)README.md", ":(exclude)PRIVACY.md", ":(exclude)LICENSE", ":(exclude,glob)docs/**",
    );
    commits = numberCommits([firstCommit, ...laterCommits.split(/\r?\n/).filter(Boolean)]);
    version = commits.at(-1).version;
  }

  if (isTag && ref !== tagPrefix + version) {
    throw new Error("Tag " + ref.slice("refs/tags/".length) + " harus cocok dengan versi installer v" + version + ".");
  }
  return { version, commits };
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
// Tanpa penanda dianggap patch. Penanda dibuang dari catatan changelog.
const bumpMarker = /\[(major|minor|patch)\]/i;

function bumpKind(title) {
  return title.match(bumpMarker)?.[1].toLowerCase() ?? "patch";
}

function cleanTitle(title) {
  return title.replace(bumpMarker, " ").replace(/\s+/g, " ").trim();
}

// Versi dihitung ulang dari riwayat git saja: commit pertama = firstRelease,
// lalu tiap commit berikutnya menaikkan versi sesuai penanda di judulnya.
function numberCommits(commits) {
  let [major, minor, patch] = firstRelease.split(".").map(Number);
  return commits.map((commit, index) => {
    const title = commitTitle(commit);
    if (index > 0) {
      const kind = bumpKind(title);
      if (kind === "major") [major, minor, patch] = [major + 1, 0, 0];
      else if (kind === "minor") [minor, patch] = [minor + 1, 0];
      else patch += 1;
    }
    return { commit, title: cleanTitle(title), version: [major, minor, patch].join(".") };
  });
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

const sourceVersion = require("../src-tauri/tauri.conf.json").version;
const { version, commits } = buildVersion(process.env.GITHUB_REF, sourceVersion);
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
fillChangelog(commits);
if (version !== sourceVersion) {
  for (const [path, contents] of manifestUpdates) {
    writeFileSync(path, contents);
  }
}
appendFileSync(process.env.GITHUB_OUTPUT, "version=" + version + "\n");
console.log("Versi installer " + version);
