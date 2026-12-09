// Lumagraft interface. Talks only to the local Rust backend through Tauri's IPC.
"use strict";

const T = window.__TAURI__;
const invoke = (cmd, args) => T.core.invoke(cmd, args);
const $ = (id) => document.getElementById(id);
const state = { presets: [], clips: {}, match: null, busy: false, scrubTimer: null };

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
  $("btn-shots").disabled = !(state.clips.target && state.clips.target.presetId);
  const el = slotEl(role);
  const c = state.clips[role];
  const drop = el.querySelector(".drop");
  if (!c) {
    el.classList.remove("filled");
    drop.innerHTML = el.dataset.empty;
    return;
  }
  el.classList.add("filled");
  const wantDisplay = role === "reference";
  const options = state.presets.filter((p) => p.display === wantDisplay)
    .map((p) => `<option value="${p.id}" ${p.id === c.presetId ? "selected" : ""}>${esc(p.maker === "Display" ? p.label : p.maker + " " + p.label)}</option>`).join("");
  const badge = { stated: "From file", guessed: "Guess", chosen: "Set by you", unknown: "Unknown" }[c.certainty];
  drop.innerHTML = `
    <div class="clip-meta">
      <div class="clip-top">
        <img class="thumb" src="${c.thumb}" alt="">
        <div class="clip-id">
          <div class="clip-name"><b title="${esc(c.path)}">${esc(c.name)}</b><button class="linkish" data-act="remove">Remove</button></div>
          <dl class="facts">
            <dt>Picture</dt><dd title="${esc(c.camera)}">${c.width}×${c.height}, ${c.bitDepth}-bit ${esc(c.codec)}</dd>
            <dt>Curve</dt><dd title="${esc(c.curve)}">${c.curve ? esc(c.curve) : "not known"}</dd>
            <dt>Gamut</dt><dd title="${esc(c.gamut)}">${c.gamut ? esc(c.gamut) : "not known"}</dd>
          </dl>
        </div>
      </div>
      <div class="fmt">
        <select data-act="preset" aria-label="Format of this clip">${c.presetId ? "" : '<option value="" selected disabled>Choose the format…</option>'}${options}</select>
        <select data-act="range" aria-label="Signal levels">
          <option value="video" ${c.range === "video" ? "selected" : ""}>Video</option>
          <option value="full" ${c.range === "full" ? "selected" : ""}>Full</option>
        </select>
      </div>
      <div class="evidence ${c.certainty}" title="${esc(c.evidence)} File tags: transfer ${esc(c.tagTransfer)}, primaries ${esc(c.tagPrimaries)}, range ${esc(c.tagRange)}."><span class="badge ${c.certainty}">${badge}</span> ${esc(c.evidence)}</div>
    </div>`;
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
  const path = await T.dialog.open({
    multiple: false,
    title: { reference: "Choose the graded reference", source: "Choose the reference before grading", target: "Choose the clip to grade" }[role],
    filters: [{ name: "Video and stills", extensions: ["mov", "mp4", "mxf", "m4v", "mkv", "avi", "mts", "png", "jpg", "jpeg", "tif", "tiff", "dpx", "exr", "bmp", "ppm"] }, { name: "All files", extensions: ["*"] }],
  });
  if (path) await loadClip(role, typeof path === "string" ? path : path.path);
}

document.querySelectorAll(".slot").forEach((el) => {
  const role = el.dataset.role;
  el.dataset.empty = el.querySelector(".drop").innerHTML;
  el.addEventListener("click", async (ev) => {
    const act = ev.target.dataset && ev.target.dataset.act;
    if (act === "remove") {
      await invoke("clear_clip", { role });
      delete state.clips[role];
      renderSlot(role);
      clearMatch();
      await maybeMatch();
    } else if (!state.clips[role]) {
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
      // Dropped outside a slot: fill the first empty one, reference first.
      const role = slot ? slot.dataset.role : ["reference", "target", "source"].find((r) => !state.clips[r]);
      if (role) loadClip(role, p.paths[0]);
    }
  });
}

// ---------- matching ----------

function clearMatch() {
  state.match = null;
  $("split").classList.add("hidden");
  $("viewer-empty").classList.remove("hidden");
  $("quality").innerHTML = '<div class="q-empty">Match quality appears here.</div>';
  $("btn-export").disabled = true;
  $("btn-resolve").disabled = true;
  $("scrub").disabled = true;
  $("chk-weak").disabled = true;
  $("chk-weak").checked = false;
  $("weak-note").textContent = "";
}

function ready() {
  const { reference, target, source } = state.clips;
  return reference && target && reference.presetId && target.presetId && (!source || source.presetId);
}

function options() {
  return { exposure: $("opt-exposure").checked, whiteBalance: $("opt-wb").checked, skin: $("opt-skin").checked, frames: 5 };
}

async function maybeMatch() {
  if (!ready()) { clearMatch(); return; }
  setBusy(true, state.clips.source ? "Recovering the grade…" : "Estimating the look…");
  try {
    state.match = await invoke("match_now", { options: options() });
    renderMatch();
  } catch (e) {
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
  const verdict = paired
    ? (m.meetsThresholds ? `Within the accuracy limits (mean under ${fmt(m.thresholdMean, 1)}, 99th percentile under ${fmt(m.thresholdP99, 1)})` : "Outside the accuracy limits")
    : "Estimated from the graded picture alone. Add the reference before grading for an exact copy.";
  $("quality").innerHTML = `
    <div class="q-top"><span class="q-label ${cls}">${esc(m.label)}</span><span class="q-score">confidence ${fmt(m.score, 0)} / 100</span><button class="linkish" id="btn-report">Full report</button></div>
    <div class="evidence ${paired && m.meetsThresholds ? "" : "guessed"}">${esc(verdict)}</div>
    <div class="q-grid">
      <div><span>${paired ? "Mean ΔE" : "Fit spread"}</span><b>${fmt(m.mean)}</b></div>
      <div><span>99th pct</span><b>${fmt(m.p99)}</b></div>
      <div><span>Colours covered</span><b>${fmt(m.coverage * 100, 0)} %</b></div>
      <div><span>Skin ΔE</span><b>${m.skinMean == null ? "n/a" : fmt(m.skinMean)}</b></div>
      <div><span>Exposure</span><b>${m.exposureStops >= 0 ? "+" : ""}${fmt(m.exposureStops)} stops</b></div>
      <div><span>White balance</span><b>R ×${fmt(m.wbRed)}  B ×${fmt(m.wbBlue)}</b></div>
    </div>
    <ul class="q-reasons">${m.reasons.map((r) => `<li>${esc(r)}</li>`).join("")}</ul>`;
  $("btn-report").addEventListener("click", () => openDialog("Match report", `<pre>${esc(m.report)}</pre>`));
  $("btn-export").disabled = false;
  $("btn-resolve").disabled = false;
  $("chk-weak").disabled = false;
  const t = state.clips.target;
  $("scrub").disabled = t.isImage || !(t.duration > 0);
}

["opt-exposure", "opt-wb", "opt-skin"].forEach((id) => $(id).addEventListener("change", maybeMatch));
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

$("btn-export").addEventListener("click", async () => {
  const editors = [...document.querySelectorAll(".editors input:checked")].map((i) => i.value);
  if (!editors.length) { toast("Choose at least one editor to export for.", true); return; }
  const dir = await T.dialog.open({ directory: true, title: "Choose a folder for the exported files" });
  if (!dir) return;
  const ref = state.clips.reference;
  const name = ref.name.replace(/\.[^.]+$/, "");
  try {
    const files = await invoke("export_bundle", { dir, name, editors });
    const capcut = editors.includes("capcut")
      ? `<div class="dlg-actions"><button class="primary" id="btn-capcut">Show the CapCut LUT</button></div><p class="export-note">In CapCut: select the clip, Adjustment &gt; LUT &gt; Import, choose that file. CapCut has no plugin system, so this one import is by hand.</p>`
      : "";
    openDialog("Exported", `<p>${files.length} files written to <b>${esc(dir)}</b>. Each editor's folder has a short README with the steps.</p>${capcut}<ul class="files">${files.map((f) => `<li>${esc(f.replace(dir, "").replace(/^[\\/]/, ""))}</li>`).join("")}</ul>`);
    if (capcut) $("btn-capcut").addEventListener("click", async () => {
      try { await invoke("reveal_capcut"); } catch (e) { toast(String(e), true); }
    });
  } catch (e) { toast(String(e), true); }
});

// ---------- working inside the editors ----------

const refName = () => (state.clips.reference ? state.clips.reference.name.replace(/\.[^.]+$/, "") : "Look");

$("btn-resolve").addEventListener("click", async () => {
  setBusy(true, "Sending to Resolve…");
  try {
    const msg = await invoke("apply_in_resolve", { name: refName() });
    openDialog("DaVinci Resolve", `<pre>${esc(msg)}</pre><p class="export-note">Lumagraft adds a colour version called "Lumagraft" to each clip, so the clip's own grade stays in its first version. Select the clips in Resolve's timeline first; with none selected it uses the clip under the playhead.</p>`);
  } catch (e) { toast(String(e), true); }
  setBusy(false);
});

const shots = { list: [] };
function renderShots(extra) {
  const hero = state.clips.target;
  openDialog("Match more shots", `
    <p>Other shots are brought to the exposure and white balance of the Target clip <b>${esc(hero ? hero.name : "")}</b>${state.match ? ", and get the matched look as well" : ""}.</p>
    <div class="dlg-actions">
      <button class="ghost" id="sh-add">Add clips…</button>
      <button class="ghost" id="sh-resolve">Get clips sent from Resolve</button>
      <button class="ghost" id="sh-clear"${shots.list.length ? "" : " disabled"}>Clear</button>
    </div>
    <ul class="shot-list">${shots.list.map((p) => `<li><span>${esc(p.split(/[\\/]/).pop())}</span><span class="hint">${esc(p)}</span></li>`).join("") || '<li><span class="hint">No shots yet.</span></li>'}</ul>
    <div class="dlg-actions"><button class="primary" id="sh-run"${shots.list.length ? "" : " disabled"}>Match ${shots.list.length || ""} shot${shots.list.length === 1 ? "" : "s"}…</button></div>
    ${extra || ""}`);
  $("sh-add").addEventListener("click", async () => {
    const picked = await T.dialog.open({ multiple: true, title: "Choose the shots to match", filters: [{ name: "Video", extensions: ["mov", "mp4", "mxf", "m4v", "mkv", "avi", "mts"] }, { name: "All files", extensions: ["*"] }] });
    for (const p of [].concat(picked || [])) { const path = typeof p === "string" ? p : p.path; if (!shots.list.includes(path)) shots.list.push(path); }
    renderShots();
  });
  $("sh-resolve").addEventListener("click", async () => {
    try {
      for (const p of await invoke("resolve_clips")) if (!shots.list.includes(p) && (!hero || p !== hero.path)) shots.list.push(p);
      renderShots();
    } catch (e) { renderShots(`<p class="export-note">${esc(String(e))}</p>`); }
  });
  $("sh-clear").addEventListener("click", () => { shots.list = []; renderShots(); });
  $("sh-run").addEventListener("click", async () => {
    const dir = await T.dialog.open({ directory: true, title: "Choose a folder for the shot LUTs" });
    if (!dir) return;
    try {
      const r = await invoke("match_shots", { shots: shots.list, dir });
      renderShots(`<h3>Result</h3><pre>${esc(r.report)}</pre>
        <div class="dlg-actions"><button class="primary" id="sh-apply">Apply all in Resolve</button></div>
        <p class="export-note">Each shot's LUT is in ${esc(r.folder)}${r.withLook ? " (the _graded files include the look)" : ""}. For Premiere or CapCut, use those files as the clip's LUT.</p>`);
      $("sh-apply").addEventListener("click", async () => {
        try { openDialog("DaVinci Resolve", `<pre>${esc(await invoke("apply_shots_in_resolve"))}</pre>`); } catch (e) { toast(String(e), true); }
      });
    } catch (e) { toast(String(e), true); }
  });
}
$("btn-shots").addEventListener("click", () => renderShots());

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
    await invoke("tool_status");
    for (const [role, path] of await invoke("launch_files")) {
      state.busy = false;
      await loadClip(role, path);
    }
  } catch (e) {
    toast(String(e), true);
  }
})();
