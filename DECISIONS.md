# Decisions log

Each entry: what was decided, and why. Newest at the bottom.

**D1. Name is Lumagraft.** Matchlight is an existing Light Illusion product and
Lookgraft was too close to another name. Chosen by the project coordinator after
web searches found no product called Lumagraft.

**D2. "99.9 % accuracy" is defined as ΔE2000 thresholds.** There is no standard
"percent accuracy" for colour. The measurable definition used everywhere in this
repo: mean ΔE2000 < 1.0 (below the threshold most people can see) and
99th-percentile ΔE2000 < 2.0, measured on ColorChecker patches and on round-trip
recovery of known LUTs. Results are reported per test, pass or fail.

**D3. The core has no runtime dependencies and makes no network calls.** The
person asked for the tool to work fully offline. All formulas, matrices and chart
data are compiled into the binary. Small maths (3x3 matrices, the solver) is
written in the crate instead of pulling a linear algebra library, which also
keeps builds reproducible.

**D4. Gamut matrices are derived, not copied.** Each gamut is stored as the
primaries and white point the manufacturer publishes; the RGB to XYZ matrix is
computed from them (SMPTE RP 177). The tests then compare against the published
matrices. A typed-in matrix with one wrong digit would be hard to spot; a wrong
primary fails the test.

**D5. Fujifilm's F-Log constants are kept exactly as published.** They leave a
step of about 0.1 of a 10-bit code value where the toe meets the log segment.
Matching what cameras and other tools do matters more than a smoother curve.

**D6. Canon Log 2 and 3 use the v1.2 formulas in code-value form** (black at code
value 95 and 128). This is the form current Canon documents and the ACES input
transforms use.

**D7. Python and colour-science are used only to generate test references.**
An independent implementation is the best available check that a formula was
transcribed correctly. It is not shipped and not needed to run the tests.

**D8. The look lives in ACEScct / AP1, apart from any camera conversion.** Each
clip is decoded with its own manufacturer formula into scene-linear AP1, and the
look is fitted from there to the display. Re-targeting the same look to another
camera only swaps the decode step. A `.cube` has to contain both steps because
the format allows nothing else, so Lumagraft generates one per target camera
from the separate parts.

**D9. The look is "matrix + tone curves" plus a 3D LUT correction.** A plain
smoothed 3D LUT gave mean ΔE 0.44 but a 99th percentile near 5, because
smoothing flattened the highlight shoulder where pixels are sparse. Fitting a
matrix and per-channel curves first, then a 33-point LUT on what is left,
brought the 99th percentile to about 0.4. It also means colours the reference
never contained fall back to a sensible tone curve.

**D10. Two matching modes, reported separately.** "Paired" uses the reference
before and after grading and recovers the grade pixel by pixel; this is the mode
that meets the D2 thresholds. "Reference only" has just the graded image and
estimates the look statistically; it cannot meet the same thresholds, and its
measured error is published separately instead of being blended in.

**D11. One pixel in ten is held out of every fit** and used to report the fit's
own ΔE. The tests check that this self-reported number matches the true error,
so the confidence figure shown to the user is not self-flattering.

**D12. Robust re-weighting never distrusts a pixel that is within about one
8-bit code value.** Without that floor, perfectly clean references had 10 % of
their pixels flagged as inconsistent.

**D13. Reference-only matching uses optimal transport, with Reinhard as the
baseline to beat.** Measured on similar scenes: transport mean ΔE 0.7 to 1.9,
Reinhard 0.7 to 3.0. On very different scenes both copy the reference's overall
brightness and palette, and the error against "the same grade on your footage"
is ΔE 15 to 32. That is a property of the problem (the graded picture does not
say what it looked like before), so the app labels this mode an estimate, caps
its confidence at 60, and steers people to paired mode for an exact copy.

**D14. Exposure and white balance use medians.** Exposure is the median scene
luminance and balance is the median log chromaticity, both measured after
decoding to scene-linear. A cast shifts the median chromaticity by exactly its
gain, and medians ignore a few saturated objects. Exposure is measured after
removing the cast, otherwise a warm cast reads as extra exposure. Gains are
limited to 3 stops. In reference-only mode the transport already absorbs these
differences, so no separate gains are applied.

**D15. Skin protection is weighting, not a separate transform.** Skin pixels
get four times the weight in the paired fit, and their error is reported on its
own. In reference-only mode skin is matched skin-to-skin as its own region. A
separate skin transform would put a seam in the LUT.

**D16. Lumagraft does not write `.drx` files itself.** The format is Resolve's
own and undocumented; a hand-written file could load wrongly or break with a
Resolve update. The export includes a script that makes Resolve apply the LUT,
grab a still and export the `.drx`, so the PowerGrade is a genuine one.

**D17. The Resolve DCTL does the camera decode in code and loads the look as a
separate LUT.** This is the one export format that can keep the two apart, and
it gives exposure and white balance sliders. The test suite compiles every
generated DCTL as C and compares it with the Rust pipeline (15,200 colours, 20
presets).

**D18. Decoding is done by ffmpeg run as a local child process.** Writing
decoders for ProRes, H.264, HEVC and the rest is out of scope and ffmpeg is the
reference implementation. It is bundled with the app, never downloaded, and no
part of Lumagraft opens a network connection. Camera detection reads the file's
tags and the text metadata cameras embed (no exiftool or MediaInfo needed).

**D19. The look is fitted in levels (3, 5, 9, 17, 33 points), each correcting
what the coarser ones left.** A fine level changes nothing where it has no
data, so colours the reference never showed are decided by the broad levels
instead of by a blind extension of fine detail.

**D20. The thresholds are claimed only for colours the reference contained.**
A colour counts as "contained" when every corner of its lattice cell saw at
least eight reference pixels. Measured on image-like footage: contained colours
mean ΔE 0.13 to 0.23, 99th percentile 0.5 to 1.1; colours not contained mean
1.4 to 1.8, 99th percentile up to 8. No fitting method can know what a grade
does to a colour it never saw, so the app flags those areas instead.

**D21. A file name beats a Rec.709 tag when detecting the log format.** Cameras
routinely tag log footage as Rec.709. An end-to-end test caught this, along
with a second trap: untagged footage under 720 lines is decoded with the BT.601
matrix by convention, which shifts colours by about ΔE 1 if the file was really
BT.709. The app shows the matrix and levels it assumed.

**D22. Apple Log added** to the plan's camera list, because iPhone footage is
common among CapCut users. Formula from Apple's white paper.

**D23. The app's interface is plain HTML, CSS and JavaScript with no build step
and no web fonts.** Nothing has to be fetched to build or run the interface, and
the window's content security policy blocks every network request. The app has
no updater, telemetry or licence check. Its only permissions are window basics
and native file dialogs.

**D24. The interface uses neutral greys only.** Coloured chrome next to a
picture shifts how its colours are judged, which matters in a grading tool.

**D25. The app crate is outside the main workspace.** Building the core and
running its tests then needs no GUI libraries.

**D26. Previews are sent to the window as BMP data URLs.** That avoids an image
encoding dependency; a 960-pixel preview is about 2 MB and is sent only when
the frame changes.

**D27. `lumagraft demo-clips` writes sample clips with a known look,** so the
tool can be tried, and its answer checked, without footage.

**D28. Premiere gets a `.cube` and instructions on `main`; the panel stays on a
branch.** Premiere's UXP API can add Lumetri to a clip but has no documented way
to set its Input LUT (Adobe community answer, May 2026), so the panel in the
plan cannot be built as described. This changes the plan, so it is raised as
question 1 in NOTES.md rather than decided here.

**D29. The PowerGrade script sets the LUT on the clip's node graph,** which is
where Resolve 21.2's scripting API puts `SetLUT`, with a fallback to the older
per-clip call.

**D30. Premiere: the person chose "LUT file plus helper panel" (2026-12-09), so
the panel moved to `main` and ships inside every Premiere export.** Supersedes
D28. Choices made while finishing it:
- The app installs the LUT into Premiere's per-user Input LUT folder itself
  (Adobe's documented `Adobe/Common/LUTs/Technical`), because Lumagraft knows
  the file and the folder and a panel would need two dialogs to do the same.
  It is the only thing Lumagraft writes outside the folder you export to; the
  export list and README name the path, a failure never fails the export, and
  the CLI does it only with `--install-premiere-lut`.
- The panel finds Lumetri's match name from Premiere's own effect list, so a
  renamed effect does not break it; `AE.ADBE Lumetri` is the fallback.
- It walks the video tracks for selected clips, not the raw selection, because
  the selection also holds audio clips and adding a video effect to those fails.
- All actions go in one transaction and are created inside the lock, following
  a developer-forum report that objects created before the lock went stale.
- The `.ccx` is written by a small store-only zip writer in the core, to keep
  the core free of dependencies. Checked with `unzip -t`.
- `localFileSystem: "request"`, not `"fullAccess"`: the panel only ever needs
  the one folder the user points it at.
- The panel's logic takes Premiere's modules as arguments so it can be tested
  under Node. That test proves the logic, not Premiere, and the docs say so.

**D31. Installers are built on GitHub's own Mac, Windows and Linux machines.**
A Mac app cannot be built on Linux, and building on each real system also runs
the tests there. Choices:
- Runs on demand (push to `release-build`, a `v*` tag, or by hand), not on
  every push, because macOS minutes cost ten times Linux minutes on a private
  repository.
- Separate Apple Silicon and Intel builds, rather than one universal app,
  so each is tested on the chip it runs on.
- FFmpeg is LGPL only (Lumagraft runs it as a separate program, so its own
  licence is unaffected). On macOS it is built from the release tarball with
  networking switched off and nothing from Homebrew linked in, checked with
  `otool`; Windows and Linux use BtbN's LGPL builds. A GPL build fails the job.
  The licence and source location ship next to the binaries.
- Tests decode with that bundled ffmpeg, and a full ffmpeg is installed only to
  make the H.264 test clips, so the test reads files the way users' machines will.
- Windows installers embed WebView2 (about 130 MB larger) so installing needs
  no internet, per the offline requirement.
- macOS apps are ad-hoc signed and Windows installers unsigned. Real signing
  needs an Apple Developer account and a Windows code-signing certificate,
  both paid and in your name; until then macOS needs right-click > Open the
  first time and Windows SmartScreen shows "More info > Run anyway".

**D32. Frames are read from ffmpeg as planar 16-bit RGB (gbrp16le).** The first
builds on GitHub failed the 8-bit H.264 accuracy test on all four systems
(exported LUT off by mean ΔE 34) while it passed here. Cause, found by comparing
decodes with the encoded image in CI: FFmpeg 8.0, which ships in the app and is
also what Homebrew and Chocolatey install, converts 8-bit 4:2:0 to packed
rgb48le wrongly when the scale filter uses area + full_chroma_int +
accurate_rnd at the native size (mean error 0.21 against 0.004 with FFmpeg 6.1).
Seven alternatives were measured on the same clip; asking for planar gbrp16le
instead was the most accurate on both versions (0.0038) and keeps the area
filter used for downscaling. `scripts/diagnose-decode.py` runs in CI whenever
the tests fail, so a future FFmpeg change shows up the same way.

**D33. The Mac build uses FFmpeg 9.1, the same release as the Windows and Linux
builds.** With 9.1 (BtbN, Linux) the end-to-end test gave mean ΔE 0.13 (ProRes)
and 0.20 (H.264); with 8.0.1 built on the Mac it gave 0.47 and 1.20 even after
D32, although single-frame reads matched. Rather than chase a second 8.0
difference, every platform now ships the same FFmpeg release.

**D34. The plan now includes working inside the editors and shot matching.**
Asked for by you on 2026-12-09. Features are modelled on what those products
do, not how: no code, names or look copied. Everything stays offline.

**D35. Shot matching changes only exposure and white balance.** A scene-linear
gain per channel is what a change of exposure or light does to a sensor, so it
transfers across cameras without inventing colour. Contrast and creative colour
come from the look match. Different angles see different colours, so the
report says to expect about ΔE 1 to 2 there, and gains at their limits are
flagged per shot.

**D36. Resolve is driven through its own Python, with a menu fallback.**
Resolve 21 ships ResolvePython, which can reach a running Resolve when
External scripting is set to Local. SetLUT only takes LUTs inside Resolve's
LUT folder, so the bridge copies them to `LUT/Lumagraft` first. Grades go into
a new local version, so nothing is overwritten. The same script is installed
under Workspace > Scripts for setups where outside scripts are off.

**D37. Premiere: learn the Input LUT ID once, then apply it.** UXP has no call
that maps a .cube file to an LUT ID, and Lumetri's Input LUT parameter takes an
undocumented number. Reading the ID from a clip the person set by hand is the
only documented route. It sets the source clip's Input LUT, so all uses of that
clip get it.

**D38. CapCut: no edits to CapCut's files.** Recent CapCut versions encrypt
project drafts, and its LUT storage is undocumented; writing to them could
damage a project and cannot be tested here. Lumagraft keeps the LUT in a fixed
folder and opens it in Finder or Explorer.

**D39. Premiere panel installed with Adobe's UPIA.** Adobe documents
UnifiedPluginInstallerAgent (`--install` on macOS, `/install` on Windows) for
installing a .ccx outside the marketplace; Creative Cloud puts it on every
machine with Premiere. If it is missing or refuses, the app shows the one
manual step (double-click the .ccx).

**D40. Reference-only matching chooses between full transport and a
content-robust transfer.** The robust transfer keeps the grade's neutral tint
per lightness band and one saturation factor, read from the least saturated
pixels, which are greys in almost any scene. A sliced Wasserstein distance after
that transfer decides: under 3.5 the scenes count as alike (full transport),
over 5.5 as different (robust only), blended in between. Thresholds come from
measurements (alike 0.7-2.9, different 5.2-15.4). Lightness is only treated as
part of the look when the two pictures' mid-tones are within L* 10; otherwise
the footage keeps its own key (night footage with a day look stayed at ΔE 3.7
instead of 27).

**D41. Skin keeps its own complexion.** Matching skin to the reference's skin
moved one person's complexion toward another's. Skin pixels now get only the
grade's tint, saturation and contrast. Light / medium / dark skin from a
medium-skin reference: ΔE 3.6 / 2.1 / 4.3 (was 7.9 / 1.2 / 4.4). Fairer across
skin tones, at a small cost when the reference has the same skin.

**D42. LUTs of 33 points or fewer are fitted, not sampled.** Twelve rounds of
least-squares back-projection over a lattice twice as fine make the
interpolated LUT follow the look between nodes. CapCut keeps its 33-point file
and now lands within the target like the 65-point ones.

**D43. The app talks to Resolve itself, not through the DaVinci MCP
connection.** The MCP connection lets Claude drive Resolve; the installed app
has to work for any editor without Claude and offline. Both use Resolve's own
scripting API, so the app's button does what the MCP would do. The MCP was
used to check the new calls live. Node trees come from a saved PowerGrade
template because the API has no call to add nodes; labels in the template
("Balance"/"CST", "Look"/"LUT") tell Lumagraft where its two LUTs go.

**D44. Editable nodes: CDL wheels plus a residual look LUT.** Resolve's
scripting can set a node's LUT and its ASC CDL (SetCDL), nothing else, so the
editable parts are CDL values: exposure and white balance as ACEScct offsets
(log2(gain)/17.52, exact above the ACEScct toe), contrast around mid grey,
tint, power and saturation fitted by coordinate descent to the look. The look
LUT is solved as Output⁻¹ ∘ look ∘ (CDLs undone, true gains applied), so the
chain equals the single LUT when nothing is changed. Saturation is held to
0.5-1.6, contrast 0.6-1.7 and power 0.7-1.4: at saturation near 0 (noir) the
look LUT had to undo a divide by almost zero and p99 reached 2.21; with the
limits it is 0.42. The working space is ACEScct because that is where Resolve
colourists expect wheels and creative nodes to sit.

**D45. From the graded look alone, exposure and white balance are the
person's call, not a guess.** Tried: take the look's picture back to scene
light, compare exposure (median and 98th percentile) and balance with the
footage, and apply the fix only when the footage then looked like the same
kind of scene. Over 72 cases (4 looks, 3 references, 6 footage cases) it made
things worse overall (sum of mean ΔE 552 vs 466 with no fix): a warm interior
and an under-exposed tungsten clip, or a bright day and an over-exposed clip,
have the same statistics. A white/grey pick and an exposure slider are exact
when used (ΔE 15.4 to 1.6 on the under-exposed clip) and cost one click.

**D46. Look strength blends in display space against the neutral render.**
0 % is the footage through the plain neutral rendering (what "before" means
once log footage is on a Rec.709 timeline), 100 % the full match. It lives in
the model, so every export and the Resolve node split follow it without
separate code. Blending against the log picture would be meaningless (flat
grey), and blending in the working space would shift exposure, not strength.

**D47. Built-in looks are fitted, not special-cased.** A look is a function
from scene light to display; Lumagraft renders it on synthetic scenes
(general, warm interior, day exterior) and fits it like a reference with its
ungraded clip. One code path for everything after that. Exposure and white
balance are not auto-matched for a built-in look (there is no real scene to
match to); the person's own fix applies. No third-party looks are copied:
the names are generic and the parameters are our own.

**D48. Halation is an add-on node, grain is left to Resolve.** Halation goes
on its own labelled node as a DCTL with sliders, so the person can dial or
disable it, and it never touches the matched nodes or the accuracy numbers
(off by default). It needs the saved node template; without one it is
skipped with a note rather than stacked on the single LUT. Grain is not
written as a DCTL: DCTL has no time or frame input, so grain would not move
between frames and would look like a dirty screen. Resolve's built-in Film
Grain does it properly. Halation is written from the physics (light
reflecting off the film base into the red layer), not copied from any paid
plugin.
