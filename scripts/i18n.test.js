const { test } = require("node:test");
const assert = require("node:assert/strict");
const { readFileSync, readdirSync } = require("node:fs");
const path = require("node:path");
const { translate, createI18n } = require("../ui/shared/i18n.js");
const catalog = require("../ui/shared/translations.json");
const { en, id } = catalog;

const slots = (text) => [...text.matchAll(/\{([a-z_]+)\}/g)].map((m) => m[1]).sort();

test("English and Indonesian keep the same nonempty keys and placeholders", () => {
  assert.deepEqual(Object.keys(en).sort(), Object.keys(id).sort());
  for (const [key, text] of Object.entries(en)) {
    assert.ok(text.trim() && id[key].trim(), key);
    assert.deepEqual(slots(text), slots(id[key]), key);
  }
});

test("missing keys fall back to English and then to the key itself", () => {
  assert.equal(translate(catalog, "id", "unknown_label"), "unknown_label");
  assert.equal(translate(catalog, "en", "setup_voice_model", { model: "tiny" }), "Speech recognition (tiny)");
  assert.equal(translate({ en: { only_en: "Hello" }, id: {} }, "id", "only_en"), "Hello");
  assert.equal(translate(catalog, "id", "setup_voice_model"), "Pengenalan suara ({model})");
});

test("new strings contain no em dash", () => {
  for (const [lang, table] of Object.entries(catalog)) {
    for (const [key, text] of Object.entries(table)) assert.ok(!text.includes("—"), `${lang}.${key}`);
  }
});

test("every key used by the Settings page exists in both languages", () => {
  const ui = path.join(__dirname, "..", "ui", "settings");
  const html = readFileSync(path.join(ui, "index.html"), "utf8");
  const js = readFileSync(path.join(ui, "settings.js"), "utf8");
  const used = new Set();
  for (const m of html.matchAll(/data-i18n(?:-[a-z]+)?="([^"]+)"/g)) used.add(m[1]);
  for (const m of js.matchAll(/\btx\("([^"]+)"/g)) used.add(m[1]);
  for (const m of js.matchAll(/"(js_[a-z0-9_]+)"/g)) used.add(m[1]);
  assert.ok(used.size > 200);
  const missing = [...used].filter((key) => !Object.hasOwn(en, key) || !Object.hasOwn(id, key));
  assert.deepEqual(missing, []);
});

test("Settings keys used by Rust exist (backend keys are not dead)", () => {
  const src = path.join(__dirname, "..", "src-tauri", "src");
  const files = [];
  (function walk(dir) {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const file = path.join(dir, entry.name);
      if (entry.isDirectory()) walk(file);
      else if (file.endsWith(".rs")) files.push(file);
    }
  })(src);
  const used = new Set();
  for (const file of files) {
    const text = readFileSync(file, "utf8");
    for (const m of text.matchAll(/i18n::(?:tr|trf|text|fill)\(\s*(?:[^"(),]+,\s*)?"([a-z0-9_]+)"/g)) used.add(m[1]);
  }
  assert.ok(used.size > 40);
  assert.deepEqual([...used].filter((key) => !Object.hasOwn(en, key) || !Object.hasOwn(id, key)), []);
});

function fakeDocument(elements) {
  return {
    documentElement: { lang: "" },
    querySelectorAll(selector) {
      const attr = selector.slice(1, -1);
      return elements.filter((el) => el.attrs[attr] !== undefined);
    },
  };
}
function fakeElement(attrs) {
  return {
    attrs,
    dataset: {},
    textContent: "",
    placeholder: "",
    getAttribute(name) { return this.attrs[name]; },
    setAttribute(name, value) { this.attrs[`set:${name}`] = value; },
  };
}

test("apply fills text, placeholders, and search labels, and switches live", () => {
  const text = fakeElement({ "data-i18n": "island_later" });
  const field = fakeElement({ "data-i18n-placeholder": "island_install" });
  const panel = fakeElement({ "data-i18n-label": "island_focus" });
  const doc = fakeDocument([text, field, panel]);
  const i18n = createI18n(catalog, "en");
  i18n.apply(doc);
  assert.deepEqual([text.textContent, field.placeholder, panel.dataset.label, doc.documentElement.lang], ["Later", "Install", "Focus", "en"]);
  i18n.setLanguage("id");
  i18n.apply(doc);
  assert.deepEqual([text.textContent, field.placeholder, panel.dataset.label, doc.documentElement.lang], ["Nanti", "Pasang", "Fokus", "id"]);
  assert.match(i18n.alternateText(Object.assign(text, { querySelectorAll: () => [] })), /Later/);
});

test("CHANGELOG.en.md lists the same versions as CHANGELOG.md", () => {
  const root = path.join(__dirname, "..");
  const versions = (file) => [...readFileSync(path.join(root, file), "utf8").matchAll(/^## (\d+\.\d+\.\d+)\s*$/gm)].map((m) => m[1]);
  assert.deepEqual(versions("CHANGELOG.en.md"), versions("CHANGELOG.md"));
});
