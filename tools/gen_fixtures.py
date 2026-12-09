"""Generate reference fixtures from the colour-science library (independent implementation).

Run: python tools/gen_fixtures.py > crates/lumagraft-core/tests/fixtures/reference.json
Dev-time only. Lumagraft itself never needs Python or network access.
"""
import json, warnings
warnings.filterwarnings("ignore")
import numpy as np
import colour
from colour.models import (log_encoding_SLog3, log_encoding_ARRILogC3, log_encoding_ARRILogC4,
    log_encoding_CanonLog2, log_encoding_CanonLog3, log_encoding_VLog, log_encoding_Log3G10,
    log_encoding_NLog, log_encoding_FLog, log_encoding_FLog2, oetf_DaVinciIntermediate,
    log_encoding_ACEScct, oetf_BlackmagicFilmGeneration5)

xs = [-0.005, 0.0, 0.0005, 0.002, 0.005, 0.01, 0.02, 0.05, 0.1, 0.18, 0.3, 0.5, 0.9, 1.0, 2.0, 5.0, 12.0, 40.0]
x = np.array(xs)
curves = {
    "slog3": log_encoding_SLog3(x),
    "logc3": log_encoding_ARRILogC3(x),
    "logc4": log_encoding_ARRILogC4(x),
    # Canon v1.2 formulas: output is a 10-bit code value / 1023 (black = CV 95 and CV 128)
    "clog2": log_encoding_CanonLog2(x, out_normalised_code_value=True, in_reflection=True),
    "clog3": log_encoding_CanonLog3(x, out_normalised_code_value=True, in_reflection=True),
    "vlog": log_encoding_VLog(x),
    "log3g10": log_encoding_Log3G10(x),
    "nlog": log_encoding_NLog(x),
    "flog": log_encoding_FLog(x),
    "flog2": log_encoding_FLog2(x),
    "bmdfilm5": oetf_BlackmagicFilmGeneration5(x),
    "di": oetf_DaVinciIntermediate(x),
    "acescct": log_encoding_ACEScct(x),
    "applelog": colour.models.log_encoding_AppleLogProfile(x),
}
gam = {
    "Rec.709": "ITU-R BT.709", "Rec.2020": "ITU-R BT.2020", "P3-D65": "P3-D65",
    "ACES AP0": "ACES2065-1", "ACES AP1": "ACEScg", "Sony S-Gamut3": "S-Gamut3",
    "Sony S-Gamut3.Cine": "S-Gamut3.Cine", "ARRI Wide Gamut 3": "ARRI Wide Gamut 3",
    "ARRI Wide Gamut 4": "ARRI Wide Gamut 4", "REDWideGamutRGB": "REDWideGamutRGB",
    "Canon Cinema Gamut": "Cinema Gamut", "Panasonic V-Gamut": "V-Gamut",
    "Blackmagic Wide Gamut (Gen 5)": "Blackmagic Wide Gamut", "DaVinci Wide Gamut": "DaVinci Wide Gamut",
}
gamuts = {}
for mine, theirs in gam.items():
    cs = colour.RGB_COLOURSPACES[theirs]
    npm = colour.normalised_primary_matrix(cs.primaries, cs.whitepoint)
    gamuts[mine] = {"derived": npm.tolist(), "published": np.array(cs.matrix_RGB_to_XYZ).tolist()}

# dE2000 pairs (Sharma et al. test data subset + random)
rng = np.random.default_rng(7)
lab1 = np.concatenate([[[50, 2.6772, -79.7751], [50, 3.1571, -77.2803], [50, -1.3802, -84.2814], [60.2574, -34.0099, 36.2677], [2.0776, 0.0795, -1.135]], rng.uniform([0, -80, -80], [100, 80, 80], (40, 3))])
lab2 = np.concatenate([[[50, 0, -82.7485], [50, 0, -82.7485], [50, 0, -82.7485], [60.4626, -34.1751, 39.4387], [0.9033, -0.0636, -0.5514]], rng.uniform([0, -80, -80], [100, 80, 80], (40, 3))])
de = colour.delta_E(lab1, lab2, method="CIE 2000")

# ColorChecker Classic 2005 under D65 -> linear Rec.709 (scene reflectance colours) and Lab (D65)
cc = colour.CCS_COLOURCHECKERS["ColorChecker 2005"]
xyY = np.array(list(cc.data.values()))
XYZ = colour.xyY_to_XYZ(xyY)
XYZ_d65 = colour.adaptation.chromatic_adaptation_VonKries(XYZ, colour.xy_to_XYZ(cc.illuminant), colour.xy_to_XYZ([0.3127, 0.3290]), transform="Bradford")
cs709 = colour.RGB_COLOURSPACES["ITU-R BT.709"]
rgb709 = XYZ_d65 @ np.linalg.inv(colour.normalised_primary_matrix(cs709.primaries, [0.3127, 0.3290])).T
lab = colour.XYZ_to_Lab(XYZ_d65, [0.3127, 0.3290])
# Lab conversion check values
xyz_s = rng.uniform(0.0, 1.0, (10, 3))
lab_s = colour.XYZ_to_Lab(xyz_s, [0.3127, 0.3290])

print(json.dumps({
    "colour_version": colour.__version__,
    "x": xs,
    "curves": {k: np.asarray(v).tolist() for k, v in curves.items()},
    "gamuts": gamuts,
    "de2000": {"lab1": lab1.tolist(), "lab2": lab2.tolist(), "de": de.tolist()},
    "colorchecker": {"names": list(cc.data.keys()), "xyz_d65": XYZ_d65.tolist(), "rgb709_linear": rgb709.tolist(), "lab_d65": lab.tolist()},
    "xyz_to_lab": {"xyz": xyz_s.tolist(), "lab": lab_s.tolist()},
}, indent=1))
