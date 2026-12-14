const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const { getCurrentWindow, LogicalSize } = window.__TAURI__.window;
const $ = (id) => document.getElementById(id);

let i18n = createI18n({ en: {}, id: {} }, "en");
const tx = (key, values) => i18n.t(key, values);

let settings = null;
let micMuted = false;
let micDenied = false;
let models = [];
let aiProviders = [];
let ttsMode = "windows";
let activeSttDrawer = null;
let selectedCloud = "groq";
let downloadingModel = null;
let locError = null;
const lastBytes = {};

function isSttReady() {
  if (!settings?.jarvis_enabled) return true;
  const hasCloud = aiProviders.some((p) => (p.id === "groq" || p.id === "gemini") && p.has_key);
  const hasLocal = models.some((m) => (m.key === "id" || m.key === "turbo") && m.installed);
  return hasCloud || hasLocal;
}

let lastWinH = 0;

function syncWindowSize() {
  const avail = window.screen?.availHeight ?? 900;
  const compact = avail <= 700;
  const shell = $("welcome_shell");
  shell.classList.toggle("is-compact", compact);
  shell.classList.remove("is-overflow");
  const naturalH = Math.ceil(shell.getBoundingClientRect().height);
  const maxH = Math.max(460, avail - 24);
  const overflow = naturalH > maxH;
  shell.classList.toggle("is-overflow", overflow);
  const targetH = overflow ? maxH : Math.max(380, naturalH);
  if (targetH > 0 && targetH !== lastWinH) {
    lastWinH = targetH;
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
  $("pop_stt_row").hidden = !settings.jarvis_enabled;
  $("pop_voice_row").hidden = !settings.jarvis_enabled;

  const hasGroq = aiProviders.some((p) => p.id === "groq" && p.has_key);
  const hasGemini = aiProviders.some((p) => p.id === "gemini" && p.has_key);
  const idInstalled = models.some((m) => m.key === "id" && m.installed);
  const turboInstalled = models.some((m) => m.key === "turbo" && m.installed);
  const piperInstalled = models.some((m) => m.key === "piper" && m.installed);

  if (!settings.jarvis_enabled) {
    $("pop_jarvis_desc").textContent = tx("pop_jarvis_desc");
  } else if (hasGroq) {
    $("pop_jarvis_desc").textContent = tx("pop_jarvis_ready", { mode: "Groq" });
  } else if (hasGemini) {
    $("pop_jarvis_desc").textContent = tx("pop_jarvis_ready", { mode: "Gemini" });
  } else if (idInstalled || turboInstalled) {
    $("pop_jarvis_desc").textContent = tx("pop_jarvis_ready", { mode: tx("ui_local") });
  } else {
    $("pop_jarvis_desc").textContent = tx("pop_jarvis_need_setup");
  }

  document.querySelectorAll("#pop_stt_chips button").forEach((b) => {
    b.setAttribute("aria-pressed", String(b.dataset.sttTab === activeSttDrawer));
  });
  $("pop_stt_cloud_panel").hidden = !settings.jarvis_enabled || activeSttDrawer !== "cloud";
  $("pop_stt_local_panel").hidden = !settings.jarvis_enabled || activeSttDrawer !== "local";

  document.querySelectorAll("#pop_stt_provider button").forEach((b) => {
    b.setAttribute("aria-pressed", String(b.dataset.provider === selectedCloud));
  });
  const cloudProvider = aiProviders.find((p) => p.id === selectedCloud);
  const hasCloudKey = Boolean(cloudProvider?.has_key);
  $("pop_api_badge").hidden = !hasCloudKey;
  $("pop_api_key").placeholder = hasCloudKey ? tx("js_ai_key_placeholder_saved") : tx("ui_paste_api_key");
  const apiDraft = $("pop_api_key").value.trim();
  const apiDeleteMode = hasCloudKey && !apiDraft;
  const apiBtn = $("pop_api_save");
  apiBtn.textContent = apiDeleteMode ? tx("pop_stt_remove") : tx("ui_save");
  apiBtn.classList.toggle("danger", apiDeleteMode);
  apiBtn.classList.toggle("primary", !apiDeleteMode);
  apiBtn.disabled = !hasCloudKey && !apiDraft;

  const locKey = settings.whisper_model === "turbo" ? "turbo" : "id";
  document.querySelectorAll("#pop_loc_model button").forEach((b) => {
    b.setAttribute("aria-pressed", String(b.dataset.model === locKey));
  });
  const locModel = models.find((m) => m.key === locKey);
  const locInstalled = Boolean(locModel?.installed);
  const locBusy = downloadingModel === locKey;
  $("pop_loc_badge").hidden = !locInstalled || locBusy;
  $("pop_loc_prog").hidden = !locBusy;
  const locBtn = $("pop_loc_btn");
  locBtn.disabled = Boolean(downloadingModel);
  locBtn.classList.toggle("danger", locInstalled && !locBusy);
  locBtn.classList.toggle("primary", !locInstalled || locBusy);
  locBtn.textContent = locBusy
    ? tx("js_downloading")
    : locInstalled
      ? tx("pop_stt_remove")
      : tx("pop_stt_download");
  if (!locBusy) {
    $("pop_loc_note").textContent = locError || tx("pop_stt_local_hint");
    $("pop_loc_note").classList.toggle("is-err", Boolean(locError));
  } else {
    $("pop_loc_note").classList.remove("is-err");
  }
  $("pop_piper_pick").textContent = piperInstalled ? "Piper" : tx("pop_piper_85");

  const ready = isSttReady();
  const blocked = Boolean(downloadingModel) || !ready;
  $("pop_done").disabled = blocked;
  const hint = $("pop_done_hint");
  if (downloadingModel) {
    hint.hidden = false;
    hint.textContent = tx("pop_done_wait_dl");
  } else if (settings.jarvis_enabled && !ready) {
    hint.hidden = false;
    hint.textContent = tx("pop_done_need_stt");
  } else {
    hint.hidden = true;
    hint.textContent = "";
  }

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

  window.gogoSyncMood?.();
  requestAnimationFrame(syncWindowSize);
}

async function savePatch(patch) {
  try {
    settings = await invoke("save_settings", { patch });
    if ("jarvis_enabled" in patch) {
      micMuted = await invoke("get_mic_muted").catch(() => micMuted);
    }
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

// ---------- Pixel Squircle Mascot Physics & Expressions ----------
function initMascot() {
  const btn = $("gogo_poke");
  const wrap = $("gogo_wrap");
  const shadow = $("gogo_shadow");
  const ripple = $("gogo_ripple");
  const fx = $("gogo_fx");
  const eyesGroup = $("gogo_eyes");
  const face = $("gogo_face");
  const isReduced = () => document.documentElement.dataset.motion === "reduce";

  let expr = "open";
  let blinking = false;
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
  };

  const UNIT = 4.6;
  const GRID = {
    open: [".XXX.", "XXXXX", "XXXXX", "XXXXX", "XXXXX", "XXXXX", ".XXX."],
    wide: [".XXX.", "XXXXX", "XXXXX", "XXXXX", "XXXXX", "XXXXX", "XXXXX", "XXXXX", ".XXX."],
    happy: [".XXXX.", "XXXXXX", "XX..XX"],
    shy: ["XX..XX", "XXXXXX", ".XXXX."],
    blink: ["XXXXXX"],
    muted: ["XXXXX", "XXXXX"],
    slash: ["...XX", "..XX.", ".XX..", "XX..."],
  };

  function rowFill(r, total, muted) {
    if (muted) return "var(--gogo-muted)";
    if (r === 0 || (total >= 5 && r === 1) || (total >= 9 && r === 2)) return "var(--gogo-eye-top)";
    return r / Math.max(1, total - 1) < 0.62 ? "var(--gogo-eye-mid)" : "var(--gogo-eye-bot)";
  }

  function drawGrid(cx, cy, rows, muted) {
    const h = rows.length;
    const w = rows[0].length;
    const x0 = cx - (w * UNIT) / 2;
    const y0 = cy - (h * UNIT) / 2;
    let out = "";
    for (let r = 0; r < h; r++) {
      const fill = rowFill(r, h, muted);
      for (let c = 0; c < w; c++) {
        if (rows[r][c] === "X") {
          out += `<rect x="${(x0 + c * UNIT).toFixed(2)}" y="${(y0 + r * UNIT).toFixed(2)}" width="${(UNIT + 0.15).toFixed(2)}" height="${(UNIT + 0.15).toFixed(2)}" fill="${fill}" shape-rendering="crispEdges"/>`;
        }
      }
    }
    return out;
  }

  function renderEyes() {
    const muted = settings ? !settings.jarvis_enabled : false;
    if (muted && expr === "open") {
      eyesGroup.innerHTML = drawGrid(43, 40, GRID.muted, true) + drawGrid(77, 40, GRID.muted, true) + drawGrid(60, 40, GRID.slash, true);
      return;
    }
    if (blinking && expr === "open") {
      eyesGroup.innerHTML = drawGrid(43, 40, GRID.blink, false) + drawGrid(77, 40, GRID.blink, false);
      return;
    }
    if (expr === "wide") {
      eyesGroup.innerHTML = drawGrid(41, 40, GRID.wide, false) + drawGrid(79, 40, GRID.wide, false);
    } else if (expr === "happy") {
      eyesGroup.innerHTML = drawGrid(43, 40, GRID.happy, false) + drawGrid(77, 40, GRID.happy, false);
    } else if (expr === "wink") {
      eyesGroup.innerHTML = drawGrid(43, 39, GRID.open, false) + drawGrid(77, 43, GRID.happy, false);
    } else if (expr === "shy") {
      eyesGroup.innerHTML = drawGrid(43, 43, GRID.shy, false) + drawGrid(77, 43, GRID.shy, false);
    } else {
      eyesGroup.innerHTML = drawGrid(43, 40, GRID.open, false) + drawGrid(77, 40, GRID.open, false);
    }
  }

  function setEyes(mode) {
    expr = mode;
    renderEyes();
  }

  window.gogoSyncMood = () => renderEyes();
  renderEyes();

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
        blinking = true;
        renderEyes();
        setTimeout(() => {
          blinking = false;
          renderEyes();
        }, 120);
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
      requestAnimationFrame(tick);
      return;
    }
    const dt = Math.min(0.032, (now - last) / 1000);
    last = now;
    if (expr !== "open" && now > exprUntil && !dragging) {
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

    const stretch = Math.max(-0.14, Math.min(0.14, -phys.vy * 0.0008));
    const breath = Math.sin(now / 700) * 1.4;
    wrap.style.transform = `translate3d(${phys.x.toFixed(1)}px, ${(phys.y + breath).toFixed(1)}px, 0) rotate(${phys.rot.toFixed(2)}deg) scale(${(1 - stretch * 0.5).toFixed(3)}, ${(1 + stretch).toFixed(3)})`;
    shadow.style.transform = `scale(${Math.max(0.6, 1 - Math.abs(phys.y) * 0.008).toFixed(3)})`;
    face.setAttribute("transform", `translate(0, ${glanceY})`);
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
$("pop_stt_chips").addEventListener("click", (e) => {
  const b = e.target.closest("button[data-stt-tab]");
  if (!b) return;
  activeSttDrawer = activeSttDrawer === b.dataset.sttTab ? null : b.dataset.sttTab;
  renderState();
});
$("pop_stt_provider").addEventListener("click", (e) => {
  const b = e.target.closest("button[data-provider]");
  if (!b) return;
  selectedCloud = b.dataset.provider;
  renderState();
});
$("pop_api_key").addEventListener("input", () => {
  renderState();
});
$("pop_api_save").addEventListener("click", async () => {
  const cloudProvider = aiProviders.find((p) => p.id === selectedCloud);
  const hasCloudKey = Boolean(cloudProvider?.has_key);
  const draft = $("pop_api_key").value.trim();
  if (!hasCloudKey && !draft) return;
  $("pop_api_save").disabled = true;
  try {
    aiProviders = await invoke("set_api_key", { provider: selectedCloud, key: draft });
    $("pop_api_key").value = "";
    renderState();
  } catch (err) {
    console.error("set_api_key", err);
    renderState();
  }
});
$("pop_api_get").addEventListener("click", () => {
  const fallbackUrl = selectedCloud === "gemini"
    ? "https://aistudio.google.com/apikey"
    : "https://console.groq.com/keys";
  const url = aiProviders.find((p) => p.id === selectedCloud)?.key_url || fallbackUrl;
  invoke("open_link", { url }).catch(() => {});
});
$("pop_loc_model").addEventListener("click", (e) => {
  const b = e.target.closest("button[data-model]");
  if (!b || downloadingModel) return;
  locError = null;
  savePatch({ whisper_model: b.dataset.model });
});
$("pop_loc_btn").addEventListener("click", async () => {
  if (!settings || downloadingModel) return;
  const key = settings.whisper_model === "turbo" ? "turbo" : "id";
  const installed = models.some((m) => m.key === key && m.installed);
  locError = null;
  if (installed) {
    try {
      models = await invoke("delete_model", { key });
      renderState();
    } catch (err) {
      locError = String(err);
      renderState();
    }
    return;
  }
  downloadingModel = key;
  $("pop_loc_bar").style.width = "0%";
  renderState();
  try {
    await invoke("download_model", { key });
    models = await invoke("model_status");
  } catch (err) {
    locError = String(err);
  } finally {
    downloadingModel = null;
    renderState();
  }
});
listen("models://progress", (e) => {
  const p = e.payload;
  if (p.done) {
    delete lastBytes[p.key];
    if (p.error && p.key === downloadingModel) {
      locError = p.error;
    }
    return;
  }
  if (!p.total || p.key !== downloadingModel) return;
  if ((lastBytes[p.key] ?? 0) > p.downloaded) return;
  lastBytes[p.key] = p.downloaded;
  const frac = p.downloaded / p.total;
  $("pop_loc_bar").style.width = `${Math.round(frac * 100)}%`;
  $("pop_loc_note").textContent = tx("js_progress_mb", {
    done: Math.round(p.downloaded / 1048576),
    total: Math.round(p.total / 1048576),
  });
});
listen("providers://updated", (e) => {
  if (Array.isArray(e.payload)) {
    aiProviders = e.payload;
    renderState();
  }
});
listen("models://updated", (e) => {
  if (Array.isArray(e.payload)) {
    models = e.payload;
    renderState();
  }
});
listen("assistant://mute", (e) => {
  micMuted = Boolean(e.payload);
  renderState();
});
listen("settings://changed", (e) => {
  if (e.payload && typeof e.payload === "object") {
    settings = e.payload;
    if (settings.ui_language) {
      i18n.setLanguage(settings.ui_language);
      i18n.apply(document);
    }
    renderState();
  }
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

$("pop_done").addEventListener("click", () => {
  if (downloadingModel || !isSttReady()) return;
  invoke("finish_welcome", { openSettings: false });
});
$("pop_open_settings").addEventListener("click", () => invoke("finish_welcome", { openSettings: true }));
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    e.preventDefault();
    if (downloadingModel || !isSttReady()) {
      $("pop_stt_chips")?.querySelector("button")?.focus();
      return;
    }
    invoke("finish_welcome", { openSettings: false });
  }
});
window.addEventListener("focus", async () => {
  refreshMicPermission();
  try {
    const [mList, providers, muted] = await Promise.all([
      invoke("model_status"),
      invoke("ai_providers"),
      invoke("get_mic_muted"),
    ]);
    models = mList;
    aiProviders = providers;
    micMuted = muted;
    renderState();
  } catch {}
});

(async () => {
  const card = document.querySelector(".popup-card");
  if (card && typeof ResizeObserver !== "undefined") {
    new ResizeObserver(() => syncWindowSize()).observe(card);
  }
  try {
    const catalog = await (await fetch("../shared/translations.json")).json();
    i18n = createI18n(catalog, "en");
  } catch {}
  const [s, muted, mList, providers, micOk] = await Promise.all([
    invoke("get_settings"),
    invoke("get_mic_muted"),
    invoke("model_status"),
    invoke("ai_providers").catch(() => []),
    invoke("check_mic_permission").catch(() => true),
  ]);
  settings = s;
  micMuted = muted;
  models = mList;
  aiProviders = providers;
  micDenied = !micOk;
  if (!aiProviders.some((p) => p.id === "groq" && p.has_key) && aiProviders.some((p) => p.id === "gemini" && p.has_key)) {
    selectedCloud = "gemini";
  }
  i18n.setLanguage(settings.ui_language);
  i18n.apply(document);
  document.documentElement.classList.add("i18n-ready");
  renderState();
  initMascot();
})();
