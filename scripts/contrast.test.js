const { test } = require("node:test");
const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");

// Kontras WCAG AA untuk token warna di kedua tema (Terang dan Gelap), termasuk saat dipaksa
// lewat data-theme dan saat mengikuti Windows.
const css = readFileSync(path.join(__dirname, "..", "ui", "shared", "tokens.css"), "utf8");

function block(selector) {
  const start = css.indexOf(selector);
  assert.ok(start >= 0, `blok ${selector} tidak ada di tokens.css`);
  const open = css.indexOf("{", start);
  const close = css.indexOf("}", open);
  return css.slice(open + 1, close);
}
function vars(text) {
  return Object.fromEntries([...text.matchAll(/--([a-z0-9-]+):\s*(#[0-9a-f]{3,8})\s*;/gi)].map((m) => [m[1], m[2].toLowerCase()]));
}
const light = vars(block(":root {"));
const dark = vars(block(':root[data-theme="dark"]'));
const darkAuto = vars(block(':root:not([data-theme="light"])'));

function rgba(hex) {
  let h = hex.slice(1);
  if (h.length <= 4) h = [...h].map((c) => c + c).join("");
  const n = (i) => parseInt(h.slice(i, i + 2), 16);
  return { r: n(0), g: n(2), b: n(4), a: h.length === 8 ? n(6) / 255 : 1 };
}
function over(fg, bg) {
  const f = rgba(fg), b = rgba(bg);
  const mix = (x, y) => Math.round(x * f.a + y * (1 - f.a));
  return { r: mix(f.r, b.r), g: mix(f.g, b.g), b: mix(f.b, b.b), a: 1 };
}
function luminance({ r, g, b }) {
  const lin = (v) => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; };
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}
function ratio(fgHex, bgHex, under) {
  const bg = rgba(bgHex).a < 1 ? over(bgHex, under) : rgba(bgHex);
  const fg = rgba(fgHex).a < 1 ? over(fgHex, rgb(bg)) : rgba(fgHex);
  const [a, b] = [luminance(fg), luminance(bg)].sort((x, y) => y - x);
  return (a + 0.05) / (b + 0.05);
}
const rgb = ({ r, g, b }) => `#${[r, g, b].map((v) => v.toString(16).padStart(2, "0")).join("")}`;

// [teks, latar, minimum]. 4.5 untuk teks normal, 3 untuk teks besar atau komponen UI.
const pairs = [
  ["text-1", "bg-body", 4.5], ["text-1", "bg-surface", 4.5], ["text-1", "bg-card", 4.5], ["text-1", "bg-muted", 4.5],
  ["text-2", "bg-body", 4.5], ["text-2", "bg-surface", 4.5], ["text-2", "bg-card", 4.5], ["text-2", "bg-muted", 4.5],
  ["text-3", "bg-surface", 4.5], ["text-3", "bg-card", 4.5], ["text-3", "bg-body", 4.5],
  ["on-accent", "accent", 4.5], ["accent", "bg-surface", 4.5], ["accent", "bg-card", 4.5],
  ["on-error", "error", 4.5], ["error", "bg-surface", 4.5], ["error", "bg-card", 4.5],
  ["success", "bg-surface", 4.5], ["info", "bg-surface", 4.5],
  ["chg-new-fg", "chg-new-bg", 4.5], ["chg-fix-fg", "chg-fix-bg", 4.5], ["chg-bug-fg", "chg-bug-bg", 4.5],
  ["text-1", "chg-code-bg", 4.5], ["border-strong", "bg-card", 1.2],
];

for (const [name, theme] of [["Terang", light], ["Gelap", dark]]) {
  test(`tema ${name}: kontras token memenuhi WCAG AA`, () => {
    const failures = [];
    for (const [fg, bg, min] of pairs) {
      assert.ok(theme[fg] && theme[bg], `token ${fg} atau ${bg} hilang di tema ${name}`);
      const under = theme["bg-card"];
      const value = ratio(theme[fg], theme[bg], under);
      if (value < min) failures.push(`${fg} di atas ${bg}: ${value.toFixed(2)} < ${min}`);
    }
    assert.deepEqual(failures, []);
  });
}

test("tema Gelap otomatis (ikut Windows) sama dengan Gelap paksa", () => {
  const { ["color-scheme"]: _a, ...a } = darkAuto;
  assert.deepEqual(darkAuto, dark);
  assert.deepEqual(Object.keys(light).sort(), Object.keys(dark).sort());
});
