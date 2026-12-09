# Lumagraft notes

## Questions waiting on you

None right now.

## Where things stand

See the checklist at the bottom of this file; it is updated after every step.

## How to run the tests

```
cargo test            # everything, offline
```

`tools/gen_fixtures.py` regenerates the reference numbers used by the colour
science tests. It needs Python and the colour-science package, and is a
development tool only. The app and the test suite do not need it.

## Step log

1. **Colour science core** (done, 8 tests pass). 13 camera log curves, 3 display
   curves and 14 gamuts, each written from the manufacturer's published formula
   and checked three ways: against an independent implementation (colour-science
   0.4.7) to 2e-6, against the mid-grey and black code values stated in each white
   paper, and for round trip, monotonicity and continuity. CIE Lab and ΔE2000 are
   checked against Sharma's published test pairs.

2. **Grade recovery from before/after frames** (done, 5 tests pass). Known looks
   are applied to synthetic S-Log3 footage, recovered, then applied to different
   footage from nine other cameras through the exported 65-point `.cube`.
   Measured ΔE2000: mean 0.06 to 0.15, 99th percentile 0.28 to 0.55, against
   thresholds of 1.0 and 2.0. ColorChecker patches at three exposures: mean
   0.05 to 0.08, worst patch 0.31. A noisy 8-bit reference still gives mean 0.15.
   The single worst pixel can reach ΔE 18 for colours far outside anything the
   reference contained; the coverage figure exists to flag those.
