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
  assert.equal(build(main), "version=0.6.17\nrelease=false");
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

test("penanda [minor] dan [major] di judul PR menaikkan versi yang sesuai", (t) => {
  const repo = mkdtempSync(join(tmpdir(), "jarvis-build-bump-"));
  t.after(() => rmSync(repo, { recursive: true, force: true }));
  const git = (...args) => execFileSync("git", args, { cwd: repo, encoding: "utf8", stdio: "pipe" }).trim();
  const write = (file, content) => writeFileSync(join(repo, file), content);
  const read = (file) => readFileSync(join(repo, file), "utf8");
  const output = join(repo, ".git", "version-output");
  const build = () => {
    writeFileSync(output, "");
    execFileSync(process.execPath, ["scripts/build-version.js"], {
      cwd: repo, env: { ...process.env, GITHUB_REF: "refs/heads/main", GITHUB_OUTPUT: output }, stdio: "pipe",
    });
    git("restore", "--", "package.json", "src-tauri");
    return readFileSync(output, "utf8").trim();
  };
  let pr = 0;
  const merge = (title) => {
    pr += 1;
    git("switch", "-q", "-c", "pr" + pr);
    write("app.txt", "perubahan " + pr + "\n");
    git("add", "app.txt");
    git("commit", "-m", "Kerjaan " + pr);
    git("switch", "-q", "main");
    git("merge", "--no-ff", "pr" + pr, "-m", "Merge pull request #" + pr + " from jarvis/pr" + pr, "-m", title);
  };

  git("init", "-b", "main");
  git("config", "user.name", "Jarvis CI");
  git("config", "user.email", "ci@example.invalid");
  for (const dir of ["scripts", "src-tauri"]) mkdirSync(join(repo, dir));
  write("package.json", '{"version":"0.6.16"}\n');
  write("src-tauri/tauri.conf.json", '{"version":"0.6.16"}\n');
  write("src-tauri/Cargo.toml", '[package]\nversion = "0.6.16"\n');
  write("src-tauri/Cargo.lock", '[[package]]\nname = "gogojarvis"\nversion = "0.6.16"\n');
  write("CHANGELOG.md", "# Changelog\n\n## 0.6.16\n- Versi lama.\n");
  copyFileSync(join(__dirname, "build-version.js"), join(repo, "scripts", "build-version.js"));
  git("add", ".");
  git("commit", "-m", "[major] Aktifkan penomoran versi");
  assert.equal(build(), "version=0.6.17");

  merge("Perbaiki mic");
  assert.equal(build(), "version=0.6.18");
  merge("[minor] Fitur alarm baru");
  assert.equal(build(), "version=0.7.0");
  merge("[patch] Rapikan teks");
  assert.equal(build(), "version=0.7.1");
  write("app.txt", "squash merge\n");
  git("commit", "-am", "Pengingat suara [MINOR] (#9)");
  assert.equal(build(), "version=0.8.0");
  merge("[major] Antarmuka baru");
  assert.equal(build(), "version=1.0.0");
  merge("Perbaiki crash");
  assert.equal(build(), "version=1.0.1");

  const changelog = read("CHANGELOG.md");
  assert.match(changelog, /## 1\.0\.1\n- Perbaiki crash\n\n## 1\.0\.0\n- Antarmuka baru\n\n## 0\.8\.0\n- Pengingat suara \(#9\)\n/);
  assert.match(changelog, /## 0\.7\.0\n- Fitur alarm baru\n\n## 0\.6\.18\n- Perbaiki mic\n\n## 0\.6\.17\n- Aktifkan penomoran versi\n\n## 0\.6\.16\n/);
  assert.doesNotMatch(changelog, /\[(major|minor|patch)\]/i);
});

test("bagian Belum dirilis dipindahkan ke heading versi terbaru saat build rilis", (t) => {
  const repo = mkdtempSync(join(tmpdir(), "jarvis-build-unreleased-"));
  t.after(() => rmSync(repo, { recursive: true, force: true }));
  const git = (...args) => execFileSync("git", args, { cwd: repo, encoding: "utf8", stdio: "pipe" }).trim();
  const write = (file, content) => writeFileSync(join(repo, file), content);
  const read = (file) => readFileSync(join(repo, file), "utf8");
  const output = join(repo, ".git", "version-output");
  const build = (ref = "refs/heads/main") => {
    writeFileSync(output, "");
    execFileSync(process.execPath, ["scripts/build-version.js"], {
      cwd: repo, env: { ...process.env, GITHUB_REF: ref, GITHUB_OUTPUT: output }, stdio: "pipe",
    });
    git("restore", "--", "package.json", "src-tauri");
    return readFileSync(output, "utf8").trim();
  };

  git("init", "-b", "main");
  git("config", "user.name", "Jarvis CI");
  git("config", "user.email", "ci@example.invalid");
  for (const dir of ["scripts", "src-tauri"]) mkdirSync(join(repo, dir));
  write("package.json", '{"version":"0.6.16"}\n');
  write("src-tauri/tauri.conf.json", '{"version":"0.6.16"}\n');
  write("src-tauri/Cargo.toml", '[package]\nversion = "0.6.16"\n');
  write("src-tauri/Cargo.lock", '[[package]]\nname = "gogojarvis"\nversion = "0.6.16"\n');
  write("CHANGELOG.md", "# Changelog\n\n## 0.6.17\n- Versi awal.\n");
  copyFileSync(join(__dirname, "build-version.js"), join(repo, "scripts", "build-version.js"));
  copyFileSync(join(__dirname, "changelog-notes.js"), join(repo, "scripts", "changelog-notes.js"));
  git("add", ".");
  git("commit", "-m", "Aktifkan penomoran versi");

  // PR menambah catatan manual di "Belum dirilis".
  git("switch", "-q", "-c", "fitur-v2");
  write("CHANGELOG.md", "# Changelog\n\n## Belum dirilis\n- Catatan manual fitur baru.\n\n## 0.6.17\n- Versi awal.\n");
  git("add", "CHANGELOG.md");
  git("commit", "-m", "Tambah fitur");
  // Build cabang PR tidak mengubah Belum dirilis.
  assert.equal(build("refs/heads/fitur-v2"), "version=0.6.16");
  assert.match(read("CHANGELOG.md"), /^## Belum dirilis$/m);

  git("switch", "-q", "main");
  git("merge", "--no-ff", "fitur-v2", "-m", "Merge pull request #59 from jarvis/fitur-v2", "-m", "[minor] Fitur baru");
  // changelog-notes.js mengambil dari Belum dirilis sebelum build-version.js dijalankan (kasus job publish-release).
  const releaseNotes = execFileSync(process.execPath, ["scripts/changelog-notes.js", "0.7.0", "--unreleased"], {
    cwd: repo, encoding: "utf8",
  });
  assert.equal(releaseNotes, "- Catatan manual fitur baru.\n");
  // Tanpa --unreleased (build tag di luar main) bagian Belum dirilis tidak ikut terbit.
  const tagNotes = execFileSync(process.execPath, ["scripts/changelog-notes.js", "0.7.0"], {
    cwd: repo, encoding: "utf8",
  });
  assert.equal(tagNotes, "");

  // Heading versi yang sengaja kosong tidak boleh jatuh ke Belum dirilis.
  write("CHANGELOG.md", "# Changelog\n\n## Belum dirilis\n- Catatan lain.\n\n## 0.7.0\n\n## 0.6.17\n- Versi awal.\n");
  const emptyVersionNotes = execFileSync(process.execPath, ["scripts/changelog-notes.js", "0.7.0", "--unreleased"], {
    cwd: repo, encoding: "utf8",
  });
  assert.equal(emptyVersionNotes, "");
  write("CHANGELOG.md", "# Changelog\n\n## Belum dirilis\n- Catatan manual fitur baru.\n\n## 0.6.17\n- Versi awal.\n");

  // Saat build rilis di main, Belum dirilis diganti jadi ## 0.7.0 tanpa duplikasi judul commit.
  assert.equal(build("refs/heads/main"), "version=0.7.0");
  const promoted = read("CHANGELOG.md").replace(/\r\n/g, "\n");
  assert.doesNotMatch(promoted, /## Belum dirilis/);
  assert.equal(promoted, "# Changelog\n\n## 0.7.0\n- Catatan manual fitur baru.\n\n## 0.6.17\n- Versi awal.\n");

  // Bagian Belum dirilis yang kosong dibuang dan diganti judul commit.
  git("restore", "--", "CHANGELOG.md");
  write("CHANGELOG.md", "# Changelog\n\n## Belum dirilis\n\n## 0.6.17\n- Versi awal.\n");
  assert.equal(build("refs/heads/main"), "version=0.7.0");
  const fromTitle = read("CHANGELOG.md").replace(/\r\n/g, "\n");
  assert.doesNotMatch(fromTitle, /## Belum dirilis/);
  assert.equal(fromTitle, "# Changelog\n\n## 0.7.0\n- Fitur baru\n\n## 0.6.17\n- Versi awal.\n");

  // Mode --rotate-changelog memindahkan Belum dirilis secara langsung untuk publish-release.sh.
  write("CHANGELOG.md", "# Changelog\n\n## Belum dirilis\n- Catatan rilis 0.7.0.\n\n## 0.6.17\n- Versi awal.\n");
  execFileSync(process.execPath, ["scripts/build-version.js", "--rotate-changelog", "0.7.0"], {
    cwd: repo, stdio: "pipe",
  });
  assert.equal(
    read("CHANGELOG.md").replace(/\r\n/g, "\n"),
    "# Changelog\n\n## 0.7.0\n- Catatan rilis 0.7.0.\n\n## 0.6.17\n- Versi awal.\n",
  );
});

test("versi berjangkar pada tag rilis terakhir dan menghormati [skip release]", (t) => {
  const repo = mkdtempSync(join(tmpdir(), "jarvis-build-tag-anchor-"));
  t.after(() => rmSync(repo, { recursive: true, force: true }));
  const git = (...args) => execFileSync("git", args, { cwd: repo, encoding: "utf8", stdio: "pipe" }).trim();
  const write = (file, content) => writeFileSync(join(repo, file), content);
  const output = join(repo, ".git", "version-output");
  const build = (ref = "refs/heads/main") => {
    writeFileSync(output, "");
    execFileSync(process.execPath, ["scripts/build-version.js"], {
      cwd: repo, env: { ...process.env, GITHUB_REF: ref, GITHUB_OUTPUT: output }, stdio: "pipe",
    });
    git("restore", "--", "package.json", "src-tauri", "CHANGELOG.md");
    return readFileSync(output, "utf8").trim();
  };

  git("init", "-b", "main");
  git("config", "user.name", "Jarvis CI");
  git("config", "user.email", "ci@example.invalid");
  for (const dir of ["scripts", "src-tauri"]) mkdirSync(join(repo, dir));
  write("package.json", '{"version":"0.6.16"}\n');
  write("src-tauri/tauri.conf.json", '{"version":"0.6.16"}\n');
  write("src-tauri/Cargo.toml", '[package]\nversion = "0.6.16"\n');
  write("src-tauri/Cargo.lock", '[[package]]\nname = "gogojarvis"\nversion = "0.6.16"\n');
  write("CHANGELOG.md", "# Changelog\n\n## 0.7.0\n- Rilis besar.\n");
  copyFileSync(join(__dirname, "build-version.js"), join(repo, "scripts", "build-version.js"));
  git("add", ".");
  git("commit", "-m", "Rilis 0.7.0");
  git("tag", "v0.7.0");

  // Build ulang commit yang sudah punya tag selalu memakai versi tag-nya.
  assert.equal(build(), "version=0.7.0");

  // Commit dengan [skip release] tidak menaikkan versi.
  write("app.txt", "refactor internal\n");
  git("add", "app.txt");
  git("commit", "-m", "Rapikan struktur [skip release]");
  assert.equal(build(), "version=0.7.0\nrelease=false");

  // Commit biasa naik patch dari 0.7.0 -> 0.7.1.
  write("app.txt", "perbaikan bug\n");
  git("add", "app.txt");
  git("commit", "-m", "Perbaiki bug mic");
  assert.equal(build(), "version=0.7.1");

  // Commit [minor] naik ke 0.8.0.
  write("app.txt", "fitur v2\n");
  git("add", "app.txt");
  git("commit", "-m", "[minor] Tambah WakeWord v2");
  assert.equal(build(), "version=0.8.0");

  // Tag pra-rilis (v0.9.0-beta.1) bukan tag rilis: pencarian tetap berjangkar pada v0.7.0.
  git("tag", "v0.9.0-beta.1");
  write("app.txt", "patch setelah beta\n");
  git("add", "app.txt");
  git("commit", "-m", "Perbaiki setelah beta");
  assert.equal(build(), "version=0.8.1");

  // [skip release] sesudah commit yang menaikkan versi (saat rilis baru belum bertag) tetap merilis versi gabungan.
  write("app.txt", "rapikan lagi\n");
  git("add", "app.txt");
  git("commit", "-m", "Rapikan lagi [skip release]");
  assert.equal(build(), "version=0.8.1");

  // Setelah v0.8.1 bertag, commit [skip release] atau Conventional Commits bekerja sesuai standar.
  git("tag", "v0.8.1");
  write("app.txt", "skip setelah rilis\n");
  git("add", "app.txt");
  git("commit", "-m", "Rapikan lagi [skip release]");
  assert.equal(build(), "version=0.8.1\nrelease=false");

  write("app.txt", "fix whatsapp\n");
  git("add", "app.txt");
  git("commit", "-m", "fix(whatsapp): perbaikan fokus WebView2");
  assert.equal(build(), "version=0.8.2");

  write("app.txt", "fitur baru tanpa tag [minor]\n");
  git("add", "app.txt");
  git("commit", "-m", "feat(voice): dukungan wake word baru");
  assert.equal(build(), "version=0.9.0");

  write("app.txt", "breaking change\n");
  git("add", "app.txt");
  git("commit", "-m", "feat!: ubah format config");
  assert.equal(build(), "version=1.0.0");
});

test("daftar pengecualian build-version.js sinkron dengan paths-ignore di ci.yml", () => {
  const { IGNORED_PATHS } = require("./build-version.js");
  const ci = readFileSync(join(__dirname, "..", ".github", "workflows", "ci.yml"), "utf8");
  const block = ci.match(/paths-ignore:\r?\n((?:[ \t]+-[ \t]+"[^"]+"\r?\n)+)/);
  assert.ok(block, "paths-ignore harus ada di .github/workflows/ci.yml");
  const ciPaths = [...block[1].matchAll(/"([^"]+)"/g)].map((m) => m[1]);
  assert.deepEqual(IGNORED_PATHS, ciPaths);
});
