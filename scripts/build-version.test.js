const assert = require("node:assert/strict");
const { execFileSync } = require("node:child_process");
const { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } = require("node:fs");
const { tmpdir } = require("node:os");
const { join } = require("node:path");
const test = require("node:test");

test("versi installer mengikuti merge dan stabil ketika build dijalankan ulang", (t) => {
  const repo = mkdtempSync(join(tmpdir(), "jarvis-build-version-"));
  t.after(() => rmSync(repo, { recursive: true, force: true }));
  const git = (...args) => execFileSync("git", args, { cwd: repo, encoding: "utf8", stdio: "pipe" }).trim();
  const write = (file, content) => writeFileSync(join(repo, file), content);
  const read = (file) => readFileSync(join(repo, file), "utf8");
  const output = join(repo, ".git", "version-output");
  const build = (ref) => {
    writeFileSync(output, "");
    execFileSync(process.execPath, ["scripts/build-version.js"], {
      cwd: repo, env: { ...process.env, GITHUB_REF: ref, GITHUB_OUTPUT: output }, stdio: "pipe",
    });
    return readFileSync(output, "utf8").trim();
  };
  const main = "refs/heads/main";

  git("init", "-b", "main");
  git("config", "user.name", "Jarvis CI");
  git("config", "user.email", "ci@example.invalid");
  for (const dir of ["scripts", "src-tauri", "docs"]) mkdirSync(join(repo, dir));
  write("package.json", '{"version":"0.6.16"}\n');
  write("src-tauri/tauri.conf.json", '{"version":"0.6.16"}\n');
  write("src-tauri/Cargo.toml", '[package]\nversion = "0.6.16"\n');
  write("src-tauri/Cargo.lock", '[[package]]\nname = "gogojarvis"\nversion = "0.6.16"\n');
  git("add", ".");
  git("commit", "-m", "Initial");

  git("switch", "-c", "prepare");
  const manualNotes = "# Changelog\r\n\r\n## 0.6.17\r\n- Catatan manual.\r\n\r\n## 0.6.16\r\n- Versi lama.\r\n";
  write("CHANGELOG.md", manualNotes);
  git("add", "CHANGELOG.md");
  git("commit", "-m", "Prepare changelog");
  copyFileSync(join(__dirname, "build-version.js"), join(repo, "scripts", "build-version.js"));
  git("add", "scripts/build-version.js");
  git("commit", "-m", "Enable release numbering");
  assert.equal(build("refs/heads/prepare"), "version=0.6.16");
  assert.equal(read("CHANGELOG.md"), manualNotes);
  git("switch", "main");
  git("merge", "--no-ff", "prepare", "-m", "Merge release numbering");
  const firstRelease = git("rev-parse", "HEAD");
  assert.equal(build(main), "version=0.6.17");
  assert.equal(read("CHANGELOG.md"), manualNotes);
  git("restore", "--", "package.json", "src-tauri");

  git("switch", "-c", "documentation");
  write("README.md", "# Jarvis\n");
  write("docs/setup.md", "Petunjuk instalasi\n");
  git("add", ".");
  git("commit", "-m", "Documentation only");
  git("switch", "main");
  git("merge", "--no-ff", "documentation", "-m", "Merge docs");
  assert.equal(build(main), "version=0.6.17");
  git("restore", "--", "package.json", "src-tauri");

  git("switch", "-c", "feature");
  write("feature.txt", "Perubahan aplikasi\n");
  git("add", "feature.txt");
  git("commit", "-m", "Update app");
  git("switch", "main");
  git("merge", "--no-ff", "feature", "-m", "Merge pull request #42 from jarvis/feature", "-m", "Perbaiki pemutar musik");
  git("update-ref", "refs/remotes/origin/main", "HEAD");
  assert.equal(build(main), "version=0.6.18");
  assert.equal(JSON.parse(read("package.json")).version, "0.6.18");
  assert.equal(JSON.parse(read("src-tauri/tauri.conf.json")).version, "0.6.18");
  assert.match(read("src-tauri/Cargo.toml"), /^version = "0\.6\.18"$/m);
  assert.match(read("src-tauri/Cargo.lock"), /^version = "0\.6\.18"$/m);
  const embeddedNotes = manualNotes.replace("## 0.6.17", "## 0.6.18\r\n- Perbaiki pemutar musik\r\n\r\n## 0.6.17");
  assert.equal(read("CHANGELOG.md"), embeddedNotes);
  git("restore", "--", "package.json", "src-tauri");
  assert.equal(build(main), "version=0.6.18");
  assert.equal(read("CHANGELOG.md"), embeddedNotes);
  git("restore", "--", "CHANGELOG.md");
  assert.equal(build("refs/tags/v0.6.18"), "version=0.6.18");
  assert.equal(read("CHANGELOG.md"), embeddedNotes);
  assert.throws(() => build("refs/tags/v0.6.99"), /harus cocok dengan versi installer v0\.6\.18/);

  git("restore", "--", "CHANGELOG.md", "package.json", "src-tauri");
  git("switch", "--detach", firstRelease);
  assert.equal(build("refs/tags/v0.6.17"), "version=0.6.17");
  assert.equal(read("CHANGELOG.md"), manualNotes);
});
