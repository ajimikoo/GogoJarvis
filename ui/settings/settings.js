const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);

let settings = null;
let models = [];
let gpuBuild = false;
let downloading = null;
let toastTimer;

function toast(text, isError = false) {
  const t = $("toast");
  t.textContent = text;
  t.classList.toggle("error", isError);
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (t.hidden = true), isError ? 6000 : 1600);
}

function pressed(groupId, value) {
  for (const b of $(groupId).children) b.setAttribute("aria-pressed", String(b.dataset.value === value));
}

function render(s) {
  for (const id of ["launch_at_startup", "close_to_tray"]) $(id).setAttribute("aria-checked", String(s[id]));
  $("hotkey").value = s.hotkey;
  $("hotkey").classList.remove("invalid");
  pressed("overlay_position", s.overlay_position);
  pressed("prefix", s.prefix);
  pressed("whisper_model", s.whisper_model);
  pressed("acceleration", s.acceleration);
  $("glass_opacity").value = s.glass_opacity;
  $("glass_opacity_out").textContent = `${s.glass_opacity}%`;
  $("hide_after_secs").value = String(s.hide_after_secs);
  $("language").value = s.language;
  $("sensitivity").value = s.sensitivity;
  $("sensitivity_out").textContent = s.sensitivity;
  $("mic_device").value = s.mic_device ?? "";
  renderModel();
}

function renderWake() {
  if (!settings) return;
  const key = `wake-${settings.prefix.toLowerCase()}`;
  const m = models.find((x) => x.key === key);
  const busy = downloading === key;
  $("wake_title").textContent = `Model wake word “${settings.prefix}”`;
  $("wake_note").textContent = m?.installed
    ? "Terpasang. Whisper hanya menyala setelah prefix terdengar, jadi CPU tetap ringan."
    : "Belum terpasang. Tanpa model ini Jarvis memakai Whisper untuk mendengar prefix (lebih berat).";
  $("wake_download").hidden = !!m?.installed;
  $("wake_download").disabled = busy;
  $("wake_download").textContent = busy ? "Mengunduh…" : "Unduh model wake word";
}

function renderModel() {
  if (!settings) return;
  renderWake();
  const m = models.find((x) => x.key === settings.whisper_model);
  const name = settings.whisper_model === "small" ? "Small" : "Base";
  $("model_title").textContent = `Model ${name}`;
  const busy = downloading === settings.whisper_model;
  $("download").hidden = !m || m.installed;
  $("download").disabled = busy;
  $("download").textContent = busy ? "Mengunduh…" : `Unduh ${m ? m.approx_mb : ""} MB`;
  $("progress").hidden = !busy;
  $("model_note").textContent = !m
    ? ""
    : m.installed
      ? "Terpasang di PC ini."
      : "Belum diunduh. Dibutuhkan sekali, setelah itu berjalan tanpa internet.";
  $("accel_note").textContent = gpuBuild
    ? "Otomatis memakai GPU kalau tersedia, dan kembali ke CPU kalau GPU gagal."
    : "Versi ini dibangun tanpa dukungan GPU, jadi semua pilihan berjalan di CPU.";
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

function renderStatus(st) {
  $("ear_status").classList.toggle("bad", !st.ok);
  $("ear_message").textContent = st.message || "Menyiapkan…";
  $("mic_name").textContent = st.mic ? `Sedang dipakai: ${st.mic}` : "Mikrofon default Windows";
}

async function loadMics() {
  const mics = await invoke("list_microphones");
  const sel = $("mic_device");
  sel.innerHTML = "";
  const def = document.createElement("option");
  def.value = "";
  def.textContent = "Default Windows";
  sel.append(def);
  for (const m of mics) {
    const o = document.createElement("option");
    o.value = m.id;
    o.textContent = m.name;
    sel.append(o);
  }
  if (settings) sel.value = settings.mic_device ?? "";
}

async function loadModels() {
  models = await invoke("model_status");
  renderModel();
}

// Navigasi tab
document.querySelectorAll(".nav").forEach((n) =>
  n.addEventListener("click", () => {
    document.querySelectorAll(".nav").forEach((x) => x.setAttribute("aria-selected", String(x === n)));
    document.querySelectorAll(".panel").forEach((p) => (p.hidden = p.dataset.panel !== n.dataset.tab));
    if (n.dataset.tab === "prefix") loadMics();
  }),
);

for (const id of ["launch_at_startup", "close_to_tray"]) {
  $(id).addEventListener("click", () => save({ [id]: !settings[id] }));
}
$("hotkey").addEventListener("change", (e) => save({ hotkey: e.target.value.trim() }));
for (const id of ["overlay_position", "prefix", "whisper_model", "acceleration"]) {
  $(id).addEventListener("click", (e) => {
    const b = e.target.closest("button");
    if (b) save({ [id]: b.dataset.value });
  });
}
$("glass_opacity").addEventListener("input", (e) => ($("glass_opacity_out").textContent = `${e.target.value}%`));
$("glass_opacity").addEventListener("change", (e) => save({ glass_opacity: Number(e.target.value) }));
$("hide_after_secs").addEventListener("change", (e) => save({ hide_after_secs: Number(e.target.value) }));
$("language").addEventListener("change", (e) => save({ language: e.target.value }));
$("sensitivity").addEventListener("input", (e) => ($("sensitivity_out").textContent = e.target.value));
$("sensitivity").addEventListener("change", (e) => save({ sensitivity: Number(e.target.value) }));
$("mic_device").addEventListener("change", (e) => save({ mic_device: e.target.value || null }));
$("try").addEventListener("click", () => invoke("talk_now"));

$("download").addEventListener("click", async () => {
  const key = settings.whisper_model;
  downloading = key;
  $("progress_bar").style.width = "0%";
  renderModel();
  try {
    await invoke("download_model", { key });
    toast("Model terpasang");
  } catch (err) {
    toast(String(err), true);
  } finally {
    downloading = null;
    await loadModels();
  }
});

$("wake_download").addEventListener("click", async () => {
  const key = `wake-${settings.prefix.toLowerCase()}`;
  downloading = key;
  renderWake();
  try {
    await invoke("download_model", { key });
    toast("Model wake word terpasang");
  } catch (err) {
    toast(String(err), true);
  } finally {
    downloading = null;
    await loadModels();
  }
});

listen("models://progress", (e) => {
  const p = e.payload;
  if (p.total && p.key === settings?.whisper_model) $("progress_bar").style.width = `${Math.round((p.downloaded / p.total) * 100)}%`;
  if (p.total && p.key === settings?.whisper_model) $("model_note").textContent = `${Math.round(p.downloaded / 1048576)} dari ${Math.round(p.total / 1048576)} MB`;
});
listen("ear://status", (e) => renderStatus(e.payload));
listen("ear://level", (e) => {
  const on = Math.round(e.payload * 10);
  [...$("meter").children].forEach((bar, i) => bar.classList.toggle("on", i < on));
});

(async () => {
  const info = await invoke("build_info");
  gpuBuild = info.gpu_build;
  $("version").textContent = `Versi ${info.version} · tahap 2`;
  settings = await invoke("get_settings");
  await Promise.all([loadMics(), loadModels()]);
  render(settings);
  renderStatus(await invoke("ear_status"));
})();
