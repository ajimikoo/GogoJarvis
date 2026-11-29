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
  if (ref !== mainRef && !isTag) return manifestVersion;

  const commit = git("rev-parse", "HEAD");
  const onMain = ref === mainRef ||
    git("rev-list", "--first-parent", "refs/remotes/origin/main").split(/\r?\n/).includes(commit);
  let version = manifestVersion;
  if (onMain) {
    // Versi pertama jatuh pada merge yang memasukkan skrip ini ke main.
    const firstCommit = git(
      "log", "--first-parent", "--diff-merges=first-parent", "--diff-filter=A",
      "--reverse", "--no-patch", "--format=%H", commit, "--", "scripts/build-version.js",
    ).split(/\r?\n/, 1)[0];
    if (!firstCommit) throw new Error("Commit awal versi otomatis tidak ditemukan.");
    // Samakan pengecualian ini dengan push.paths-ignore di .github/workflows/ci.yml.
    const count = Number(git(
      "rev-list", "--first-parent", "--count", firstCommit + ".." + commit, "--", ".",
      ":(exclude)README.md", ":(exclude)PRIVACY.md", ":(exclude)LICENSE", ":(exclude,glob)docs/**",
    ));
    const [major, minor, basePatch] = firstRelease.split(".").map(Number);
    const patch = basePatch + count;
    if (patch > 65535) throw new Error("Nomor patch melebihi batas versi MSI Windows.");
    version = [major, minor, patch].join(".");
  }

  if (isTag && ref !== tagPrefix + version) {
    throw new Error("Tag " + ref.slice("refs/tags/".length) + " harus cocok dengan versi installer v" + version + ".");
  }
  return version;
}

const sourceVersion = require("../src-tauri/tauri.conf.json").version;
const version = buildVersion(process.env.GITHUB_REF, sourceVersion);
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
if (version !== sourceVersion) {
  for (const [path, contents] of manifestUpdates) {
    writeFileSync(path, contents);
  }
}
appendFileSync(process.env.GITHUB_OUTPUT, "version=" + version + "\n");
console.log("Versi installer " + version);
