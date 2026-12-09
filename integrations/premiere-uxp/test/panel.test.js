// Runs the panel's logic under Node against stand-ins for Premiere's modules.
// It proves the logic (selection, skipping, one undo step, error messages).
// It does not prove Premiere behaves like the stand-ins.
const test = require("node:test");
const assert = require("node:assert");
const panel = require("../index.js");

function fakePremiere({ tracks, matchNames = ["AE.ADBE Mosaic", "AE.ADBE Lumetri"], displayNames = ["Mosaic", "Lumetri Color"], hasSequence = true }) {
  const log = { transactions: [], locked: 0, created: [] };
  let inLock = false;
  const mkClip = (c) => {
    const comps = (c.effects || []).map((m) => ({ getMatchName: async () => m }));
    const chain = {
      getComponentCount: () => comps.length,
      getComponentAtIndex: (i) => comps[i],
      createAppendComponentAction: (component) => {
        assert.ok(inLock, "actions must be created inside lockedAccess");
        return { append: component, to: c.name };
      },
    };
    return { getIsSelected: async () => !!c.selected, getComponentChain: async () => chain };
  };
  const sequence = {
    getVideoTrackCount: async () => tracks.length,
    getVideoTrack: async (i) => ({
      getTrackItems: async (type, includeEmpty) => {
        assert.strictEqual(type, 1);
        assert.strictEqual(includeEmpty, false);
        return tracks[i].map(mkClip);
      },
    }),
  };
  const project = {
    getActiveSequence: async () => (hasSequence ? sequence : null),
    lockedAccess: (fn) => { log.locked += 1; inLock = true; try { fn(); } finally { inLock = false; } },
    executeTransaction: (fn, label) => {
      const actions = [];
      fn({ addAction: (a) => { actions.push(a); return true; } });
      log.transactions.push({ label, actions });
      return true;
    },
  };
  const ppro = {
    Constants: { TrackItemType: { EMPTY: 0, CLIP: 1 } },
    Project: { getActiveProject: async () => project },
    VideoFilterFactory: {
      getMatchNames: async () => matchNames,
      getDisplayNames: async () => displayNames,
      createComponent: async (m) => { log.created.push(m); return { matchName: m }; },
    },
  };
  return { ppro, log };
}

test("adds Lumetri to selected video clips only, in one undo step", async () => {
  const { ppro, log } = fakePremiere({ tracks: [
    [{ name: "a", selected: true }, { name: "b" }],
    [{ name: "c", selected: true, effects: ["AE.ADBE Mosaic"] }],
  ] });
  const r = await panel.addLumetriToSelection(ppro);
  assert.deepStrictEqual(r, { added: 2, skipped: 0, matchName: "AE.ADBE Lumetri" });
  assert.strictEqual(log.transactions.length, 1);
  assert.deepStrictEqual(log.transactions[0].actions.map((a) => a.to), ["a", "c"]);
  assert.strictEqual(log.locked, 1);
});

test("skips clips that already have Lumetri and changes nothing if all do", async () => {
  const { ppro, log } = fakePremiere({ tracks: [[{ name: "a", selected: true, effects: ["AE.ADBE Lumetri"] }]] });
  const r = await panel.addLumetriToSelection(ppro);
  assert.deepStrictEqual([r.added, r.skipped], [0, 1]);
  assert.strictEqual(log.transactions.length, 0);
  assert.strictEqual(log.created.length, 0);
});

test("plain messages when there is nothing to act on", async () => {
  await assert.rejects(panel.addLumetriToSelection(fakePremiere({ tracks: [[{ name: "a" }]] }).ppro), /Select at least one video clip/);
  await assert.rejects(panel.addLumetriToSelection(fakePremiere({ tracks: [], hasSequence: false }).ppro), /Open a sequence/);
});

test("finds Lumetri's match name from Premiere's list, by display name, or falls back", async () => {
  assert.strictEqual(await panel.findLumetriMatchName(fakePremiere({ tracks: [], matchNames: ["X", "PR.ADBE Lumetri2"], displayNames: ["X", "Y"] }).ppro), "PR.ADBE Lumetri2");
  assert.strictEqual(await panel.findLumetriMatchName(fakePremiere({ tracks: [], matchNames: ["X", "AE.ADBE Colour9"], displayNames: ["X", "Lumetri Color"] }).ppro), "AE.ADBE Colour9");
  assert.strictEqual(await panel.findLumetriMatchName(fakePremiere({ tracks: [], matchNames: ["X"], displayNames: ["X"] }).ppro), panel.LUMETRI_FALLBACK);
  assert.strictEqual(await panel.findLumetriMatchName({ VideoFilterFactory: { getMatchNames: async () => { throw new Error("no"); } } }), panel.LUMETRI_FALLBACK);
});

test("installs a LUT, asking for the folder once and remembering it", async () => {
  const copies = [];
  let folderAsked = 0;
  const folder = { nativePath: "/LUTs/Technical" };
  const uxp = { storage: { localFileSystem: {
    getFileForOpening: async () => ({ name: "Lumagraft_Look_slog3.cube", copyTo: async (f, o) => { copies.push([f, o]); } }),
    getFolder: async () => { folderAsked += 1; return folder; },
    createPersistentToken: async () => "tok",
    getEntryForPersistentToken: async (t) => { assert.strictEqual(t, "tok"); return folder; },
  } } };
  const mem = {};
  const store = { getItem: (k) => mem[k] || null, setItem: (k, v) => { mem[k] = v; } };
  const first = await panel.installLut(uxp, store);
  const second = await panel.installLut(uxp, store);
  assert.deepStrictEqual(first, { name: "Lumagraft_Look_slog3", folder: "/LUTs/Technical" });
  assert.deepStrictEqual(second, first);
  assert.strictEqual(folderAsked, 1);
  assert.strictEqual(copies.length, 2);
  assert.deepStrictEqual(copies[0][1], { overwrite: true });
});

test("cancelling the file dialog does nothing", async () => {
  const uxp = { storage: { localFileSystem: { getFileForOpening: async () => null } } };
  assert.strictEqual(await panel.installLut(uxp, { getItem: () => null, setItem: () => {} }), null);
});
