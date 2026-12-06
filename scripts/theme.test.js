// theme.js dimuat di <head>; kalau error di sini, tema tidak pernah terpasang.
const test = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const SOURCE = fs.readFileSync(path.join(__dirname, "..", "ui", "shared", "theme.js"), "utf8");

function load(saved) {
  const store = new Map(saved === undefined ? [] : [["gogojarvis.theme", saved]]);
  const root = {
    // Mirip browser: `window` tidak punya documentElement, hanya `window.document`.
    document: { documentElement: { dataset: {} } },
    localStorage: { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, v) },
  };
  root.window = root;
  vm.runInNewContext(SOURCE, root);
  return { root, store, dataset: root.document.documentElement.dataset };
}

test("tema tersimpan dipasang saat dimuat", () => {
  assert.strictEqual(load("dark").dataset.theme, "dark");
  assert.strictEqual(load("light").dataset.theme, "light");
});

test("tanpa pilihan, atau 'system', atribut data-theme dilepas", () => {
  assert.strictEqual(load().dataset.theme, undefined);
  const { root, dataset } = load("dark");
  assert.strictEqual(root.GogoTheme.apply("system"), "system");
  assert.strictEqual(dataset.theme, undefined);
});

test("nilai tidak dikenal jatuh ke system dan pilihan disimpan", () => {
  const { root, store, dataset } = load("light");
  assert.strictEqual(root.GogoTheme.apply("neon"), "system");
  assert.strictEqual(dataset.theme, undefined);
  assert.strictEqual(store.get("gogojarvis.theme"), "system");
  root.GogoTheme.apply("dark");
  assert.strictEqual(store.get("gogojarvis.theme"), "dark");
});
