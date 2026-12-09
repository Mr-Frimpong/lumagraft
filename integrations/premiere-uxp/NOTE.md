# Premiere Pro panel: NOT WORKING YET, untested

This branch holds a draft. Nothing here has been loaded in Premiere Pro.

## Why it is on a branch

The plan called for a UXP panel that loads a `.cube` into Lumetri. Premiere's
UXP API has no documented way to set Lumetri's Input LUT (Adobe community
answer, May 2026: "UXP can apply effects, and manipulate their component param
streams", with no path to the LUT parameter). So the panel cannot do the one
thing it was meant to do.

## What the draft does instead

1. You choose the `.cube` Lumagraft exported.
2. The panel copies it into a folder you pick once (Premiere's Lumetri LUT
   folder, so the LUT shows up in the Input LUT dropdown after a restart).
3. The panel adds Lumetri Color to the selected clips.
4. You choose the LUT from the Input LUT dropdown. This step stays manual.

## What is unverified

- The `premierepro` calls in `index.js` (`Project.getActiveProject`,
  `getActiveSequence`, `getSelection`, `VideoFilterFactory.createComponent`,
  `createAppendComponentAction`, `lockedAccess`, `executeTransaction`) are
  written from Adobe's published samples and have not been run.
- `"AE.ADBE Lumetri"` as the match name of Lumetri Color.
- The manifest's minimum Premiere version.
- Whether Premiere picks up a new LUT in its LUT folder without a restart.

## To finish it

Load the folder with Adobe's UXP Developer Tool, fix whatever the calls above
get wrong, and decide (NOTES.md question 1) whether a panel that still needs
one manual click is worth shipping.
