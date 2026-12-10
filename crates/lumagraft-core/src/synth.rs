//! Synthetic scenes, charts and reference looks with known ground truth.
//!
//! Used by the test suite and by the app's built-in self-test, so accuracy can be
//! measured on any machine, offline, without real footage.

use crate::colorspace::{ColorSpace, WorkingConverter};
use crate::gamut::{rgb_to_rgb, ACES_AP1, REC709};
use crate::math::{Mat3, Vec3};
use crate::transfer::Curve;

/// Small deterministic generator (SplitMix64) so tests are reproducible.
pub struct Rng(pub u64);

impl Rng {
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        z ^ (z >> 31)
    }
    pub fn uniform(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.uniform()
    }
    pub fn normal(&mut self) -> f64 {
        let u = self.uniform().max(1e-300);
        let v = self.uniform();
        (-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * v).cos()
    }
}

/// ColorChecker Classic (2005 data), linear Rec.709 under D65. 24 patches.
pub const COLORCHECKER_REC709_LINEAR: [Vec3; 24] = include!("colorchecker_rec709.in");

pub const COLORCHECKER_NAMES: [&str; 24] = [
    "dark skin", "light skin", "blue sky", "foliage", "blue flower", "bluish green", "orange", "purplish blue",
    "moderate red", "purple", "yellow green", "orange yellow", "blue", "green", "red", "yellow", "magenta", "cyan",
    "white 9.5", "neutral 8", "neutral 6.5", "neutral 5", "neutral 3.5", "black 2",
];

/// ColorChecker patches as scene-linear AP1, at the given exposure offset in stops.
pub fn colorchecker_ap1(stops: f64) -> Vec<Vec3> {
    let m = rgb_to_rgb(&REC709, &ACES_AP1);
    let g = 2f64.powf(stops);
    COLORCHECKER_REC709_LINEAR.iter().map(|p| m.mul_vec([p[0] * g, p[1] * g, p[2] * g])).collect()
}

/// What kind of scene content to synthesise.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scene {
    /// Broad mix of natural reflectances, skin, sky and foliage at many exposures.
    General,
    /// Warm, low-key interior: skin and wood tones, few blues, deep shadows.
    WarmInterior,
    /// Bright exterior: sky, foliage, highlights.
    DayExterior,
}

/// Random scene-linear AP1 colours with a plausible natural distribution.
pub fn scene_ap1(scene: Scene, n: usize, seed: u64) -> Vec<Vec3> {
    let mut rng = Rng(seed);
    let m = rgb_to_rgb(&REC709, &ACES_AP1);
    let cc = &COLORCHECKER_REC709_LINEAR;
    // Patch groups: skin 0,1; sky 2,7,12; foliage 3,10,13; warm 6,11,15,8,14; neutrals 18..24
    let (weights, key, spread): (&[(usize, f64)], f64, f64) = match scene {
        Scene::General => (&[(0, 1.), (1, 2.), (2, 2.), (3, 2.), (4, 1.), (5, 1.), (6, 1.), (7, 1.), (8, 1.), (9, 1.), (10, 1.), (11, 1.), (12, 1.), (13, 1.), (14, 1.), (15, 1.), (16, 1.), (17, 1.), (18, 1.), (19, 2.), (20, 3.), (21, 3.), (22, 2.), (23, 2.)], 0.0, 2.2),
        Scene::WarmInterior => (&[(0, 4.), (1, 6.), (6, 3.), (11, 3.), (8, 2.), (14, 1.), (15, 1.), (3, 1.), (20, 2.), (21, 3.), (22, 3.), (23, 4.), (2, 0.3), (12, 0.2)], -1.2, 1.8),
        Scene::DayExterior => (&[(2, 6.), (7, 2.), (12, 1.), (3, 5.), (10, 3.), (13, 2.), (1, 2.), (0, 1.), (18, 3.), (19, 3.), (20, 2.), (21, 1.), (15, 1.), (17, 1.), (5, 1.)], 0.8, 1.6),
    };
    let total: f64 = weights.iter().map(|w| w.1).sum();
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let pick = |rng: &mut Rng| {
            let mut t = rng.uniform() * total;
            for (i, w) in weights {
                if t < *w {
                    return cc[*i];
                }
                t -= w;
            }
            cc[weights[0].0]
        };
        // Mix two reflectances (gradients, edges, mixed pixels), perturb, light it.
        let a = pick(&mut rng);
        let b = pick(&mut rng);
        let t = if rng.uniform() < 0.6 { 0.0 } else { rng.uniform() };
        let mut c = [0.0; 3];
        let sat = rng.range(0.55, 1.25);
        for k in 0..3 {
            c[k] = a[k] * (1.0 - t) + b[k] * t;
        }
        let y = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        for k in 0..3 {
            c[k] = (y + (c[k] - y) * sat) * (1.0 + 0.04 * rng.normal());
        }
        let stops = key + spread * rng.normal() * 0.8;
        let mut gain = 2f64.powf(stops.clamp(-7.0, 4.5));
        if rng.uniform() < 0.02 {
            gain *= rng.range(4.0, 20.0); // speculars and practical lights
        }
        // A mild coloured illuminant variation.
        let tint = [1.0 + 0.05 * rng.normal(), 1.0, 1.0 + 0.05 * rng.normal()];
        let lin = m.mul_vec([c[0] * gain * tint[0], c[1] * gain * tint[1], c[2] * gain * tint[2]]);
        out.push([lin[0].max(-0.002), lin[1].max(-0.002), lin[2].max(-0.002)]);
    }
    out
}

/// Encode scene-linear AP1 into a camera space, quantised to `bits` (0 = no quantisation)
/// with optional sensor-like noise (`noise` = standard deviation in code-value fraction).
pub fn encode_camera(lin_ap1: &[Vec3], space: ColorSpace, bits: u32, noise: f64, seed: u64) -> Vec<Vec3> {
    let conv = WorkingConverter::new(space);
    let mut rng = Rng(seed ^ 0xC0FFEE);
    lin_ap1
        .iter()
        .map(|p| {
            let mut v = conv.from_linear_ap1(*p);
            for c in v.iter_mut() {
                if noise > 0.0 {
                    *c += noise * rng.normal();
                }
                *c = quantise(c.clamp(0.0, 1.0), bits);
            }
            v
        })
        .collect()
}

pub fn quantise(v: f64, bits: u32) -> f64 {
    if bits == 0 {
        v
    } else {
        let m = ((1u64 << bits) - 1) as f64;
        (v * m).round() / m
    }
}

fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A creative look with known ground truth: scene-linear AP1 in, display signal out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    /// Plain display rendering: tone curve only, no creative colour.
    Neutral,
    /// Teal shadows / warm highlights, filmic contrast, slightly reduced saturation.
    TealOrange,
    /// Low-saturation, high-contrast "bleach bypass" with a cool cast.
    Bleach,
    /// Warm, faded vintage look with lifted blacks and a hue twist.
    WarmFade,
    /// Extreme: nearly black and white, very hard contrast.
    Noir,
    /// Extreme: "day for night", 1.5 stops darker and strongly blue.
    DayForNight,
    /// Extreme: cross-processed film, green shadows, yellow highlights, big hue twist.
    CrossProcess,
    /// Extreme: crushed blacks and clipped-looking highlights, saturated.
    Crushed,
}

pub const ALL_LOOKS: [Look; 4] = [Look::Neutral, Look::TealOrange, Look::Bleach, Look::WarmFade];
/// Heavy looks used by the scenario tests, beyond the everyday ones above.
pub const EXTREME_LOOKS: [Look; 4] = [Look::Noir, Look::DayForNight, Look::CrossProcess, Look::Crushed];

fn tone(x: f64, contrast: f64, pivot: f64, shoulder: f64, toe_lift: f64) -> f64 {
    // Contrast around mid grey in log, then a smooth shoulder to 1.0.
    let x = x.max(0.0);
    let v = pivot * (x / 0.18).powf(contrast);
    let v = v / (1.0 + (v / shoulder).powf(1.6)).powf(1.0 / 1.6);
    toe_lift + (1.0 - toe_lift) * (v / shoulder).min(1.0) * shoulder.min(1.0)
}

impl Look {
    pub fn name(&self) -> &'static str {
        match self {
            Look::Neutral => "neutral",
            Look::TealOrange => "teal-orange",
            Look::Bleach => "bleach",
            Look::WarmFade => "warm-fade",
            Look::Noir => "noir",
            Look::DayForNight => "day-for-night",
            Look::CrossProcess => "cross-process",
            Look::Crushed => "crushed",
        }
    }

    /// Scene-linear AP1 -> Rec.709 gamma 2.4 display signal in `[0, 1]`.
    pub fn apply(&self, lin_ap1: Vec3) -> Vec3 {
        let to709: Mat3 = rgb_to_rgb(&ACES_AP1, &REC709);
        let lum = |c: Vec3| 0.2722 * c[0] + 0.6741 * c[1] + 0.0537 * c[2]; // AP1 luminance
        let (contrast, pivot, sat, toe) = match self {
            Look::Neutral => (1.15, 0.20, 1.0, 0.0),
            Look::TealOrange => (1.30, 0.19, 0.92, 0.0),
            Look::Bleach => (1.45, 0.20, 0.55, 0.0),
            Look::WarmFade => (1.05, 0.22, 0.85, 0.035),
            Look::Noir => (1.75, 0.20, 0.08, 0.0),
            Look::DayForNight => (1.20, 0.07, 0.45, 0.01),
            Look::CrossProcess => (1.50, 0.21, 1.25, 0.02),
            Look::Crushed => (1.95, 0.20, 1.35, 0.0),
        };
        let mut c = [lin_ap1[0].max(0.0), lin_ap1[1].max(0.0), lin_ap1[2].max(0.0)];
        let y = lum(c).max(1e-9);
        // Saturation, reduced in the highlights.
        let s = sat * (1.0 - 0.35 * smoothstep(0.5, 6.0, y));
        for k in 0..3 {
            c[k] = (y + (c[k] - y) * s).max(0.0);
        }
        // Split toning in scene-linear, driven by luminance.
        let shadow = 1.0 - smoothstep(0.02, 0.25, y);
        let high = smoothstep(0.18, 1.2, y);
        let (sh, hi): (Vec3, Vec3) = match self {
            Look::Neutral => ([1.0, 1.0, 1.0], [1.0, 1.0, 1.0]),
            Look::TealOrange => ([0.86, 1.02, 1.12], [1.08, 1.0, 0.88]),
            Look::Bleach => ([0.97, 1.0, 1.05], [0.98, 1.0, 1.03]),
            Look::WarmFade => ([1.06, 1.0, 0.92], [1.07, 1.01, 0.90]),
            Look::Noir => ([1.0, 1.0, 1.0], [1.0, 1.0, 1.0]),
            Look::DayForNight => ([0.70, 0.92, 1.40], [0.75, 0.95, 1.30]),
            Look::CrossProcess => ([0.88, 1.15, 0.95], [1.12, 1.08, 0.72]),
            Look::Crushed => ([0.95, 1.0, 1.04], [1.04, 1.0, 0.95]),
        };
        for k in 0..3 {
            c[k] *= 1.0 + (sh[k] - 1.0) * shadow + (hi[k] - 1.0) * high;
        }
        // Hue twist: rotate chroma slightly, more for saturated colours.
        if matches!(self, Look::WarmFade | Look::TealOrange | Look::CrossProcess) {
            let y2 = lum(c);
            let (u, v) = (c[0] - y2, c[2] - y2);
            let chroma = (u * u + v * v).sqrt() / y2.max(1e-6);
            let ang = match self { Look::WarmFade => 0.10, Look::CrossProcess => 0.30, _ => -0.06 } * smoothstep(0.0, 0.8, chroma);
            let (sn, cs) = ang.sin_cos();
            let (u2, v2) = (u * cs - v * sn, u * sn + v * cs);
            let r = y2 + u2;
            let b = y2 + v2;
            let g = (y2 - 0.2722 * r - 0.0537 * b) / 0.6741;
            c = [r.max(0.0), g.max(0.0), b.max(0.0)];
        }
        // Per-channel filmic tone curve, then to display primaries with soft gamut handling.
        let t = [tone(c[0], contrast, pivot, 1.0, toe), tone(c[1], contrast, pivot, 1.0, toe), tone(c[2], contrast, pivot, 1.0, toe)];
        let d = to709.mul_vec(t);
        // Soft clip to [0, 1] (smooth, so the look stays a smooth function).
        let soft = |v: f64| {
            let v = v.max(0.0);
            if v < 0.8 {
                v
            } else {
                0.8 + 0.2 * (1.0 - (-(v - 0.8) / 0.2).exp())
            }
        };
        [
            Curve::Gamma24.encode(soft(d[0]).min(1.0)),
            Curve::Gamma24.encode(soft(d[1]).min(1.0)),
            Curve::Gamma24.encode(soft(d[2]).min(1.0)),
        ]
    }
}

/// A scene image: smooth gradients between random scene colours, plus a chart strip.
pub fn scene_image(scene: Scene, w: usize, h: usize, seed: u64) -> Vec<Vec3> {
    #[allow(non_snake_case)]
    let (W, H) = (w, h);
    let (gw, gh) = (17usize, 10usize);
    let grid = scene_ap1(scene, gw * gh, seed);
    let chart = colorchecker_ap1(0.0);
    let mut px = Vec::with_capacity(W * H);
    for y in 0..H {
        for x in 0..W {
            if y >= H - 40 {
                px.push(chart[(x * 24 / W).min(23)]);
                continue;
            }
            let fx = x as f64 / (W - 1) as f64 * (gw - 1) as f64;
            let fy = y as f64 / (H - 41) as f64 * (gh - 1) as f64;
            let (ix, iy) = ((fx.floor() as usize).min(gw - 2), (fy.floor() as usize).min(gh - 2));
            let (tx, ty) = (fx - ix as f64, fy - iy as f64);
            let g = |i: usize, j: usize| grid[i + gw * j];
            let mut c = [0.0; 3];
            for k in 0..3 {
                // interpolate in log so gradients look like light falloff
                let l = |v: f64| (v.max(1e-4)).ln();
                let v = l(g(ix, iy)[k]) * (1.0 - tx) * (1.0 - ty) + l(g(ix + 1, iy)[k]) * tx * (1.0 - ty) + l(g(ix, iy + 1)[k]) * (1.0 - tx) * ty + l(g(ix + 1, iy + 1)[k]) * tx * ty;
                c[k] = v.exp();
            }
            px.push(c);
        }
    }
    px
}

