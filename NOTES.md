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
