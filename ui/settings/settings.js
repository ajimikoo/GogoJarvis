const { invoke } = window.__TAURI__.core;
const $ = (id) => document.getElementById(id);

let settings = null;
let toastTimer;

function toast(text, isError = false) {
  const t = $("toast");
  t.textContent = text;
  t.classList.toggle("error", isError);
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (t.hidden = true), isError ? 5000 : 1600);
}

function render(s) {
  for (const id of ["launch_at_startup", "close_to_tray"]) $(id).setAttribute("aria-checked", String(s[id]));
  $("hotkey").value = s.hotkey;
  $("hotkey").classList.remove("invalid");
  for (const b of $("overlay_position").children) b.setAttribute("aria-pressed", String(b.dataset.value === s.overlay_position));
  for (const b of $("prefix").children) b.setAttribute("aria-pressed", String(b.dataset.value === s.prefix));
  $("glass_opacity").value = s.glass_opacity;
  $("glass_opacity_out").textContent = `${s.glass_opacity}%`;
  $("hide_after_secs").value = String(s.hide_after_secs);
}

async function save(patch) {
  try {
    settings = await invoke("save_settings", { settings: { ...settings, ...patch } });
    render(settings);
    toast("Tersimpan");
  } catch (err) {
    render(settings);
    if ("hotkey" in patch) $("hotkey").classList.add("invalid");
    toast(String(err), true);
  }
}

// Navigasi tab
document.querySelectorAll(".nav").forEach((n) =>
  n.addEventListener("click", () => {
    document.querySelectorAll(".nav").forEach((x) => x.setAttribute("aria-selected", String(x === n)));
    document.querySelectorAll(".panel").forEach((p) => (p.hidden = p.dataset.panel !== n.dataset.tab));
  }),
);

for (const id of ["launch_at_startup", "close_to_tray"]) {
  $(id).addEventListener("click", () => save({ [id]: !settings[id] }));
}
$("hotkey").addEventListener("change", (e) => save({ hotkey: e.target.value.trim() }));
$("overlay_position").addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (b) save({ overlay_position: b.dataset.value });
});
$("prefix").addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (b) save({ prefix: b.dataset.value });
});
$("glass_opacity").addEventListener("input", (e) => ($("glass_opacity_out").textContent = `${e.target.value}%`));
$("glass_opacity").addEventListener("change", (e) => save({ glass_opacity: Number(e.target.value) }));
$("hide_after_secs").addEventListener("change", (e) => save({ hide_after_secs: Number(e.target.value) }));
$("try").addEventListener("click", () => invoke("talk_now"));

invoke("get_settings").then((s) => {
  settings = s;
  render(s);
});
