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
