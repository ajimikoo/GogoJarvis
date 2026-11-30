const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const mute = document.getElementById("mute");
const muteLabel = document.getElementById("mute-label");
const updateBtn = document.getElementById("update");
const updateLabel = document.getElementById("update-label");
let request = 0;

function applyStatus(st) {
  mute.setAttribute("aria-pressed", String(st.muted));
  muteLabel.textContent = st.muted ? "Aktifkan mikrofon" : "Bisukan mikrofon";
  const ver =
    typeof st.update_version === "string"
      ? st.update_version.trim().replace(/^v/i, "")
      : "";
  if (ver) {
    updateLabel.textContent = `Perbarui ke v${ver}`;
    updateBtn.hidden = false;
    updateBtn.disabled = false;
  } else {
    updateBtn.hidden = true;
    updateBtn.disabled = true;
  }
}

async function act(action) {
  const current = ++request;
  try {
    const status = await invoke("tray_action", { action });
    if (current === request && status) {
      applyStatus(status);
    }
  } catch (error) {
    console.error("Menu GogoJarvis:", error);
  }
}

mute.addEventListener("click", () => act("toggle_mute"));
updateBtn.addEventListener("click", () => {
  if (updateBtn.hidden) return;
  updateBtn.disabled = true;
  act("update");
});
document.getElementById("settings").addEventListener("click", () => act("settings"));
document.getElementById("exit").addEventListener("click", () => act("exit"));
listen("tray://status", (event) => applyStatus(event.payload));
window.addEventListener("focus", () => act("state"));
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape") act("dismiss");
});
act("state");
