const { test } = require("node:test");
const assert = require("node:assert/strict");
const { translate } = require("../ui/shared/i18n.js");
const { en, id } = require("../ui/shared/translations.json");

test("English and Indonesian keep the same nonempty keys and placeholders", () => {
  assert.deepEqual(Object.keys(en).sort(), Object.keys(id).sort());
  const slots = (text) => [...text.matchAll(/\{([a-z_]+)\}/g)].map((m) => m[1]).sort();
  for (const [key, text] of Object.entries(en)) {
    assert.ok(text.trim() && id[key].trim(), key);
    assert.deepEqual(slots(text), slots(id[key]), key);
  }
  assert.equal(translate({ en, id }, "id", "unknown_label"), "unknown_label");
  assert.equal(translate({ en, id }, "en", "setup_voice_model", { model: "tiny" }), "Speech recognition (tiny)");
});
