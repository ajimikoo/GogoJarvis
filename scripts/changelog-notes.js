// Ambil catatan satu versi dari CHANGELOG.md untuk catatan rilis GitHub.
// Pemakaian: node scripts/changelog-notes.js 0.11.1 > notes.md
const fs = require("fs");
const path = require("path");

function compareSemver(a, b) {
  const pa = a.split(".").map(Number);
  const pb = b.split(".").map(Number);
  for (let i = 0; i < 3; i++) {
    if (pa[i] !== pb[i]) return pa[i] - pb[i];
  }
  return 0;
}

function section(lines, heading) {
  const start = lines.findIndex((l) => l.trim() === heading);
  if (start < 0) return null;
  const rest = lines.slice(start + 1);
  const end = rest.findIndex((l) => l.startsWith("## "));
  return rest.slice(0, end < 0 ? undefined : end).join("\n").trim();
}

function sectionsInRange(lines, afterVersion, targetVersion) {
  if (!afterVersion || !/^\d+\.\d+\.\d+$/.test(afterVersion) || !/^\d+\.\d+\.\d+$/.test(targetVersion)) {
    return section(lines, `## ${targetVersion}`) ?? "";
  }
  const matched = [];
  for (const line of lines) {
    const m = line.trim().match(/^## (\d+\.\d+\.\d+)$/);
    if (!m) continue;
    const ver = m[1];
    if (compareSemver(ver, afterVersion) > 0 && compareSemver(ver, targetVersion) <= 0) {
      const body = section(lines, `## ${ver}`);
      if (body) matched.push({ ver, body });
    }
  }
  if (!matched.length) return "";
  if (matched.length === 1 && matched[0].ver === targetVersion) {
    return matched[0].body;
  }
  return matched
    .sort((a, b) => compareSemver(b.ver, a.ver))
    .map(({ ver, body }) => `## ${ver}\n${body}`)
    .join("\n\n");
}

const version = process.argv[2];
const afterVersion = process.argv[3] || "";
const text = fs.readFileSync(path.join(__dirname, "..", "CHANGELOG.md"), "utf8");
const lines = text.split(/\r?\n/);
const notes = sectionsInRange(lines, afterVersion, version);
if (!notes) process.exit(0);
process.stdout.write(notes + "\n");
