const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);

let settings = null;
let models = [];
let gpuBuild = false;
let downloading = null;
let toastTimer;
let aiProviders = [];
let voiceStatus = { windows_voice: null, engine: null };
let activeTab = "overview";
let searchQuery = "";
let micMuted = true;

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
    if ($("dock_details")) {
      $("dock_details").hidden = !searching && !settings.dock_enabled;
    }
  }

  for (const nav of document.querySelectorAll(".nav")) {
    nav.setAttribute("aria-selected", String(!searching && nav.dataset.tab === activeTab));
  }

  const auxSelectors = [".status-line:not(#ai_result)", ".heard", "#setup", "#changelog", "#history_more_wrap", "#history_empty"];
  for (const sel of auxSelectors) {
    for (const el of document.querySelectorAll(sel)) {
      el.classList.toggle("search-aux-hidden", searching);
    }
  }

  let totalMatches = 0;

  for (const panel of document.querySelectorAll(".panel")) {
    const pHead = panel.querySelector(":scope > .p-head");
    if (pHead) pHead.hidden = searching;

    if (!searching) {
      panel.hidden = panel.dataset.panel !== activeTab;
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
    const tabLabel = panel.dataset.label || "";
    let panelHasMatch = false;

    for (const sec of panel.querySelectorAll(".group-sec")) {
      if (sec.hidden || sec.dataset.searchSkip === "true") {
        sec.classList.add("search-hidden");
        continue;
      }
      const grpTitle = sec.dataset.groupTitle || "";
      const titleEl = sec.querySelector(":scope > .group-title");
      const rows = [...sec.querySelectorAll(".row")];
      let secMatches = 0;

      if (rows.length > 0) {
        for (const row of rows) {
          if (row.dataset.permanentHidden === "true" || row.hidden) {
            row.classList.add("search-hidden");
            continue;
          }
          const matched = rowMatchesQuery(row, q, `${catName} ${tabLabel} ${grpTitle}`);
          row.classList.toggle("search-hidden", !matched);
          if (matched) {
            secMatches++;
            totalMatches++;
            const titleBold = row.querySelector(".lbl > b");
            if (titleBold) {
              const tag = document.createElement("span");
              tag.className = "loc-tag";
              tag.textContent = catName ? `${catName} > ${tabLabel}` : tabLabel;
              titleBold.prepend(tag);
            }
            const acc = row.closest(".builtin-accordion");
            if (acc) acc.open = true;
          }
        }
      } else {
        // Kartu tanpa .row statis (seperti daftar Custom Commands atau Conversation Log)
        const secText = `${catName} ${tabLabel} ${grpTitle} ${sec.textContent}`.toLowerCase();
        const matched = secText.includes(q);
        if (matched) {
          secMatches = 1;
          totalMatches++;
        }
      }

      sec.classList.toggle("search-hidden", secMatches === 0);
      if (secMatches > 0) {
        panelHasMatch = true;
        if (titleEl) titleEl.textContent = `${catName ? `${catName} › ` : ""}${tabLabel} › ${grpTitle}`;
      }
    }

    panel.hidden = !panelHasMatch;
  }

  if (searching) {
    $("search_summary").textContent = totalMatches
      ? `Ditemukan ${totalMatches} setelan untuk kata kunci "${rawQuery}".`
      : `Tidak ada setelan yang cocok untuk "${rawQuery}".`;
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

// ---------- Render pengaturan ----------

let dockCatalog;
function translateDock(language) {
  if (!dockCatalog) return;
  for (const el of document.querySelectorAll("[data-dock-text]")) {
    el.textContent = translate(dockCatalog, language, el.dataset.dockText);
  }
  for (const el of document.querySelectorAll("[data-dock-aria]")) {
    el.setAttribute("aria-label", translate(dockCatalog, language, el.dataset.dockAria));
  }
}
fetch("../shared/translations.json")
  .then((response) => response.json())
  .then((catalog) => {
    dockCatalog = catalog;
    if (settings) translateDock(settings.language === "en" ? "en" : "id");
  })
  .catch((error) => console.warn("GogoDock translations unavailable", error));

function render(s) {
  translateDock(s.language === "en" ? "en" : "id");
  for (const id of ["jarvis_enabled", "island_enabled", "dock_enabled", "launch_at_startup", "auto_update"]) $(id).setAttribute("aria-checked", String(s[id]));
  $("dock_enabled_panel").setAttribute("aria-checked", String(Boolean(s.dock_enabled)));
  $("dock_details").hidden = !s.dock_enabled;
  $("jarvis_mic_active").setAttribute("aria-checked", String(!micMuted));
  $("hotkey").value = s.hotkey;
  $("hotkey").classList.remove("invalid");
  for (const id of ["dock_magnification", "dock_show_start", "dock_show_trash", "mascot_expressive", "island_media", "island_lyrics", "island_volume_hud", "island_hardware_hud", "island_privacy", "island_shelf", "island_calendar", "pomodoro_dnd", "pomodoro_auto_next", "pomodoro_sound", "island_notifications", "island_hide_windows_banner", "island_update_notif", "read_incoming_messages"]) $(id).setAttribute("aria-checked", String(s[id]));
  pressed("dock_size", s.dock_size ?? "auto");
  const dockGlass = s.dock_glass ?? "liquid";
  pressed("dock_glass", dockGlass);
  pressed("dock_glass_overview", dockGlass);
  pressed("dock_hide_taskbar", String(s.dock_hide_taskbar ?? true));
  pressed("dock_visibility", s.dock_visibility ?? (s.dock_auto_hide === false ? "always" : "smart"));
  pressed("dock_monitor", s.dock_monitor ?? "primary");
  const dockOp = s.dock_opacity ?? 68;
  const dockBlur = s.dock_blur ?? 70;
  $("dock_opacity").value = String(dockOp);
  $("dock_opacity_out").textContent = `${dockOp}%`;
  $("dock_blur").value = String(dockBlur);
  $("dock_blur_out").textContent = `${dockBlur}%`;
  $("dock_blur").disabled = dockGlass === "solid";
  $("dock_blur_row").classList.toggle("muted-row", dockGlass === "solid");
  pressed("island_style", s.island_style ?? "notch");
  pressed("island_physics", s.island_physics ?? "spring");
  pressed("island_monitor", s.island_monitor ?? "primary");
  pressed("island_content", islandContentKey(s));
  pressed("pomodoro_preset", s.pomodoro_preset ?? "25/5");
  pressed("island_visibility", s.island_visibility ?? (s.island_fullscreen_line ? "collapse_on_maximize" : "always"));
  pressed("prefix", s.prefix);
  pressed("wake_engine", s.wake_v2 ? "v2" : "std");
  renderWakeV2();
  pressed("whisper_model", s.whisper_model);
  pressed("stt", s.stt);
  pressed("tts", s.tts);
  pressed("acceleration", s.acceleration);
  $("hide_after_secs").value = String(s.hide_after_secs);
  $("mascot_fps").value = String(s.mascot_fps);
  $("language").value = s.language;
  $("sensitivity").value = s.sensitivity;
  $("sensitivity_out").textContent = s.sensitivity;
  $("mic_device").value = s.mic_device ?? "";
  $("voice_enabled").setAttribute("aria-checked", String(s.voice_enabled));
  $("chime_enabled").setAttribute("aria-checked", String(s.chime_enabled));
  $("voice_barge_in").setAttribute("aria-checked", String(s.voice_barge_in));
  $("dictation_enabled").setAttribute("aria-checked", String(s.dictation_enabled));
  $("dictation_cleanup").setAttribute("aria-checked", String(s.dictation_cleanup));
  const dkSel = $("dictation_hotkey");
  const dkVal = s.dictation_hotkey || "RightCtrl";
  if (![...dkSel.options].some((o) => o.value === dkVal)) dkSel.add(new Option(dkVal, dkVal));
  dkSel.value = dkVal;
  $("history_enabled").setAttribute("aria-checked", String(s.history_enabled));
  $("voice").value = s.voice;
  $("voice_speed").value = s.voice_speed;
  $("voice_speed_out").textContent = `${s.voice_speed}%`;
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
  syncAllSelects();
  applyLayout();
}

function currentAiProvider() {
  return aiProviders.find((x) => x.id === settings?.ai_provider) ?? null;
}

function syncAiKeyButton(p = currentAiProvider()) {
  const btn = $("ai_key_save");
  const hasDraft = $("ai_key").value.trim().length > 0;
  const removeMode = Boolean(p?.has_key) && !hasDraft;
  btn.textContent = removeMode ? "Hapus" : "Simpan";
  btn.classList.toggle("primary", !removeMode);
  btn.classList.toggle("danger", removeMode);
  btn.disabled = !p || (!p.has_key && !hasDraft);
  btn.setAttribute("aria-label", removeMode ? `Hapus API key ${p.name}` : p ? `Simpan API key ${p.name}` : "Simpan API key");
}

function renderAi(skipModel = false) {
  if (!settings) return;
  if (!skipModel) renderModel(); // catatan pengenalan suara ikut berubah saat API key diisi
  pressed("ai_provider", settings.ai_provider);
  const p = currentAiProvider();
  $("ai_details").hidden = !p;
  $("ai_test").disabled = !p || !p.has_key;
  if (!p) {
    syncAiKeyButton(null);
    applyLayout();
    return;
  }
  $("ai_key_title").textContent = `API key ${p.name}`;
  const note = $("ai_key_note");
  note.textContent = p.has_key ? "Tersimpan di Windows Credential Manager. Tempel key baru untuk mengganti. " : "Belum diisi. ";
  const link = document.createElement("button");
  link.className = "link";
  link.textContent = "Dapatkan API key";
  link.addEventListener("click", () => invoke("open_link", { url: p.key_url }).catch((e) => toast(String(e), true)));
  note.append(link);
  $("ai_key").placeholder = p.has_key ? "••••••••  (tersimpan)" : "Tempel API key";
  if (!p.has_key) $("ai_model_note").textContent = "Otomatis memilih model bawaan yang masih tersedia.";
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
  sel.replaceChildren(new Option("Otomatis (disarankan)", ""), ...names.map((m) => new Option(m, m)));
  sel.value = current;
  syncSelect(sel);
  if (p.has_key && !(p.id in modelLists)) loadModelList(p);
}
async function loadModelList(p) {
  modelLists[p.id] = [];
  try {
    modelLists[p.id] = await invoke("ai_models", { provider: p.id });
    $("ai_model_note").textContent = "Otomatis memilih model bawaan yang masih tersedia.";
  } catch (err) {
    delete modelLists[p.id];
    $("ai_model_note").textContent = `Daftar model tidak bisa diambil: ${err}`;
    return;
  }
  if (settings.ai_provider === p.id) renderModelList(p);
}

const VOICE_NAMES = { "voice-id": "Bahasa Indonesia", "voice-en-gb": "English (Alan)", "voice-en-us": "English (Lessac)" };

const LOCALES = { "voice-id": "id-ID", "voice-en-gb": "en-GB", "voice-en-us": "en-US" };
const LANG_NAMES = { "id-ID": "Bahasa Indonesia", "en-GB": "English (Inggris)", "en-US": "English (Amerika)" };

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

function renderVoice() {
  if (!settings) return;
  const locale = LOCALES[settings.voice] ?? "id-ID";
  const lang = LANG_NAMES[locale];
  const wantWindows = prefersWindows();
  const usingWindows = voiceStatus.engine === "windows";
  const auto = settings.tts === "auto" ? "Otomatis: " : "";
  $("tts_note").textContent = usingWindows
    ? `${auto}${voiceStatus.windows_voice} dari Windows. Offline, langsung jalan, tanpa unduhan.`
    : wantWindows
      ? `${auto}suara Windows ${lang} belum terpasang, jadi sementara pakai Piper.`
      : `${auto}Piper, suara offline yang diunduh sekali. Paling bagus untuk English.`;
  $("winvoice_row").hidden = !wantWindows || !!voiceStatus.windows_voice;
  $("winvoice_note").textContent = `Di Windows: Waktu & bahasa > Ucapan > Tambah suara, pilih ${lang}. Setelah terpasang, buka lagi tab ini.`;
  // Suara Windows dipakai: Piper tidak perlu diunduh.
  $("voice_dl_row").hidden = usingWindows && wantWindows;
  const m = models.find((x) => x.key === settings.voice);
  const engine = models.find((x) => x.key === "piper");
  const busy = downloading === settings.voice;
  const installed = !!m?.installed && !!engine?.installed;
  const mb = (m ? m.approx_mb : 0) + (engine && !engine.installed ? engine.approx_mb : 0);
  $("voice_title").textContent = `Suara ${VOICE_NAMES[settings.voice] ?? ""}`;
  $("voice_note").textContent = installed
    ? "Terpasang di PC ini."
    : `Belum diunduh (sekitar ${mb} MB${engine && !engine.installed ? ", termasuk mesin Piper" : ""}). Sekali saja, setelah itu tanpa internet.`;
  $("voice_download").hidden = installed;
  $("voice_download").disabled = busy;
  $("voice_download").textContent = busy ? "Mengunduh…" : "Unduh suara";
  $("voice_progress").hidden = !busy;
  $("test_voice").disabled = !installed && !voiceStatus.engine;
  applyLayout();
}

const KIND_LABEL = { app: "Aplikasi / folder", url: "Situs", shell: "Perintah" };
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
    phrase.placeholder = "Ucapan, mis. mode kerja";
    phrase.value = c.phrase;
    phrase.setAttribute("aria-label", "Ucapan");
    const kind = document.createElement("select");
    kind.className = "select";
    kind.setAttribute("aria-label", "Jenis");
    for (const [v, label] of Object.entries(KIND_LABEL)) {
      const o = document.createElement("option");
      o.value = v;
      o.textContent = label;
      kind.append(o);
    }
    kind.value = c.kind;
    const target = document.createElement("input");
    target.className = "input mono";
    target.placeholder = KIND_HINT[c.kind];
    target.value = c.target;
    target.setAttribute("aria-label", "Target");
    const del = document.createElement("button");
    del.className = "icon-btn";
    del.textContent = "×";
    del.title = "Hapus";
    del.setAttribute("aria-label", "Hapus perintah");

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
    toast("Model wake word terpasang");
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
  $("wake_title").textContent = `Model wake word “${settings.prefix}”`;
  $("wake_note").textContent = m?.installed
    ? "Terpasang. Pengenalan suara hanya menyala setelah prefix terdengar, jadi CPU tetap ringan."
    : "Belum terpasang. Tanpa model ini GogoJarvis hanya bisa dipanggil dengan pintasan keyboard.";
  // Semua prefix di daftar bisa dipilih; modelnya diunduh dari sini kalau belum terpasang.
  for (const b of $("prefix").children) {
    const k = wakeKey(b.dataset.value);
    b.disabled = !PREBUILT_WAKES.has(k);
  }
  $("wake_download").hidden = !!m?.installed;
  $("wake_download").disabled = busy;
  $("wake_download").textContent = busy ? "Mengunduh…" : "Unduh model wake word";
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
    ? "Mengunduh model v2…"
    : settings.wake_v2 && !installed
      ? "Model v2 belum terpasang, sementara memakai model Standar. Pilih v2 lagi untuk mengunduh (sekitar 8 MB)."
      : "Eksperimental: model LiveKit WakeWord (sekitar 8 MB, diunduh sekali, jalan offline). Kalau sering salah terpicu atau tidak merespons, kembali ke Standar.";
}

// Sama dengan ear::cloud::engine: Otomatis = Groq kalau ada key-nya, lalu Gemini, lalu lokal.
function sttEngine() {
  if (!settings) return "local";
  if (settings.stt !== "auto") return settings.stt;
  const has = (id) => aiProviders.some((p) => p.id === id && p.has_key);
  return has("groq") ? "groq" : has("gemini") ? "gemini" : "local";
}

function renderModel() {
  if (!settings) return;
  renderWake();
  renderVoice();
  // Mode cloud: tidak ada model Whisper di PC, jadi barisnya disembunyikan.
  const engine = sttEngine();
  const local = engine === "local";
  $("whisper_row").hidden = !local;
  $("model_row").hidden = !local;
  const sttName = { groq: "Groq", gemini: "Gemini" }[engine];
  const hasKey = (id) => aiProviders.some((p) => p.id === id && p.has_key);
  $("stt_note").textContent = local
    ? settings.stt === "auto"
      ? "Otomatis: belum ada API key Groq atau Gemini, jadi Whisper berjalan di PC ini tanpa internet (lebih berat di CPU dan RAM)."
      : "Whisper berjalan di PC ini tanpa internet. Lebih berat di CPU dan RAM."
    : `${settings.stt === "auto" ? "Otomatis memakai " : ""}${sttName}: hanya perintah setelah prefix yang dikirim, hemat RAM. ${hasKey(engine) ? "API key sudah ada." : `Isi API key ${sttName} di tab AI & Chat.`}`;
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
    // Baca baris belum lengkap dari state terbaru setelah simpan selesai agar edit atau
    // baris dari tombol "+" yang terjadi selama request berlangsung tidak ikut hilang.
    settings =
      !("commands" in patch) && settings?.commands
        ? { ...saved, commands: mergeIncompleteCommands(saved.commands ?? [], settings.commands) }
        : saved;
    render(settings);
    toast("Tersimpan");
    return true;
  } catch (err) {
    render(settings);
    if ("hotkey" in patch) $("hotkey").classList.add("invalid");
    toast(String(err), true);
    return false;
  }
}

let lastMicName = null;

function renderStatus(st) {
  $("ear_status").classList.toggle("bad", !st.ok);
  $("ear_message").textContent = st.message || "Menyiapkan…";
  $("mic_name").textContent = st.mic ? `Sedang dipakai: ${st.mic}` : "Otomatis (headset / default Windows)";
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
  def.textContent = "Otomatis (Headset / Default)";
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
const histDateFmt = new Intl.DateTimeFormat("id-ID", { dateStyle: "medium", timeStyle: "short" });
let historyEntries = [];
let historyLimit = HIST_PAGE;
let historyQuery = "";

async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text);
    toast("Jawaban disalin");
  } catch {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.append(ta);
    ta.select();
    const ok = document.execCommand("copy");
    ta.remove();
    toast(ok ? "Jawaban disalin" : "Gagal menyalin jawaban", !ok);
  }
}

function histRow(e) {
  const row = document.createElement("div");
  row.className = "hist";
  const meta = document.createElement("div");
  meta.className = "meta";
  const t = new Date(e.at);
  const when = isNaN(t) ? e.at : histDateFmt.format(t);
  const info = document.createElement("span");
  info.textContent = [when, e.action, e.latency_ms ? `${(e.latency_ms / 1000).toFixed(1).replace(".", ",")} dtk` : ""].filter(Boolean).join(" · ");
  meta.append(info);
  if (e.reply) {
    const copy = document.createElement("button");
    copy.className = "btn copy-btn";
    copy.type = "button";
    copy.textContent = "Salin";
    copy.title = "Salin jawaban GogoJarvis";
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
    $("history_more").textContent = `Muat lebih banyak (${remaining} lagi)`;
  }
  $("history_empty").textContent = q ? "Tidak ada percakapan yang cocok." : "Belum ada percakapan.";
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
    toast("Riwayat dihapus");
  } catch (err) {
    toast(String(err), true);
  }
});
listen("history://added", (e) => {
  historyEntries = [e.payload, ...historyEntries].slice(0, 300);
  if (activeTab === "history" || searchQuery.trim()) renderHistory();
});

// ---------- Persiapan pertama ----------
async function loadSetup() {
  const st = await invoke("setup_status");
  const required = st.items.filter((i) => !i.optional);
  const box = $("setup");
  box.hidden = required.length === 0 && !st.running;
  if (box.hidden) return;
  const mb = st.items.reduce((n, i) => n + i.approx_mb, 0);
  $("setup_title").textContent = st.running ? "Menyiapkan GogoJarvis…" : "Siapkan GogoJarvis";
  if (!st.running) $("setup_note").textContent = `GogoJarvis perlu mengunduh ${st.items.map((i) => i.label).join(", ")} (sekitar ${mb} MB), sekali saja.`;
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
      $("setup_title").textContent = "Sebagian unduhan gagal";
      $("setup_note").textContent = p.errors.join(" ");
      $("setup_start").hidden = false;
      $("setup_start").textContent = "Coba lagi";
    } else {
      toast("GogoJarvis siap dipakai");
    }
    return;
  }
  $("setup").hidden = false;
  $("setup_start").hidden = true;
  $("setup_progress").hidden = false;
  $("setup_title").textContent = `Menyiapkan GogoJarvis (${p.step} dari ${p.total})`;
  $("setup_note").textContent = `Mengunduh ${p.label}…`;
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

// Navigasi tab
document.querySelectorAll(".nav").forEach((n) =>
  n.addEventListener("click", () => {
    activeTab = n.dataset.tab;
    searchQuery = "";
    $("settings_search").value = "";
    closeAllSelects();
    applyLayout();
    $("main_content").scrollTop = 0;
    if (n.dataset.tab === "input") loadMics();
    if (n.dataset.tab === "voice") loadVoiceStatus();
    if (n.dataset.tab === "history") loadHistory();
    if (n.dataset.tab === "timer") loadTimers();
    if (n.dataset.tab === "ai") loadMemory();
    if (n.dataset.tab === "commands") loadMisses();
    if (n.dataset.tab === "changelog") loadChangelog();
  }),
);

for (const id of ["jarvis_enabled", "island_enabled", "dock_enabled", "dock_magnification", "dock_show_start", "dock_show_trash", "launch_at_startup", "auto_update", "mascot_expressive", "island_media", "island_lyrics", "island_volume_hud", "island_hardware_hud", "island_privacy", "island_shelf", "island_calendar", "pomodoro_dnd", "pomodoro_auto_next", "pomodoro_sound", "island_notifications", "island_hide_windows_banner", "island_update_notif", "read_incoming_messages", "voice_enabled", "chime_enabled", "voice_barge_in", "dictation_enabled", "dictation_cleanup", "history_enabled", "briefing_auto", "briefing_news", "persona_enabled", "memory_enabled", "offline_fallback"]) {
  $(id).addEventListener("click", () => save({ [id]: !settings[id] }));
}
$("dock_configure").addEventListener("click", () => document.querySelector('button[data-tab="dock"]').click());
$("dock_enabled_panel").addEventListener("click", () => save({ dock_enabled: !settings.dock_enabled }));
$("dock_glass_overview").addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (!b || b.disabled) return;
  save({ dock_glass: b.dataset.value });
});
$("dock_hide_taskbar").addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (!b || b.disabled) return;
  save({ dock_hide_taskbar: b.dataset.value === "true" });
});
$("dock_opacity").addEventListener("input", (e) => ($("dock_opacity_out").textContent = `${e.target.value}%`));
$("dock_opacity").addEventListener("change", (e) => save({ dock_opacity: Number(e.target.value) }));
$("dock_blur").addEventListener("input", (e) => ($("dock_blur_out").textContent = `${e.target.value}%`));
$("dock_blur").addEventListener("change", (e) => save({ dock_blur: Number(e.target.value) }));
$("dock_import_pins").addEventListener("click", async () => {
  try {
    const count = await invoke("dock_import_taskbar_pins");
    toast(`${count} pin taskbar tersinkron.`);
  } catch (err) {
    toast(String(err), true);
  }
});
$("jarvis_mic_active").addEventListener("click", async () => {
  try {
    micMuted = await invoke("set_mic_muted", { muted: !micMuted });
    $("jarvis_mic_active").setAttribute("aria-checked", String(!micMuted));
    toast(micMuted ? "Mikrofon dibisukan" : "Mikrofon aktif");
  } catch (err) {
    toast(String(err), true);
  }
});
$("open_notifications").addEventListener("click", () => invoke("open_notifications_settings").catch((e) => toast(String(e), true)));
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
for (const id of ["dock_size", "dock_glass", "dock_visibility", "dock_monitor", "island_style", "island_physics", "island_monitor", "island_visibility", "pomodoro_preset", "prefix", "stt", "tts", "whisper_model", "acceleration"]) {
  $(id).addEventListener("click", async (e) => {
    const b = e.target.closest("button");
    if (!b || b.disabled) return;
    await save({ [id]: b.dataset.value });
    if (id === "prefix") {
      const key = wakeKey(b.dataset.value);
      if (PREBUILT_WAKES.has(key) && !models.some((x) => x.key === key && x.installed)) {
        downloadWake(key);
      }
    }
  });
}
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
$("try").addEventListener("click", () => invoke("talk_now"));
// Pembaruan otomatis
let update = null;
function renderUpdate(u) {
  update = u;
  const btn = $("update_btn");
  btn.disabled = false;
  if (!u.enabled) {
    $("update_title").textContent = "Pembaruan";
    $("update_note").textContent = "Build ini dibuat sendiri, jadi tidak bisa update otomatis. Pakai installer dari halaman Releases.";
    btn.hidden = true;
    return;
  }
  btn.hidden = false;
  if (u.installing) {
    $("update_title").textContent = `Memasang versi ${u.available}`;
    $("update_note").textContent = u.percent == null ? "Mengunduh…" : `Mengunduh… ${u.percent}%. GogoJarvis akan tertutup lalu terbuka lagi.`;
    btn.disabled = true;
  } else if (u.available) {
    $("update_title").textContent = `Versi ${u.available} tersedia`;
    $("update_note").textContent = `Sekarang versi ${u.current}. GogoJarvis akan tertutup sebentar lalu terbuka lagi.`;
    btn.textContent = `Pasang versi ${u.available}`;
  } else if (u.error) {
    $("update_title").textContent = "Gagal cek pembaruan";
    $("update_note").textContent = u.error;
    btn.textContent = "Coba lagi";
  } else {
    $("update_title").textContent = "Sudah versi terbaru";
    $("update_note").textContent = `Versi ${u.current}.`;
    btn.textContent = "Cek pembaruan";
  }
}
$("update_btn").addEventListener("click", async () => {
  $("update_btn").disabled = true;
  try {
    if (update?.available) {
      await invoke("install_update");
    } else {
      $("update_note").textContent = "Mengecek…";
      renderUpdate(await invoke("check_update"));
    }
  } catch (e) {
    $("update_title").textContent = "Gagal memperbarui";
    $("update_note").textContent = String(e);
    toast(String(e), true);
  } finally {
    $("update_btn").disabled = Boolean(update?.installing);
  }
});
listen("update://status", (e) => renderUpdate(e.payload));

$("open_logs").addEventListener("click", () => invoke("open_logs").catch((e) => toast(String(e), true)));
$("voice").addEventListener("change", (e) => save({ voice: e.target.value }).then(loadVoiceStatus));
$("tts").addEventListener("click", () => saveQueue.then(loadVoiceStatus));
// Kembali dari Settings Windows setelah memasang suara: perbarui statusnya bila tab TTS & Persona aktif.
window.addEventListener("focus", () => settings && (activeTab === "voice" || searchQuery.trim()) && loadVoiceStatus());
$("open_speech").addEventListener("click", () => invoke("open_speech_settings").catch((e) => toast(String(e), true)));
$("voice_speed").addEventListener("input", (e) => ($("voice_speed_out").textContent = `${e.target.value}%`));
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
    toast("Suara terpasang");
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
    toast(deleting ? "API key dihapus" : "API key tersimpan");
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
  $("ai_result_text").textContent = "Menghubungi…";
  $("ai_test").disabled = true;
  try {
    $("ai_result_text").textContent = `Tersambung. Jawaban: “${await invoke("test_ai")}”`;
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

$("wake_download").addEventListener("click", () => downloadWake(wakeKey(settings.prefix)));

// Kemajuan per model hanya boleh maju (unduhan dilanjutkan tidak membuat bar mundur).
const lastBytes = {};
listen("models://progress", (e) => {
  const p = e.payload;
  if (p.done) {
    delete lastBytes[p.key];
    if (p.error && p.key === settings?.whisper_model) $("model_note").textContent = p.error;
    return;
  }
  if (!p.total) return;
  if ((lastBytes[p.key] ?? 0) > p.downloaded) return;
  lastBytes[p.key] = p.downloaded;
  const frac = p.downloaded / p.total;
  const pct = `${Math.round(frac * 100)}%`;
  const mb = `${Math.round(p.downloaded / 1048576)} dari ${Math.round(p.total / 1048576)} MB`;
  if (setupStep && !$("setup_progress").hidden && p.key === setupStep.key) {
    setSetupBar(frac);
    $("setup_note").textContent = `Mengunduh ${setupStep.label}… ${mb}`;
  }
  if (p.key === settings?.whisper_model) {
    $("progress_bar").style.width = pct;
    $("model_note").textContent = mb;
  }
  if (downloading === settings?.voice && (p.key === "piper" || p.key === settings.voice)) {
    $("voice_progress_bar").style.width = pct;
    $("voice_note").textContent = `${p.key === "piper" ? "Mesin Piper" : "Suara"}: ${mb}`;
  }
});
listen("ear://status", (e) => renderStatus(e.payload));
window.addEventListener("focus", () => (activeTab === "input" || searchQuery.trim()) && loadMics());
listen("ear://heard", (e) => {
  const { text, for_jarvis } = e.payload;
  $("heard").textContent = text.startsWith("(")
    ? `Terakhir terdengar: ${text}`
    : `Terakhir terdengar: “${text}” ${for_jarvis ? "✓ untuk GogoJarvis" : "✗ bukan untuk GogoJarvis (prefix tidak cocok)"}`;
});
listen("ear://level", (e) => {
  if (activeTab !== "input" && !searchQuery.trim()) return;
  const on = Math.round(e.payload * 10);
  [...$("meter").children].forEach((bar, i) => bar.classList.toggle("on", i < on));
});

listen("assistant://mute", (e) => {
  micMuted = Boolean(e.payload);
  $("jarvis_mic_active").setAttribute("aria-checked", String(!micMuted));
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

(async () => {
  syncAllSelects();
  const info = await invoke("build_info");
  gpuBuild = info.gpu_build;
  $("version").textContent = `Versi ${info.version}`;
  [settings, aiProviders, micMuted] = await Promise.all([
    invoke("get_settings"),
    invoke("ai_providers"),
    invoke("get_mic_muted"),
  ]);
  await Promise.all([loadMics(), loadModels()]);
  render(settings);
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
  if (key.includes("bug")) return { label: "Bug fix", kind: "bug" };
  if (key === "baru" || key === "yang baru" || key === "new") return { label: "Baru", kind: "new" };
  return { label: "Perbaikan", kind: "fix" };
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
        bucket = { label: null, kind: null, items: [] };
        current.categories.push(bucket);
      }
      bucket.items.push(item[1].trim());
      current.count += 1;
    }
  }
  return versions.filter((v) => v.count > 0);
}

// Changelog: CHANGELOG.md yang ikut di dalam aplikasi, ditampilkan per versi & kategori.
let changelogLoaded = false;
async function loadChangelog() {
  if (changelogLoaded) return;
  const text = await invoke("changelog");
  const box = $("changelog");
  box.textContent = "";
  const versions = parseChangelogSections(text);
  versions.forEach((v, idx) => {
    const card = document.createElement("article");
    card.className = idx === 0 ? "group changelog latest" : "group changelog";
    const top = document.createElement("div");
    top.className = "chg-top";
    const h = document.createElement("h2");
    h.textContent = `Versi ${v.version}`;
    top.append(h);
    if (idx === 0) {
      const latest = document.createElement("span");
      latest.className = "chg-latest";
      latest.textContent = "Terbaru";
      top.append(latest);
    }
    const count = document.createElement("span");
    count.className = "chg-count";
    count.textContent = `${v.count} perubahan`;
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
      if (cat.label) {
        const wrap = document.createElement("div");
        wrap.className = "chg-cat";
        const badge = document.createElement("span");
        badge.className = `chg-tag ${cat.kind}`;
        badge.textContent = cat.label;
        wrap.append(badge, ul);
        card.append(wrap);
      } else {
        ul.className = "uncategorized";
        card.append(ul);
      }
    }
    box.append(card);
  });
  changelogLoaded = true;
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
    voice.setAttribute("aria-label", `Suara ${prefixLabel}`);
    voice.append(new Option("Suara umum", ""), ...Object.entries(VOICE_NAMES).map(([k, v]) => new Option(v, k)));
    voice.value = p.voice;
    const speed = document.createElement("select");
    speed.className = "select";
    speed.setAttribute("aria-label", `Kecepatan ${prefixLabel}`);
    for (const v of [80, 90, 100, 105, 110, 120, 130]) speed.append(new Option(`${v}%`, String(v)));
    if (![...speed.options].some((o) => o.value === String(p.speed))) speed.append(new Option(`${p.speed}%`, String(p.speed)));
    speed.value = String(p.speed);
    const style = document.createElement("input");
    style.className = "input";
    style.value = p.style;
    style.placeholder = "Gaya bicara, mis. ceria dan santai";
    style.setAttribute("aria-label", `Gaya bicara ${prefixLabel}`);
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
  if (ok) toast("Persona dikembalikan ke bawaan");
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
    del.title = "Hapus";
    del.setAttribute("aria-label", "Hapus");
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
  toast("Ingatan dihapus");
});

const VIA_LABEL = { ai: "dijawab AI", wikipedia: "dijawab Wikipedia", lokal: "ditebak lokal", none: "tidak terjawab" };
function promoteMissToCommand(phraseText) {
  const phrase = phraseText.trim();
  if (!phrase || !settings) return;
  const cmds = settings.commands ?? [];
  const existingIdx = cmds.findIndex((c) => c.phrase.trim().toLowerCase() === phrase.toLowerCase());
  if (existingIdx >= 0) {
    const row = $("cmd_list").children[existingIdx];
    row?.scrollIntoView({ behavior: "smooth", block: "center" });
    row?.querySelectorAll(".input")[1]?.focus();
    toast("Sudah ada di daftar perintah");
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
        const row = factRow(m.text, null, [`${m.count}×`, VIA_LABEL[m.via] ?? m.via, m.action].filter(Boolean).join(" · "));
        const add = document.createElement("button");
        add.className = "icon-btn add";
        add.type = "button";
        add.textContent = "+";
        add.title = "Jadikan perintah buatan sendiri";
        add.setAttribute("aria-label", `Jadikan “${m.text}” sebagai perintah`);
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
  if (!cmds.length) return toast("Belum ada perintah untuk diekspor", true);
  const blob = new Blob([JSON.stringify(cmds, null, 2)], { type: "application/json" });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = "jarvis-perintah.json";
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
  toast(`${cmds.length} perintah diekspor`);
});
$("cmd_import").addEventListener("click", () => $("cmd_import_file").click());
$("cmd_import_file").addEventListener("change", async (e) => {
  const file = e.target.files?.[0];
  e.target.value = "";
  if (!file || !settings) return;
  try {
    const parsed = JSON.parse(await file.text());
    if (!Array.isArray(parsed)) throw new Error("Format file harus berupa daftar JSON.");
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
      toast(skipped ? `Semua perintah sudah ada (${skipped} dilewati)` : "Tidak ada perintah valid di file JSON", true);
      return;
    }
    const ok = await saveCommands([...existing, ...added]);
    if (ok) {
      if (drafts.length) {
        settings = { ...settings, commands: mergeIncompleteCommands(settings.commands ?? [], drafts) };
        renderCommands();
      }
      toast(skipped ? `${added.length} perintah diimpor (${skipped} sudah ada)` : `${added.length} perintah diimpor`);
    }
  } catch (err) {
    toast(`Gagal impor JSON: ${err.message || err}`, true);
  }
});

// ---------- Nada dering alarm kustom ----------
const BUILTIN_RINGTONES = [
  ["classic", "Lonceng Klasik (bawaan)"],
  ["radar", "Radar (bawaan)"],
  ["gentle", "Lembut (bawaan)"],
  ["digital", "Digital (bawaan)"],
  ["morning", "Pagi Cerah (bawaan)"],
];

function renderAlarmRingtones() {
  if (!settings) return;
  const sel = $("alarm_ringtone");
  const custom = settings.alarm_custom_tones ?? [];
  sel.replaceChildren(
    ...BUILTIN_RINGTONES.map(([val, label]) => new Option(label, val)),
    ...custom.map((t) => new Option(`${t.name} (kustom)`, `custom:${t.id}`)),
  );
  sel.value = settings.alarm_ringtone || "classic";
  syncSelect(sel);
  $("alarm_custom_list").replaceChildren(
    ...custom.map((t) =>
      factRow(t.name, async () => {
        try {
          settings = await invoke("remove_alarm_audio", { id: t.id });
          render(settings);
          toast("Nada kustom dihapus");
        } catch (err) {
          toast(String(err), true);
        }
      }, "Audio kustom"),
    ),
  );
}

$("alarm_ringtone").addEventListener("change", (e) => save({ alarm_ringtone: e.target.value }));
$("alarm_preview").addEventListener("click", async () => {
  const btn = $("alarm_preview");
  if (btn.dataset.playing === "1") {
    await invoke("stop_alarm_preview").catch(() => {});
    btn.dataset.playing = "0";
    btn.textContent = "Tes";
    return;
  }
  btn.dataset.playing = "1";
  btn.textContent = "Hentikan";
  try {
    await invoke("preview_alarm_ringtone", { ringtone: $("alarm_ringtone").value });
  } catch (err) {
    toast(String(err), true);
  } finally {
    btn.dataset.playing = "0";
    btn.textContent = "Tes";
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
      toast("Nada dering kustom ditambahkan");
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
    name.placeholder = "Nama panggilan, mis. Budi / Mama";
    name.value = c.name;
    name.setAttribute("aria-label", "Nama kontak");
    const phone = document.createElement("input");
    phone.className = "input mono";
    phone.placeholder = "Nomor WA, mis. 081234567890";
    phone.value = c.phone;
    phone.setAttribute("aria-label", "Nomor WhatsApp");
    const del = document.createElement("button");
    del.className = "icon-btn";
    del.textContent = "×";
    del.title = "Hapus kontak";
    del.setAttribute("aria-label", "Hapus kontak");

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
  return t.paused_left == null ? left : `${left} (dijeda)`;
}
function renderTimers(list) {
  clearInterval(timerTick);
  const rows = list.map((t) =>
    factRow(
      t.label ? `Jam ${t.clock} · ${t.label}` : `Alarm jam ${t.clock}`,
      () => invoke("alarm_cancel", { id: t.id }).catch((err) => toast(String(err), true)),
      `sisa ${timerLeft(t)}`,
    ),
  );
  $("timer_list").replaceChildren(...rows);
  $("timer_note").textContent = list.length ? "Klik × untuk membatalkan." : "Belum ada timer atau alarm.";
  // Perbarui angka sisa saja, supaya tombol × tidak dibuat ulang tiap detik.
  if (list.length) {
    timerTick = setInterval(() => {
      rows.forEach((row, i) => (row.querySelector(".count").textContent = `sisa ${timerLeft(list[i])}`));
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
  if (!(minutes > 0)) return toast("Isi lama timer dalam menit", true);
  try {
    await invoke("alarm_add", { minutes });
    toast("Timer dimulai");
  } catch (err) {
    toast(String(err), true);
  }
});
$("alarm_add").addEventListener("click", async () => {
  if (!/^([01]\d|2[0-3]):[0-5]\d$/.test($("alarm_time").value || "")) return toast("Pilih jam alarm", true);
  const [hour, minute] = $("alarm_time").value.split(":").map(Number);
  try {
    await invoke("alarm_add", { hour, minute });
    toast("Alarm dipasang");
  } catch (err) {
    toast(String(err), true);
  }
});
