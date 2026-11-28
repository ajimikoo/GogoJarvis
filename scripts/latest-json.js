// Membuat latest.json untuk updater Tauri dari hasil build (dipanggil CI).
// Pemakaian: node scripts/latest-json.js <pemilik/repo>
const fs = require("fs");
const path = require("path");

const repo = process.argv[2];
const root = path.join(__dirname, "..");
const version = require(path.join(root, "src-tauri", "tauri.conf.json")).version;
const bundle = path.join(root, "src-tauri", "target", "release", "bundle");
const base = `https://github.com/${repo}/releases/download/v${version}`;

function entry(dir, ext) {
  const folder = path.join(bundle, dir);
  const file = fs.readdirSync(folder).find((f) => f.endsWith(ext));
  if (!file) return null;
  const sig = path.join(folder, `${file}.sig`);
  if (!fs.existsSync(sig)) return null;
  return {
    signature: fs.readFileSync(sig, "utf8").trim(),
    url: `${base}/${encodeURIComponent(file)}`,
  };
}

const nsis = entry("nsis", ".exe");
const msi = entry("msi", ".msi");
const platforms = {};
if (nsis) {
  platforms["windows-x86_64"] = nsis;
  platforms["windows-x86_64-nsis"] = nsis;
}
if (msi) platforms["windows-x86_64-msi"] = msi;

console.log(
  JSON.stringify(
    {
      version,
      notes: `Jarvis v${version}`,
      pub_date: new Date().toISOString(),
      platforms,
    },
    null,
    2,
  ),
);
