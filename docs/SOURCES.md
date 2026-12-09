# Where each formula comes from

All curves and gamuts are implemented from the manufacturers' own documents, not
from third-party LUTs.

| Item | Source document |
|---|---|
| S-Log3, S-Gamut3, S-Gamut3.Cine | Sony, "Technical Summary for S-Gamut3.Cine/S-Log3 and S-Gamut3/S-Log3" |
| LogC3, ARRI Wide Gamut 3 | ARRI, "ALEXA Log C Curve: Usage in VFX" |
| LogC4, ARRI Wide Gamut 4 | ARRI, "ARRI LogC4 Logarithmic Color Space Specification" |
| Canon Log 2, Canon Log 3, Cinema Gamut | Canon, "Canon Log Gamma Curves" white paper, v1.2 |
| V-Log, V-Gamut | Panasonic, "V-Log/V-Gamut Reference Manual" |
| Log3G10, REDWideGamutRGB | RED, "REDWideGamutRGB and Log3G10" white paper |
| N-Log | Nikon, "N-Log Specification Document" |
| F-Log, F-Log2 | Fujifilm, "F-Log Data Sheet" and "F-Log2 Data Sheet" |
| Blackmagic Film Gen 5, Blackmagic Wide Gamut | Blackmagic Design, "Generation 5 Color Science" technical note |
| Apple Log | Apple, "Apple Log Profile White Paper" |
| DaVinci Intermediate, DaVinci Wide Gamut | Blackmagic Design, "DaVinci Resolve 17 Wide Gamut Intermediate" |
| ACEScct, AP0, AP1 | Academy, S-2016-001 and S-2014-004 |
| CIEDE2000 | Sharma, Wu, Dalal, "The CIEDE2000 Color-Difference Formula", 2005 |
| ColorChecker reference values | X-Rite ColorChecker Classic, 2005 data (via BabelColor) |

## Premiere Pro panel

- Adobe, Premiere UXP API reference: VideoFilterFactory, VideoComponentChain, Component, TrackItemSelection, VideoClipTrackItem, CompoundAction (https://developer.adobe.com/premiere-pro/uxp/ppro_reference/), read 2026-12-09.
- Adobe, UXP manifest (https://developer.adobe.com/premiere-pro/uxp/plugins/concepts/manifest), read 2026-12-09.
- Adobe community FAQ, "Premiere Pro Lumetri Color custom LUT directory and location": per-user and all-users LUT folders, Technical feeds Input LUT, scanned at launch.
- Creative Cloud Developer Forums, "The script object is no longer valid when trying to append video filter component": create actions inside the lock, keep audio items out.
