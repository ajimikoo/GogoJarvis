// Ambil catatan satu versi dari CHANGELOG.md untuk catatan rilis GitHub.
// Dengan --unreleased, heading versi yang belum ada diganti isi "## Belum dirilis".
// Pemakaian: node scripts/changelog-notes.js 0.6.10 [--unreleased] > notes.md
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
const allowUnreleased = process.argv.includes("--unreleased");
const text = fs.readFileSync(path.join(__dirname, "..", "CHANGELOG.md"), "utf8");
const lines = text.split(/\r?\n/);
const versionNotes = section(lines, `## ${version}`);
// Pakai "## Belum dirilis" hanya bila heading versi belum ada, bukan bila heading versi sengaja kosong.
const notes = versionNotes !== null
  ? versionNotes
  : (allowUnreleased ? (section(lines, "## Belum dirilis") ?? "") : "");
if (!notes) process.exit(0);
process.stdout.write(notes + "\n");
