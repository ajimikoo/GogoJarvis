const { test } = require("node:test");
const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");

const root = path.join(__dirname, "..");
const PAGES = [
  "ui/settings/index.html",
  "ui/welcome/index.html",
];

function stripTags(html) {
  return html.replace(/<svg\b[\s\S]*?<\/svg>/gi, "").replace(/<[^>]+>/g, "").trim();
}

for (const rel of PAGES) {
  const html = readFileSync(path.join(root, rel), "utf8");

  test(`${rel}: declares lang, title, main landmark, and h1`, () => {
    assert.match(html, /<html[^>]*\blang="[a-z-]+"/i);
    assert.match(html, /<title>[^<]+<\/title>/i);
    assert.match(html, /<main\b/i);
    assert.match(html, /<h1\b[^>]*>[\s\S]*?<\/h1>/i);
  });

  test(`${rel}: switches and composite groups have ARIA roles and names`, () => {
    for (const m of html.matchAll(/<button\b([^>]*)>([\s\S]*?)<\/button>/gi)) {
      const attrs = m[1];
      const text = stripTags(m[2]);
      if (/\brole="switch"/i.test(attrs)) {
        assert.match(attrs, /\baria-checked="(?:true|false)"/i, `switch missing aria-checked: ${attrs}`);
        assert.match(attrs, /\baria-label(?:ledby)?="[^"]+"/i, `switch missing accessible name: ${attrs}`);
      } else if (!text) {
        assert.match(attrs, /\baria-label(?:ledby)?="[^"]+"/i, `icon button missing accessible name: ${attrs}`);
      }
    }
    for (const m of html.matchAll(/<([a-z0-9]+)\b([^>]*\brole="(?:group|radiogroup|tablist)"[^>]*)>/gi)) {
      assert.match(m[2], /\baria-label(?:ledby)?="[^"]+"/i, `${m[1]} role missing accessible name: ${m[2]}`);
    }
  });

  test(`${rel}: form controls and images have accessible labels or alt`, () => {
    const labeled = new Set([...html.matchAll(/<label\b[^>]*\bfor="([^"]+)"/gi)].map((m) => m[1]));
    for (const m of html.matchAll(/<(input|select|textarea)\b([^>]*)>/gi)) {
      const attrs = m[2];
      const id = attrs.match(/\bid="([^"]+)"/i)?.[1];
      const hasAria = /\baria-label(?:ledby)?="[^"]+"/i.test(attrs);
      assert.ok(hasAria || (id && labeled.has(id)), `unlabeled ${m[1]}: ${attrs}`);
    }
    for (const m of html.matchAll(/<img\b([^>]*)>/gi)) {
      assert.match(m[1], /\balt="[^"]*"/i, `img missing alt: ${m[1]}`);
    }
    assert.equal(html.match(/\btabindex="[1-9]\d*"/gi), null, "positive tabindex breaks natural focus order");
  });
}

test("UI stylesheets preserve focus indicators and reduced-motion rules", () => {
  const settingsCss = readFileSync(path.join(root, "ui/settings/settings.css"), "utf8");
  const welcomeCss = readFileSync(path.join(root, "ui/welcome/welcome.css"), "utf8");
  const tokensCss = readFileSync(path.join(root, "ui/shared/tokens.css"), "utf8");
  assert.match(settingsCss, /:focus-visible\b/);
  assert.match(welcomeCss, /:focus-visible\b/);
  assert.match(tokensCss, /prefers-reduced-motion:\s*reduce/);
  assert.match(welcomeCss, /prefers-reduced-motion:\s*reduce/);
});
