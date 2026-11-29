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
    commits = [firstCommit, ...laterCommits.split(/\r?\n/).filter(Boolean)];
    const [major, minor, basePatch] = firstRelease.split(".").map(Number);
    const patch = basePatch + commits.length - 1;
    if (patch > 65535) throw new Error("Nomor patch melebihi batas versi MSI Windows.");
    version = [major, minor, patch].join(".");
  }

  if (isTag && ref !== tagPrefix + version) {
    throw new Error("Tag " + ref.slice("refs/tags/".length) + " harus cocok dengan versi installer v" + version + ".");
  }
  return { version, commits };
}

// Use the same commits that determine the installer version. Handwritten notes win.
function fillChangelog(commits) {
  if (!commits.length) return;
  const path = resolve(root, "CHANGELOG.md");
  const text = readFileSync(path, "utf8");
  const newline = text.includes("\r\n") ? "\r\n" : "\n";
  const heading = /^## (\d+\.\d+\.\d+)[ \t]*\r?$/gm;
  const existing = new Set([...text.matchAll(heading)].map((match) => match[1]));
  const [major, minor, basePatch] = firstRelease.split(".").map(Number);
  const missing = commits.map((commit, index) => ({
    commit, version: [major, minor, basePatch + index].join("."),
  })).filter(({ version }) => !existing.has(version));
  if (!missing.length) return;

  for (const release of missing) {
    const [subject, firstBodyLine] = git("show", "-s", "--format=%s%n%b", release.commit).split(/\r?\n/, 2);
    const title = /^Merge pull request #\d+ from /.test(subject) && firstBodyLine?.trim()
      ? firstBodyLine.trim()
      : subject;
    release.notes = ["## " + release.version, "- " + title, "", ""].join(newline);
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
