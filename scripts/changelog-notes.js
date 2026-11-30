// Ambil catatan satu versi dari CHANGELOG.md untuk catatan rilis GitHub.
// Pemakaian: node scripts/changelog-notes.js 0.11.1 > notes.md
const fs = require("fs");
const path = require("path");

function section(lines, heading) {
  const start = lines.findIndex((l) => l.trim() === heading);
  if (start < 0) return null;
  const rest = lines.slice(start + 1);
  const end = rest.findIndex((l) => l.startsWith("## "));
  return rest.slice(0, end < 0 ? undefined : end).join("\n").trim();
}

const version = process.argv[2];
const text = fs.readFileSync(path.join(__dirname, "..", "CHANGELOG.md"), "utf8");
const lines = text.split(/\r?\n/);
const notes = section(lines, `## ${version}`) ?? "";
if (!notes) process.exit(0);
process.stdout.write(notes + "\n");
