// Kamus bersama untuk jendela Pengaturan. Sumber teks: translations.json (juga dipakai Rust).
//
// Elemen statis memakai atribut:
//   data-i18n="kunci"             isi teks
//   data-i18n-placeholder / -aria / -title    atribut placeholder, aria-label, title
//   data-i18n-label / -group / -cat           data-label, data-group-title, data-cat (pencarian setelan)
// Teks dinamis memanggil t("kunci", { slot: nilai }). Kunci yang tidak ada jatuh ke teks English,
// lalu ke nama kuncinya sendiri, supaya layar tidak pernah kosong.

function translate(catalog, language, key, values = {}) {
  const lookup = (table) => table && Object.hasOwn(table, key) ? table[key] : undefined;
  const template = lookup(catalog[language]) ?? lookup(catalog.en) ?? key;
  return template.replace(/\{([a-z_]+)\}/g, (token, slot) =>
    Object.hasOwn(values, slot) ? String(values[slot]) : token);
}

const I18N_ATTRIBUTES = [
  ["data-i18n-placeholder", (el, text) => { el.placeholder = text; }],
  ["data-i18n-aria", (el, text) => el.setAttribute("aria-label", text)],
  ["data-i18n-title", (el, text) => el.setAttribute("title", text)],
  ["data-i18n-label", (el, text) => { el.dataset.label = text; }],
  ["data-i18n-group", (el, text) => { el.dataset.groupTitle = text; }],
  ["data-i18n-cat", (el, text) => { el.dataset.cat = text; }],
];

function createI18n(catalog, language = "en") {
  const state = { catalog, language: catalog[language] ? language : "en" };
  const t = (key, values) => translate(state.catalog, state.language, key, values);
  const other = () => (state.language === "en" ? "id" : "en");
  return {
    get language() { return state.language; },
    t,
    setLanguage(next) {
      state.language = state.catalog[next] ? next : "en";
      return state.language;
    },
    /** Isi ulang semua elemen bertanda data-i18n* di bawah `root`. */
    apply(root = document) {
      if (root.documentElement) root.documentElement.lang = state.language;
      for (const el of root.querySelectorAll("[data-i18n]")) el.textContent = t(el.getAttribute("data-i18n"));
      for (const [attr, set] of I18N_ATTRIBUTES) {
        for (const el of root.querySelectorAll(`[${attr}]`)) set(el, t(el.getAttribute(attr)));
      }
    },
    /** Teks `el` (dan isinya, kecuali `deep` false) dalam bahasa lain, supaya pencarian setelan tetap cocok lintas bahasa. */
    alternateText(el, deep = true) {
      const parts = [];
      const add = (node) => {
        for (const attr of ["data-i18n", ...I18N_ATTRIBUTES.map(([name]) => name)]) {
          const key = node.getAttribute?.(attr);
          if (key) parts.push(translate(state.catalog, other(), key));
        }
      };
      add(el);
      if (deep) for (const node of el.querySelectorAll("*")) add(node);
      return parts.join(" ");
    },
  };
}

if (typeof module !== "undefined") module.exports = { translate, createI18n };
