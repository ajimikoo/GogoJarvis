// Tema tampilan: "system" (ikut Windows), "light", atau "dark". Dimuat di <head> supaya pilihan
// tersimpan terpasang sebelum halaman digambar (tanpa kedip), lalu disinkronkan dari setelan.
(function (root) {
  const KEY = "gogojarvis.theme";
  function normalize(theme) {
    return theme === "light" || theme === "dark" ? theme : "system";
  }
  function apply(theme) {
    const value = normalize(theme);
    const dataset = root.document.documentElement.dataset;
    if (value === "system") delete dataset.theme;
    else dataset.theme = value;
    try { root.localStorage.setItem(KEY, value); } catch (_) { /* penyimpanan bisa dimatikan */ }
    return value;
  }
  let saved = "system";
  try { saved = root.localStorage.getItem(KEY) ?? "system"; } catch (_) { /* abaikan */ }
  apply(saved);
  root.GogoTheme = { apply, normalize };
})(typeof window !== "undefined" ? window : globalThis);
