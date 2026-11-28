// Ambil catatan satu versi dari CHANGELOG.md untuk catatan rilis GitHub.
// Pemakaian: node scripts/changelog-notes.js 0.6.10 > notes.md
const fs = require("fs");
const path = require("path");

const version = process.argv[2];
const text = fs.readFileSync(path.join(__dirname, "..", "CHANGELOG.md"), "utf8");
const lines = text.split(/\r?\n/);
const start = lines.findIndex((l) => l.trim() === `## ${version}`);
if (start < 0) process.exit(0);
const rest = lines.slice(start + 1);
const end = rest.findIndex((l) => l.startsWith("## "));
process.stdout.write(rest.slice(0, end < 0 ? undefined : end).join("\n").trim() + "\n");
