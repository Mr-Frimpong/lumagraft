# Lumagraft helper panel for Premiere Pro

A small UXP panel (Premiere Pro 25.6 or later). Lumagraft embeds these files and
writes them into every Premiere export, as a folder and as `Lumagraft Panel.ccx`.

## What it does

- **Put the Lumagraft LUT on many clips**: set the LUT by hand on one clip
  (Project panel, right-click > Modify > Interpret Footage, Input LUT > Browse),
  select it in the timeline and click Learn. Then select the other clips and
  click Apply. The panel sets the same Input LUT on each selected clip's source in
  one undo step and reads each one back to confirm it took.
- **Add Lumetri Color to selected clips**: one click, one undo step. Clips that
  already have Lumetri are left alone. Audio clips are ignored.
- **Install a .cube file**: copies a LUT into Premiere's Input LUT folder. It asks
  for the folder once and remembers it. Normally not needed, because Lumagraft
  installs the LUT itself when it exports.

## What it cannot do

Pick a .cube by file name. Premiere's UXP API sets an Input LUT only by an
internal ID (`ClipProjectItem.createSetInputLUTIDAction`) and has no call that
turns a file into that ID, so the first clip of each LUT is set by hand and the
panel learns the ID from it. The Input LUT applies to the source clip, so every
use of that clip in any sequence gets it. Lumetri's own "Input LUT" dropdown
cannot be set by name either (its parameter takes an undocumented number).

## How far it is tested

`node --test test/panel.test.js` (also run by `cargo test`) runs the logic
against stand-ins for Premiere's modules: selection, skipping, a single
transaction created inside the lock, error messages, remembering the folder.

**It has not been loaded in Premiere Pro.** The calls follow Adobe's reference
(VideoFilterFactory, VideoComponentChain, Component, TrackItemSelection pages,
read 2026-12-09) and the Lumetri match name is looked up from Premiere's own
effect list at run time, with `AE.ADBE Lumetri` as the fallback. Still unproven
in the real host: whether `VideoFilterFactory.createComponent` accepts Lumetri
(Adobe staff said in May 2025 it could not be applied; the factory arrived in
25.6 after that), `Constants.TrackItemType.CLIP`, and whether Creative Cloud
installs a `.ccx` that was zipped by Lumagraft and not by Adobe's packager.

## First test in Premiere

1. Open Adobe's UXP Developer Tool, Add Plugin, choose `manifest.json`, Load.
2. In Premiere: Window > UXP Plugins > Lumagraft.
3. Set the Input LUT on one clip by hand, select it, click Learn; select
   another clip, click Apply. The panel's status line reports what
   happened; an error text there is what to send back.

The panel makes no network requests (`"domains": []` in the manifest).
