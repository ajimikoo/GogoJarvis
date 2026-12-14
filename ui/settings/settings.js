const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);

// Jendela disembunyikan sampai kamus terpasang (lihat settings.css); jaring pengaman bila init gagal.
setTimeout(() => document.documentElement.classList.add("i18n-ready"), 4000);

// Kamus terpasang saat init (lihat bagian paling bawah). Sebelum itu tx() jatuh ke nama kunci.
let i18n = createI18n({ en: {}, id: {} }, "en");
const tx = (key, values) => i18n.t(key, values);

let settings = null;
let models = [];
let gpuBuild = false;
let downloading = null;
let toastTimer;
let aiProviders = [];
let voiceStatus = { windows_voice: null, engine: null };
let activeTab = "overview";
const subTabs = { input: "stt", island: "look", tools: "timer" };
const TAB_ALIASES = {
  island_style_widgets: ["island", "look"],
  island_gogo_notif: ["island", "widgets"],
  timer: ["tools", "timer"],
  history: ["tools", "history"],
  changelog: ["tools", "changelog"],
};
let searchQuery = "";
let micMuted = true;
let downloadState = null;

const SVG_NS = "http://www.w3.org/2000/svg";

function svgIcon(pathData, className) {
  const svg = document.createElementNS(SVG_NS, "svg");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("fill", "none");
  svg.setAttribute("stroke", "currentColor");
  svg.setAttribute("stroke-width", "1.8");
  svg.setAttribute("stroke-linecap", "round");
  svg.setAttribute("stroke-linejoin", "round");
  svg.setAttribute("aria-hidden", "true");
  if (className) svg.setAttribute("class", className);
  const path = document.createElementNS(SVG_NS, "path");
  path.setAttribute("d", pathData);
  svg.append(path);
  return svg;
}

// ---------- Custom themed listbox wrapper untuk <select class="select"> ----------

function closeAllSelects() {
  for (const wrap of document.querySelectorAll(".cselect.open")) {
    wrap.classList.remove("open");
    const btn = wrap.querySelector(".cselect-btn");
    const menu = wrap.querySelector(".cselect-menu");
    if (btn) btn.setAttribute("aria-expanded", "false");
    if (menu) menu.hidden = true;
  }
}

function openSelect(sel, focusSelected = false) {
  const ui = sel._cselect;
  if (!ui || sel.disabled) return;
  closeAllSelects();
  syncSelect(sel);
  ui.wrap.classList.add("open");
  ui.btn.setAttribute("aria-expanded", "true");
  ui.menu.hidden = false;
  if (focusSelected) {
    const opts = [...ui.menu.querySelectorAll(".cselect-opt")];
    const target = opts.find((o) => o.getAttribute("aria-selected") === "true") ?? opts[0];
    target?.focus();
  }
}

function syncSelect(sel) {
  const ui = sel._cselect;
  if (!ui) return;
  const opts = [...sel.options];
  const selected = opts.find((o) => o.value === sel.value) ?? opts[0];
  ui.label.textContent = selected ? selected.textContent : "";
  ui.btn.disabled = sel.disabled;
  // Nama aksesibel mengikuti <select> asli, yang diterjemahkan setelah pembungkus dibuat.
  const name = sel.getAttribute("aria-label");
  for (const el of [ui.btn, ui.menu]) {
    if (name) el.setAttribute("aria-label", name);
    else el.removeAttribute("aria-label");
  }

  ui.menu.replaceChildren(
    ...opts.map((opt) => {
      const active = opt.value === sel.value;
      const li = document.createElement("li");
      const optBtn = document.createElement("button");
      optBtn.type = "button";
      optBtn.className = "cselect-opt";
      optBtn.setAttribute("role", "option");
      optBtn.setAttribute("aria-selected", String(active));
      optBtn.dataset.value = opt.value;
      const textSpan = document.createElement("span");
      textSpan.className = "cselect-opt-label";
      textSpan.textContent = opt.textContent;
      optBtn.append(textSpan);
      if (active) {
        optBtn.append(svgIcon("M3.5 8.5l3 3 6-6.5", "cselect-check"));
      }
      optBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        const changed = sel.value !== opt.value;
        sel.value = opt.value;
        syncSelect(sel);
        closeAllSelects();
        ui.btn.focus();
        if (changed) sel.dispatchEvent(new Event("change", { bubbles: true }));
      });
      li.append(optBtn);
      return li;
    }),
  );
}

function upgradeSelect(sel) {
  if (!sel) return;
  if (sel._cselect) {
    syncSelect(sel);
    return;
  }
  const wrap = document.createElement("div");
  wrap.className = "cselect";
  if (sel.id) wrap.dataset.for = sel.id;

  sel.parentNode.insertBefore(wrap, sel);
  wrap.append(sel);
  sel.classList.add("native-select");
  sel.tabIndex = -1;
  sel.setAttribute("aria-hidden", "true");

  const btn = document.createElement("button");
  btn.type = "button";
  btn.className = "cselect-btn";
  btn.setAttribute("aria-haspopup", "listbox");
  btn.setAttribute("aria-expanded", "false");
  const ariaLabel = sel.getAttribute("aria-label");
  if (ariaLabel) btn.setAttribute("aria-label", ariaLabel);

  const label = document.createElement("span");
  label.className = "cselect-label";
  const chev = svgIcon("M4 6l4 4 4-4", "cselect-chev");
  btn.append(label, chev);

  const menu = document.createElement("ul");
  menu.className = "cselect-menu";
  menu.setAttribute("role", "listbox");
  menu.hidden = true;
  if (ariaLabel) menu.setAttribute("aria-label", ariaLabel);

  wrap.append(btn, menu);
  sel._cselect = { wrap, btn, label, menu };

  btn.addEventListener("click", (e) => {
    e.stopPropagation();
    if (wrap.classList.contains("open")) {
      closeAllSelects();
    } else {
      openSelect(sel, false);
    }
  });

  btn.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp" || e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      e.stopPropagation();
      openSelect(sel, true);
    }
  });

  menu.addEventListener("keydown", (e) => {
    const items = [...menu.querySelectorAll(".cselect-opt")];
    if (!items.length) return;
    const idx = items.indexOf(document.activeElement);
    if (e.key === "ArrowDown") {
      e.preventDefault();
      items[(idx + 1) % items.length].focus();
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      items[(idx - 1 + items.length) % items.length].focus();
    } else if (e.key === "Home") {
      e.preventDefault();
      items[0].focus();
    } else if (e.key === "End") {
      e.preventDefault();
      items[items.length - 1].focus();
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      closeAllSelects();
      btn.focus();
    } else if (e.key === "Tab") {
      closeAllSelects();
    }
  });

  sel.addEventListener("change", () => syncSelect(sel));
  const obs = new MutationObserver(() => syncSelect(sel));
  obs.observe(sel, { childList: true, attributes: true, attributeFilter: ["disabled"] });
  syncSelect(sel);
}

function syncAllSelects() {
  for (const sel of document.querySelectorAll("select.select")) {
    upgradeSelect(sel);
  }
}

document.addEventListener("click", closeAllSelects);
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") closeAllSelects();
});

// ---------- Utilitas umum ----------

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

function islandContentKey(s) {
  if (s.island_clock && s.island_battery) return "all";
  if (s.island_clock) return "clock";
  if (s.island_battery) return "battery";
  return "mascot";
}

// ---------- Pengungkapan bertahap & pencarian lintas kategori ----------

function rowMatchesQuery(row, q, contextText) {
  const cloneParts = [contextText];
  const lbl = row.querySelector(".lbl");
  if (lbl) cloneParts.push(lbl.textContent);
  for (const inp of row.querySelectorAll("input, select, button")) {
    if (inp.id) cloneParts.push(inp.id);
    if (inp.placeholder) cloneParts.push(inp.placeholder);
    if (inp.tagName === "BUTTON") cloneParts.push(inp.textContent);
    if (inp.tagName === "SELECT") {
      cloneParts.push([...inp.options].map((o) => o.textContent).join(" "));
    }
  }
  const accordion = row.closest(".builtin-accordion");
  if (accordion) {
    const body = accordion.querySelector(".accordion-body");
    if (body) cloneParts.push(body.textContent);
  }
  // Teks bahasa lain ikut dicari, supaya kata kunci lama (mis. "baterai") tetap menemukan setelan di UI English.
  cloneParts.push(i18n.alternateText(row));
  return cloneParts.join(" ").toLowerCase().includes(q);
}

function applyLayout() {
  const rawQuery = searchQuery.trim();
  const q = rawQuery.toLowerCase();
  const searching = q.length > 0;

  // Bersihkan tag lokasi lama sebelum menghitung ulang.
  for (const tag of document.querySelectorAll(".loc-tag")) tag.remove();

  $("search_head").hidden = !searching;
  $("search_banner").hidden = !searching;

  // Status pengungkapan bertahap (disembunyikan saat induknya mati, kecuali saat mencari).
  if (settings) {
    for (const el of document.querySelectorAll("[data-parent]")) {
      const parentOn = !!settings[el.dataset.parent];
      el.classList.toggle("disclosure-hidden", !searching && !parentOn);
    }
  }

  for (const nav of document.querySelectorAll(".nav")) {
    const selected = !searching && nav.dataset.tab === activeTab;
    nav.setAttribute("aria-selected", String(selected));
    nav.tabIndex = selected || (searching && !nav.hidden) ? 0 : -1;
  }

  const auxSelectors = [
    ".status-line:not(#ai_result)",
    ".heard",
    "#setup",
    "#changelog",
    "#history_more_wrap",
    "#history_empty",
    ".calm-banner:not(#monitor_banner)",
    ".group-note",
    ".sub-tabs",
    ".pillar-grid",
    ".notice",
  ];
  for (const sel of auxSelectors) {
    for (const el of document.querySelectorAll(sel)) {
      el.classList.toggle("search-aux-hidden", searching);
    }
  }

  let totalMatches = 0;

  for (const panel of document.querySelectorAll(".panel")) {
    const pHead = panel.querySelector(":scope > .p-head");
    if (pHead) pHead.hidden = searching;

    const panelName = panel.dataset.panel;
    for (const pane of panel.querySelectorAll(":scope > .sub-pane")) {
      pane.hidden = searching ? false : pane.dataset.subpane !== subTabs[panelName];
    }

    if (!searching) {
      panel.hidden = panelName !== activeTab;
      for (const sec of panel.querySelectorAll(".group-sec")) {
        sec.classList.remove("search-hidden");
        const titleEl = sec.querySelector(":scope > .group-title");
        if (titleEl && sec.dataset.groupTitle) {
          titleEl.textContent = sec.dataset.groupTitle;
        }
      }
      for (const row of panel.querySelectorAll(".row")) {
        row.classList.remove("search-hidden");
      }
      continue;
    }

    const catName = panel.dataset.cat || "";
    const panelAlt = i18n.alternateText(panel, false);
    let panelHasMatch = false;

    for (const sec of panel.querySelectorAll(".group-sec")) {
      if (sec.hidden || sec.dataset.searchSkip === "true") {
        sec.classList.add("search-hidden");
        continue;
      }
      const grpTitle = sec.dataset.groupTitle || "";
      const subPane = sec.closest(".sub-pane");
      const subBtn = subPane ? panel.querySelector(`.sub-tab[data-sub="${subPane.dataset.subpane}"]`) : null;
      const subTitle = subBtn ? subBtn.textContent.trim() : "";
      const contextAlt = `${panelAlt} ${i18n.alternateText(sec, false)} ${subBtn ? i18n.alternateText(subBtn, false) : ""}`;
      const titleEl = sec.querySelector(":scope > .group-title");
      const rows = [...sec.querySelectorAll(".row")];
      let secMatches = 0;

      if (rows.length > 0) {
        for (const row of rows) {
          if (row.dataset.permanentHidden === "true" || row.hidden) {
            row.classList.add("search-hidden");
            continue;
          }
          const matched = rowMatchesQuery(row, q, `${catName} ${subTitle} ${grpTitle} ${contextAlt}`);
          row.classList.toggle("search-hidden", !matched);
          if (matched) {
            secMatches++;
            totalMatches++;
            const titleBold = row.querySelector(".lbl > b, .lbl > label");
            if (titleBold) {
              const tag = document.createElement("span");
              tag.className = "loc-tag";
              tag.textContent = [catName, subTitle].filter(Boolean).join(" › ");
              titleBold.prepend(tag);
            }
            const acc = row.closest(".builtin-accordion");
            if (acc) acc.open = true;
          }
        }
      } else {
        const secText = `${catName} ${subTitle} ${grpTitle} ${contextAlt} ${sec.textContent} ${i18n.alternateText(sec)}`.toLowerCase();
        const matched = secText.includes(q);
        if (matched) {
          secMatches = 1;
          totalMatches++;
        }
      }

      sec.classList.toggle("search-hidden", secMatches === 0);
      if (secMatches > 0) {
        panelHasMatch = true;
        if (titleEl) titleEl.textContent = [catName, subTitle, grpTitle].filter(Boolean).join(" › ");
      }
    }

    panel.hidden = !panelHasMatch;
  }

  if (searching) {
    const monRowHidden = $("island_monitor")?.closest(".row")?.classList.contains("search-hidden");
    $("monitor_banner")?.classList.toggle("search-aux-hidden", Boolean(monRowHidden));
    $("search_summary").textContent = totalMatches
      ? tx("js_search_found", { count: totalMatches, query: rawQuery })
      : tx("js_search_none", { query: rawQuery });
  } else {
    $("monitor_banner")?.classList.remove("search-aux-hidden");
  }
}

$("settings_search").addEventListener("input", (e) => {
  searchQuery = e.target.value;
  applyLayout();
});
$("settings_search").addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    searchQuery = "";
    e.target.value = "";
    applyLayout();
  }
});
$("search_clear").addEventListener("click", () => {
  searchQuery = "";
  $("settings_search").value = "";
  applyLayout();
  $("settings_search").focus();
});

// ---------- Bahasa tampilan ----------

/** Pasang bahasa baru ke semua teks. Teks yang dibuat skrip ikut dirender ulang agar tidak tertinggal. */
function setUiLanguage(language) {
  const switching = document.documentElement.classList.contains("i18n-ready") && i18n.language !== language;
  i18n.setLanguage(language);
  i18n.apply(document);
  document.documentElement.classList.add("i18n-ready");
  syncAllSelects();
  if (switching) relocalize();
}

function renderSidebarStatus() {
  const dot = $("side_dot");
  const text = $("side_status");
  if (!dot || !text) return;
  const v = appVersion ? `v${appVersion}` : "GogoJarvis";
  const jarvisOn = settings ? !!settings.jarvis_enabled : true;
  const micOn = jarvisOn && !micMuted;
  dot.classList.toggle("off", !micOn);
  const key = !jarvisOn ? "js_status_off" : micOn ? "js_status_on" : "js_status_muted";
  text.textContent = tx(key, { version: v });
}

function relocalize() {
  renderSidebarStatus();
  const navText = document.querySelector(`.nav[data-tab="${activeTab}"] .nav-main > span:last-child`)?.textContent;
  if (navText && $("compact_title")) $("compact_title").textContent = navText;
  $("ai_model_note").textContent = tx("ui_automatically_picks_a_default_model_that_is");
  if (update) {
    renderUpdate(update);
  } else {
    $("update_title").textContent = tx("ui_updates");
    $("update_note").textContent = tx("ui_not_checked_yet");
  }
  $("ear_message").textContent = tx("ui_getting_ready");
  if (lastEarStatus) renderStatus(lastEarStatus);
  renderHeard();
  renderHistory();
  renderTimers(lastTimers);
  loadSetup().catch(() => {});
  loadMics().catch(() => {});
  loadMisses();
  if (activeTab === "tools" && subTabs.tools === "changelog") loadChangelog();
}

// ---------- Render pengaturan ----------

function render(s) {
  GogoTheme.apply(s.theme);
  GogoTheme.applyMotion?.(s.reduce_motion);
  if (s.ui_language !== i18n.language) setUiLanguage(s.ui_language);
  pressed("ui_language", s.ui_language);
  pressed("ov_lang_seg", s.ui_language);
  pressed("theme", s.theme ?? "system");
  pressed("ov_theme_seg", s.theme ?? "system");
  for (const id of ["jarvis_enabled", "island_enabled", "launch_at_startup", "auto_update", "reduce_motion"]) $(id).setAttribute("aria-checked", String(!!s[id]));
  $("island_enabled_2")?.setAttribute("aria-checked", String(!!s.island_enabled));
  if ($("ov_jarvis_desc")) {
    $("ov_jarvis_desc").textContent = tx(s.jarvis_enabled ? "ui_ov_jv_on_d" : "ui_ov_jv_off_d");
  }
  $("jarvis_mic_active").setAttribute("aria-checked", String(!micMuted));
  $("hotkey").value = s.hotkey;
  $("hotkey").classList.remove("invalid");
  for (const id of ["mascot_expressive", "island_greeting", "island_media", "island_lyrics", "pomodoro_enabled", "island_timer", "island_hw_monitor", "island_volume_hud", "island_hardware_hud", "meeting_mode_enabled", "meeting_auto_dnd_pause", "island_privacy", "hide_from_capture", "island_shelf", "island_calendar", "pomodoro_dnd", "pomodoro_auto_next", "pomodoro_sound", "island_notifications", "island_hide_windows_banner", "island_update_notif", "read_incoming_messages"]) $(id).setAttribute("aria-checked", String(s[id]));
  pressed("island_style", s.island_style ?? "notch");
  pressed("ov_island_style", s.island_style ?? "notch");
  $("island_off_banner").hidden = !!s.island_enabled;
  pressed("island_physics", s.island_physics ?? "spring");
  pressed("island_monitor", s.island_monitor ?? "primary");
  renderMonitorBanner();
  pressed("island_content", islandContentKey(s));
  pressed("pomodoro_preset", s.pomodoro_preset ?? "25/5");
  pressed("island_visibility", s.island_visibility ?? (s.island_fullscreen_line ? "collapse_on_maximize" : "always"));
  pressed("prefix", s.prefix);
  pressed("wake_engine", s.wake_v2 ? "v2" : "std");
  renderWakeV2();
  pressed("stt", s.stt);
  if (s.stt === "groq" || s.stt === "gemini") sttCloudTab = s.stt;
  pressed("tts_mode", ttsModeOf(s));
  pressed("acceleration", s.acceleration);
  $("hide_after_secs").value = String(s.hide_after_secs);
  $("mascot_fps").value = String(s.mascot_fps);
  $("language").value = s.language;
  $("sensitivity").value = s.sensitivity;
  $("sensitivity_out").textContent = s.sensitivity;
  $("mic_device").value = s.mic_device ?? "";
  $("chime_enabled").setAttribute("aria-checked", String(s.chime_enabled));
  $("voice_barge_in").setAttribute("aria-checked", String(s.voice_barge_in));
  $("dictation_enabled").setAttribute("aria-checked", String(s.dictation_enabled));
  $("dictation_cleanup").setAttribute("aria-checked", String(s.dictation_cleanup));
  if (document.activeElement !== $("stt_glossary") && !$("stt_glossary").classList.contains("invalid")) {
    $("stt_glossary").value = s.stt_glossary ?? "";
  }
  $("stt_glossary_contacts").setAttribute("aria-checked", String(s.stt_glossary_contacts ?? false));
  const dkSel = $("dictation_hotkey");
  const dkVal = s.dictation_hotkey || "RightCtrl";
  if (![...dkSel.options].some((o) => o.value === dkVal)) dkSel.add(new Option(dkVal, dkVal));
  dkSel.value = dkVal;
  $("history_enabled").setAttribute("aria-checked", String(s.history_enabled));
  $("voice").value = s.voice;
  $("voice_speed").value = s.voice_speed;
  $("voice_speed").setAttribute("aria-valuetext", `${(s.voice_speed / 100).toFixed(1)}x`);
  $("voice_speed_out").textContent = `${(s.voice_speed / 100).toFixed(1)}x`;
  $("voice_volume").value = s.voice_volume;
  $("voice_volume_out").textContent = `${s.voice_volume}%`;
  for (const id of ["briefing_auto", "briefing_news", "persona_enabled", "memory_enabled", "offline_fallback"]) $(id).setAttribute("aria-checked", String(s[id]));
  for (const id of ["briefing_city", "briefing_calendar", "music_dir", "nickname"]) if (document.activeElement !== $(id)) $(id).value = s[id];
  renderPersonas();
  renderAlarmRingtones();
  renderContacts();
  renderModel();
  renderCommands();
  renderAi(true);
  renderVoice();
  renderDownloadState();
  renderSidebarStatus();
  syncAllSelects();
  applyLayout();
}

function renderDownloadState() {
  const row = $("ov_model_row");
  if (!row) return;
  const st = downloadState;
  if (!st || st.phase === "ready") {
    row.hidden = true;
    return;
  }
  row.hidden = false;
  const desc = $("mdl_desc");
  const prog = $("mdl_prog");
  const bar = $("mdl_bar");
  const cancelBtn = $("mdl_cancel");
  const retryBtn = $("mdl_retry");
  if (st.phase === "verifying") {
    desc.textContent = tx("dl_verify");
    prog.hidden = false;
    bar.style.width = "100%";
    cancelBtn.hidden = true;
    retryBtn.hidden = true;
  } else if (st.phase === "failed") {
    const errKey =
      st.error_kind === "offline"
        ? "dl_err_offline_l"
        : st.error_kind === "disk_full"
          ? "dl_err_disk_l"
          : st.error_kind === "checksum"
            ? "dl_err_checksum_l"
            : st.error_kind === "cancelled"
              ? "dl_err_cancelled_l"
              : null;
    desc.textContent = errKey ? tx(errKey) : st.error || tx("dl_hub_err_t");
    prog.hidden = true;
    bar.style.width = "0%";
    cancelBtn.hidden = true;
    retryBtn.hidden = false;
    const retryKey =
      st.error_kind === "offline" || st.error_kind === "cancelled"
        ? "dl_resume"
        : st.error_kind === "checksum"
          ? "dl_again"
          : "dl_retry";
    retryBtn.textContent = tx(retryKey);
  } else {
    const pct = st.percent ?? 0;
    desc.textContent = tx("mdl_progress", { p: pct });
    prog.hidden = false;
    bar.style.width = `${Math.min(100, Math.max(0, pct))}%`;
    cancelBtn.hidden = false;
    retryBtn.hidden = true;
  }
}

function currentAiProvider() {
  return aiProviders.find((x) => x.id === settings?.ai_provider) ?? null;
}

function syncAiKeyButton(p = currentAiProvider()) {
  const btn = $("ai_key_save");
  const hasDraft = $("ai_key").value.trim().length > 0;
  const removeMode = Boolean(p?.has_key) && !hasDraft;
  btn.textContent = removeMode ? tx("js_delete") : tx("js_save");
  btn.classList.toggle("primary", !removeMode);
  btn.classList.toggle("danger", removeMode);
  btn.disabled = !p || (!p.has_key && !hasDraft);
  btn.setAttribute(
    "aria-label",
    removeMode ? tx("js_ai_key_delete_aria", { name: p.name }) : p ? tx("js_ai_key_save_aria", { name: p.name }) : tx("js_ai_key_save_plain"),
  );
}

function renderAi(skipModel = false) {
  if (!settings) return;
  if (!skipModel) renderModel(); // catatan pengenalan suara ikut berubah saat API key diisi
  pressed("ai_provider", settings.ai_provider);
  const p = currentAiProvider();
  $("ai_none_banner").hidden = !!p;
  $("ai_details").hidden = !p;
  $("ai_test").disabled = !p || !p.has_key;
  if (!p) {
    syncAiKeyButton(null);
    applyLayout();
    return;
  }
  $("ai_key_title").textContent = tx("js_ai_key_title", { name: p.name });
  const note = $("ai_key_note");
  note.textContent = (p.has_key ? tx("js_ai_key_stored") : tx("js_ai_key_empty")) + " ";
  const link = document.createElement("button");
  link.className = "link";
  link.textContent = tx("js_ai_key_get");
  link.addEventListener("click", () => invoke("open_link", { url: p.key_url }).catch((e) => toast(String(e), true)));
  note.append(link);
  $("ai_key").placeholder = p.has_key ? tx("js_ai_key_placeholder_saved") : tx("ui_paste_api_key");
  if (!p.has_key) $("ai_model_note").textContent = tx("ui_automatically_picks_a_default_model_that_is");
  syncAiKeyButton(p);
  renderModelList(p);
  applyLayout();
}

// Daftar model diambil dari penyedia (sekali per penyedia + key).
const modelLists = {};
function renderModelList(p) {
  const sel = $("ai_model");
  const list = modelLists[p.id] ?? [];
  const current = settings.ai_model;
  const names = current && !list.includes(current) ? [current, ...list] : list;
  sel.replaceChildren(new Option(tx("js_auto_recommended"), ""), ...names.map((m) => new Option(m, m)));
  sel.value = current;
  syncSelect(sel);
  if (p.has_key && !(p.id in modelLists)) loadModelList(p);
}
async function loadModelList(p) {
  modelLists[p.id] = [];
  try {
    modelLists[p.id] = await invoke("ai_models", { provider: p.id });
    $("ai_model_note").textContent = tx("ui_automatically_picks_a_default_model_that_is");
  } catch (err) {
    delete modelLists[p.id];
    $("ai_model_note").textContent = tx("js_model_list_failed", { error: err });
    return;
  }
  if (settings.ai_provider === p.id) renderModelList(p);
}

const VOICE_NAMES = { "voice-id": "Bahasa Indonesia", "voice-en-gb": "English (Alan)", "voice-en-us": "English (Lessac)" };
const LANG_NAME_KEYS = { "id-ID": "js_lang_id", "en-GB": "js_lang_en_gb", "en-US": "js_lang_en_us" };

const LOCALES = { "voice-id": "id-ID", "voice-en-gb": "en-GB", "voice-en-us": "en-US" };

async function loadVoiceStatus() {
  try {
    voiceStatus = await invoke("voice_status");
  } catch {
    voiceStatus = { windows_voice: null, engine: null };
  }
  renderVoice();
}

// Sama dengan voice::prefers_windows: Otomatis = Windows untuk Bahasa Indonesia.
function prefersWindows() {
  if (settings.tts === "windows") return true;
  if (settings.tts === "piper") return false;
  return (LOCALES[settings.voice] ?? "id-ID") === "id-ID";
}

function ttsModeOf(s) {
  if (!s?.voice_enabled) return "off";
  if (s.tts === "windows" || s.tts === "piper") return s.tts;
  return (LOCALES[s.voice] ?? "id-ID") === "id-ID" ? "windows" : "piper";
}

function renderVoice() {
  if (!settings) return;
  const mode = ttsModeOf(settings);
  const locale = LOCALES[settings.voice] ?? "id-ID";
  const lang = tx(LANG_NAME_KEYS[locale]);
  $("voice_text_only_banner").hidden = mode !== "off";
  $("voice_chime_row").hidden = mode === "off";
  $("voice_speed_row").hidden = mode === "off";
  $("voice_vol_row").hidden = mode === "off";
  $("winvoice_row").hidden = mode !== "windows" || !!voiceStatus.windows_voice;
  $("winvoice_note").textContent = tx("js_winvoice_help", { lang });
  $("voice_choice_row").hidden = mode !== "piper";
  $("voice_dl_row").hidden = mode !== "piper";
  if (mode === "off") {
    $("tts_note").textContent = tx("js_tts_off_note");
  } else if (mode === "windows") {
    $("tts_note").textContent = voiceStatus.windows_voice
      ? tx("js_tts_windows_active", { voice: voiceStatus.windows_voice })
      : tx("js_tts_windows_missing", { lang });
  } else {
    $("tts_note").textContent = tx("js_tts_piper");
  }
  const m = models.find((x) => x.key === settings.voice);
  const engine = models.find((x) => x.key === "piper");
  const busy = downloading === settings.voice;
  const installed = !!m?.installed && !!engine?.installed;
  const mb = (m ? m.approx_mb : 0) + (engine && !engine.installed ? engine.approx_mb : 0);
  $("voice_title").textContent = tx("js_voice_title", { name: VOICE_NAMES[settings.voice] ?? "" });
  $("voice_note").textContent = installed
    ? tx("js_installed_here")
    : tx(engine && !engine.installed ? "js_voice_not_downloaded_engine" : "js_voice_not_downloaded", { mb });
  $("voice_download").hidden = installed;
  $("voice_download").disabled = busy;
  $("voice_download").textContent = busy ? tx("js_downloading") : tx("js_download_voice");
  $("voice_progress").hidden = !busy;
  $("test_voice").disabled = mode === "off" || (!installed && !voiceStatus.engine);
  applyLayout();
}

const KIND_LABEL_KEYS = { app: "js_kind_app", url: "js_kind_url", shell: "js_kind_shell" };
const KIND_HINT = { app: "C:\\Program Files\\…\\app.exe", url: "https://…", shell: "start slack & start chrome" };

function renderCommands() {
  const list = $("cmd_list");
  list.innerHTML = "";
  const cmds = settings?.commands ?? [];
  $("cmd_empty").hidden = cmds.length > 0;
  $("cmd_export").disabled = !cmds.some((c) => c.phrase && c.target);
  cmds.forEach((c, i) => {
    const row = document.createElement("div");
    row.className = "cmd";
    const phrase = document.createElement("input");
    phrase.className = "input";
    phrase.placeholder = tx("js_cmd_phrase_placeholder");
    phrase.value = c.phrase;
    phrase.setAttribute("aria-label", tx("js_cmd_phrase"));
    const kind = document.createElement("select");
    kind.className = "select";
    kind.setAttribute("aria-label", tx("js_cmd_kind"));
    for (const [v, labelKey] of Object.entries(KIND_LABEL_KEYS)) {
      const o = document.createElement("option");
      o.value = v;
      o.textContent = tx(labelKey);
      kind.append(o);
    }
    kind.value = c.kind;
    const target = document.createElement("input");
    target.className = "input mono";
    target.placeholder = KIND_HINT[c.kind];
    target.value = c.target;
    target.setAttribute("aria-label", tx("js_cmd_target"));
    const del = document.createElement("button");
    del.className = "icon-btn";
    del.textContent = "×";
    del.title = tx("js_delete");
    del.setAttribute("aria-label", tx("js_cmd_delete"));

    const update = () => {
      const next = settings.commands.map((x, j) =>
        j === i ? { phrase: phrase.value.trim(), kind: kind.value, target: target.value.trim() } : x,
      );
      // Baris yang belum lengkap disimpan nanti, saat kedua kolom terisi.
      if (next[i].phrase && next[i].target) saveCommands(next);
      else settings = { ...settings, commands: next };
    };
    phrase.addEventListener("change", update);
    target.addEventListener("change", update);
    kind.addEventListener("change", () => {
      target.placeholder = KIND_HINT[kind.value];
      update();
    });
    del.addEventListener("click", () => saveCommands(settings.commands.filter((_, j) => j !== i)));
    row.append(phrase, kind, target, del);
    list.append(row);
    upgradeSelect(kind);
  });
}

async function saveCommands(commands) {
  return save({ commands });
}

const PREBUILT_WAKES = new Set([
  "wake-hey-jarvis",
  "wake-hey-luna",
  "wake-alexa",
]);
/** Model BETA Hey Jarvis v2 (LiveKit WakeWord); sama dengan `models::HEY_JARVIS_V2`. */
const WAKE_V2_KEY = "wake-hey-jarvis-v2";
let queuedWake = null;

async function downloadWake(key) {
  if (downloading) {
    if (downloading !== key) queuedWake = key;
    return;
  }
  downloading = key;
  renderWake();
  try {
    await invoke("download_model", { key });
    toast(tx("js_wake_installed"));
  } catch (err) {
    toast(String(err), true);
  } finally {
    downloading = null;
    try {
      await loadModels();
    } catch (err) {
      renderWake();
      toast(String(err), true);
    }
    const next = queuedWake;
    queuedWake = null;
    if (next && !models.some((x) => x.key === next && x.installed)) {
      downloadWake(next);
    }
  }
}

function renderWake() {
  if (!settings) return;
  const key = wakeKey(settings.prefix);
  const m = models.find((x) => x.key === key);
  const busy = downloading === key;
  $("wake_title").textContent = tx("js_wake_title", { prefix: settings.prefix });
  $("wake_note").textContent = m?.installed ? tx("js_wake_note_installed") : tx("js_wake_note_missing");
  // Semua prefix di daftar bisa dipilih; modelnya diunduh dari sini kalau belum terpasang.
  for (const b of $("prefix").children) {
    const k = wakeKey(b.dataset.value);
    b.disabled = !PREBUILT_WAKES.has(k);
  }
  $("wake_download").hidden = !!m?.installed;
  $("wake_download").disabled = busy;
  $("wake_download").textContent = busy ? tx("js_downloading") : tx("js_wake_download");
  renderWakeV2();
}

// Pilihan BETA hanya relevan untuk prefix "Hey Jarvis" (satu-satunya yang punya model v2).
function renderWakeV2() {
  if (!settings) return;
  const row = $("wake_v2_row");
  row.hidden = wakeKey(settings.prefix) !== "wake-hey-jarvis";
  if (row.hidden) return;
  const installed = models.some((x) => x.key === WAKE_V2_KEY && x.installed);
  const busy = downloading === WAKE_V2_KEY;
  for (const b of $("wake_engine").children) b.disabled = busy;
  $("wake_v2_note").textContent = busy
    ? tx("js_wake_v2_downloading")
    : settings.wake_v2 && !installed
      ? tx("js_wake_v2_missing")
      : tx("js_wake_v2_note");
}

let sttCloudTab = "groq";

// Sama dengan ear::cloud::engine: Otomatis = Groq kalau ada key-nya, lalu Gemini, lalu lokal.
function sttEngine() {
  if (!settings) return "local";
  if (settings.stt !== "auto") return settings.stt;
  const has = (id) => aiProviders.some((p) => p.id === id && p.has_key);
  return has("groq") ? "groq" : has("gemini") ? "gemini" : "local";
}

function syncSttKeyButton(cp = aiProviders.find((x) => x.id === sttCloudTab) ?? null) {
  const btn = $("stt_api_save");
  if (!btn) return;
  const hasDraft = $("stt_api_key").value.trim().length > 0;
  const removeMode = Boolean(cp?.has_key) && !hasDraft;
  btn.textContent = removeMode ? tx("js_delete") : tx("js_save");
  btn.classList.toggle("primary", !removeMode);
  btn.classList.toggle("danger", removeMode);
  btn.disabled = !cp || (!cp.has_key && !hasDraft);
}

function renderModel() {
  if (!settings) return;
  renderWake();
  renderVoice();
  const engine = sttEngine();
  const hasKey = (id) => aiProviders.some((p) => p.id === id && p.has_key);
  const localKey = settings.whisper_model === "turbo" ? "turbo" : "id";
  const hasLocal = (k) => models.some((x) => x.key === k && x.installed);
  const activeLocal = settings.stt === "auto"
    ? (hasLocal(localKey) ? localKey : hasLocal("id") ? "id" : hasLocal("turbo") ? "turbo" : null)
    : (hasLocal(localKey) ? localKey : null);

  if (engine === "groq" && hasKey("groq")) {
    $("stt_note").textContent = tx("js_stt_ready_groq");
  } else if (engine === "gemini" && hasKey("gemini")) {
    $("stt_note").textContent = tx("js_stt_ready_gemini");
  } else if (engine === "local" && activeLocal) {
    const name = tx(activeLocal === "turbo" ? "js_stt_model_turbo_name" : "js_stt_model_id_name");
    $("stt_note").textContent = tx("js_stt_ready_local", { name });
  } else {
    $("stt_note").textContent = tx("js_stt_need_setup");
  }
  const sttReady =
    (engine === "groq" && hasKey("groq")) ||
    (engine === "gemini" && hasKey("gemini")) ||
    (engine === "local" && Boolean(activeLocal));
  const needsStt = settings.jarvis_enabled && !sttReady;
  if ($("ov_stt_alert")) $("ov_stt_alert").hidden = !needsStt;
  if ($("nav_stt_badge")) $("nav_stt_badge").hidden = !needsStt;

  $("stt_cloud_row").hidden = settings.stt === "local";
  $("stt_local_row").hidden = settings.stt === "groq" || settings.stt === "gemini";

  pressed("stt_cloud_provider", sttCloudTab);
  const cp = aiProviders.find((p) => p.id === sttCloudTab) ?? null;
  const sttNote = $("stt_api_note");
  if (cp) {
    sttNote.textContent = (cp.has_key ? tx("js_ai_key_stored") : tx("js_ai_key_empty")) + " ";
    const link = document.createElement("button");
    link.type = "button";
    link.className = "link";
    link.textContent = tx("js_ai_key_get");
    link.addEventListener("click", () => invoke("open_link", { url: cp.key_url }).catch((e) => toast(String(e), true)));
    sttNote.append(link);
    $("stt_api_key").placeholder = cp.has_key ? tx("js_ai_key_placeholder_saved") : tx("ui_paste_api_key");
  } else {
    sttNote.textContent = "";
  }
  syncSttKeyButton(cp);

  for (const key of ["id", "turbo"]) {
    const card = document.querySelector(`.stt-model-card[data-model="${key}"]`);
    const pick = card?.querySelector("[data-pick]");
    const m = models.find((x) => x.key === key);
    const installed = Boolean(m?.installed);
    const busy = downloading === key;
    if (card) card.classList.toggle("is-selected", localKey === key);
    if (pick) pick.setAttribute("aria-pressed", String(localKey === key));
    $(`loc_${key}_badge`).hidden = !installed || busy;
    $(`loc_${key}_prog`).hidden = !busy;
    const note = $(`loc_${key}_note`);
    if (!busy && !note.dataset.err) note.hidden = true;
    const btn = $(`loc_${key}_btn`);
    btn.disabled = Boolean(downloading);
    if (busy) {
      btn.textContent = tx("js_downloading");
      btn.classList.add("primary");
      btn.classList.remove("danger");
    } else if (installed) {
      btn.textContent = tx("js_remove");
      btn.classList.remove("primary");
      btn.classList.add("danger");
    } else {
      btn.textContent = tx("js_download_mb", { mb: m ? m.approx_mb : (key === "id" ? 264 : 574) });
      btn.classList.add("primary");
      btn.classList.remove("danger");
    }
  }
  $("accel_note").textContent = gpuBuild
    ? tx("ui_automatically_uses_the_gpu_when_available_an")
    : tx("js_no_gpu_build");
  applyLayout();
}

let saveQueue = Promise.resolve();

function save(patch) {
  saveQueue = saveQueue.then(() => persistSettings(patch));
  return saveQueue;
}

function mergeIncompleteCommands(savedCommands, currentCommands) {
  const drafts = (currentCommands ?? []).filter((c) => !c.phrase || !c.target);
  if (!drafts.length) return savedCommands;
  const same = (a, b) => a.phrase === b.phrase && a.kind === b.kind && a.target === b.target;
  const extra = drafts.filter((d) => !savedCommands.some((s) => same(s, d)));
  return extra.length ? [...savedCommands, ...extra] : savedCommands;
}

async function persistSettings(patch) {
  try {
    const saved = await invoke("save_settings", { patch });
    if ("jarvis_enabled" in patch) {
      micMuted = await invoke("get_mic_muted").catch(() => micMuted);
    }
    // Baca baris belum lengkap dari state terbaru setelah simpan selesai agar edit atau
    // baris dari tombol "+" yang terjadi selama request berlangsung tidak ikut hilang.
    settings =
      !("commands" in patch) && settings?.commands
        ? { ...saved, commands: mergeIncompleteCommands(saved.commands ?? [], settings.commands) }
        : saved;
    render(settings);
    toast(tx("js_saved"));
    return true;
  } catch (err) {
    render(settings);
    if ("hotkey" in patch) $("hotkey").classList.add("invalid");
    toast(String(err), true);
    return false;
  }
}

let lastMicName = null;
let lastEarStatus = null;
let lastHeard = null;
let appVersion = "";
let displayCount = 1;

function renderMonitorBanner() {
  $("monitor_banner").hidden = !(settings?.island_monitor === "secondary" && displayCount < 2);
}

async function loadDisplays() {
  displayCount = await invoke("display_count").catch(() => 1);
  renderMonitorBanner();
}

function renderStatus(st) {
  $("ear_status").classList.toggle("bad", !st.ok);
  $("ear_mic_privacy").hidden = Boolean(st.ok);
  lastEarStatus = st;
  $("ear_message").textContent = st.message || tx("ui_getting_ready");
  $("mic_name").textContent = st.mic ? tx("js_mic_in_use", { name: st.mic }) : tx("js_mic_auto");
  if (st.mic && st.mic !== lastMicName) {
    lastMicName = st.mic;
    loadMics();
  }
}

async function loadMics() {
  const mics = await invoke("list_microphones");
  const sel = $("mic_device");
  sel.innerHTML = "";
  const def = document.createElement("option");
  def.value = "";
  def.textContent = tx("js_mic_default_option");
  sel.append(def);
  for (const m of mics) {
    const o = document.createElement("option");
    o.value = m.id;
    o.textContent =
      m.is_headset && !m.name.toLowerCase().includes("headset")
        ? `${m.name} (Headset)`
        : m.name;
    sel.append(o);
  }
  if (settings) sel.value = settings.mic_device ?? "";
  syncSelect(sel);
}

async function loadModels() {
  models = await invoke("model_status");
  renderModel();
  loadVoiceStatus();
}

// ---------- Riwayat ----------
const HIST_PAGE = 50;
const histDateFmt = () => new Intl.DateTimeFormat(i18n.language === "id" ? "id-ID" : "en-US", { dateStyle: "medium", timeStyle: "short" });
let historyEntries = [];
let historyLimit = HIST_PAGE;
let historyQuery = "";

async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text);
    toast(tx("js_answer_copied"));
  } catch {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.append(ta);
    ta.select();
    const ok = document.execCommand("copy");
    ta.remove();
    toast(ok ? tx("js_answer_copied") : tx("js_answer_copy_failed"), !ok);
  }
}

function histRow(e) {
  const row = document.createElement("div");
  row.className = "hist";
  const meta = document.createElement("div");
  meta.className = "meta";
  const t = new Date(e.at);
  const when = isNaN(t) ? e.at : histDateFmt().format(t);
  const info = document.createElement("span");
  info.textContent = [when, e.action, e.latency_ms ? tx("js_latency", { seconds: (e.latency_ms / 1000).toFixed(1).replace(".", i18n.language === "id" ? "," : ".") }) : ""].filter(Boolean).join(" · ");
  meta.append(info);
  if (e.reply) {
    const copy = document.createElement("button");
    copy.className = "btn copy-btn";
    copy.type = "button";
    copy.textContent = tx("js_copy");
    copy.title = tx("js_copy_answer");
    copy.addEventListener("click", () => copyText(e.reply));
    meta.append(copy);
  }
  const you = document.createElement("div");
  you.className = "you";
  you.textContent = e.heard;
  const jv = document.createElement("div");
  jv.className = "jv";
  jv.textContent = e.reply;
  row.append(meta, you, jv);
  return row;
}

function renderHistory() {
  const list = $("history_list");
  const q = historyQuery.trim().toLowerCase();
  const filtered = q
    ? historyEntries.filter((e) =>
        `${e.heard ?? ""} ${e.reply ?? ""} ${e.action ?? ""}`.toLowerCase().includes(q),
      )
    : historyEntries;
  const shown = filtered.slice(0, historyLimit);
  list.replaceChildren(...shown.map(histRow));
  const remaining = filtered.length - shown.length;
  $("history_more_wrap").hidden = remaining <= 0;
  if (remaining > 0) {
    $("history_more").textContent = tx("js_history_more", { count: remaining });
  }
  $("history_empty").textContent = q ? tx("js_history_no_match") : tx("ui_no_conversations_yet");
  $("history_empty").hidden = filtered.length > 0;
}

async function loadHistory() {
  historyEntries = await invoke("get_history");
  historyLimit = HIST_PAGE;
  renderHistory();
}

$("history_search").addEventListener("input", (e) => {
  historyQuery = e.target.value;
  historyLimit = HIST_PAGE;
  renderHistory();
});
$("history_more").addEventListener("click", () => {
  historyLimit += HIST_PAGE;
  renderHistory();
});

$("history_clear").addEventListener("click", async () => {
  try {
    await invoke("clear_history");
    historyQuery = "";
    $("history_search").value = "";
    await loadHistory();
    toast(tx("js_history_cleared"));
  } catch (err) {
    toast(String(err), true);
  }
});
listen("history://added", (e) => {
  historyEntries = [e.payload, ...historyEntries].slice(0, 300);
  if ((activeTab === "tools" && subTabs.tools === "history") || searchQuery.trim()) renderHistory();
});

// ---------- Persiapan pertama ----------
let lastSetup = null;
async function loadSetup() {
  const st = await invoke("setup_status");
  const required = st.items.filter((i) => !i.optional);
  const box = $("setup");
  box.hidden = required.length === 0 && !st.running;
  if (box.hidden) return;
  const mb = st.items.reduce((n, i) => n + i.approx_mb, 0);
    lastSetup = st;
  $("setup_title").textContent = st.running ? tx("js_setup_running") : tx("ui_set_up_gogojarvis");
  if (!st.running) $("setup_note").textContent = tx("js_setup_note", { items: st.items.map((i) => i.label).join(", "), mb });
  $("setup_start").hidden = st.running;
  $("setup_progress").hidden = !st.running;
}

$("setup_start").addEventListener("click", async () => {
  $("setup").classList.remove("bad");
  await invoke("setup_start");
  await loadSetup();
});
listen("setup://progress", async (e) => {
  const p = e.payload;
  if (p.done) {
    await loadModels();
    await loadSetup();
    if (p.errors.length) {
      $("setup").hidden = false;
      $("setup").classList.add("bad");
      $("setup_title").textContent = tx("js_setup_partial");
      $("setup_note").textContent = p.errors.join(" ");
      $("setup_start").hidden = false;
      $("setup_start").textContent = tx("js_retry");
    } else {
      toast(tx("js_setup_ready"));
    }
    return;
  }
  $("setup").hidden = false;
  $("setup_start").hidden = true;
  $("setup_progress").hidden = false;
  $("setup_title").textContent = tx("js_setup_step", { step: p.step, total: p.total });
  $("setup_note").textContent = tx("js_setup_downloading", { label: p.label });
  setupStep = p;
  setSetupBar(0);
});
// Bar persiapan menunjukkan kemajuan total semua langkah, jadi tidak kembali ke 0
// setiap pindah file.
let setupStep = null;
function setSetupBar(frac) {
  if (!setupStep) return;
  const pct = ((setupStep.step - 1 + Math.min(frac, 1)) / setupStep.total) * 100;
  $("setup_bar").style.width = `${pct.toFixed(1)}%`;
}

function setDrawerOpen(open) {
  const shell = $("app_shell");
  if (!shell) return;
  shell.classList.toggle("drawer-open", open);
  $("drawer_btn")?.setAttribute("aria-expanded", String(open));
}

function syncSidebarSub() {
  for (const btn of document.querySelectorAll(".nav-sub[data-jump][data-sub]")) {
    const on = btn.dataset.jump === activeTab && btn.dataset.sub === subTabs[activeTab];
    if (on) btn.setAttribute("aria-current", "page");
    else btn.removeAttribute("aria-current");
  }
}

function setSubTab(panelName, subName, loadData = true) {
  if (!(panelName in subTabs)) return;
  subTabs[panelName] = subName;
  syncSidebarSub();
  const panel = document.querySelector(`.panel[data-panel="${panelName}"]`);
  if (!panel) return;
  for (const btn of panel.querySelectorAll('.sub-tabs [role="tab"]')) {
    const on = btn.dataset.sub === subName;
    btn.setAttribute("aria-selected", String(on));
    btn.tabIndex = on ? 0 : -1;
  }
  for (const pane of panel.querySelectorAll(":scope > .sub-pane")) {
    pane.hidden = pane.dataset.subpane !== subName;
  }
  if (!loadData) return;
  if (panelName === "tools") {
    if (subName === "timer") loadTimers();
    else if (subName === "history") loadHistory();
    else if (subName === "changelog") loadChangelog();
  }
}

for (const list of document.querySelectorAll('.sub-tabs[role="tablist"]')) {
  const panelName = list.closest(".panel")?.dataset.panel;
  if (!panelName) continue;
  list.addEventListener("click", (e) => {
    const btn = e.target.closest('[role="tab"]');
    if (!btn) return;
    setSubTab(panelName, btn.dataset.sub);
    $("main_content").scrollTop = 0;
  });
  list.addEventListener("keydown", (e) => {
    const btns = [...list.querySelectorAll('[role="tab"]')];
    const idx = btns.indexOf(document.activeElement);
    if (idx < 0) return;
    let next = -1;
    if (e.key === "ArrowRight") next = (idx + 1) % btns.length;
    else if (e.key === "ArrowLeft") next = (idx - 1 + btns.length) % btns.length;
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = btns.length - 1;
    if (next >= 0) {
      e.preventDefault();
      btns[next].focus();
      setSubTab(panelName, btns[next].dataset.sub);
    }
  });
}

$("drawer_btn")?.addEventListener("click", () => {
  const isOpen = $("app_shell")?.classList.contains("drawer-open");
  setDrawerOpen(!isOpen);
});
$("drawer_backdrop")?.addEventListener("click", () => setDrawerOpen(false));
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && $("app_shell")?.classList.contains("drawer-open")) {
    setDrawerOpen(false);
    $("drawer_btn")?.focus();
  }
});

// Navigasi tab
function openTab(tabId, subTab) {
  const alias = TAB_ALIASES[tabId];
  if (alias) {
    tabId = alias[0];
    if (!subTab) subTab = alias[1];
  }
  activeTab = tabId;
  if (subTab && tabId in subTabs) subTabs[tabId] = subTab;
  searchQuery = "";
  $("settings_search").value = "";
  closeAllSelects();
  setDrawerOpen(false);
  if (tabId in subTabs) setSubTab(tabId, subTabs[tabId], false);
  else syncSidebarSub();
  applyLayout();
  const navText = document.querySelector(`.nav[data-tab="${tabId}"] .nav-main > span:last-child`)?.textContent;
  if (navText && $("compact_title")) $("compact_title").textContent = navText;
  $("main_content").scrollTop = 0;
  if (tabId === "input") loadMics();
  if (tabId === "voice") loadVoiceStatus();
  if (tabId === "ai") loadMemory();
  if (tabId === "commands") loadMisses();
  if (tabId === "island") loadDisplays();
  if (tabId === "tools") {
    if (subTabs.tools === "timer") loadTimers();
    else if (subTabs.tools === "history") loadHistory();
    else if (subTabs.tools === "changelog") loadChangelog();
  }
}

document.querySelectorAll(".nav").forEach((n) =>
  n.addEventListener("click", () => openTab(n.dataset.tab)),
);

$("tablist").addEventListener("keydown", (e) => {
  const tabs = [...document.querySelectorAll("#tablist .nav")].filter((t) => !t.hidden);
  const idx = tabs.indexOf(document.activeElement);
  if (idx < 0) return;
  let next = -1;
  if (e.key === "ArrowDown") next = (idx + 1) % tabs.length;
  else if (e.key === "ArrowUp") next = (idx - 1 + tabs.length) % tabs.length;
  else if (e.key === "Home") next = 0;
  else if (e.key === "End") next = tabs.length - 1;
  if (next >= 0) {
    e.preventDefault();
    tabs[next].focus();
    openTab(tabs[next].dataset.tab);
  }
});

document.querySelectorAll("[data-jump]").forEach((btn) =>
  btn.addEventListener("click", () => openTab(btn.dataset.jump, btn.dataset.sub)),
);
document.querySelectorAll("[data-try-chip]").forEach((btn) =>
  btn.addEventListener("click", () => {
    if (!settings?.jarvis_enabled) {
      toast(tx("js_turn_on_jarvis_first"), true);
      return;
    }
    invoke("talk_now").catch((err) => toast(String(err), true));
  }),
);
$("btn_enable_island_1")?.addEventListener("click", () => save({ island_enabled: true }));
$("island_enabled_2")?.addEventListener("click", () => save({ island_enabled: !settings.island_enabled }));
$("btn_try_voice").addEventListener("click", () => {
  if (!settings?.jarvis_enabled) {
    toast(tx("js_turn_on_jarvis_first"), true);
    return;
  }
  invoke("talk_now").catch((err) => toast(String(err), true));
});
$("mdl_cancel").addEventListener("click", () => {
  invoke("cancel_download").catch((err) => toast(String(err), true));
});
$("mdl_retry").addEventListener("click", () => {
  invoke("retry_download").catch((err) => toast(String(err), true));
});

for (const id of ["jarvis_enabled", "island_enabled", "launch_at_startup", "auto_update", "reduce_motion", "mascot_expressive", "island_greeting", "island_media", "island_lyrics", "pomodoro_enabled", "island_timer", "island_hw_monitor", "island_volume_hud", "island_hardware_hud", "meeting_mode_enabled", "meeting_auto_dnd_pause", "island_privacy", "hide_from_capture", "island_shelf", "island_calendar", "pomodoro_dnd", "pomodoro_auto_next", "pomodoro_sound", "island_notifications", "island_hide_windows_banner", "island_update_notif", "read_incoming_messages", "chime_enabled", "voice_barge_in", "dictation_enabled", "dictation_cleanup", "stt_glossary_contacts", "history_enabled", "briefing_auto", "briefing_news", "persona_enabled", "memory_enabled", "offline_fallback"]) {
  $(id).addEventListener("click", () => save({ [id]: !settings[id] }));
}
$("jarvis_mic_active").addEventListener("click", async () => {
  try {
    micMuted = await invoke("set_mic_muted", { muted: !micMuted });
    $("jarvis_mic_active").setAttribute("aria-checked", String(!micMuted));
    renderSidebarStatus();
    toast(micMuted ? tx("js_mic_muted") : tx("js_mic_on"));
  } catch (err) {
    toast(String(err), true);
  }
});
$("open_notifications").addEventListener("click", () => invoke("open_notifications_settings").catch((e) => toast(String(e), true)));
for (const id of ["open_welcome", "open_welcome_ov"]) {
  $(id)?.addEventListener("click", () => invoke("open_welcome").catch((e) => toast(String(e), true)));
}
$("ov_lang_seg")?.addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (b && !b.disabled) save({ ui_language: b.dataset.value });
});
$("ov_theme_seg")?.addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (b && !b.disabled) save({ theme: b.dataset.value });
});
$("hotkey").addEventListener("change", (e) => save({ hotkey: e.target.value.trim() }));
$("dictation_hotkey").addEventListener("change", (e) => save({ dictation_hotkey: e.target.value }));
$("island_content").addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (!b || b.disabled) return;
  const v = b.dataset.value;
  save({
    island_clock: v === "clock" || v === "all",
    island_battery: v === "battery" || v === "all",
  });
});
for (const id of ["ui_language", "theme", "island_style", "island_physics", "island_monitor", "island_visibility", "pomodoro_preset", "prefix", "stt", "acceleration"]) {
  $(id).addEventListener("click", async (e) => {
    const b = e.target.closest("button");
    if (!b || b.disabled) return;
    if (id === "stt" && (b.dataset.value === "groq" || b.dataset.value === "gemini")) {
      sttCloudTab = b.dataset.value;
    }
    await save({ [id]: b.dataset.value });
    if (id === "island_monitor") loadDisplays();
    if (id === "prefix") {
      const key = wakeKey(b.dataset.value);
      if (PREBUILT_WAKES.has(key) && !models.some((x) => x.key === key && x.installed)) {
        downloadWake(key);
      }
    }
  });
}
$("btn_monitor_primary").addEventListener("click", () => save({ island_monitor: "primary" }));
$("ov_island_style").addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (!b || b.disabled) return;
  save({ island_style: b.dataset.value });
});
$("tts_mode").addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (!b || b.disabled) return;
  const v = b.dataset.value;
  const patch = v === "off" ? { voice_enabled: false } : { voice_enabled: true, tts: v };
  save(patch).then(loadVoiceStatus);
});
$("wake_engine").addEventListener("click", async (e) => {
  const b = e.target.closest("button");
  if (!b || b.disabled) return;
  const v2 = b.dataset.value === "v2";
  await save({ wake_v2: v2 });
  if (v2 && !models.some((x) => x.key === WAKE_V2_KEY && x.installed)) downloadWake(WAKE_V2_KEY);
});
$("hide_after_secs").addEventListener("change", (e) => save({ hide_after_secs: Number(e.target.value) }));
$("mascot_fps").addEventListener("change", (e) => save({ mascot_fps: Number(e.target.value) }));
$("language").addEventListener("change", (e) => save({ language: e.target.value }));
$("sensitivity").addEventListener("input", (e) => ($("sensitivity_out").textContent = e.target.value));
$("sensitivity").addEventListener("change", (e) => save({ sensitivity: Number(e.target.value) }));
$("mic_device").addEventListener("change", (e) => save({ mic_device: e.target.value || null }));
function uniqueGlossaryTerms(raw) {
  const seen = new Set();
  const out = [];
  for (const part of String(raw ?? "").split(/[,;\r\n]+/)) {
    const clean = part.replace(/[\x00-\x1f\x7f]/g, "").replace(/\s+/g, " ").trim();
    if (!clean) continue;
    const low = clean.toLowerCase();
    if (seen.has(low)) continue;
    seen.add(low);
    out.push(clean);
  }
  return out;
}
$("stt_glossary").addEventListener("input", (e) => e.target.classList.remove("invalid"));
$("stt_glossary").addEventListener("change", (e) => {
  const terms = uniqueGlossaryTerms(e.target.value);
  const formatted = terms.join(", ");
  const chars = [...formatted].length;
  if (terms.length > 100 || chars > 500) {
    e.target.classList.add("invalid");
    toast(tx("js_stt_glossary_limit", { count: terms.length, chars }), true);
    return;
  }
  e.target.classList.remove("invalid");
  save({ stt_glossary: formatted });
});
listen("display://changed", () => loadDisplays());
$("try").addEventListener("click", () => invoke("talk_now"));
// Pembaruan otomatis
let update = null;
function renderUpdate(u) {
  update = u;
  const btn = $("update_btn");
  const ovAlert = $("ov_upd_alert");
  const ovInstall = $("ov_upd_install");
  const navBadge = $("nav_upd_badge");
  btn.disabled = false;
  btn.classList.remove("primary");
  if (!u.enabled) {
    $("update_title").textContent = tx("ui_updates");
    $("update_note").textContent = tx("js_update_custom_build");
    btn.hidden = true;
    if (ovAlert) ovAlert.hidden = true;
    if (navBadge) navBadge.hidden = true;
    return;
  }
  btn.hidden = false;
  const hasAvail = Boolean(u.available);
  if (navBadge) navBadge.hidden = !hasAvail;
  if (ovAlert) {
    ovAlert.hidden = !hasAvail;
    if (hasAvail && ovInstall) {
      if (u.installing) {
        $("ov_upd_t").textContent = tx("js_update_installing", { version: u.available });
        $("ov_upd_d").textContent = u.percent == null ? tx("js_downloading") : tx("js_update_downloading", { percent: u.percent });
        ovInstall.disabled = true;
      } else {
        $("ov_upd_t").textContent = tx("ui_upd_ready_t", { version: u.available });
        $("ov_upd_d").textContent = tx("ui_upd_ready_d");
        ovInstall.disabled = false;
      }
    }
  }
  if (u.installing) {
    $("update_title").textContent = tx("js_update_installing", { version: u.available });
    $("update_note").textContent = u.percent == null ? tx("js_downloading") : tx("js_update_downloading", { percent: u.percent });
    btn.disabled = true;
  } else if (u.available) {
    $("update_title").textContent = tx("js_update_available", { version: u.available });
    $("update_note").textContent = tx("ui_upd_ready_d");
    btn.textContent = tx("js_update_install", { version: u.available });
    btn.classList.add("primary");
  } else if (u.error) {
    $("update_title").textContent = tx("js_update_check_failed");
    $("update_note").textContent = u.error;
    btn.textContent = tx("js_retry");
  } else {
    $("update_title").textContent = tx("js_update_latest");
    $("update_note").textContent = tx("js_update_version", { current: u.current });
    btn.textContent = tx("ui_check_for_updates");
  }
}
async function triggerUpdateInstallOrCheck() {
  const btn = $("update_btn");
  const ovInstall = $("ov_upd_install");
  btn.disabled = true;
  if (ovInstall) ovInstall.disabled = true;
  try {
    if (update?.available) {
      await invoke("install_update");
    } else {
      $("update_note").textContent = tx("js_update_checking");
      renderUpdate(await invoke("check_update"));
    }
  } catch (e) {
    $("update_title").textContent = tx("js_update_failed");
    $("update_note").textContent = String(e);
    toast(String(e), true);
  } finally {
    const lock = Boolean(update?.installing);
    btn.disabled = lock;
    if (ovInstall) ovInstall.disabled = lock;
  }
}
$("update_btn").addEventListener("click", triggerUpdateInstallOrCheck);
$("ov_upd_install")?.addEventListener("click", triggerUpdateInstallOrCheck);
listen("update://status", (e) => renderUpdate(e.payload));

$("open_logs").addEventListener("click", () => invoke("open_logs").catch((e) => toast(String(e), true)));
$("report_issue").addEventListener("click", () => invoke("report_issue").catch((e) => toast(String(e), true)));
$("ear_mic_privacy").addEventListener("click", () => invoke("open_mic_privacy").catch((e) => toast(String(e), true)));
$("voice").addEventListener("change", (e) => save({ voice: e.target.value }).then(loadVoiceStatus));
// Kembali dari Settings Windows setelah memasang suara: perbarui statusnya bila tab TTS & Persona aktif.
window.addEventListener("focus", () => {
  if (!settings) return;
  if (activeTab === "voice" || searchQuery.trim()) loadVoiceStatus();
  if (activeTab === "island" || searchQuery.trim()) loadDisplays();
});
$("open_speech").addEventListener("click", () => invoke("open_speech_settings").catch((e) => toast(String(e), true)));
$("voice_speed").addEventListener("input", (e) => {
  const label = `${(Number(e.target.value) / 100).toFixed(1)}x`;
  $("voice_speed_out").textContent = label;
  e.target.setAttribute("aria-valuetext", label);
});
$("voice_speed").addEventListener("change", (e) => save({ voice_speed: Number(e.target.value) }));
$("voice_volume").addEventListener("input", (e) => ($("voice_volume_out").textContent = `${e.target.value}%`));
$("voice_volume").addEventListener("change", (e) => save({ voice_volume: Number(e.target.value) }));
$("test_voice").addEventListener("click", async () => {
  $("test_voice").disabled = true;
  try {
    await invoke("test_voice");
  } catch (err) {
    toast(String(err), true);
  } finally {
    renderVoice();
  }
});
$("voice_download").addEventListener("click", async () => {
  const key = settings.voice;
  downloading = key;
  $("voice_progress_bar").style.width = "0%";
  renderVoice();
  try {
    await invoke("download_model", { key });
    toast(tx("js_voice_installed"));
  } catch (err) {
    toast(String(err), true);
  } finally {
    downloading = null;
    await loadModels();
  }
});
$("ai_provider").addEventListener("click", (e) => {
  const b = e.target.closest("button");
  // Model khusus milik penyedia lama tidak cocok untuk penyedia baru.
  if (b && b.dataset.value !== settings.ai_provider) {
    $("ai_key").value = "";
    save({ ai_provider: b.dataset.value, ai_model: "" });
  }
});
$("ai_model").addEventListener("change", (e) => save({ ai_model: e.target.value }));
$("ai_key").addEventListener("input", () => syncAiKeyButton());
$("ai_key").addEventListener("keydown", (e) => {
  if (e.key === "Enter" && $("ai_key").value.trim().length > 0) {
    e.preventDefault();
    $("ai_key_save").click();
  }
});
$("ai_key_save").addEventListener("click", async () => {
  const p = currentAiProvider();
  const draft = $("ai_key").value.trim();
  const deleting = Boolean(p?.has_key) && !draft;
  if (!p || (!p.has_key && !draft)) return;
  $("ai_key_save").disabled = true;
  try {
    aiProviders = await invoke("set_api_key", { provider: settings.ai_provider, key: draft });
    $("ai_key").value = "";
    delete modelLists[settings.ai_provider];
    if (deleting) $("ai_result").hidden = true;
    renderAi();
    toast(deleting ? tx("js_ai_key_deleted") : tx("js_ai_key_saved"));
  } catch (err) {
    toast(String(err), true);
  } finally {
    syncAiKeyButton();
  }
});
$("ai_test").addEventListener("click", async () => {
  const box = $("ai_result");
  box.hidden = false;
  box.classList.remove("bad");
  $("ai_result_text").textContent = tx("js_ai_connecting");
  $("ai_test").disabled = true;
  try {
    $("ai_result_text").textContent = tx("js_ai_connected", { answer: await invoke("test_ai") });
  } catch (err) {
    box.classList.add("bad");
    $("ai_result_text").textContent = String(err);
  } finally {
    renderAi();
  }
});
$("cmd_add").addEventListener("click", () => {
  // Tambah baris kosong di UI saja; disimpan saat ucapan dan target terisi.
  settings = { ...settings, commands: [...settings.commands, { phrase: "", kind: "app", target: "" }] };
  renderCommands();
  const inputs = $("cmd_list").querySelectorAll(".cmd:last-child .input");
  inputs[0]?.focus();
});

$("stt_cloud_provider").addEventListener("click", (e) => {
  const b = e.target.closest("button[data-value]");
  if (!b) return;
  sttCloudTab = b.dataset.value;
  $("stt_api_key").value = "";
  renderModel();
});
$("stt_api_key").addEventListener("input", () => syncSttKeyButton());
$("stt_api_save").addEventListener("click", async () => {
  const cp = aiProviders.find((p) => p.id === sttCloudTab);
  const draft = $("stt_api_key").value.trim();
  const deleting = Boolean(cp?.has_key) && !draft;
  if (!cp || (!cp.has_key && !draft)) return;
  $("stt_api_save").disabled = true;
  try {
    aiProviders = await invoke("set_api_key", { provider: sttCloudTab, key: draft });
    $("stt_api_key").value = "";
    delete modelLists[sttCloudTab];
    renderAi();
    toast(deleting ? tx("js_ai_key_deleted") : tx("js_ai_key_saved"));
  } catch (err) {
    toast(String(err), true);
  } finally {
    syncSttKeyButton();
  }
});

$("stt_model_cards").addEventListener("click", async (e) => {
  const pickBtn = e.target.closest("[data-pick]");
  if (pickBtn) {
    const key = pickBtn.dataset.pick;
    await save({ whisper_model: key });
    return;
  }
  const actBtn = e.target.closest("[data-model-btn]");
  if (!actBtn || downloading) return;
  const key = actBtn.dataset.modelBtn;
  const installed = models.some((m) => m.key === key && m.installed);
  const note = $(`loc_${key}_note`);
  delete note.dataset.err;
  note.hidden = true;
  if (installed) {
    try {
      await invoke("delete_model", { key });
      toast(tx("js_model_removed"));
      await loadModels();
    } catch (err) {
      toast(String(err), true);
    }
    return;
  }
  downloading = key;
  $(`loc_${key}_bar`).style.width = "0%";
  renderModel();
  try {
    await invoke("download_model", { key });
    await save({ whisper_model: key });
    toast(tx("js_model_installed"));
  } catch (err) {
    toast(String(err), true);
  } finally {
    downloading = null;
    await loadModels();
  }
});

$("wake_download").addEventListener("click", () => downloadWake(wakeKey(settings.prefix)));

// Kemajuan per model hanya boleh maju (unduhan dilanjutkan tidak membuat bar mundur).
const lastBytes = {};
listen("models://progress", (e) => {
  const p = e.payload;
  if (p.done) {
    delete lastBytes[p.key];
    if (p.error && (p.key === "id" || p.key === "turbo")) {
      const note = $(`loc_${p.key}_note`);
      if (note) {
        note.dataset.err = "1";
        note.hidden = false;
        note.textContent = p.error;
      }
    }
    return;
  }
  if (!p.total) return;
  if ((lastBytes[p.key] ?? 0) > p.downloaded) return;
  lastBytes[p.key] = p.downloaded;
  const frac = p.downloaded / p.total;
  const pct = `${Math.round(frac * 100)}%`;
  const mb = tx("js_progress_mb", { done: Math.round(p.downloaded / 1048576), total: Math.round(p.total / 1048576) });
  if (setupStep && !$("setup_progress").hidden && p.key === setupStep.key) {
    setSetupBar(frac);
    $("setup_note").textContent = `${tx("js_setup_downloading", { label: setupStep.label })} ${mb}`;
  }
  if (p.key === "id" || p.key === "turbo") {
    const bar = $(`loc_${p.key}_bar`);
    const note = $(`loc_${p.key}_note`);
    if (bar) bar.style.width = pct;
    if (note) {
      note.hidden = false;
      note.textContent = mb;
    }
  }
  if (downloading === settings?.voice && (p.key === "piper" || p.key === settings.voice)) {
    $("voice_progress_bar").style.width = pct;
    $("voice_note").textContent = `${p.key === "piper" ? tx("js_piper_engine") : tx("ui_voice")}: ${mb}`;
  }
});
listen("ear://status", (e) => renderStatus(e.payload));
window.addEventListener("focus", () => (activeTab === "input" || searchQuery.trim()) && loadMics());
function renderHeard() {
  if (!lastHeard) {
    $("heard").textContent = tx("ui_last_heard_nothing_yet_try_saying_hey_jarvis");
    return;
  }
  const { text, for_jarvis } = lastHeard;
  $("heard").textContent = text.startsWith("(")
    ? tx("js_heard_plain", { text })
    : tx(for_jarvis ? "js_heard_for_jarvis" : "js_heard_not_for_jarvis", { text });
}
listen("ear://heard", (e) => {
  lastHeard = e.payload;
  renderHeard();
});
listen("ear://level", (e) => {
  if (activeTab !== "input" && !searchQuery.trim()) return;
  const on = Math.round(e.payload * 10);
  [...$("meter").children].forEach((bar, i) => bar.classList.toggle("on", i < on));
});

listen("assistant://mute", (e) => {
  micMuted = Boolean(e.payload);
  $("jarvis_mic_active").setAttribute("aria-checked", String(!micMuted));
  renderSidebarStatus();
});
listen("download://state", (e) => {
  downloadState = e.payload ?? null;
  renderDownloadState();
});
listen("settings://changed", (e) => {
  if (e.payload && typeof e.payload === "object") {
    settings =
      settings?.commands
        ? { ...e.payload, commands: mergeIncompleteCommands(e.payload.commands ?? [], settings.commands) }
        : e.payload;
    render(settings);
  }
});
listen("providers://updated", (e) => {
  if (Array.isArray(e.payload)) {
    aiProviders = e.payload;
    renderAi();
  }
});
listen("models://updated", (e) => {
  if (Array.isArray(e.payload)) {
    models = e.payload;
    renderModel();
    renderVoice();
  }
});

(async () => {
  try {
    const catalog = await (await fetch("../shared/translations.json")).json();
    i18n = createI18n(catalog, "en");
  } catch (err) {
    console.error("kamus bahasa tidak bisa dimuat", err);
  }
  syncAllSelects();
  const info = await invoke("build_info");
  gpuBuild = info.gpu_build;
  appVersion = info.version;
  [settings, aiProviders, micMuted, downloadState] = await Promise.all([
    invoke("get_settings"),
    invoke("ai_providers"),
    invoke("get_mic_muted"),
    invoke("download_state"),
  ]);
  i18n.setLanguage(settings.ui_language);
  i18n.apply(document);
  document.documentElement.classList.add("i18n-ready");
  renderSidebarStatus();
  await Promise.all([loadMics(), loadModels(), loadDisplays()]);
  render(settings);
  const pendingCmd = (await invoke("take_pending_command").catch(() => null)) || pendingMakeCommand;
  if (pendingCmd) handleMakeCommand(pendingCmd);
  renderStatus(await invoke("ear_status"));
  await loadSetup();
  try {
    renderUpdate(await invoke("check_update"));
  } catch (e) {
    renderUpdate({ enabled: true, error: String(e) });
  }
})();

/** Sama dengan `models::wake_key` di Rust: "Hey Jarvis" → "wake-hey-jarvis". */
function wakeKey(prefix) {
  return `wake-${prefix.trim().split(/\s+/).join("-").toLowerCase()}`;
}

// Merender teks **tebal** dan `kode` via DOM secara aman (tanpa innerHTML).
function appendFormattedText(parent, raw) {
  const token = /(`[^`]+`|\*\*[^*]+\*\*)/g;
  let last = 0;
  for (const match of raw.matchAll(token)) {
    if (match.index > last) parent.append(document.createTextNode(raw.slice(last, match.index)));
    const chunk = match[0];
    const el = document.createElement(chunk.startsWith("`") ? "code" : "b");
    el.textContent = chunk.startsWith("`") ? chunk.slice(1, -1) : chunk.slice(2, -2);
    parent.append(el);
    last = match.index + chunk.length;
  }
  if (last < raw.length) parent.append(document.createTextNode(raw.slice(last)));
}

function categoryMeta(label) {
  const key = label.trim().toLowerCase();
  if (key.includes("bug")) return { labelKey: "js_chg_bug", kind: "bug" };
  if (key === "baru" || key === "yang baru" || key === "new" || key === "added") return { labelKey: "js_chg_new", kind: "new" };
  return { labelKey: "js_chg_fix", kind: "fix" };
}

function parseChangelogSections(text) {
  const versions = [];
  let current = null;
  let bucket = null;
  for (const rawLine of text.split(/\r?\n/)) {
    const version = rawLine.match(/^##\s+(.+)/);
    const category = rawLine.match(/^###\s+(.+)/);
    const item = rawLine.match(/^[-*]\s+(.+)/);
    if (version) {
      current = { version: version[1].trim(), categories: [], count: 0 };
      bucket = null;
      versions.push(current);
    } else if (category && current) {
      bucket = { ...categoryMeta(category[1]), items: [] };
      current.categories.push(bucket);
    } else if (item && current && item[1].trim()) {
      if (!bucket) {
        bucket = { labelKey: null, kind: null, items: [] };
        current.categories.push(bucket);
      }
      bucket.items.push(item[1].trim());
      current.count += 1;
    }
  }
  return versions.filter((v) => v.count > 0);
}

// Changelog: CHANGELOG.md yang ikut di dalam aplikasi, ditampilkan per versi & kategori.
let changelogLoadedFor = null;
async function loadChangelog() {
  if (changelogLoadedFor === i18n.language) return;
  const language = i18n.language;
  const text = await invoke("changelog", { lang: language });
  if (language !== i18n.language) return; // bahasa diganti lagi selama menunggu
  const box = $("changelog");
  box.textContent = "";
  const versions = parseChangelogSections(text);
  versions.forEach((v, idx) => {
    const card = document.createElement("article");
    card.className = idx === 0 ? "group changelog latest" : "group changelog";
    const top = document.createElement("div");
    top.className = "chg-top";
    const h = document.createElement("h2");
    h.textContent = tx("js_version", { version: v.version });
    top.append(h);
    if (idx === 0) {
      const latest = document.createElement("span");
      latest.className = "chg-latest";
      latest.textContent = tx("js_chg_latest");
      top.append(latest);
    }
    const count = document.createElement("span");
    count.className = "chg-count";
    count.textContent = tx("js_chg_count", { count: v.count });
    top.append(count);
    card.append(top);

    for (const cat of v.categories) {
      if (!cat.items.length) continue;
      const ul = document.createElement("ul");
      for (const line of cat.items) {
        const li = document.createElement("li");
        appendFormattedText(li, line);
        ul.append(li);
      }
      if (cat.labelKey) {
        const wrap = document.createElement("div");
        wrap.className = "chg-cat";
        const badge = document.createElement("span");
        badge.className = `chg-tag ${cat.kind}`;
        badge.textContent = tx(cat.labelKey);
        wrap.append(badge, ul);
        card.append(wrap);
      } else {
        ul.className = "uncategorized";
        card.append(ul);
      }
    }
    box.append(card);
  });
  changelogLoadedFor = language;
}

// ---------- Briefing, persona, memori, perintah gagal ----------
for (const id of ["briefing_city", "briefing_calendar", "music_dir", "nickname"]) {
  $(id).addEventListener("change", (e) => save({ [id]: e.target.value.trim() }));
}
$("briefing_now").addEventListener("click", async () => {
  $("briefing_now").disabled = true;
  try {
    await invoke("briefing_now");
  } catch (err) {
    toast(String(err), true);
  } finally {
    $("briefing_now").disabled = false;
  }
});

const PERSONA_PREFIXES = {
  jarvis: "Hey Jarvis",
  luna: "Hey Luna",
  alexa: "Alexa",
};

function renderPersonas() {
  const list = $("persona_list");
  list.innerHTML = "";
  if (!settings) return;
  const word = settings.prefix.trim().split(/\s+/).pop().toLowerCase();
  (settings.personas ?? []).forEach((p, i) => {
    const prefixLabel = PERSONA_PREFIXES[p.word.toLowerCase()] ?? p.word;
    const row = document.createElement("div");
    row.className = "persona" + (settings.persona_enabled && p.word.toLowerCase() === word ? " active" : "");
    const nameWrap = document.createElement("div");
    nameWrap.className = "persona-name";
    const name = document.createElement("b");
    name.textContent = prefixLabel;
    nameWrap.append(name);
    if (prefixLabel.toLowerCase() !== p.word.toLowerCase()) {
      const sub = document.createElement("span");
      sub.textContent = p.word;
      nameWrap.append(sub);
    }
    const voice = document.createElement("select");
    voice.className = "select";
    voice.setAttribute("aria-label", tx("js_persona_voice_aria", { name: prefixLabel }));
    voice.append(new Option(tx("js_persona_voice_default"), ""), ...Object.entries(VOICE_NAMES).map(([k, v]) => new Option(v, k)));
    voice.value = p.voice;
    const speed = document.createElement("select");
    speed.className = "select";
    speed.setAttribute("aria-label", tx("js_persona_speed_aria", { name: prefixLabel }));
    for (const v of [80, 90, 100, 105, 110, 120, 130]) speed.append(new Option(`${v}%`, String(v)));
    if (![...speed.options].some((o) => o.value === String(p.speed))) speed.append(new Option(`${p.speed}%`, String(p.speed)));
    speed.value = String(p.speed);
    const style = document.createElement("input");
    style.className = "input";
    style.value = p.style;
    style.placeholder = tx("js_persona_style_placeholder");
    style.setAttribute("aria-label", tx("js_persona_style_aria", { name: prefixLabel }));
    const update = () => {
      const personas = settings.personas.map((x, j) =>
        j === i ? { ...x, voice: voice.value, speed: Number(speed.value), style: style.value.trim() } : x,
      );
      save({ personas });
    };
    voice.addEventListener("change", update);
    speed.addEventListener("change", update);
    style.addEventListener("change", update);
    row.append(nameWrap, voice, speed, style);
    list.append(row);
    upgradeSelect(voice);
    upgradeSelect(speed);
  });
}

$("persona_reset").addEventListener("click", async () => {
  const ok = await save({ personas: [] });
  if (ok) toast(tx("js_persona_reset"));
});

function factRow(text, onDelete, count) {
  const row = document.createElement("div");
  row.className = "fact";
  const t = document.createElement("span");
  t.textContent = text;
  row.append(t);
  if (count !== undefined) {
    const c = document.createElement("span");
    c.className = "count";
    c.textContent = count;
    row.append(c);
  }
  if (onDelete) {
    const del = document.createElement("button");
    del.className = "icon-btn";
    del.textContent = "×";
    del.title = tx("js_delete");
    del.setAttribute("aria-label", tx("js_delete"));
    del.addEventListener("click", onDelete);
    row.append(del);
  }
  return row;
}

function renderMemory(facts) {
  $("memory_list").replaceChildren(
    ...facts.map((f, i) =>
      factRow(f.text, async () => {
        try {
          renderMemory(await invoke("memory_delete", { index: i }));
        } catch (err) {
          toast(String(err), true);
        }
      }),
    ),
  );
  $("memory_clear").disabled = facts.length === 0;
}
async function loadMemory() {
  try {
    renderMemory(await invoke("memory_list"));
  } catch (err) {
    toast(String(err), true);
  }
}
$("memory_clear").addEventListener("click", async () => {
  await invoke("memory_clear").catch((err) => toast(String(err), true));
  await loadMemory();
  toast(tx("js_memory_cleared"));
});

const VIA_LABEL_KEYS = { ai: "js_via_ai", wikipedia: "js_via_wikipedia", lokal: "js_via_local", none: "js_via_none" };
let pendingMakeCommand = null;
function handleMakeCommand(phraseText) {
  const phrase = String(phraseText || "").trim();
  if (!phrase) return;
  if (!settings) {
    pendingMakeCommand = phrase;
    return;
  }
  pendingMakeCommand = null;
  openTab("commands");
  promoteMissToCommand(phrase);
}
listen("settings://make-command", (e) => {
  invoke("take_pending_command").catch(() => null);
  handleMakeCommand(e.payload);
});
listen("settings://toast", (e) => {
  if (e.payload) toast(String(e.payload), true);
});
function promoteMissToCommand(phraseText) {
  const phrase = phraseText.trim();
  if (!phrase || !settings) return;
  const cmds = settings.commands ?? [];
  const existingIdx = cmds.findIndex((c) => c.phrase.trim().toLowerCase() === phrase.toLowerCase());
  if (existingIdx >= 0) {
    const row = $("cmd_list").children[existingIdx];
    row?.scrollIntoView({ behavior: "smooth", block: "center" });
    row?.querySelectorAll(".input")[1]?.focus();
    toast(tx("js_cmd_exists"));
    return;
  }
  settings = { ...settings, commands: [...cmds, { phrase, kind: "app", target: "" }] };
  renderCommands();
  const row = $("cmd_list").lastElementChild;
  row?.scrollIntoView({ behavior: "smooth", block: "center" });
  row?.querySelectorAll(".input")[1]?.focus();
}

async function loadMisses() {
  try {
    const list = await invoke("top_misses");
    $("miss_list").replaceChildren(
      ...list.map((m) => {
        const row = factRow(m.text, null, [`${m.count}×`, VIA_LABEL_KEYS[m.via] ? tx(VIA_LABEL_KEYS[m.via]) : m.via, m.action].filter(Boolean).join(" · "));
        const add = document.createElement("button");
        add.className = "icon-btn add";
        add.type = "button";
        add.textContent = "+";
        add.title = tx("js_miss_promote");
        add.setAttribute("aria-label", tx("js_miss_promote_aria", { text: m.text }));
        add.addEventListener("click", () => promoteMissToCommand(m.text));
        row.append(add);
        return row;
      }),
    );
    $("miss_clear").disabled = list.length === 0;
  } catch (err) {
    toast(String(err), true);
  }
}
$("miss_clear").addEventListener("click", async () => {
  await invoke("clear_misses").catch((err) => toast(String(err), true));
  await loadMisses();
});

// Ekspor & impor perintah buatan sendiri (JSON, mode gabung aman).
$("cmd_export").addEventListener("click", () => {
  const cmds = (settings?.commands ?? []).filter((c) => c.phrase && c.target);
  if (!cmds.length) return toast(tx("js_export_none"), true);
  const blob = new Blob([JSON.stringify(cmds, null, 2)], { type: "application/json" });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = "jarvis-perintah.json";
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
  toast(tx("js_exported", { count: cmds.length }));
});
$("cmd_import").addEventListener("click", () => $("cmd_import_file").click());
$("cmd_import_file").addEventListener("change", async (e) => {
  const file = e.target.files?.[0];
  e.target.value = "";
  if (!file || !settings) return;
  try {
    const parsed = JSON.parse(await file.text());
    if (!Array.isArray(parsed)) throw new Error(tx("js_import_format"));
    const drafts = (settings.commands ?? []).filter((c) => !c.phrase || !c.target);
    const existing = (settings.commands ?? []).filter((c) => c.phrase && c.target);
    const seen = new Set(existing.map((c) => c.phrase.trim().toLowerCase()));
    const added = [];
    let skipped = 0;
    for (const item of parsed) {
      if (!item || typeof item !== "object") continue;
      const phrase = String(item.phrase ?? "").trim();
      const target = String(item.target ?? "").trim();
      const kind = ["app", "url", "shell"].includes(item.kind) ? item.kind : "app";
      if (!phrase || !target) continue;
      const key = phrase.toLowerCase();
      if (seen.has(key)) {
        skipped++;
        continue;
      }
      seen.add(key);
      added.push({ phrase, kind, target });
    }
    if (!added.length) {
      toast(skipped ? tx("js_import_all_exist", { skipped }) : tx("js_import_none_valid"), true);
      return;
    }
    const ok = await saveCommands([...existing, ...added]);
    if (ok) {
      if (drafts.length) {
        settings = { ...settings, commands: mergeIncompleteCommands(settings.commands ?? [], drafts) };
        renderCommands();
      }
      toast(skipped ? tx("js_imported_skipped", { count: added.length, skipped }) : tx("js_imported", { count: added.length }));
    }
  } catch (err) {
    toast(tx("js_import_failed", { error: err.message || err }), true);
  }
});

// ---------- Nada dering alarm kustom ----------
const BUILTIN_RINGTONES = [
  ["classic", "js_tone_classic"],
  ["radar", "js_tone_radar"],
  ["gentle", "js_tone_gentle"],
  ["digital", "js_tone_digital"],
  ["morning", "js_tone_morning"],
];

function renderAlarmRingtones() {
  if (!settings) return;
  const sel = $("alarm_ringtone");
  const custom = settings.alarm_custom_tones ?? [];
  sel.replaceChildren(
    ...BUILTIN_RINGTONES.map(([val, labelKey]) => new Option(tx(labelKey), val)),
    ...custom.map((t) => new Option(tx("js_tone_custom_option", { name: t.name }), `custom:${t.id}`)),
  );
  sel.value = settings.alarm_ringtone || "classic";
  syncSelect(sel);
  $("alarm_custom_list").replaceChildren(
    ...custom.map((t) =>
      factRow(t.name, async () => {
        try {
          settings = await invoke("remove_alarm_audio", { id: t.id });
          render(settings);
          toast(tx("js_tone_removed"));
        } catch (err) {
          toast(String(err), true);
        }
      }, tx("js_tone_custom_label")),
    ),
  );
}

$("alarm_ringtone").addEventListener("change", (e) => save({ alarm_ringtone: e.target.value }));
$("alarm_preview").addEventListener("click", async () => {
  const btn = $("alarm_preview");
  if (btn.dataset.playing === "1") {
    await invoke("stop_alarm_preview").catch(() => {});
    btn.dataset.playing = "0";
    btn.textContent = tx("ui_test");
    return;
  }
  btn.dataset.playing = "1";
  btn.textContent = tx("js_stop");
  try {
    await invoke("preview_alarm_ringtone", { ringtone: $("alarm_ringtone").value });
  } catch (err) {
    toast(String(err), true);
  } finally {
    btn.dataset.playing = "0";
    btn.textContent = tx("ui_test");
  }
});
$("alarm_add_audio").addEventListener("click", async () => {
  const btn = $("alarm_add_audio");
  btn.disabled = true;
  try {
    const updated = await invoke("pick_alarm_audio");
    if (updated) {
      settings = updated;
      render(settings);
      toast(tx("js_tone_added"));
    }
  } catch (err) {
    toast(String(err), true);
  } finally {
    btn.disabled = false;
  }
});

// ---------- Daftar alias kontak WhatsApp ----------
function renderContacts() {
  const list = $("contact_list");
  list.innerHTML = "";
  const contacts = settings?.contacts ?? [];
  $("contact_empty").hidden = contacts.length > 0;
  contacts.forEach((c, i) => {
    const row = document.createElement("div");
    row.className = "contact-row";
    const name = document.createElement("input");
    name.className = "input";
    name.placeholder = tx("js_contact_name_placeholder");
    name.value = c.name;
    name.setAttribute("aria-label", tx("js_contact_name"));
    const phone = document.createElement("input");
    phone.className = "input mono";
    phone.placeholder = tx("js_contact_phone_placeholder");
    phone.value = c.phone;
    phone.setAttribute("aria-label", tx("js_contact_phone"));
    const del = document.createElement("button");
    del.className = "icon-btn";
    del.textContent = "×";
    del.title = tx("js_contact_delete");
    del.setAttribute("aria-label", tx("js_contact_delete"));

    const update = () => {
      const next = settings.contacts.map((x, j) =>
        j === i ? { name: name.value.trim(), phone: phone.value.trim() } : x,
      );
      if (next[i].name && next[i].phone) save({ contacts: next });
      else settings = { ...settings, contacts: next };
    };
    name.addEventListener("change", update);
    phone.addEventListener("change", update);
    del.addEventListener("click", () => save({ contacts: settings.contacts.filter((_, j) => j !== i) }));
    row.append(name, phone, del);
    list.append(row);
  });
}

$("contact_add").addEventListener("click", () => {
  settings = { ...settings, contacts: [...(settings.contacts ?? []), { name: "", phone: "" }] };
  renderContacts();
  const inputs = $("contact_list").querySelectorAll(".contact-row:last-child .input");
  inputs[0]?.focus();
});
// Timer & alarm (disimpan modul alarm, sama dengan perintah suara)
let timerTick;
function timerLeft(t) {
  const secs = t.paused_left ?? Math.max(0, Math.ceil((t.fire_ms - Date.now()) / 1000));
  const h = Math.floor(secs / 3600), m = Math.floor((secs % 3600) / 60), s = secs % 60;
  const left = h ? `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}` : `${m}:${String(s).padStart(2, "0")}`;
  return t.paused_left == null ? left : tx("js_timer_paused", { left });
}
let lastTimers = [];
function renderTimers(list) {
  lastTimers = list;
  clearInterval(timerTick);
  const rows = list.map((t) =>
    factRow(
      t.label ? tx("js_timer_label", { clock: t.clock, label: t.label }) : tx("js_alarm_label", { clock: t.clock }),
      () => invoke("alarm_cancel", { id: t.id }).catch((err) => toast(String(err), true)),
      tx("js_timer_left", { left: timerLeft(t) }),
    ),
  );
  $("timer_list").replaceChildren(...rows);
  $("timer_note").textContent = list.length ? tx("js_timer_cancel_hint") : tx("ui_no_timers_or_alarms_yet");
  // Perbarui angka sisa saja, supaya tombol × tidak dibuat ulang tiap detik.
  if (list.length) {
    timerTick = setInterval(() => {
      rows.forEach((row, i) => (row.querySelector(".count").textContent = tx("js_timer_left", { left: timerLeft(list[i]) })));
    }, 1000);
  }
}
async function loadTimers() {
  try {
    renderTimers(await invoke("alarms_list"));
  } catch (err) {
    toast(String(err), true);
  }
}
listen("alarms://changed", () => loadTimers());
$("timer_add").addEventListener("click", async () => {
  const minutes = Math.round(Number($("timer_minutes").value));
  if (!(minutes > 0)) return toast(tx("js_timer_minutes_needed"), true);
  try {
    await invoke("alarm_add", { minutes });
    toast(tx("js_timer_started"));
  } catch (err) {
    toast(String(err), true);
  }
});
$("alarm_add").addEventListener("click", async () => {
  if (!/^([01]\d|2[0-3]):[0-5]\d$/.test($("alarm_time").value || "")) return toast(tx("js_alarm_time_needed"), true);
  const [hour, minute] = $("alarm_time").value.split(":").map(Number);
  try {
    await invoke("alarm_add", { hour, minute });
    toast(tx("js_alarm_set"));
  } catch (err) {
    toast(String(err), true);
  }
});
