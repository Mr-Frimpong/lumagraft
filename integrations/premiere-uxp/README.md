# Lumagraft helper panel for Premiere Pro

A small UXP panel (Premiere Pro 25.6 or later). Lumagraft embeds these files and
writes them into every Premiere export, as a folder and as `Lumagraft Panel.ccx`.

## What it does

- **Add Lumetri Color to selected clips**: one click, one undo step. Clips that
  already have Lumetri are left alone. Audio clips are ignored.
- **Install a .cube file**: copies a LUT into Premiere's Input LUT folder. It asks
  for the folder once and remembers it. Normally not needed, because Lumagraft
  installs the LUT itself when it exports.

## What it cannot do

Choose the Input LUT. Premiere's UXP API has no call that sets Lumetri's Input
LUT, so you pick the `Lumagraft_...` entry under Lumetri Color > Basic
Correction > Input LUT yourself. If Adobe adds the call, this is the place to use it.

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
3. Select a clip, click the first button. The panel's status line reports what
   happened; an error text there is what to send back.

The panel makes no network requests (`"domains": []` in the manifest).
