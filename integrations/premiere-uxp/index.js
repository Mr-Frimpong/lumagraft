// DRAFT, UNTESTED. See NOTE.md. Works offline: the manifest allows no network domains.
const { storage } = require("uxp");
const ppro = require("premierepro");

const fs = storage.localFileSystem;
let lutFile = null;
let lutFolder = null;
const status = (t) => { document.getElementById("status").textContent = t; };
const refresh = () => { document.getElementById("apply").disabled = !(lutFile && lutFolder); };

document.getElementById("pick").addEventListener("click", async () => {
  lutFile = await fs.getFileForOpening({ types: ["cube"] });
  if (lutFile) status("LUT: " + lutFile.name);
  refresh();
});

document.getElementById("folder").addEventListener("click", async () => {
  // macOS:   /Library/Application Support/Adobe/Common/LUTs/Technical
  // Windows: C:\Program Files\Adobe\Common\LUTs\Technical
  lutFolder = await fs.getFolder();
  if (lutFolder) status("LUT folder: " + lutFolder.nativePath);
  refresh();
});

document.getElementById("apply").addEventListener("click", async () => {
  try {
    await lutFile.copyTo(lutFolder, { overwrite: true });

    const project = await ppro.Project.getActiveProject();
    const sequence = await project.getActiveSequence();
    if (!sequence) { status("Open a sequence and select the clips first."); return; }
    const selection = await sequence.getSelection();
    const items = await selection.getTrackItems();
    if (!items || !items.length) { status("Select at least one clip in the timeline."); return; }

    let added = 0;
    for (const item of items) {
      const chain = await item.getComponentChain();
      const lumetri = await ppro.VideoFilterFactory.createComponent("AE.ADBE Lumetri");
      project.lockedAccess(() => {
        project.executeTransaction((compound) => {
          compound.addAction(chain.createAppendComponentAction(lumetri));
        }, "Lumagraft: add Lumetri Color");
      });
      added += 1;
    }
    status("LUT installed and Lumetri added to " + added + " clip(s).\nNow choose \"" + lutFile.name.replace(/\.cube$/i, "") +
      "\" under Lumetri > Basic Correction > Input LUT.\nIf it is not listed, restart Premiere Pro once.");
  } catch (e) {
    status("Failed: " + (e && e.message ? e.message : e));
  }
});
