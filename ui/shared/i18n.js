function translate(catalog, language, key, values = {}) {
  const lookup = (table) => table && Object.hasOwn(table, key) ? table[key] : undefined;
  const template = lookup(catalog[language]) ?? lookup(catalog.en) ?? key;
  return template.replace(/\{([a-z_]+)\}/g, (token, slot) =>
    Object.hasOwn(values, slot) ? String(values[slot]) : token);
}

if (typeof module !== "undefined") module.exports = { translate };
