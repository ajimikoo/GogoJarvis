// Tema tampilan: "system" (ikut Windows), "light", atau "dark", serta status Reduce Motion.
// Dimuat di <head> supaya pilihan tersimpan terpasang sebelum halaman digambar (tanpa kedip).
(function (root) {
  const KEY = "gogojarvis.theme";
  const MOTION_KEY = "gogojarvis.reduce_motion";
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
  function applyMotion(reduceMotion) {
    const reduce = Boolean(reduceMotion);
    root.document.documentElement.dataset.motion = reduce ? "reduce" : "on";
    try { root.localStorage.setItem(MOTION_KEY, reduce ? "1" : "0"); } catch (_) { /* penyimpanan bisa dimatikan */ }
    return reduce;
  }
  let saved = "system";
  let savedMotion = false;
  try {
    saved = root.localStorage.getItem(KEY) ?? "system";
    savedMotion = root.localStorage.getItem(MOTION_KEY) === "1";
  } catch (_) { /* abaikan */ }
  apply(saved);
  applyMotion(savedMotion);
  root.GogoTheme = { apply, applyMotion, normalize };
})(typeof window !== "undefined" ? window : globalThis);
