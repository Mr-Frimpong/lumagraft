// Lumagraft interface. Talks only to the local Rust backend through Tauri's IPC.
"use strict";

const T = window.__TAURI__;
const invoke = (cmd, args) => T.core.invoke(cmd, args);
const $ = (id) => document.getElementById(id);
const state = { presets: [], clips: {}, match: null, busy: false, scrubTimer: null, others: [], editFmt: {}, opts: { exposure: true, whiteBalance: true, skin: true }, fix: { path: null, stops: 0, white: null }, picking: false };
const VIDEO_EXT = ["mov", "mp4", "mxf", "m4v", "mkv", "avi", "mts", "braw"];
const STILL_EXT = ["png", "jpg", "jpeg", "tif", "tiff", "dpx", "exr", "bmp", "ppm", "heic", "webp"];
const baseName = (p) => String(p).split(/[\\/]/).pop();

const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
const fmt = (n, d = 2) => Number(n).toFixed(d);

function toast(text, isError) {
  const t = $("toast");
  t.textContent = text;
  t.classList.toggle("error", !!isError);
  t.classList.remove("hidden");
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => t.classList.add("hidden"), isError ? 7000 : 3500);
}

function setBusy(on, text) {
  state.busy = on;
  $("busy").classList.toggle("hidden", !on);
  if (text) $("busy-text").textContent = text;
}

// ---------- clips ----------

function slotEl(role) { return document.querySelector(`.slot[data-role="${role}"]`); }

function renderSlot(role) {
  const el = slotEl(role);
  const c = state.clips[role];
  const drop = el.querySelector(".drop");
  if (role === "source") el.classList.toggle("hidden", !c && !state.showSource);
  $("btn-add-source").classList.toggle("hidden", !!state.clips.source || !!state.showSource || !!state.style);
  $("btn-pick-style").classList.toggle("hidden", !!state.style || !!state.clips.reference);
  $("btn-add-more").classList.toggle("hidden", !state.clips.target);
  if (!c) {
    el.classList.remove("filled");
    drop.innerHTML = el.dataset.empty;
    return;
  }
  el.classList.add("filled");
  const wantDisplay = role === "reference";
  const options = state.presets.filter((p) => p.display === wantDisplay)
    .map((p) => `<option value="${p.id}" ${p.id === c.presetId ? "selected" : ""}>${esc(p.maker === "Display" ? p.label : p.maker + " " + p.label)}</option>`).join("");
  const sure = c.certainty === "stated" || c.certainty === "chosen";
  const label = c.presetId ? (state.presets.find((p) => p.id === c.presetId) || {}) : null;
  const fmtName = label ? (label.maker === "Display" || !label.maker ? label.label : label.maker + " " + label.label) : "Format not known";
  const editing = state.editFmt[role] || !c.presetId || (!sure && role !== "reference");
  const kind = c.isImage ? "Still" : `${fmt(c.duration, 1)} s`;
  drop.innerHTML = `
    <div class="clip-meta">
      <div class="clip-top">
        <img class="thumb" src="${c.thumb}" alt="">
        <div class="clip-id">
          <div class="clip-name"><b title="${esc(c.path)}">${esc(c.name)}</b><button class="linkish" data-act="remove">Remove</button></div>
          <span class="hint-l">${c.width}×${c.height} · ${c.bitDepth}-bit ${esc(c.codec)} · ${kind}</span>
          ${editing ? "" : `<div class="fmt-line"><span><b>${esc(fmtName)}</b> <span class="badge ${c.certainty}">${{ stated: "from file", chosen: "set by you", guessed: "guess", unknown: "unknown" }[c.certainty]}</span></span><button class="linkish" data-act="edit">Change</button></div>`}
        </div>
      </div>
      ${editing ? `
      <div class="fmt">
        <select data-act="preset" aria-label="Format of this clip">${c.presetId ? "" : '<option value="" selected disabled>Choose the camera format…</option>'}${options}</select>
        <select data-act="range" aria-label="Signal levels">
          <option value="video" ${c.range === "video" ? "selected" : ""}>Video</option>
          <option value="full" ${c.range === "full" ? "selected" : ""}>Full</option>
        </select>
      </div>
      <div class="evidence ${c.certainty}" title="${esc(c.evidence)} File tags: transfer ${esc(c.tagTransfer)}, primaries ${esc(c.tagPrimaries)}, range ${esc(c.tagRange)}.">${c.certainty === "guessed" ? "Please check: " : ""}${esc(c.evidence)}</div>` : ""}
    </div>`;
}

function renderOthers() {
  $("others").classList.toggle("hidden", !state.others.length);
  $("others-count").textContent = `${state.others.length} more clip${state.others.length === 1 ? "" : "s"}`;
  $("others-list").innerHTML = state.others.map((p) => `<li title="${esc(p)}">${esc(baseName(p))}</li>`).join("");
}

async function setOthers(list) {
  const hero = state.clips.target && state.clips.target.path;
  state.others = [...new Set(list)].filter((p) => p !== hero);
  try { await invoke("set_others", { paths: state.others }); } catch (e) { toast(String(e), true); }
  renderOthers();
}

async function loadClip(role, path) {
  if (state.busy) return;
  setBusy(true, "Reading clip…");
  try {
    state.clips[role] = await invoke("load_clip", { role, path });
    renderSlot(role);
    await maybeMatch();
  } catch (e) {
    toast(String(e), true);
  } finally {
    setBusy(false);
  }
}

async function chooseFile(role) {
  const many = role === "target";
  const picked = await T.dialog.open({
    multiple: many,
    title: { reference: "Choose the look you like", source: "Choose the same clip before grading", target: "Choose your clips" }[role],
    filters: [{ name: role === "target" ? "Video" : "Video and stills", extensions: role === "target" ? VIDEO_EXT.concat(STILL_EXT) : VIDEO_EXT.concat(STILL_EXT) }, { name: "All files", extensions: ["*"] }],
  });
  const paths = [].concat(picked || []).map((p) => (typeof p === "string" ? p : p.path));
  if (!paths.length) return;
  if (role === "target") await addFootage(paths);
  else await loadClip(role, paths[0]);
}

// The first clip is the one shown and matched to the look; the rest follow it.
async function addFootage(paths) {
  if (!state.clips.target) {
    await loadClip("target", paths[0]);
    if (!state.clips.target) return;
    paths = paths.slice(1);
  }
  if (paths.length) await setOthers(state.others.concat(paths));
}

document.querySelectorAll(".slot").forEach((el) => {
  const role = el.dataset.role;
  el.dataset.empty = el.querySelector(".drop").innerHTML;
  el.addEventListener("click", async (ev) => {
    const act = ev.target.dataset && ev.target.dataset.act;
    if (act === "remove") {
      await invoke("clear_clip", { role });
      delete state.clips[role];
      delete state.editFmt[role];
      renderSlot(role);
      clearMatch();
      await maybeMatch();
    } else if (act === "edit") {
      state.editFmt[role] = true;
      renderSlot(role);
    } else if (!state.clips[role] && !(ev.target.closest && ev.target.closest("select"))) {
      chooseFile(role);
    }
  });
  el.addEventListener("keydown", (ev) => { if ((ev.key === "Enter" || ev.key === " ") && ev.target === el && !state.clips[role]) { ev.preventDefault(); chooseFile(role); } });
  el.addEventListener("change", async (ev) => {
    const act = ev.target.dataset && ev.target.dataset.act;
    if (act !== "preset" && act !== "range") return;
    const c = state.clips[role];
    const presetId = el.querySelector('[data-act="preset"]').value || c.presetId;
    if (!presetId) return;
    try {
      state.clips[role] = await invoke("set_space", { role, presetId, range: el.querySelector('[data-act="range"]').value });
      renderSlot(role);
      await maybeMatch();
    } catch (e) { toast(String(e), true); }
  });
});

async function dropped(role, paths) {
  if (!role) role = !state.clips.reference ? "reference" : "target";
  if (role === "target") return addFootage(paths);
  await loadClip(role, paths[0]);
  // A look plus footage dropped together: the rest is footage.
  if (role === "reference" && paths.length > 1) await addFootage(paths.slice(1));
}

// Native drag and drop: Tauri reports the file paths and the drop position.
if (T.webview && T.webview.getCurrentWebview) {
  T.webview.getCurrentWebview().onDragDropEvent((ev) => {
    const p = ev.payload;
    const scale = window.devicePixelRatio || 1;
    const at = p.position ? document.elementFromPoint(p.position.x / scale, p.position.y / scale) : null;
    const slot = at && at.closest ? at.closest(".slot") : null;
    document.querySelectorAll(".slot.over").forEach((s) => s.classList.remove("over"));
    if (p.type === "over" || p.type === "enter") {
      if (slot) slot.classList.add("over");
    } else if (p.type === "drop" && p.paths && p.paths.length) {
      dropped(slot ? slot.dataset.role : null, p.paths);
    }
  });
}

// ---------- matching ----------

function clearMatch() {
  state.match = null;
  $("split").classList.add("hidden");
  $("viewer-empty").classList.remove("hidden");
  $("quality").innerHTML = '<div class="q-empty">Match quality appears here.</div>';
  setSendEnabled(false);
  $("scrub").disabled = true;
  $("chk-weak").disabled = true;
  $("chk-weak").checked = false;
  $("weak-note").textContent = "";
  state.picking = false;
  syncFix();
}

function ready() {
  const { reference, target, source } = state.clips;
  if (state.style) return !!(target && target.presetId);
  return reference && target && reference.presetId && target.presetId && (!source || source.presetId);
}

// ---------- built-in looks ----------

function renderStyle() {
  const st = state.style;
  $("style-chosen").classList.toggle("hidden", !st);
  document.querySelector('[data-role="reference"]').classList.toggle("hidden", !!st);
  $("btn-pick-style").classList.toggle("hidden", !!st || !!state.clips.reference);
  if (st) {
    $("style-swatch").src = st.swatch;
    $("style-name").textContent = st.name;
    $("style-blurb").textContent = st.blurb;
    $("btn-add-source").classList.add("hidden");
  }
}

async function pickStyle() {
  if (!state.styles) state.styles = await invoke("list_styles");
  openDialog("Built-in looks", `<p class="hint-l">Our own starting looks. Pick one, then fix your footage and set the strength.</p>
    <div class="style-grid">${state.styles.map((s) => `<button class="style-card${state.style && state.style.id === s.id ? " on" : ""}" data-style="${esc(s.id)}"><img src="${s.swatch}" alt=""><b>${esc(s.name)}</b><span>${esc(s.blurb)}</span></button>`).join("")}</div>`);
  document.querySelectorAll("[data-style]").forEach((b) => b.addEventListener("click", async () => {
    const st = state.styles.find((x) => x.id === b.dataset.style);
    try {
      await invoke("set_style", { id: st.id });
      state.style = st;
      $("dlg").close();
      renderStyle();
      await maybeMatch();
    } catch (e) { toast(String(e), true); }
  }));
}
$("btn-pick-style").addEventListener("click", pickStyle);
$("btn-style-change").addEventListener("click", pickStyle);
$("btn-style-clear").addEventListener("click", async () => {
  await invoke("set_style", { id: null });
  state.style = null;
  renderStyle();
  renderSlot("reference");
  await maybeMatch();
});

function currentFix() {
  const t = state.clips.target;
  return t && state.fix.path === t.path ? state.fix : { stops: 0, white: null };
}

function options() {
  const f = currentFix();
  return { ...state.opts, frames: 5, fixStops: f.stops, fixWhite: f.white };
}

// ---------- the person's own exposure / white-balance fix ----------

function syncFix() {
  const f = currentFix();
  const on = !!state.match;
  $("fix-exp").disabled = !on;
  $("btn-pick-white").disabled = !on;
  $("fix-exp").value = f.stops;
  $("fix-exp-val").textContent = (f.stops > 0 ? "+" : "") + Number(f.stops).toFixed(1);
  $("btn-fix-reset").disabled = !on || (f.stops === 0 && !f.white);
  $("look-strength").disabled = !on;
  if (!on) { $("look-strength").value = 100; $("look-strength-val").textContent = "100"; }
  $("btn-pick-white").textContent = state.picking ? "Click white or grey in the picture…" : (f.white ? "White picked ✓" : "Pick white / grey");
  $("split").classList.toggle("picking", state.picking);
  $("fix-note").textContent = state.picking ? "" : (f.white || f.stops !== 0)
    ? "Fixed before the look. In Resolve this is the Exposure + White Balance node."
    : (state.match && (state.match.mode !== "paired" || state.match.style) ? "Clip too dark, bright or off-colour? Fix it here first for a better match." : "");
}

function setFix(change) {
  const t = state.clips.target;
  if (!t) return;
  const f = currentFix();
  state.fix = { path: t.path, stops: f.stops, white: f.white, ...change };
  syncFix();
  maybeMatch();
}

let fixTimer = null;
$("fix-exp").addEventListener("input", () => {
  $("fix-exp-val").textContent = (Number($("fix-exp").value) > 0 ? "+" : "") + Number($("fix-exp").value).toFixed(1);
  clearTimeout(fixTimer);
  fixTimer = setTimeout(() => setFix({ stops: Number($("fix-exp").value) }), 350);
});
let strengthTimer = null;
$("look-strength").addEventListener("input", () => {
  $("look-strength-val").textContent = $("look-strength").value;
  clearTimeout(strengthTimer);
  strengthTimer = setTimeout(async () => {
    if (!state.match) return;
    try {
      showPreview(await invoke("set_strength", { strength: Number($("look-strength").value) / 100, time: state.match.preview.time }));
    } catch (e) { toast(String(e), true); }
  }, 120);
});
$("btn-pick-white").addEventListener("click", () => { state.picking = !state.picking; syncFix(); });
$("btn-fix-reset").addEventListener("click", () => { state.picking = false; setFix({ stops: 0, white: null }); });
$("split").addEventListener("pointerdown", (ev) => {
  if (!state.picking || !state.match) return;
  ev.stopImmediatePropagation();
  ev.preventDefault();
  const r = $("split").getBoundingClientRect();
  const x = (ev.clientX - r.left) / r.width, y = (ev.clientY - r.top) / r.height;
  state.picking = false;
  setFix({ white: [Math.min(1, Math.max(0, x)), Math.min(1, Math.max(0, y)), state.match.preview.time] });
}, true);

async function maybeMatch() {
  if (!ready()) { clearMatch(); return; }
  setBusy(true, state.clips.source ? "Copying the grade…" : "Matching the look…");
  try {
    state.match = await invoke("match_now", { options: options() });
    // A new match starts at full strength; keep the strength the person chose.
    const pct = Number($("look-strength").value);
    if (pct !== 100) state.match.preview = await invoke("set_strength", { strength: pct / 100, time: state.match.preview.time });
    renderMatch();
  } catch (e) {
    if (String(e).includes("too dark")) state.fix.white = null;
    clearMatch();
    toast(String(e), true);
  } finally {
    setBusy(false);
  }
}

function showPreview(pv) {
  state.match.preview = pv;
  $("split").style.setProperty("--ar", `${pv.width} / ${pv.height}`);
  $("img-before").src = pv.before;
  $("img-after").src = $("chk-weak").checked ? pv.weak : pv.after;
  const pct = pv.weakFraction * 100;
  $("weak-note").textContent = pct < 0.5 ? "No weak areas in this frame" : `${fmt(pct, 0)} % of this frame is a weak match`;
  sizeBefore();
}

function sizeBefore() {
  // The "before" image must stay full-size while its wrapper is clipped.
  const w = $("split").clientWidth;
  $("img-before").style.width = w + "px";
}
new ResizeObserver(sizeBefore).observe($("viewer"));

function renderMatch() {
  const m = state.match;
  $("viewer-empty").classList.add("hidden");
  $("split").classList.remove("hidden");
  showPreview(m.preview);
  const cls = { "Exact match": "exact", "Close match": "close", "Approximate": "approx", "Estimate": "estimate", "Weak": "weak" }[m.label] || "approx";
  const paired = m.mode === "paired";
  const verdict = m.style ? `Built-in look: ${m.style}. Set the strength below, then apply it.` : paired
    ? (m.meetsThresholds ? `An exact copy of the grade: average difference ΔE ${fmt(m.mean)}, too small to see.` : `Close, but outside the exact-copy limits (ΔE ${fmt(m.mean)}).`)
    : "Matched from the look alone, so it is a close estimate. Add the same clip before grading for an exact copy.";
  $("quality").innerHTML = `
    <div class="q-top"><span class="q-label ${m.style ? "exact" : cls}">${esc(m.style ? "Built-in look" : m.label)}</span><button class="linkish" id="btn-report">Details</button></div>
    <div class="q-line">${esc(verdict)}</div>`;
  $("btn-report").addEventListener("click", () => openDialog("Match details", `
    <div class="q-grid">
      <div><span>${paired ? "Mean ΔE" : "Fit spread"}</span><b>${fmt(m.mean)}</b></div>
      <div><span>99th percentile</span><b>${fmt(m.p99)}</b></div>
      <div><span>Confidence</span><b>${fmt(m.score, 0)} / 100</b></div>
      <div><span>Colours covered</span><b>${fmt(m.coverage * 100, 0)} %</b></div>
      <div><span>Skin ΔE</span><b>${m.skinMean == null ? "n/a" : fmt(m.skinMean)}</b></div>
      <div><span>Exposure / WB</span><b>${m.exposureStops >= 0 ? "+" : ""}${fmt(m.exposureStops)} st · R×${fmt(m.wbRed)} B×${fmt(m.wbBlue)}</b></div>
    </div>
    <ul class="q-reasons">${m.reasons.map((r) => `<li>${esc(r)}</li>`).join("")}</ul>
    <h3>Full report</h3><pre>${esc(m.report)}</pre>`));
  setSendEnabled(true);
  $("chk-weak").disabled = false;
  const t = state.clips.target;
  $("scrub").disabled = t.isImage || !(t.duration > 0);
  syncFix();
}

function setSendEnabled(on) {
  document.querySelectorAll("[data-send]").forEach((b) => { b.disabled = !on; });
  $("btn-export").disabled = !on;
}
$("chk-weak").addEventListener("change", () => { if (state.match) showPreview(state.match.preview); });

$("scrub").addEventListener("input", () => {
  clearTimeout(state.scrubTimer);
  state.scrubTimer = setTimeout(async () => {
    const t = state.clips.target;
    if (!state.match || !t) return;
    const time = Math.max(0, (t.duration - 0.05) * ($("scrub").value / 1000));
    try { showPreview(await invoke("preview_at", { time })); } catch (e) { toast(String(e), true); }
  }, 140);
});

// ---------- split divider ----------

function setCut(pct) {
  const v = Math.min(100, Math.max(0, pct));
  $("split").style.setProperty("--cut", v + "%");
  $("divider").setAttribute("aria-valuenow", Math.round(v));
}
(function () {
  const split = $("split");
  let dragging = false;
  const move = (ev) => { if (dragging) { const r = split.getBoundingClientRect(); setCut(((ev.clientX - r.left) / r.width) * 100); } };
  split.addEventListener("pointerdown", (ev) => { dragging = true; split.setPointerCapture(ev.pointerId); move(ev); });
  split.addEventListener("pointermove", move);
  split.addEventListener("pointerup", () => { dragging = false; });
  split.addEventListener("pointercancel", () => { dragging = false; });
  $("divider").addEventListener("keydown", (ev) => {
    const now = Number($("divider").getAttribute("aria-valuenow"));
    if (ev.key === "ArrowLeft") setCut(now - (ev.shiftKey ? 10 : 2));
    if (ev.key === "ArrowRight") setCut(now + (ev.shiftKey ? 10 : 2));
  });
})();

// ---------- export, dialogs ----------

function openDialog(title, html) {
  $("dlg-title").textContent = title;
  $("dlg-body").innerHTML = html;
  if (!$("dlg").open) $("dlg").showModal();
}
$("dlg-close").addEventListener("click", () => $("dlg").close());

const lookName = () => (state.clips.reference ? state.clips.reference.name.replace(/\.[^.]+$/, "") : "Look");

$("opt-halation").addEventListener("change", (e) => invoke("set_halation", { on: e.target.checked }).catch((err) => toast(String(err), true)));

// Step 3: one click per editor. Files go to the Lumagraft folder; no questions.
document.querySelectorAll("[data-send]").forEach((btn) => btn.addEventListener("click", async () => {
  const editor = btn.dataset.send;
  const title = { resolve: "DaVinci Resolve", premiere: "Premiere Pro", capcut: "CapCut" }[editor];
  const n = 1 + state.others.length;
  setBusy(true, n > 1 ? `Matching ${n} clips for ${title}…` : `Sending to ${title}…`);
  try {
    const r = await invoke("send_to", { editor, name: lookName() });
    openDialog(title, `
      <p class="q-label ${r.headline.startsWith("Applied") || r.headline.includes("installed") || r.headline.includes("open") ? "close" : "approx"}" style="font-size:15px">${esc(r.headline)}</p>
      ${r.steps.length ? `<ol class="steps">${r.steps.map((x) => `<li>${esc(x)}</li>`).join("")}</ol>` : ""}
      <div class="dlg-actions"><button class="ghost" id="btn-folder">Show the files</button></div>
      <details><summary class="hint-l">Technical details</summary><pre>${esc(r.detail)}</pre></details>`);
    $("btn-folder").addEventListener("click", () => invoke("reveal_path", { path: r.folder }).catch((e) => toast(String(e), true)));
  } catch (e) { toast(String(e), true); }
  setBusy(false);
}));

$("btn-export").addEventListener("click", async () => {
  const dir = await T.dialog.open({ directory: true, title: "Choose a folder for the LUTs and files" });
  if (!dir) return;
  try {
    const files = await invoke("export_bundle", { dir, name: lookName(), editors: ["resolve", "premiere", "capcut"] });
    openDialog("Saved", `<p>${files.length} files written to <b>${esc(dir)}</b>. Each editor's folder has a short README.</p><ul class="files">${files.map((f) => `<li>${esc(f.replace(dir, "").replace(/^[\\/]/, ""))}</li>`).join("")}</ul>`);
  } catch (e) { toast(String(e), true); }
});

$("btn-add-source").addEventListener("click", () => { state.showSource = true; renderSlot("source"); });
$("btn-hide-source").addEventListener("click", async (ev) => {
  ev.stopPropagation();
  state.showSource = false;
  if (state.clips.source) { await invoke("clear_clip", { role: "source" }); delete state.clips.source; await maybeMatch(); }
  renderSlot("source");
});
$("btn-add-more").addEventListener("click", async () => {
  const picked = await T.dialog.open({ multiple: true, title: "Choose more clips from this scene", filters: [{ name: "Video", extensions: VIDEO_EXT }, { name: "All files", extensions: ["*"] }] });
  const paths = [].concat(picked || []).map((p) => (typeof p === "string" ? p : p.path));
  if (paths.length) await setOthers(state.others.concat(paths));
});
$("btn-others-clear").addEventListener("click", () => setOthers([]));

$("btn-settings").addEventListener("click", () => {
  const o = state.opts;
  openDialog("Settings", `<div class="opts">
    <label class="check"><input type="checkbox" data-opt="exposure" ${o.exposure ? "checked" : ""}> Match exposure</label>
    <label class="check"><input type="checkbox" data-opt="whiteBalance" ${o.whiteBalance ? "checked" : ""}> Match white balance</label>
    <label class="check"><input type="checkbox" data-opt="skin" ${o.skin ? "checked" : ""}> Protect skin tones</label>
    <p class="hint-l">All on is right for almost every clip. Sent files are kept in ${esc(state.library || "the Lumagraft folder in Movies or Videos")}.</p></div>`);
  document.querySelectorAll("[data-opt]").forEach((i) => i.addEventListener("change", () => { state.opts[i.dataset.opt] = i.checked; maybeMatch(); }));
});

$("btn-accuracy").addEventListener("click", async () => {
  openDialog("Verify accuracy", "<p>Measuring on built-in test footage with known answers. This takes about a minute and uses no internet.</p>");
  try {
    const rows = await invoke("self_test");
    const judged = rows.filter((r) => r.result !== "reported");
    const passed = judged.filter((r) => r.result === "pass").length;
    let html = `<p><b>${passed} of ${judged.length}</b> threshold tests pass on this computer. Limits: mean ΔE2000 under 1.0 and 99th percentile under 2.0. Rows marked "reported" are estimates and are shown as measured.</p>`;
    let group = "";
    for (const r of rows) {
      if (r.group !== group) {
        if (group) html += "</table>";
        group = r.group;
        html += `<h3>${esc(group)}</h3><table><tr><th>Case</th><th class="n">Mean</th><th class="n">99th pct</th><th class="n">Worst</th><th>Result</th></tr>`;
      }
      html += `<tr><td>${esc(r.case)}</td><td class="n">${fmt(r.mean)}</td><td class="n">${fmt(r.p99)}</td><td class="n">${fmt(r.worst)}</td><td class="res-${r.result}">${r.result}</td></tr>`;
    }
    openDialog("Verify accuracy", html + "</table>");
  } catch (e) { openDialog("Verify accuracy", `<p>${esc(String(e))}</p>`); }
});

(async function init() {
  setCut(50);
  try {
    state.presets = await invoke("list_presets");
    state.library = await invoke("library_folder");
    await invoke("tool_status");
    for (const [role, path] of await invoke("launch_files")) {
      state.busy = false;
      if (role === "style") {
        state.styles = await invoke("list_styles");
        state.style = state.styles.find((x) => x.id === path) || null;
        if (state.style) { await invoke("set_style", { id: path }); renderStyle(); }
        continue;
      }
      if (role === "source") state.showSource = true;
      await loadClip(role, path);
    }
    renderSlot("source");
  } catch (e) {
    toast(String(e), true);
  }
})();
