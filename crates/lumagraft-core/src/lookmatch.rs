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
pub struct NeutralRender {
    to_display: Mat3,
    display: ColorSpace,
}

impl NeutralRender {
    pub fn new(display: ColorSpace) -> Self {
        NeutralRender { to_display: rgb_to_rgb(&WORKING_GAMUT, &display.gamut), display }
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

    let mut moved = match method {
        TransferMethod::OptimalTransport => distribution_transfer(&x, &r, opt.iterations, 0x4C47),
        TransferMethod::Reinhard => reinhard_transfer(&x, &r),
    };

    // Skin: match the target's skin tones to the reference's skin tones on their own,
    // so a global shift driven by, say, a lot of foliage cannot drag faces with it.
    let mut notes = Vec::new();
    let mut weights = vec![1.0f64; x.len()];
    if opt.protect_skin && method == TransferMethod::OptimalTransport {
        let xs: Vec<f64> = x.iter().map(|p| skin_weight(*p)).collect();
        let x_idx: Vec<usize> = (0..x.len()).filter(|i| xs[*i] > 0.5).collect();
        let r_skin: Vec<Vec3> = r.iter().copied().filter(|p| skin_weight(*p) > 0.5).collect();
        let enough = |n: usize, total: usize| n >= 300 && n as f64 >= 0.004 * total as f64;
        if enough(x_idx.len(), x.len()) && enough(r_skin.len(), r.len()) {
            let x_skin: Vec<Vec3> = x_idx.iter().map(|i| x[*i]).collect();
            let skin_moved = distribution_transfer(&x_skin, &r_skin, opt.iterations, 0x534B);
            for (k, &i) in x_idx.iter().enumerate() {
                let w = ((xs[i] - 0.5) * 2.0).clamp(0.0, 1.0);
                for c in 0..3 {
                    moved[i][c] = moved[i][c] * (1.0 - w) + skin_moved[k][c] * w;
                }
                weights[i] = 1.0 + 3.0 * w;
            }
            notes.push(format!(
                "Skin tones matched as their own region ({:.1} % of the target, {:.1} % of the reference).",
                100.0 * x_idx.len() as f64 / x.len() as f64,
                100.0 * r_skin.len() as f64 / r.len() as f64
            ));
        } else {
            notes.push("Not enough skin in both clips to match skin separately.".to_string());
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
