// Lumagraft helper panel for Premiere Pro (UXP).
// Works offline: the manifest allows no network domains.
//
// What it does:
// - Copies one clip's Input LUT to every selected clip. Premiere's API sets an
//   Input LUT only by an internal ID (ClipProjectItem.createSetInputLUTIDAction)
//   and offers no way to turn a .cube file into that ID, so you choose the
//   Lumagraft LUT by hand once (Modify > Interpret Footage, Input LUT), the panel
//   reads its ID from that clip ("Learn") and then applies it to the rest.
// - Adds Lumetri Color to the selected clips, for grading on top.
// - Copies a .cube into Premiere's Input LUT folder.
//
// The logic takes the host modules as arguments so `test/panel.test.js` can run
// it under Node with stand-ins. That test checks the logic, not Premiere.

const LUMETRI_FALLBACK = "AE.ADBE Lumetri";
const TOKEN_KEY = "lumagraft.lutFolderToken";

// Lumetri's match name, read from Premiere's own effect list where possible.
async function findLumetriMatchName(ppro) {
  const factory = ppro.VideoFilterFactory;
  try {
    const matchNames = await factory.getMatchNames();
    const byMatch = matchNames.find((n) => /lumetri/i.test(n));
    if (byMatch) return byMatch;
    const displayNames = await factory.getDisplayNames();
    const i = displayNames.findIndex((n) => /^lumetri/i.test(n));
    if (i >= 0 && matchNames[i]) return matchNames[i];
  } catch (e) {
    // Fall through to the long-standing name.
  }
  return LUMETRI_FALLBACK;
}

// Selected clips on video tracks. Walking the video tracks keeps audio clips out:
// appending a video effect to an audio clip fails.
async function selectedVideoClips(ppro, sequence) {
  const clips = [];
  const trackCount = await sequence.getVideoTrackCount();
  for (let t = 0; t < trackCount; t++) {
    const track = await sequence.getVideoTrack(t);
    const items = await track.getTrackItems(ppro.Constants.TrackItemType.CLIP, false);
    for (const item of items || []) {
      if (await item.getIsSelected()) clips.push(item);
    }
  }
  return clips;
}

async function chainHasEffect(chain, matchName) {
  const n = await chain.getComponentCount();
  for (let i = 0; i < n; i++) {
    const c = await chain.getComponentAtIndex(i);
    if (c && (await c.getMatchName()) === matchName) return true;
  }
  return false;
}

// Returns { added, skipped, matchName }. Throws an Error with a plain message
// when there is nothing to act on.
async function addLumetriToSelection(ppro) {
  const project = await ppro.Project.getActiveProject();
  if (!project) throw new Error("Open a project first.");
  const sequence = await project.getActiveSequence();
  if (!sequence) throw new Error("Open a sequence and select the clips first.");
  const clips = await selectedVideoClips(ppro, sequence);
  if (!clips.length) throw new Error("Select at least one video clip in the timeline.");

  const matchName = await findLumetriMatchName(ppro);

  // All async work first; actions are created inside the lock (Adobe's guidance:
  // objects fetched before an await can go stale once the lock is taken).
  const targets = [];
  let skipped = 0;
  for (const clip of clips) {
    const chain = await clip.getComponentChain();
    if (await chainHasEffect(chain, matchName)) { skipped += 1; continue; }
    const component = await ppro.VideoFilterFactory.createComponent(matchName);
    targets.push({ chain, component });
  }

  let failure = null;
  if (targets.length) {
    project.lockedAccess(() => {
      const ok = project.executeTransaction((compound) => {
        for (const { chain, component } of targets) {
          compound.addAction(chain.createAppendComponentAction(component));
        }
      }, "Lumagraft: add Lumetri Color");
      if (ok === false) failure = "Premiere refused the change.";
    });
  }
  if (failure) throw new Error(failure);
  return { added: targets.length, skipped, matchName };
}

const LEARNED_KEY = "lumagraft.learnedLut";

// The project item (source clip) behind a timeline clip, as a ClipProjectItem.
async function clipProjectItem(ppro, trackItem) {
  const pi = await trackItem.getProjectItem();
  if (!pi) return null;
  return ppro.ClipProjectItem.cast(pi);
}

// Read the Input LUT ID from the first selected clip. Returns { id, clip }.
async function learnInputLut(ppro) {
  const project = await ppro.Project.getActiveProject();
  if (!project) throw new Error("Open a project first.");
  const sequence = await project.getActiveSequence();
  if (!sequence) throw new Error("Open a sequence and select the clips first.");
  const clips = await selectedVideoClips(ppro, sequence);
  if (!clips.length) throw new Error("Select the clip whose Input LUT you set by hand.");
  const item = await clipProjectItem(ppro, clips[0]);
  const id = item ? await item.getInputLUTID() : "";
  if (!id) {
    throw new Error("That clip has no Input LUT yet. Set it first: right-click the clip in the Project panel > Modify > Interpret Footage, Input LUT > Browse, and choose the Lumagraft .cube.");
  }
  return { id, clip: item.name || "clip" };
}

// Put the learned Input LUT on every selected clip, in one undo step, then read
// each back to confirm. Returns { applied, already, failed }.
async function applyInputLutToSelection(ppro, id) {
  if (!id) throw new Error("Learn a LUT from a clip first.");
  const project = await ppro.Project.getActiveProject();
  if (!project) throw new Error("Open a project first.");
  const sequence = await project.getActiveSequence();
  if (!sequence) throw new Error("Open a sequence and select the clips first.");
  const clips = await selectedVideoClips(ppro, sequence);
  if (!clips.length) throw new Error("Select at least one video clip in the timeline.");
  const items = [];
  let already = 0;
  for (const clip of clips) {
    const item = await clipProjectItem(ppro, clip);
    if (!item) continue;
    if ((await item.getInputLUTID()) === id) { already += 1; continue; }
    if (!items.includes(item)) items.push(item);
  }
  let refused = false;
  if (items.length) {
    project.lockedAccess(() => {
      const ok = project.executeTransaction((compound) => {
        for (const item of items) compound.addAction(item.createSetInputLUTIDAction(id));
      }, "Lumagraft: set Input LUT");
      if (ok === false) refused = true;
    });
  }
  if (refused) throw new Error("Premiere refused the change.");
  let applied = 0;
  let failed = 0;
  for (const item of items) {
    if ((await item.getInputLUTID()) === id) applied += 1; else failed += 1;
  }
  return { applied, already, failed };
}

// Copy a .cube into the Input LUT folder. The folder is asked for once and
// remembered. Returns the file name without extension, or null if cancelled.
async function installLut(uxp, store) {
  const fs = uxp.storage.localFileSystem;
  const file = await fs.getFileForOpening({ types: ["cube"] });
  if (!file) return null;

  let folder = null;
  const token = store.getItem(TOKEN_KEY);
  if (token) {
    try { folder = await fs.getEntryForPersistentToken(token); } catch (e) { folder = null; }
  }
  if (!folder) {
    folder = await fs.getFolder();
    if (!folder) return null;
    try { store.setItem(TOKEN_KEY, await fs.createPersistentToken(folder)); } catch (e) { /* ask again next time */ }
  }
  await file.copyTo(folder, { overwrite: true });
  return { name: file.name.replace(/\.cube$/i, ""), folder: folder.nativePath || folder.name };
}

function lutFolderHint(platform) {
  return /^win/i.test(platform || "")
    ? "C:\\Users\\<you>\\AppData\\Roaming\\Adobe\\Common\\LUTs\\Technical"
    : "~/Library/Application Support/Adobe/Common/LUTs/Technical";
}

if (typeof document !== "undefined") {
  const uxp = require("uxp");
  const ppro = require("premierepro");
  const status = (t) => { document.getElementById("status").textContent = t; };
  const message = (e) => (e && e.message ? e.message : String(e));

  const learned = () => { try { return JSON.parse(window.localStorage.getItem(LEARNED_KEY) || "null"); } catch (e) { return null; } };
  const showLearned = () => {
    const l = learned();
    document.getElementById("learned").textContent = l ? "Learned from: " + l.clip : "Nothing learned yet.";
    document.getElementById("copy").disabled = !l;
  };
  showLearned();

  document.getElementById("learn").addEventListener("click", async () => {
    try {
      const r = await learnInputLut(ppro);
      window.localStorage.setItem(LEARNED_KEY, JSON.stringify(r));
      showLearned();
      status("Learned the Input LUT of " + r.clip + ". Select the other clips and click Apply.");
    } catch (e) {
      status(message(e));
    }
  });

  document.getElementById("copy").addEventListener("click", async () => {
    try {
      const l = learned();
      const r = await applyInputLutToSelection(ppro, l && l.id);
      const parts = [];
      if (r.applied) parts.push("Input LUT set on " + r.applied + " clip(s).");
      if (r.already) parts.push(r.already + " clip(s) already had it.");
      if (r.failed) parts.push(r.failed + " clip(s) did not take it; set those by hand.");
      status(parts.join("\n") || "Nothing to change.");
    } catch (e) {
      status(message(e));
    }
  });

  document.getElementById("apply").addEventListener("click", async () => {
    try {
      const r = await addLumetriToSelection(ppro);
      const parts = [];
      if (r.added) parts.push("Lumetri Color added to " + r.added + " clip(s).");
      if (r.skipped) parts.push(r.skipped + " clip(s) already had it.");
      parts.push("Now choose the Lumagraft LUT under Lumetri Color > Basic Correction > Input LUT.");
      status(parts.join("\n"));
    } catch (e) {
      status(message(e));
    }
  });

  document.getElementById("install").addEventListener("click", async () => {
    try {
      const hadFolder = !!window.localStorage.getItem(TOKEN_KEY);
      if (!hadFolder) {
        status("After choosing the .cube you will be asked for Premiere's Input LUT folder, once:\n" +
          lutFolderHint(require("os").platform()) + "\nCreate the folder if it does not exist.");
      }
      const r = await installLut(uxp, window.localStorage);
      if (r) status("Installed \"" + r.name + "\" in " + r.folder + ".\nRestart Premiere Pro once so it appears under Input LUT.");
    } catch (e) {
      status("Could not install the LUT: " + message(e));
    }
  });
}

if (typeof module !== "undefined") {
  module.exports = { learnInputLut, applyInputLutToSelection, LEARNED_KEY, addLumetriToSelection, findLumetriMatchName, selectedVideoClips, installLut, lutFolderHint, LUMETRI_FALLBACK, TOKEN_KEY };
}
