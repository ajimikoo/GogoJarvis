const { test } = require("node:test");
const assert = require("node:assert/strict");
const { readdirSync, readFileSync } = require("node:fs");
const path = require("node:path");

const ui = path.join(__dirname, "..", "ui");
// Update this number downward as existing colors move to tokens.css.
const BASELINE = 17;
const excluded = new Set(["shared/tokens.css"]);
const literals = /#[0-9a-f]{8}\b|#[0-9a-f]{6}\b|#[0-9a-f]{3}\b|\b(?:rgba?|hsla?)\(/gi;

function scan(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const file = path.join(dir, entry.name);
    if (entry.isDirectory()) return scan(file);
    if (!/\.(?:html|css|js)$/.test(entry.name)) return [];
    const relative = path.relative(ui, file).split(path.sep).join("/");
    if (excluded.has(relative)) return [];
    const count = (readFileSync(file, "utf8").match(literals) ?? []).length;
    return count ? [[relative, count]] : [];
  });
}

test("raw UI color literals do not exceed the baseline", () => {
  const files = scan(ui);
  const total = files.reduce((sum, [, count]) => sum + count, 0);
  assert.ok(total <= BASELINE, `Found ${total} raw colors (baseline ${BASELINE}): ${JSON.stringify(files)}`);
});
