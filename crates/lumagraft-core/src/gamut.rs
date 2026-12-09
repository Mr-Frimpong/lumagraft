//! RGB colour spaces defined by their published primaries and white points.
//!
//! Every camera gamut here is built from the chromaticities the manufacturer
//! publishes; the RGB->XYZ matrix is derived (SMPTE RP 177 normalised primary
//! matrix) rather than copied, so a typo in a matrix cannot slip in.

use crate::math::{Mat3, Vec3};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gamut {
    pub name: &'static str,
    /// (x, y) for R, G, B
    pub primaries: [[f64; 2]; 3],
    pub white: [f64; 2],
}

pub const D65: [f64; 2] = [0.3127, 0.3290];
pub const ACES_WHITE: [f64; 2] = [0.32168, 0.33767];
pub const D50: [f64; 2] = [0.3457, 0.3585];

macro_rules! gamut {
    ($id:ident, $name:expr, $r:expr, $g:expr, $b:expr, $w:expr) => {
        pub const $id: Gamut = Gamut { name: $name, primaries: [$r, $g, $b], white: $w };
    };
}

gamut!(REC709, "Rec.709", [0.640, 0.330], [0.300, 0.600], [0.150, 0.060], D65);
gamut!(REC2020, "Rec.2020", [0.708, 0.292], [0.170, 0.797], [0.131, 0.046], D65);
gamut!(P3_D65, "P3-D65", [0.680, 0.320], [0.265, 0.690], [0.150, 0.060], D65);
gamut!(ACES_AP0, "ACES AP0", [0.7347, 0.2653], [0.0, 1.0], [0.0001, -0.0770], ACES_WHITE);
gamut!(ACES_AP1, "ACES AP1", [0.713, 0.293], [0.165, 0.830], [0.128, 0.044], ACES_WHITE);
// Sony: "Technical Summary for S-Gamut3.Cine/S-Log3 and S-Gamut3/S-Log3"
gamut!(S_GAMUT3, "Sony S-Gamut3", [0.730, 0.280], [0.140, 0.855], [0.100, -0.050], D65);
gamut!(S_GAMUT3_CINE, "Sony S-Gamut3.Cine", [0.766, 0.275], [0.225, 0.800], [0.089, -0.087], D65);
// ARRI: "ALEXA Log C Curve" (AWG3) and "ARRI LogC4 Specification" (AWG4)
gamut!(ARRI_WIDE_GAMUT3, "ARRI Wide Gamut 3", [0.6840, 0.3130], [0.2210, 0.8480], [0.0861, -0.1020], D65);
gamut!(ARRI_WIDE_GAMUT4, "ARRI Wide Gamut 4", [0.7347, 0.2653], [0.1424, 0.8576], [0.0991, -0.0308], D65);
// RED: "REDWideGamutRGB and Log3G10" white paper
gamut!(RED_WIDE_GAMUT, "REDWideGamutRGB", [0.780308, 0.304253], [0.121595, 1.493994], [0.095612, -0.084589], D65);
// Canon: "Canon Log Gamma Curves / Cinema Gamut" white paper
gamut!(CANON_CINEMA_GAMUT, "Canon Cinema Gamut", [0.740, 0.270], [0.170, 1.140], [0.080, -0.100], D65);
// Panasonic: "V-Log/V-Gamut Reference manual"
gamut!(V_GAMUT, "Panasonic V-Gamut", [0.730, 0.280], [0.165, 0.840], [0.100, -0.030], D65);
// Blackmagic: "Blackmagic Generation 5 Color Science" technical note
gamut!(
    BMD_WIDE_GAMUT_GEN5,
    "Blackmagic Wide Gamut (Gen 5)",
    [0.7177215, 0.3171181],
    [0.2280410, 0.8615690],
    [0.1005841, -0.0820452],
    [0.3127170, 0.3290312]
);
// Blackmagic: "DaVinci Resolve 17 Wide Gamut Intermediate" white paper
gamut!(DAVINCI_WIDE_GAMUT, "DaVinci Wide Gamut", [0.8000, 0.3130], [0.1682, 0.9877], [0.0790, -0.1155], D65);
// Fujifilm F-Log/F-Log2 use Rec.2020 (F-Gamut == Rec.2020 primaries); Nikon N-Log uses Rec.2020.

pub fn xy_to_xyz(xy: [f64; 2]) -> Vec3 {
    [xy[0] / xy[1], 1.0, (1.0 - xy[0] - xy[1]) / xy[1]]
}

impl Gamut {
    /// Normalised primary matrix: linear RGB -> CIE XYZ (Y of white = 1).
    pub fn to_xyz(&self) -> Mat3 {
        let p = &self.primaries;
        let m = Mat3([
            [p[0][0] / p[0][1], p[1][0] / p[1][1], p[2][0] / p[2][1]],
            [1.0, 1.0, 1.0],
            [
                (1.0 - p[0][0] - p[0][1]) / p[0][1],
                (1.0 - p[1][0] - p[1][1]) / p[1][1],
                (1.0 - p[2][0] - p[2][1]) / p[2][1],
            ],
        ]);
        let s = m.inverse().mul_vec(xy_to_xyz(self.white));
        m.mul(&Mat3::diag(s))
    }

    pub fn from_xyz(&self) -> Mat3 {
        self.to_xyz().inverse()
    }
}

/// Bradford cone response matrix.
pub const BRADFORD: Mat3 = Mat3([
    [0.8951, 0.2664, -0.1614],
    [-0.7502, 1.7135, 0.0367],
    [0.0389, -0.0685, 1.0296],
]);

/// Von Kries chromatic adaptation (Bradford) from one white to another, in XYZ.
pub fn chromatic_adaptation(src_white: [f64; 2], dst_white: [f64; 2]) -> Mat3 {
    if (src_white[0] - dst_white[0]).abs() < 1e-9 && (src_white[1] - dst_white[1]).abs() < 1e-9 {
        return Mat3::IDENTITY;
    }
    let s = BRADFORD.mul_vec(xy_to_xyz(src_white));
    let d = BRADFORD.mul_vec(xy_to_xyz(dst_white));
    BRADFORD.inverse().mul(&Mat3::diag([d[0] / s[0], d[1] / s[1], d[2] / s[2]])).mul(&BRADFORD)
}

/// Linear RGB in `src` -> linear RGB in `dst`, with Bradford adaptation when whites differ.
pub fn rgb_to_rgb(src: &Gamut, dst: &Gamut) -> Mat3 {
    dst.from_xyz().mul(&chromatic_adaptation(src.white, dst.white)).mul(&src.to_xyz())
}
