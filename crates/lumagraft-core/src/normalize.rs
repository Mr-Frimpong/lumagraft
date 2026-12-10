//! Exposure and white-balance normalisation between two clips, in scene-linear.
//!
//! Without this, a look copied from a correctly exposed daylight reference onto
//! an under-exposed tungsten target would carry the lighting difference along
//! as if it were part of the grade.

use crate::math::Vec3;

#[derive(Clone, Copy, Debug)]
pub struct SceneStats {
    /// Median scene luminance (robust "key" of the image).
    pub key: f64,
    /// The same, measured after dividing out the colour balance, so a colour cast
    /// does not read as an exposure difference.
    pub key_balanced: f64,
    /// Colour balance estimate, normalised so green = 1 (median log chromaticity).
    pub neutral: Vec3,
    pub usable: usize,
}

fn luminance_ap1(c: Vec3) -> f64 {
    0.2722287 * c[0] + 0.6740818 * c[1] + 0.0536895 * c[2]
}

/// Statistics of scene-linear AP1 pixels. Near-black and near-clip pixels are ignored.
pub fn scene_stats(lin_ap1: &[Vec3], clip_level: f64) -> SceneStats {
    let mut lums = Vec::with_capacity(lin_ap1.len());
    let mut rg = Vec::with_capacity(lin_ap1.len());
    let mut bg = Vec::with_capacity(lin_ap1.len());
    for p in lin_ap1 {
        let y = luminance_ap1(*p);
        let mx = p[0].max(p[1]).max(p[2]);
        if !(y.is_finite()) || y < 0.002 || mx > clip_level * 0.9 || p.iter().any(|c| *c <= 1e-5) {
            continue;
        }
        lums.push(y);
        rg.push((p[0] / p[1]).ln());
        bg.push((p[2] / p[1]).ln());
    }
    let n = lums.len();
    if n < 16 {
        return SceneStats { key: 0.18, key_balanced: 0.18, neutral: [1.0; 3], usable: n };
    }
    let median = |v: &mut Vec<f64>| {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v[v.len() / 2]
    };
    // Medians of log chromaticity: an illuminant change shifts them by exactly the
    // log of its gain, and a few saturated objects cannot pull them.
    let neutral = [median(&mut rg).exp(), 1.0, median(&mut bg).exp()];
    let mut bal: Vec<f64> = lin_ap1
        .iter()
        .filter(|p| {
            let y = luminance_ap1(**p);
            y.is_finite() && y >= 0.002 && p[0].max(p[1]).max(p[2]) <= clip_level * 0.9 && p.iter().all(|c| *c > 1e-5)
        })
        .map(|p| luminance_ap1([p[0] / neutral[0], p[1], p[2] / neutral[2]]))
        .collect();
    SceneStats { key: median(&mut lums), key_balanced: median(&mut bal), neutral, usable: n }
}

#[derive(Clone, Copy, Debug)]
pub struct NormalizeOptions {
    pub exposure: bool,
    pub white_balance: bool,
    /// Largest exposure change allowed, in stops.
    pub max_stops: f64,
}

impl Default for NormalizeOptions {
    fn default() -> Self {
        NormalizeOptions { exposure: true, white_balance: true, max_stops: 3.0 }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Normalization {
    /// Per-channel scene-linear AP1 gains to apply to the target.
    pub gains: Vec3,
    pub exposure_stops: f64,
    /// White-balance part of the gains (green = 1).
    pub wb: Vec3,
}

impl Normalization {
    pub fn none() -> Self {
        Normalization { gains: [1.0; 3], exposure_stops: 0.0, wb: [1.0; 3] }
    }
}

/// Gains that bring the target's exposure and white balance to the reference's.
pub fn match_gains(target: &SceneStats, reference: &SceneStats, opt: &NormalizeOptions) -> Normalization {
    let mut stops = 0.0;
    if opt.exposure && target.usable >= 16 && reference.usable >= 16 {
        let (kr, kt) = if opt.white_balance { (reference.key_balanced, target.key_balanced) } else { (reference.key, target.key) };
        stops = (kr / kt).log2().clamp(-opt.max_stops, opt.max_stops);
    }
    let mut wb = [1.0; 3];
    if opt.white_balance && target.usable >= 16 && reference.usable >= 16 {
        for k in [0, 2] {
            wb[k] = (reference.neutral[k] / target.neutral[k]).clamp(0.5, 2.0);
        }
    }
    let g = 2f64.powf(stops);
    Normalization { gains: [g * wb[0], g * wb[1], g * wb[2]], exposure_stops: stops, wb }
}

/// The person's own exposure and white-balance fix: `white` is the footage's
/// colour (scene-linear AP1) of something that should be white or grey, picked
/// in the picture; `stops` is the exposure change. The colour cast of the picked
/// patch is removed (green kept), then the exposure is applied.
pub fn gains_from_fix(white: Option<Vec3>, stops: f64) -> Normalization {
    let mut wb = [1.0; 3];
    if let Some(w) = white {
        if w.iter().all(|c| c.is_finite() && *c > 1e-6) {
            wb = [(w[1] / w[0]).clamp(0.5, 2.0), 1.0, (w[1] / w[2]).clamp(0.5, 2.0)];
        }
    }
    let stops = stops.clamp(-4.0, 4.0);
    let g = 2f64.powf(stops);
    Normalization { gains: [g * wb[0], g, g * wb[2]], exposure_stops: stops, wb }
}

impl Normalization {
    /// This, then `other` on top.
    pub fn then(&self, other: &Normalization) -> Normalization {
        Normalization {
            gains: [self.gains[0] * other.gains[0], self.gains[1] * other.gains[1], self.gains[2] * other.gains[2]],
            exposure_stops: self.exposure_stops + other.exposure_stops,
            wb: [self.wb[0] * other.wb[0], 1.0, self.wb[2] * other.wb[2]],
        }
    }
}
