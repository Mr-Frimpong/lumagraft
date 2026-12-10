# Lumagraft

Copy the colour grade of one clip onto another, and export it for DaVinci
Resolve, Premiere Pro and CapCut. Runs entirely on your computer: no account,
no upload, no internet connection needed.

![Lumagraft](docs/app-screenshot.png)

## How it works

1. Drop the look you like: a graded clip, a frame grab or a photo. No
   reference? Pick one of the built-in looks instead.
2. Drop your footage: one clip or a whole scene.
   Clip too dark, too bright or off-colour? Under the preview, set the
   exposure and click "Pick white / grey" on something white or grey: it is
   fixed before the look is matched. Then set "Look strength": the full look
   is often too much, and 70-90 % usually keeps skin believable.
3. Check the before / after, then click DaVinci Resolve, Premiere Pro or
   CapCut. Keep editing and export as usual.

Tested in 65 scenarios (cameras, light, skin tones, extreme looks, each
editor): see [docs/SCENARIOS.md](docs/SCENARIOS.md).

## What it does

1. Drop in a **reference** (the graded clip or still whose look you want) and a
   **target** (your footage).
2. Lumagraft reads each file's camera, log curve and gamut, decodes them with
   the manufacturer's published formula, matches exposure and white balance,
   and works out the look in a scene-linear working space.
3. You see a before/after split of your clip, a confidence score, and where the
   match is weak.
4. Export for the editors you use.

## Two ways to match, and how accurate each is

| You supply | What you get | Accuracy |
|---|---|---|
| Reference **before and after** grading, plus your target | The grade is recovered pixel by pixel | Mean ΔE2000 about 0.1 to 0.3 on colours the reference contains. This is the "99.9 %" mode. |
| Only the **graded** reference, plus your target | The look is estimated statistically | Close when the scenes are similar; a rough copy of brightness and palette when they are not. Labelled "Estimate". |

"99.9 % accuracy" is not a standard measure, so Lumagraft uses one that is:
**mean ΔE2000 under 1.0 and 99th percentile under 2.0**. A ΔE of 1 is about the
smallest colour difference a person can see side by side. All measured numbers,
including the cases that do not meet that bar, are in
[docs/ACCURACY.md](docs/ACCURACY.md), and `lumagraft selftest` reproduces them
on your own machine.

What no tool of this kind can do: reproduce power windows, masks, tracked or
keyed corrections, grain, sharpening or glow from the reference, or know what a
grade does to a colour the reference never showed. Lumagraft reports both.

## Download

Installers for macOS (Apple Silicon and Intel), Windows and Linux are built by
GitHub: open the Actions tab, the newest successful **build** run, and download
from Artifacts. They include ffmpeg, so nothing else needs installing, and need
no internet connection.

They are not yet signed by Apple or Microsoft. The first time:
- **macOS**: open Lumagraft once, close the warning, then go to System Settings >
  Privacy & Security and click Open Anyway next to Lumagraft.
- **Windows**: on the SmartScreen warning, click More info > Run anyway.

## How it works

1. Drop the look you like: a graded clip, a frame grab or a photo.
2. Drop your footage: one clip or a whole scene.
3. Check the before / after, then click DaVinci Resolve, Premiere Pro or
   CapCut. Keep editing and export as usual.

Tested in 65 scenarios (cameras, light, skin tones, extreme looks, each
editor): see [docs/SCENARIOS.md](docs/SCENARIOS.md).

## What it does

- **Match a look**: from a graded clip, or from a single still or photo (an
  estimate). Add the same clip before grading and the match is exact.
- **Match shots to each other**: bring other shots to the hero shot's exposure
  and white balance, then give them all the look ("Match more shots").

## Working in each editor

- **DaVinci Resolve**: "Apply in Resolve" puts the grade on the clips selected
  in the timeline, as a new colour version called "Lumagraft". In Resolve,
  Workspace > Scripts > "Lumagraft - Send Clips to Lumagraft" sends the shots
  to match. Needs Preferences > System > General > External scripting: Local
  (Resolve Studio); otherwise Workspace > Scripts > "Lumagraft - Apply Grade"
  does the same. Exports also include a PowerGrade script, a DCTL and a `.cube`.
  **Editable nodes**: once, on any clip press Alt+S 8 times (9 nodes) and run
  Workspace > Scripts > "Lumagraft - Save Node Template". After that every
  clip gets the match as nodes you can change: CST, Exposure + White Balance
  and Contrast + Saturation on the wheels, Windows, Diffusion + Halation,
  Haze + Flare, Curves, Look, Output (Rec.709).
- **Premiere Pro**: a `.cube` that Lumagraft installs into Premiere's LUT list,
  plus a helper panel. Set the LUT by hand on one clip, click Learn, then Apply
  puts it on every selected clip. Premiere's plugin API cannot pick a LUT by
  file, which is why the first clip is by hand. Not yet tested inside Premiere.
- **CapCut**: no plugin system. Lumagraft keeps the `.cube` in a fixed
  "Lumagraft LUTs" folder and opens it for you; you click Import in CapCut once.

## Supported formats

Sony S-Log3 (S-Gamut3, S-Gamut3.Cine), Canon Log 2 and 3, Nikon N-Log,
Panasonic V-Log, ARRI LogC3 and LogC4, RED Log3G10, Blackmagic Film Gen 5,
Fujifilm F-Log and F-Log2, Apple Log, DaVinci Intermediate, ACEScct; Rec.709,
sRGB and P3-D65 for graded references. Sources for every formula are in
[docs/SOURCES.md](docs/SOURCES.md).

## Run it

```
cargo test --release                 # core tests, offline
cargo run --release -p lumagraft-cli -- selftest
cargo run --release -p lumagraft-cli -- demo-clips ./demo
cargo run --release -p lumagraft-cli -- match \
    --reference ./demo/reference_graded_Rec709.mov \
    --reference-source ./demo/reference_before_S-Log3-Cine.mov \
    --target ./demo/target_V-Log.mov --out ./out --preview

cd app/src-tauri && cargo run        # the desktop app
```

Reading video needs `ffmpeg` and `ffprobe`. Installers bundle them; when running
from source they are found on the PATH.

## Layout

- `crates/lumagraft-core`: colour science, matching, export. No dependencies.
- `crates/lumagraft-cli`: the `lumagraft` command.
- `app`: the desktop app (Tauri shell, plain HTML/CSS/JS interface).
- `NOTES.md`: status, open questions, known gaps. `DECISIONS.md`: why things
  are the way they are. Tick "Add film halation in Resolve" to also put Lumagraft's halation DCTL (Amount, Threshold, Radius, Warmth sliders) on the "Diffusion + Halation" node. For grain, use Resolve's Film Grain effect.
