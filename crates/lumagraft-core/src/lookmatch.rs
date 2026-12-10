//! Reference-only matching: estimate a look when only the graded reference is
//! available (no "before" frames), using optimal-transport colour transfer.
//!
//! This is an estimate, not a recovery. The colours of the target are moved so
//! that their distribution matches the reference's (Pitié et al., "Automated
//! colour grading using colour distribution transfer", 2007), skin tones are
//! matched to the reference's skin tones as their own region, and the result is
//! regularised into the same matrix + curves + smooth 3D LUT model used for
//! paired matching, so the look stays a smooth, artefact-free colour transform.

use crate::colorspace::{working_to_lin, ColorSpace, LabConverter, WorkingConverter, WORKING_GAMUT};
use crate::fit::{FitOptions, Sample};
use crate::gamut::rgb_to_rgb;
use crate::lab::{de_stats, delta_e_2000, lab_to_xyz};
use crate::matcher::{fit_model, FitReport, LookModel, MatchMode};
use crate::math::{Mat3, Vec3};
use crate::synth::Rng;

#[derive(Clone, Copy, Debug)]
pub struct RefOnlyOptions {
    pub iterations: usize,
    pub protect_skin: bool,
    pub max_samples: usize,
    pub fit: FitOptions,
}

impl Default for RefOnlyOptions {
    fn default() -> Self {
        RefOnlyOptions {
            iterations: 24,
            protect_skin: true,
            max_samples: 60_000,
            // Coarser and much smoother than paired fitting: the transported colours
            // depend on scene content, so only the broad shape should be trusted.
            fit: FitOptions { size: 17, smoothness: 3e-6, robust_rounds: 1, ..FitOptions::default() },
        }
    }
}

/// A plain, neutral scene-to-display rendering used as the starting point.
#[derive(Clone, Debug)]
pub struct NeutralRender {
    to_display: Mat3,
    from_display: Mat3,
    display: ColorSpace,
}

impl NeutralRender {
    pub fn new(display: ColorSpace) -> Self {
        let to_display = rgb_to_rgb(&WORKING_GAMUT, &display.gamut);
        NeutralRender { to_display, from_display: to_display.inverse(), display }
    }
    pub fn render_linear(&self, lin_ap1: Vec3) -> Vec3 {
        let tone = |x: f64| {
            let v = 0.20 * (x.max(0.0) / 0.18).powf(1.15);
            v / (1.0 + v.powf(1.6)).powf(1.0 / 1.6)
        };
        let d = self.to_display.mul_vec([tone(lin_ap1[0]), tone(lin_ap1[1]), tone(lin_ap1[2])]);
        self.display.from_linear([d[0].clamp(0.0, 1.0), d[1].clamp(0.0, 1.0), d[2].clamp(0.0, 1.0)])
    }
    pub fn render_working(&self, w: Vec3) -> Vec3 {
        self.render_linear(working_to_lin(w))
    }
    /// Display signal -> working (ACEScct AP1) value that renders to it. Display
    /// white needs infinite light, so channels are held just below it (0.995).
    pub fn invert_display(&self, d: Vec3) -> Vec3 {
        let lin = self.display.to_linear([d[0].clamp(0.0, 1.0), d[1].clamp(0.0, 1.0), d[2].clamp(0.0, 1.0)]);
        let t = self.from_display.mul_vec(lin);
        let untone = |y: f64| {
            let y = y.clamp(0.0, 0.995);
            let v = y / (1.0 - y.powf(1.6)).powf(1.0 / 1.6);
            0.18 * (v / 0.20).powf(1.0 / 1.15)
        };
        crate::colorspace::lin_to_working([untone(t[0]), untone(t[1]), untone(t[2])])
    }
}

/// How skin-like a Lab colour is, 0..1 (soft membership on hue, chroma and lightness).
pub fn skin_weight(lab: Vec3) -> f64 {
    let c = lab[1].hypot(lab[2]);
    let h = lab[2].atan2(lab[1]).to_degrees();
    let band = |x: f64, lo: f64, hi: f64, soft: f64| -> f64 {
        let a = ((x - (lo - soft)) / soft).clamp(0.0, 1.0);
        let b = (((hi + soft) - x) / soft).clamp(0.0, 1.0);
        a.min(b)
    };
    band(h, 30.0, 72.0, 10.0) * band(c, 12.0, 45.0, 6.0) * band(lab[0], 28.0, 88.0, 8.0)
}

fn random_rotation(rng: &mut Rng) -> [[f64; 3]; 3] {
    loop {
        let mut m = [[0.0; 3]; 3];
        for r in m.iter_mut() {
            for v in r.iter_mut() {
                *v = rng.normal();
            }
        }
        // Gram-Schmidt
        let norm = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let n0 = norm(m[0]);
        if n0 < 1e-6 {
            continue;
        }
        let e0 = [m[0][0] / n0, m[0][1] / n0, m[0][2] / n0];
        let d = dot(m[1], e0);
        let v1 = [m[1][0] - d * e0[0], m[1][1] - d * e0[1], m[1][2] - d * e0[2]];
        let n1 = norm(v1);
        if n1 < 1e-6 {
            continue;
        }
        let e1 = [v1[0] / n1, v1[1] / n1, v1[2] / n1];
        let e2 = [e0[1] * e1[2] - e0[2] * e1[1], e0[2] * e1[0] - e0[0] * e1[2], e0[0] * e1[1] - e0[1] * e1[0]];
        return [e0, e1, e2];
    }
}

/// Iterative distribution transfer: moves `x` so its 3D distribution matches `r`.
/// Returns the moved points, in the same order as `x`.
pub fn distribution_transfer(x: &[Vec3], r: &[Vec3], iterations: usize, seed: u64) -> Vec<Vec3> {
    let mut x: Vec<Vec3> = x.to_vec();
    if x.is_empty() || r.is_empty() {
        return x;
    }
    let mut rng = Rng(seed);
    let n = x.len();
    let mut order: Vec<usize> = (0..n).collect();
    let mut rproj = vec![0.0f64; r.len()];
    let mut disp = vec![[0.0f64; 3]; n];
    for it in 0..iterations {
        // First pass uses the Lab axes themselves, which fixes tone and balance directly.
        let rot = if it == 0 { [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] } else { random_rotation(&mut rng) };
        for d in disp.iter_mut() {
            *d = [0.0; 3];
        }
        for axis in rot.iter() {
            let proj = |p: &Vec3| p[0] * axis[0] + p[1] * axis[1] + p[2] * axis[2];
            for (i, p) in r.iter().enumerate() {
                rproj[i] = proj(p);
            }
            rproj.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let xp: Vec<f64> = x.iter().map(proj).collect();
            order.sort_by(|a, b| xp[*a].partial_cmp(&xp[*b]).unwrap());
            for (rank, &i) in order.iter().enumerate() {
                // matching quantile in the reference (linear interpolation)
                let q = (rank as f64 + 0.5) / n as f64 * r.len() as f64 - 0.5;
                let q = q.clamp(0.0, (r.len() - 1) as f64);
                let j = q.floor() as usize;
                let f = q - j as f64;
                let target = rproj[j] * (1.0 - f) + rproj[(j + 1).min(r.len() - 1)] * f;
                let d = target - xp[i];
                for k in 0..3 {
                    disp[i][k] += d * axis[k];
                }
            }
        }
        for (p, d) in x.iter_mut().zip(&disp) {
            for k in 0..3 {
                p[k] += d[k];
            }
        }
    }
    x
}

/// Content-robust transfer for when the reference shows a different scene.
///
/// Full distribution transfer also copies the reference's *content* (an orange
/// room makes a blue sky orange). This keeps only what a grade does to every
/// scene: the tone curve (`tone` = how strongly the lightness distribution is
/// matched, 0..1), the tint of near-neutral colours per lightness band (read
/// from the least saturated pixels, which are mostly greys and whites in any
/// scene) and an overall saturation change.
pub fn neutral_axis_transfer(x: &[Vec3], r: &[Vec3], tone: f64) -> Vec<Vec3> {
    if x.is_empty() || r.is_empty() {
        return x.to_vec();
    }
    const BANDS: usize = 6;
    let sorted = |v: &mut Vec<f64>| v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let quant = |v: &[f64], q: f64| v[((v.len() - 1) as f64 * q.clamp(0.0, 1.0)).round() as usize];
    let mut lx: Vec<f64> = x.iter().map(|p| p[0]).collect();
    let mut lr: Vec<f64> = r.iter().map(|p| p[0]).collect();
    sorted(&mut lx);
    sorted(&mut lr);
    // Lightness: quantile map, blended with identity by `tone`. Across different
    // scenes the lightness distribution mostly reflects the scene's key, not the
    // grade (even black and white points: measured, they made matters worse).
    let map_l = |l: f64| {
        let rank = lx.partition_point(|v| *v < l) as f64 / lx.len() as f64;
        l + (quant(&lr, rank) - l) * tone
    };
    // Per band of the *mapped* lightness: neutral tint and chroma level.
    let band_stats = |pts: &[(f64, f64, f64)]| -> ([Vec3; BANDS], [f64; BANDS]) {
        let mut tint = [[0.0; 3]; BANDS];
        let mut chroma = [0.0; BANDS];
        for b in 0..BANDS {
            let (lo, hi) = (100.0 * b as f64 / BANDS as f64, 100.0 * (b + 1) as f64 / BANDS as f64);
            let mut inband: Vec<(f64, f64, f64)> = pts.iter().copied().filter(|p| p.0 >= lo - 4.0 && p.0 < hi + 4.0).collect();
            if inband.len() < 50 {
                tint[b] = [f64::NAN; 3];
                chroma[b] = f64::NAN;
                continue;
            }
            inband.sort_by(|a, b| a.1.hypot(a.2).partial_cmp(&b.1.hypot(b.2)).unwrap());
            let low = &inband[..(inband.len() / 4).max(10)];
            let mut a: Vec<f64> = low.iter().map(|p| p.1).collect();
            let mut bb: Vec<f64> = low.iter().map(|p| p.2).collect();
            sorted(&mut a);
            sorted(&mut bb);
            tint[b] = [0.0, quant(&a, 0.5), quant(&bb, 0.5)];
            let mut c: Vec<f64> = inband.iter().map(|p| (p.1 - tint[b][1]).hypot(p.2 - tint[b][2])).collect();
            sorted(&mut c);
            chroma[b] = quant(&c, 0.75);
        }
        // Fill empty bands from neighbours.
        for _ in 0..BANDS {
            for b in 0..BANDS {
                if tint[b][1].is_nan() {
                    let n = if b > 0 && !tint[b - 1][1].is_nan() { Some(b - 1) } else if b + 1 < BANDS && !tint[b + 1][1].is_nan() { Some(b + 1) } else { None };
                    if let Some(n) = n {
                        tint[b] = tint[n];
                        chroma[b] = chroma[n];
                    }
                }
            }
        }
        (tint, chroma)
    };
    let xm: Vec<(f64, f64, f64)> = x.iter().map(|p| (map_l(p[0]), p[1], p[2])).collect();
    let rp: Vec<(f64, f64, f64)> = r.iter().map(|p| (p[0], p[1], p[2])).collect();
    let (tx, cx) = band_stats(&xm);
    let (tr, cr) = band_stats(&rp);
    // One saturation factor for the whole picture (per-band factors follow content).
    let mut ratios: Vec<f64> = (0..BANDS).filter(|b| cx[*b].is_finite() && cr[*b].is_finite() && cx[*b] > 1.0).map(|b| cr[b] / cx[b]).collect();
    sorted(&mut ratios);
    let sat = if ratios.is_empty() { 1.0 } else { quant(&ratios, 0.5).clamp(0.6, 1.4) };
    let interp = |t: &[Vec3; BANDS], l: f64, k: usize| {
        let f = (l / (100.0 / BANDS as f64) - 0.5).clamp(0.0, (BANDS - 1) as f64);
        let i = f.floor() as usize;
        let w = f - i as f64;
        let v = |j: usize| if t[j][k].is_nan() { 0.0 } else { t[j][k] };
        v(i) * (1.0 - w) + v((i + 1).min(BANDS - 1)) * w
    };
    xm.iter()
        .map(|&(l, a, b)| {
            let (ax, bx) = (interp(&tx, l, 1), interp(&tx, l, 2));
            let (ar, br) = (interp(&tr, l, 1), interp(&tr, l, 2));
            [l, ar + (a - ax) * sat, br + (b - bx) * sat]
        })
        .collect()
}

/// How different two Lab colour distributions are, as an average sliced
/// Wasserstein distance (ΔE-like units) over a few fixed directions.
pub fn distribution_distance(x: &[Vec3], r: &[Vec3]) -> f64 {
    if x.is_empty() || r.is_empty() {
        return 0.0;
    }
    let dirs: [[f64; 3]; 7] = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.], [0.577, 0.577, 0.577], [0.577, -0.577, 0.577], [0., 0.707, 0.707], [0., 0.707, -0.707]];
    let mut total = 0.0;
    for d in dirs {
        let proj = |v: &[Vec3]| {
            let mut p: Vec<f64> = v.iter().map(|c| c[0] * d[0] + c[1] * d[1] + c[2] * d[2]).collect();
            p.sort_by(|a, b| a.partial_cmp(b).unwrap());
            p
        };
        let (px, pr) = (proj(x), proj(r));
        let n = 200;
        total += (0..n).map(|i| {
            let q = (i as f64 + 0.5) / n as f64;
            (px[(q * (px.len() - 1) as f64) as usize] - pr[(q * (pr.len() - 1) as f64) as usize]).abs()
        }).sum::<f64>() / n as f64;
    }
    total / dirs.len() as f64
}

/// Reinhard et al. 2001 mean / standard-deviation transfer in Lab. Kept as the
/// baseline that the optimal-transport method has to beat in the tests.
pub fn reinhard_transfer(x: &[Vec3], r: &[Vec3]) -> Vec<Vec3> {
    let stats = |v: &[Vec3]| {
        let n = v.len().max(1) as f64;
        let mut m = [0.0; 3];
        for p in v {
            for k in 0..3 {
                m[k] += p[k] / n;
            }
        }
        let mut s = [0.0; 3];
        for p in v {
            for k in 0..3 {
                s[k] += (p[k] - m[k]).powi(2) / n;
            }
        }
        (m, [s[0].sqrt(), s[1].sqrt(), s[2].sqrt()])
    };
    let (mx, sx) = stats(x);
    let (mr, sr) = stats(r);
    x.iter()
        .map(|p| {
            let mut o = [0.0; 3];
            for k in 0..3 {
                o[k] = (p[k] - mx[k]) * (sr[k] / sx[k].max(1e-9)) + mr[k];
            }
            o
        })
        .collect()
}

fn subsample<T: Copy>(v: &[T], max: usize) -> Vec<T> {
    if v.len() <= max {
        return v.to_vec();
    }
    let step = v.len() as f64 / max as f64;
    (0..max).map(|i| v[(i as f64 * step) as usize]).collect()
}

fn lab_to_display(space: &ColorSpace, from_xyz: &Mat3, lab: Vec3) -> Vec3 {
    let lin = from_xyz.mul_vec(lab_to_xyz([lab[0].clamp(0.0, 100.0), lab[1], lab[2]], space.gamut.white));
    space.from_linear([lin[0].clamp(0.0, 1.0), lin[1].clamp(0.0, 1.0), lin[2].clamp(0.0, 1.0)])
}

/// Which transfer to use for the statistical match.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TransferMethod {
    OptimalTransport,
    Reinhard,
    /// [`neutral_axis_transfer`] with the given tone strength.
    NeutralAxis(f64),
    /// Decide from the clips: full transport when the two scenes look alike,
    /// the content-robust transfer when they do not, a blend in between.
    Auto,
}

/// The most a look estimated from another picture may move mid-grey
/// lightness (CIE L*). A bigger difference between the two pictures is far more
/// often the scene (night against day, a dark room against a beach) than the
/// grade, so beyond this the footage keeps its own brightness.
pub const MAX_KEY_SHIFT: f64 = 10.0;

/// Keep the footage's own key: undo any shift of median lightness beyond
/// [`MAX_KEY_SHIFT`], smoothly so black stays black and white stays white.
pub fn limit_key_shift(x: &[Vec3], moved: &mut [Vec3]) {
    let median = |v: &mut Vec<f64>| {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v[v.len() / 2]
    };
    if x.is_empty() {
        return;
    }
    let mx = median(&mut x.iter().map(|p| p[0]).collect());
    let mm = median(&mut moved.iter().map(|p| p[0]).collect());
    let shift = mm - mx;
    let excess = shift - shift.clamp(-MAX_KEY_SHIFT, MAX_KEY_SHIFT);
    if excess == 0.0 {
        return;
    }
    for p in moved.iter_mut() {
        // Full correction at mid-grey, none at L* 0 and 100.
        let t = (p[0] / 100.0).clamp(0.0, 1.0);
        let w = (4.0 * t * (1.0 - t)).min(1.0);
        p[0] = (p[0] - excess * w).clamp(0.0, 100.0);
    }
}

/// Scene distance (after the content-robust transfer) up to which the scenes
/// count as alike, and from which they count as different. Set from the
/// measurements in `tests/refonly_explore.rs`: alike scenes measured 0.7-2.9,
/// different ones 5.2-15.4.
pub const SCENES_ALIKE: f64 = 3.5;
pub const SCENES_DIFFERENT: f64 = 5.5;

/// Share of full transport to use, from the scene distance.
pub fn transport_share(distance: f64) -> f64 {
    ((SCENES_DIFFERENT - distance) / (SCENES_DIFFERENT - SCENES_ALIKE)).clamp(0.0, 1.0)
}

/// Estimate a look from the target clip (camera signal) and a graded reference
/// (display signal) that share no pixel correspondence.
pub fn fit_reference_only(
    target: &[Vec3],
    target_space: ColorSpace,
    gains: Vec3,
    reference: &[Vec3],
    display: ColorSpace,
    opt: &RefOnlyOptions,
    method: TransferMethod,
) -> (LookModel, FitReport) {
    let conv = WorkingConverter::new(target_space);
    let labc = LabConverter::new(display);
    let render = NeutralRender::new(display);
    let from_xyz = display.gamut.from_xyz();

    let tgt = subsample(target, opt.max_samples);
    let rf = subsample(reference, opt.max_samples);
    let tw: Vec<Vec3> = tgt.iter().map(|p| conv.to_working(*p, gains)).collect();
    let x: Vec<Vec3> = tw.iter().map(|w| labc.lab(render.render_working(*w))).collect();
    let r: Vec<Vec3> = rf.iter().map(|p| labc.lab(*p)).collect();

    let mut scene_note = None;
    let mut key_note: Option<String> = None;
    let mut moved = match method {
        TransferMethod::OptimalTransport => distribution_transfer(&x, &r, opt.iterations, 0x4C47),
        TransferMethod::Reinhard => reinhard_transfer(&x, &r),
        TransferMethod::NeutralAxis(t) => neutral_axis_transfer(&x, &r, t),
        TransferMethod::Auto => {
            let robust = neutral_axis_transfer(&x, &r, 0.0);
            let d0 = distribution_distance(&subsample(&robust, 12_000), &subsample(&r, 12_000));
            // A hard-contrast look changes the lightness spread but not the
            // middle, so when the middles agree also judge with lightness
            // matched. When they differ (night footage, a day reference) the
            // lightness difference is taken as the scene's and counts.
            let med = |v: &[Vec3]| {
                let mut l: Vec<f64> = v.iter().map(|p| p[0]).collect();
                l.sort_by(|a, b| a.partial_cmp(b).unwrap());
                l[l.len() / 2]
            };
            let d = if (med(&x) - med(&r)).abs() <= MAX_KEY_SHIFT {
                let probe = neutral_axis_transfer(&x, &r, 1.0);
                d0.min(distribution_distance(&subsample(&probe, 12_000), &subsample(&r, 12_000)))
            } else {
                key_note = Some(format!("Your footage is much {} than the look's picture, so it keeps its own brightness and only the look's colour and contrast were copied. If the look itself is meant to be much darker or brighter (day for night, for example), add the look's ungraded clip for an exact copy.", if med(&x) < med(&r) { "darker" } else { "brighter" }));
                d0
            };
            let w = transport_share(d);
            scene_note = Some(if w >= 1.0 {
                format!("The two scenes look alike (distance {d:.1}), so the full colour distribution was matched.")
            } else if w <= 0.0 {
                format!("The two scenes look different (distance {d:.1}), so only the grade's tint and saturation were copied, not the reference's colours or brightness. Expect an approximation.")
            } else {
                format!("The scenes are partly alike (distance {d:.1}); the match blends a full colour match ({:.0} %) with copying only the grade's tint.", w * 100.0)
            });
            if w <= 0.0 {
                robust
            } else {
                let full = distribution_transfer(&x, &r, opt.iterations, 0x4C47);
                full.iter().zip(&robust).map(|(f, b)| [b[0] + (f[0] - b[0]) * w, b[1] + (f[1] - b[1]) * w, b[2] + (f[2] - b[2]) * w]).collect()
            }
        }
    };

    if method == TransferMethod::Auto {
        limit_key_shift(&x, &mut moved);
    }

    // Skin: match the target's skin tones to the reference's skin tones on their own,
    // so a global shift driven by, say, a lot of foliage cannot drag faces with it.
    let mut notes = Vec::new();
    let mut weights = vec![1.0f64; x.len()];
    if let Some(n) = scene_note.take() {
        notes.push(n);
    }
    if let Some(n) = key_note.take() {
        notes.push(n);
    }
    // Skin keeps the person's own skin tone. Copying the reference's skin
    // distribution would turn one person's complexion into another's (measured:
    // light skin graded from a medium-skin reference moved by ΔE 7.9). Skin
    // pixels get only what the grade does to every colour: its tint per
    // lightness, its saturation and, as far as the scenes are alike, its tone.
    if opt.protect_skin && matches!(method, TransferMethod::OptimalTransport | TransferMethod::Auto) {
        let xs: Vec<f64> = x.iter().map(|p| skin_weight(*p)).collect();
        let n_skin = xs.iter().filter(|w| **w > 0.5).count();
        if n_skin >= 50 {
            let own = neutral_axis_transfer(&x, &r, 0.0);
            for i in 0..x.len() {
                let w = ((xs[i] - 0.5) * 2.0).clamp(0.0, 1.0);
                if w > 0.0 {
                    for c in 0..3 {
                        moved[i][c] = moved[i][c] * (1.0 - w) + own[i][c] * w;
                    }
                    weights[i] = 1.0 + 3.0 * w;
                }
            }
            notes.push(format!("Skin tones ({:.1} % of your footage) keep their own complexion; only the grade's tint, saturation and contrast were applied to them.", 100.0 * n_skin as f64 / x.len() as f64));
        }
    }

    let samples: Vec<Sample> =
        tw.iter().zip(&moved).zip(&weights).map(|((w, m), wt)| Sample { x: *w, y: lab_to_display(&display, &from_xyz, *m), w: *wt }).collect();
    let (model, res) = fit_model(&samples, display, &opt.fit);

    // How far the smooth model is from the raw transport (not an accuracy figure:
    // there is no ground truth in this mode).
    let des: Vec<f64> = samples.iter().step_by(7).map(|s| delta_e_2000(labc.lab(model.apply_working(s.x)), labc.lab(s.y))).collect();
    let visible = des.iter().filter(|d| **d > 2.0).count() as f64 / des.len().max(1) as f64;
    let thr = model.support_threshold();
    let coverage = model.support.iter().filter(|s| **s > thr).count() as f64 / model.support.len() as f64;
    notes.push("Estimated from the graded reference alone. The result depends on how similar the two scenes are; for an exact copy, supply the reference before and after grading.".to_string());
    let report = FitReport {
        mode: MatchMode::ReferenceOnly,
        holdout: de_stats(des),
        visible_fraction: visible,
        lattice_coverage: coverage,
        inconsistent_fraction: res.robust_weights.iter().filter(|w| **w < 0.5).count() as f64 / res.robust_weights.len().max(1) as f64,
        samples_used: samples.len(),
        skin_holdout: None,
        notes,
    };
    (model, report)
}

