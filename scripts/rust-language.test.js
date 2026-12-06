// Menjaga agar teks antarmuka berbahasa Indonesia tidak bertambah di kode Rust.
// Teks yang tampil ke pengguna harus lewat ui/shared/translations.json
// (i18n::tr / i18n::trf / i18n::text). Ini ratchet per file: angka di BASELINE
// hanya boleh turun. Saat kamu memindahkan teks ke kamus, turunkan angkanya.
// File i18n.rs, komentar, dan item #[cfg(test)] tidak dihitung.
const test = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");

const SRC = path.join(__dirname, "..", "src-tauri", "src");

// Kata yang hampir pasti berarti teks antarmuka, bukan kata kunci perintah suara.
const WORDS = [
  "Pengenalan", "Mengunduh", "Memuat", "Menyimpan", "Gagal", "Nanti", "Sedang",
  "Belum", "Tidak", "Silakan", "Berhasil", "Selesai", "Dibatalkan", "Mikrofon",
  "Pengaturan", "Tersedia", "Menyalakan", "Mematikan", "Mendengarkan",
];
const WORD_RE = new RegExp(`\\b(${WORDS.join("|")})\\b`);

// Per file: jumlah string literal berisi kata di atas (di luar tes). Hanya boleh turun.
const BASELINE = {
  "assistant.rs": 1,
  "brain.rs": 1,
  "briefing.rs": 4,
  "ear/capture.rs": 1,
  "ear/cloud.rs": 2,
  "hands/calc.rs": 2,
  "hands/chat_ui.rs": 13,
  "hands/close.rs": 3,
  "hands/mod.rs": 11,
  "hands/music.rs": 2,
  "hands/system.rs": 6,
  "notifications.rs": 1,
  "shelf.rs": 1,
};

function walk(dir) {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const p = path.join(dir, e.name);
    return e.isDirectory() ? walk(p) : p.endsWith(".rs") ? [p] : [];
  });
}

function stripComments(src) {
  let out = "";
  let i = 0;
  while (i < src.length) {
    const c = src[i];
    if (c === '"') {
      let j = i + 1;
      while (j < src.length && src[j] !== '"') j += src[j] === "\\" ? 2 : 1;
      out += src.slice(i, j + 1);
      i = j + 1;
    } else if (c === "/" && src[i + 1] === "/") {
      while (i < src.length && src[i] !== "\n") i++;
    } else if (c === "/" && src[i + 1] === "*") {
      const end = src.indexOf("*/", i + 2);
      i = end < 0 ? src.length : end + 2;
    } else {
      out += c;
      i++;
    }
  }
  return out;
}

// Hapus item yang diberi #[cfg(test)] (modul atau fungsi pembantu) dan lanjutkan memindai
// kode produksi sesudahnya. Tanda kurung kurawal dihitung di luar string literal.
function withoutTestItems(code) {
  const marker = /#\[cfg\(test\)\]/g;
  let out = "";
  let last = 0;
  let m;
  while ((m = marker.exec(code))) {
    if (m.index < last) continue;
    out += code.slice(last, m.index);
    let i = m.index + m[0].length;
    let depth = 0;
    let opened = false;
    for (; i < code.length; i++) {
      const c = code[i];
      if (c === '"') {
        i++;
        while (i < code.length && code[i] !== '"') i += code[i] === "\\" ? 2 : 1;
      } else if (c === "{") {
        depth++;
        opened = true;
      } else if (c === "}") {
        depth--;
        if (opened && depth === 0) { i++; break; }
      } else if (c === ";" && !opened) {
        i++; // item tanpa badan, mis. `use`
        break;
      }
    }
    last = i;
    marker.lastIndex = i;
  }
  return out + code.slice(last);
}

function literals(src) {
  const code = withoutTestItems(stripComments(src));
  const found = [];
  const re = /"((?:[^"\\]|\\.)*)"/gs;
  let m;
  while ((m = re.exec(code))) if (WORD_RE.test(m[1])) found.push(m[1]);
  return found;
}

function scan() {
  const counts = {};
  for (const file of walk(SRC)) {
    const rel = path.relative(SRC, file).split(path.sep).join("/");
    if (rel === "i18n.rs") continue;
    const n = literals(fs.readFileSync(file, "utf8")).length;
    if (n > 0) counts[rel] = n;
  }
  return counts;
}

test("pemindai hanya melewati item #[cfg(test)], bukan kode produksi sesudahnya", () => {
  const src = `
    fn a() { let _ = "Gagal membuka"; }
    #[cfg(test)]
    fn helper() { let _ = "Gagal di tes {"; }
    fn b() { let _ = "Tidak ada"; }
    #[cfg(test)]
    mod tests { fn t() { let _ = "Belum siap"; } }
  `;
  assert.deepStrictEqual(literals(src), ["Gagal membuka", "Tidak ada"]);
});

test("teks Indonesia di Rust tidak bertambah (ratchet per file)", () => {
  const counts = scan();
  const problems = [];
  for (const [file, n] of Object.entries(counts)) {
    const allowed = BASELINE[file] ?? 0;
    if (n > allowed) {
      problems.push(`${file}: ${n} teks berbahasa Indonesia, batas ${allowed}. Pindahkan ke ui/shared/translations.json lalu panggil i18n::tr.`);
    }
  }
  assert.deepStrictEqual(problems, []);
});

test("BASELINE tidak lebih longgar dari kenyataan", () => {
  const counts = scan();
  const stale = [];
  for (const [file, allowed] of Object.entries(BASELINE)) {
    const n = counts[file] ?? 0;
    if (n < allowed) stale.push(`${file}: sekarang ${n}, BASELINE masih ${allowed}. Turunkan angkanya.`);
  }
  assert.deepStrictEqual(stale, []);
});

if (process.env.PRINT_RUST_BASELINE) console.log(JSON.stringify(scan(), null, 2));
