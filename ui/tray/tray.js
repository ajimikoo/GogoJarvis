const { invoke } = window.__TAURI__.core;
const mute = document.getElementById("mute");
const muteLabel = document.getElementById("mute-label");
let request = 0;

async function act(action) {
  const current = ++request;
  try {
    const muted = await invoke("tray_action", { action });
    if (current === request) {
      mute.setAttribute("aria-pressed", String(muted));
      muteLabel.textContent = muted ? "Aktifkan mikrofon" : "Bisukan mikrofon";
    }
  } catch (error) {
    console.error("Menu GogoJarvis:", error);
  }
}

mute.addEventListener("click", () => act("toggle_mute"));
document.getElementById("settings").addEventListener("click", () => act("settings"));
document.getElementById("exit").addEventListener("click", () => act("exit"));
window.addEventListener("focus", () => act("state"));
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape") act("dismiss");
});
act("state");
