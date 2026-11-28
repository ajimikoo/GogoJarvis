// Overlay hanya menggambar status yang dikirim Rust lewat event "assistant://state".
const { listen } = window.__TAURI__.event;
const { invoke } = window.__TAURI__.core;

const $ = (id) => document.getElementById(id);
const island = $("island");
const LABEL = { listening: "Mendengarkan…", thinking: "Memproses", speaking: "Berbicara" };

function esc(text) {
  const d = document.createElement("div");
  d.textContent = text;
  return d.innerHTML;
}

function render(p) {
  // Siaga tidak punya tampilan; overlay sudah disembunyikan oleh Rust.
  if (p.state === "idle") return;
  island.dataset.state = p.state;
  $("status").textContent = LABEL[p.state] ?? p.state;
  $("meta").textContent = p.latency_ms ? `${(p.latency_ms / 1000).toFixed(1).replace(".", ",")} dtk` : "";

  $("you").innerHTML = esc(p.partial) + (p.state === "listening" ? '<span class="caret"></span>' : "");

  // Saat menunggu konfirmasi ("ya"), pertanyaan Jarvis tetap terlihat.
  const asking = p.state === "listening" && !!p.reply;
  const showReply = p.state === "thinking" || p.state === "speaking" || asking;
  $("jv-line").hidden = !showReply;
  if (p.state === "thinking") {
    $("jv").innerHTML = '<span class="think"><i></i><i></i><i></i></span>';
  } else if (asking) {
    $("jv").textContent = p.reply;
  } else if (p.state === "speaking") {
    const chars = [...p.reply];
    const said = chars.slice(0, p.reply_shown).join("");
    const rest = chars.slice(p.reply_shown).join("");
    $("jv").innerHTML = esc(said) + `<span class="rest">${esc(rest)}</span>`;
  }

  $("action").hidden = !(p.state === "speaking" && p.action);
  $("action").textContent = p.action ?? "";
}

// Setiap ukuran pulau berubah, minta Rust menyesuaikan jendela (pulau + ruang bayangan).
let pending = false;
let last = "";
function fit() {
  if (pending) return;
  pending = true;
  requestAnimationFrame(() => {
    pending = false;
    const r = island.getBoundingClientRect();
    const pad = parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--pad")) || 0;
    const width = Math.ceil(r.width + pad * 2);
    const height = Math.ceil(r.height + pad * 2);
    const key = `${width}x${height}`;
    if (key === last) return;
    last = key;
    invoke("overlay_fit", { width, height }).catch(console.error);
  });
}
new ResizeObserver(fit).observe(island);

function applySettings(s) {
  document.documentElement.style.setProperty("--glass-alpha", String(s.glass_opacity / 100));
}

listen("assistant://state", (e) => render(e.payload));
listen("settings://changed", (e) => applySettings(e.payload));
invoke("get_settings").then(applySettings).catch(console.error);
fit();
