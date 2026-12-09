const { invoke } = window.__TAURI__.core;
const { getCurrentWindow, LogicalSize } = window.__TAURI__.window;
const $ = (id) => document.getElementById(id);

let i18n = createI18n({ en: {}, id: {} }, "en");
const tx = (key, values) => i18n.t(key, values);

let settings = null;
let micMuted = true;
let micDenied = false;
let models = [];
let ttsMode = "windows";

function applyCompactMode() {
  const avail = window.screen?.availHeight ?? 800;
  const compact = avail <= 700;
  $("welcome_shell").classList.toggle("is-compact", compact);
  if (compact) {
    const targetH = Math.max(460, Math.min(526, avail - 40));
    getCurrentWindow().setSize(new LogicalSize(520, targetH)).catch(() => {});
  }
}

function renderState() {
  if (!settings) return;
  GogoTheme.apply(settings.theme);
  GogoTheme.applyMotion?.(settings.reduce_motion);
  document.querySelectorAll("#pop_lang button").forEach((b) => {
    b.setAttribute("aria-pressed", String(b.dataset.lang === settings.ui_language));
  });
  $("pop_jarvis").setAttribute("aria-checked", String(settings.jarvis_enabled));
  $("pop_mic_active").setAttribute("aria-checked", String(!micMuted));
  $("pop_mic_row").hidden = !settings.jarvis_enabled || micDenied;
  $("pop_nomic_strip").hidden = !settings.jarvis_enabled || !micDenied;
  $("pop_voice_row").hidden = !settings.jarvis_enabled;

  const baseInstalled = models.some((m) => m.key === "base" && m.installed);
  const vadInstalled = models.some((m) => m.key === "silero-vad" && m.installed);
  const piperInstalled = models.some((m) => m.key === "piper" && m.installed);
  $("pop_jarvis_desc").textContent =
    baseInstalled && vadInstalled ? tx("pop_jarvis_desc") : tx("pop_dl_need");
  $("pop_piper_pick").textContent = piperInstalled ? "Piper" : tx("pop_piper_85");

  ttsMode = !settings.voice_enabled
    ? "off"
    : settings.tts === "piper"
      ? "piper"
      : "windows";
  document.querySelectorAll("#pop_vo .vo-opt").forEach((wrap) => {
    const sel = wrap.dataset.vo === ttsMode;
    wrap.classList.toggle("is-sel", sel);
    const btn = wrap.querySelector(".vo-pick");
    if (btn) btn.setAttribute("aria-checked", String(sel));
  });

  $("pop_island").setAttribute("aria-checked", String(settings.island_enabled));
  $("pop_island_style_row").hidden = !settings.island_enabled;
  document.querySelectorAll("#pop_island_style button").forEach((b) => {
    b.setAttribute("aria-pressed", String(b.dataset.value === (settings.island_style ?? "notch")));
  });

  $("mouth_muted").hidden = settings.jarvis_enabled;
  window.gogoSyncMood?.();
}

async function savePatch(patch) {
  try {
    settings = await invoke("save_settings", { patch });
    if (patch.ui_language) {
      i18n.setLanguage(settings.ui_language);
      i18n.apply(document);
    }
    renderState();
  } catch (err) {
    console.error("save_settings", err);
  }
}

async function refreshMicPermission() {
  try {
    micDenied = !(await invoke("check_mic_permission"));
  } catch {
    micDenied = false;
  }
  renderState();
}

// ---------- Gogo Mascot Physics & Expressions ----------
function initMascot() {
  const btn = $("gogo_poke");
  const wrap = $("gogo_wrap");
  const shadow = $("gogo_shadow");
  const ripple = $("gogo_ripple");
  const fx = $("gogo_fx");
  const earL = $("gogo_ear_l");
  const earR = $("gogo_ear_r");
  const isReduced = () => document.documentElement.dataset.motion === "reduce";

  let expr = "open";
  let exprUntil = 0;
  let glanceUntil = 0;
  let glanceY = 0;
  let clickCount = 0;
  let dragging = false;
  let dragMoved = false;
  let startX = 0;
  let startY = 0;

  const phys = {
    x: 0, vx: 0, tx: 0,
    y: isReduced() ? 0 : -56, vy: 0, ty: 0,
    rot: 0, vrot: 0,
    earL: 0, vEarL: 0,
    earR: 0, vEarR: 0,
  };

  function syncMouth(mode) {
    const muted = settings ? !settings.jarvis_enabled : false;
    $("mouth_muted").hidden = !muted;
    $("mouth_o").hidden = muted || mode !== "wide";
    $("mouth_grin").hidden = muted || !(mode === "happy" || mode === "shy");
    $("mouth_smile").hidden = muted || mode === "wide" || mode === "happy" || mode === "shy";
  }

  function setEyes(mode) {
    for (const id of ["eyes_open", "eyes_happy", "eyes_wink", "eyes_shy", "eyes_wide"]) {
      $(id).hidden = id !== `eyes_${mode}`;
    }
    $("gogo_blush").setAttribute("opacity", mode === "shy" || mode === "happy" || mode === "wink" ? "1" : "0");
    syncMouth(mode);
  }

  window.gogoSyncMood = () => syncMouth(expr);

  function spawnSparkles() {
    if (isReduced()) return;
    ripple.classList.remove("is-pop");
    void ripple.offsetWidth;
    ripple.classList.add("is-pop");
    fx.innerHTML = "";
    for (let i = 0; i < 6; i++) {
      const ang = (Math.PI * 2 * i) / 6 + Math.random() * 0.4;
      const dist = 28 + Math.random() * 14;
      const dot = document.createElement("span");
      dot.className = "gogo-spark";
      dot.style.setProperty("--dx", `${(Math.cos(ang) * dist).toFixed(1)}px`);
      dot.style.setProperty("--dy", `${(Math.sin(ang) * dist - 8).toFixed(1)}px`);
      fx.appendChild(dot);
    }
    setTimeout(() => { fx.innerHTML = ""; }, 560);
  }

  function scheduleBlink() {
    setTimeout(() => {
      if (!isReduced() && expr === "open" && !dragging) {
        $("eye_l").setAttribute("ry", "2");
        $("eye_r").setAttribute("ry", "2");
        $("eye_l_shine").setAttribute("opacity", "0");
        $("eye_r_shine").setAttribute("opacity", "0");
        setTimeout(() => {
          $("eye_l").setAttribute("ry", "10.2");
          $("eye_r").setAttribute("ry", "10.2");
          $("eye_l_shine").setAttribute("opacity", "1");
          $("eye_r_shine").setAttribute("opacity", "1");
        }, 110);
      }
      scheduleBlink();
    }, 2200 + Math.random() * 2000);
  }
  scheduleBlink();

  btn.addEventListener("pointerdown", (e) => {
    dragging = true;
    dragMoved = false;
    startX = e.clientX;
    startY = e.clientY;
    btn.setPointerCapture(e.pointerId);
    setEyes("wide");
  });
  btn.addEventListener("pointermove", (e) => {
    if (!dragging) return;
    const dx = Math.max(-22, Math.min(22, e.clientX - startX));
    const dy = Math.max(-16, Math.min(18, e.clientY - startY));
    if (Math.hypot(dx, dy) > 4) dragMoved = true;
    phys.tx = dx;
    phys.ty = dy;
  });
  btn.addEventListener("pointerup", () => {
    if (!dragging) return;
    dragging = false;
    phys.tx = 0;
    phys.ty = 0;
    if (!dragMoved) {
      const cycle = ["happy", "wink", "shy"];
      expr = cycle[clickCount % cycle.length];
      clickCount++;
      exprUntil = performance.now() + 1400;
      setEyes(expr);
      phys.vy = -180;
      phys.vrot = (clickCount % 2 === 0 ? 1 : -1) * 110;
      spawnSparkles();
    } else {
      expr = "open";
      setEyes("open");
    }
  });

  window.gogoGlanceUp = () => {
    glanceY = -4;
    glanceUntil = performance.now() + 900;
  };

  let last = performance.now();
  function tick(now) {
    if (isReduced()) {
      wrap.style.transform = "none";
      shadow.style.transform = "none";
      earL.setAttribute("transform", "");
      earR.setAttribute("transform", "");
      requestAnimationFrame(tick);
      return;
    }
    const dt = Math.min(0.032, (now - last) / 1000);
    last = now;
    if (expr !== "open" && now > exprUntil && !dragging) {
      expr = "open";
      setEyes("open");
    }
    if (now > glanceUntil) glanceY = 0;

    const k = 240;
    const d = 16;
    phys.vx += ((phys.tx - phys.x) * k - phys.vx * d) * dt;
    phys.vy += ((phys.ty - phys.y) * k - phys.vy * d) * dt;
    phys.x += phys.vx * dt;
    phys.y += phys.vy * dt;
    phys.vrot += ((0 - phys.rot) * 200 - phys.vrot * 13) * dt;
    phys.rot += phys.vrot * dt;

    const earTarget = phys.vy * 0.09 + phys.rot * 0.45;
    phys.vEarL += ((earTarget - phys.earL) * 220 - phys.vEarL * 11) * dt;
    phys.earL += phys.vEarL * dt;
    phys.vEarR += ((earTarget * 1.15 - phys.earR) * 210 - phys.vEarR * 10) * dt;
    phys.earR += phys.vEarR * dt;

    const stretch = Math.max(-0.14, Math.min(0.14, -phys.vy * 0.0008));
    const breath = Math.sin(now / 700) * 1.4;
    wrap.style.transform = `translate3d(${phys.x.toFixed(1)}px, ${(phys.y + breath).toFixed(1)}px, 0) rotate(${phys.rot.toFixed(2)}deg) scale(${(1 - stretch * 0.5).toFixed(3)}, ${(1 + stretch).toFixed(3)})`;
    earL.setAttribute("transform", `rotate(${(-phys.earL).toFixed(2)} 98 74)`);
    earR.setAttribute("transform", `rotate(${(phys.earR).toFixed(2)} 102 74)`);
    shadow.style.transform = `scale(${Math.max(0.6, 1 - Math.abs(phys.y) * 0.008).toFixed(3)})`;
    $("gogo_face").setAttribute("transform", `translate(0, ${glanceY})`);
    requestAnimationFrame(tick);
  }
  requestAnimationFrame(tick);
}

// ---------- Wire Events ----------
$("pop_lang").addEventListener("click", (e) => {
  const b = e.target.closest("button[data-lang]");
  if (!b) return;
  savePatch({ ui_language: b.dataset.lang });
});
$("pop_jarvis").addEventListener("click", () => {
  if (!settings) return;
  savePatch({ jarvis_enabled: !settings.jarvis_enabled });
});
$("pop_mic_active").addEventListener("click", async () => {
  try {
    micMuted = await invoke("set_mic_muted", { muted: !micMuted });
    renderState();
  } catch (err) {
    console.error("set_mic_muted", err);
  }
});
$("pop_open_mic_priv").addEventListener("click", () => {
  invoke("open_mic_privacy").catch(() => {});
});
$("pop_vo").addEventListener("click", (e) => {
  const playBtn = e.target.closest("[data-vo-play]");
  if (playBtn) {
    invoke("play_voice_sample", { mode: playBtn.dataset.voPlay }).catch(() => {});
    return;
  }
  const pickBtn = e.target.closest(".vo-pick");
  const opt = pickBtn?.closest(".vo-opt");
  if (!opt) return;
  const v = opt.dataset.vo;
  if (v === "off") savePatch({ voice_enabled: false });
  else savePatch({ voice_enabled: true, tts: v });
});
$("pop_island").addEventListener("click", () => {
  if (!settings) return;
  window.gogoGlanceUp?.();
  savePatch({ island_enabled: !settings.island_enabled });
});
$("pop_island_style").addEventListener("click", (e) => {
  const b = e.target.closest("button[data-value]");
  if (!b) return;
  window.gogoGlanceUp?.();
  savePatch({ island_style: b.dataset.value });
});

$("pop_done").addEventListener("click", () => invoke("finish_welcome", { openSettings: false }));
$("pop_open_settings").addEventListener("click", () => invoke("finish_welcome", { openSettings: true }));
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    e.preventDefault();
    invoke("finish_welcome", { openSettings: false });
  }
});
window.addEventListener("focus", refreshMicPermission);

(async () => {
  applyCompactMode();
  try {
    const catalog = await (await fetch("../shared/translations.json")).json();
    i18n = createI18n(catalog, "en");
  } catch {}
  const [s, muted, mList, micOk] = await Promise.all([
    invoke("get_settings"),
    invoke("get_mic_muted"),
    invoke("model_status"),
    invoke("check_mic_permission").catch(() => true),
  ]);
  settings = s;
  micMuted = muted;
  models = mList;
  micDenied = !micOk;
  i18n.setLanguage(settings.ui_language);
  i18n.apply(document);
  document.documentElement.classList.add("i18n-ready");
  renderState();
  initMascot();
})();
