//! Estimating a look and re-targeting it.
//!
//! A [`LookModel`] is a 3D LUT from the working space (ACEScct / AP1) to a
//! display signal. It contains only the creative look and display rendering,
//! never a camera's own log conversion; [`LookModel::bake`] composes it with a
//! specific camera's conversion when a `.cube` for that camera is needed.

use crate::colorspace::{ColorSpace, LabConverter, WorkingConverter};
use crate::baseline::Baseline;
use crate::fit::{fit_lut, FitOptions, FitResult, Sample};
use crate::lab::{de_stats, delta_e_2000, DeStats};
use crate::lut::Lut3D;
use crate::math::Vec3;

#[derive(Clone, Debug)]
pub struct LookModel {
    /// Matrix + tone curves that capture the bulk of the look.
    pub baseline: Baseline,
    /// 3D correction on top of the baseline (working space in, display delta out).
    pub lut: Lut3D,
    pub display: ColorSpace,
    /// Sample weight that reached each lattice node while fitting.
    pub support: Vec<f32>,
    /// How much of the look to use, 0..1: 1 is the full match, 0 the footage with
    /// a plain neutral rendering (no look). Colourists often settle between the
    /// two; it goes into every export.
    pub strength: f64,
    neutral: crate::lookmatch::NeutralRender,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MatchMode {
    /// Reference before + after frames: the grade is recovered pixel by pixel.
    Paired,
    /// Only the graded reference: the look is estimated statistically.
    ReferenceOnly,
}

#[derive(Clone, Debug)]
pub struct FitReport {
    pub mode: MatchMode,
    /// ΔE2000 of the fitted look on reference pixels held out of the fit.
    pub holdout: DeStats,
    /// Share of held-out pixels with ΔE2000 above 2 (visible error).
    pub visible_fraction: f64,
    /// Share of the look's lattice that had sample support.
    pub lattice_coverage: f64,
    /// Share of pixels the robust fit distrusted (same input colour, different output):
    /// a sign of local corrections, grain, sharpening or heavy compression.
    pub inconsistent_fraction: f64,
    pub samples_used: usize,
    /// ΔE2000 on held-out skin-tone pixels only (paired mode, when skin is present).
    pub skin_holdout: Option<DeStats>,
    pub notes: Vec<String>,
}

impl LookModel {
    #[inline]
    pub fn apply_working(&self, w: Vec3) -> Vec3 {
        let b = self.baseline.eval(w);
        let d = self.lut.apply(w);
        let mut o = [b[0] + d[0], b[1] + d[1], b[2] + d[2]];
        if self.strength < 1.0 {
            let n = self.neutral.render_working(w);
            let s = self.strength.max(0.0);
            o = [n[0] + (o[0] - n[0]) * s, n[1] + (o[1] - n[1]) * s, n[2] + (o[2] - n[2]) * s];
        }
        [o[0].clamp(0.0, 1.0), o[1].clamp(0.0, 1.0), o[2].clamp(0.0, 1.0)]
    }

    /// Clip signal (in `conv`'s space) -> graded display signal.
    #[inline]
    pub fn apply_clip(&self, conv: &WorkingConverter, rgb: Vec3, gains: Vec3) -> Vec3 {
        self.apply_working(conv.to_working(rgb, gains))
    }

    /// Compose with a camera's conversion into one LUT: camera signal -> display signal.
    pub fn bake(&self, target: ColorSpace, gains: Vec3, size: usize) -> Lut3D {
        let conv = WorkingConverter::new(target);
        // Coarse LUTs are fitted between the nodes as well (see Lut3D::fit_from_fn).
        let mut lut = if size <= 33 { Lut3D::fit_from_fn(size, |p| self.apply_clip(&conv, p, gains), 12) } else { Lut3D::from_fn(size, |p| self.apply_clip(&conv, p, gains)) };
        lut.title = format!("Lumagraft: {} to {}", target.label(), self.display.label());
        lut
    }

    /// How well the reference supports this working-space colour, 0..1: the share of
    /// the surrounding lattice cell's corners that had reference pixels.
    #[inline]
    pub fn support_at(&self, w: Vec3) -> f64 {
        let n = self.lut.size;
        let m = (n - 1) as f64;
        let thr = self.support_threshold();
        let (idx, t) = crate::lut::tetra_weights([w[0] * m, w[1] * m, w[2] * m], n);
        (0..4).map(|k| t[k] * (self.support[idx[k]] >= thr) as u8 as f64).sum()
    }

    /// Fraction of a clip's pixels whose colours the reference actually contained.
    pub fn coverage_of(&self, conv: &WorkingConverter, pixels: &[Vec3], gains: Vec3) -> f64 {
        if pixels.is_empty() {
            return 0.0;
        }
        let hit = pixels.iter().filter(|p| self.support_at(conv.to_working(**p, gains)) >= COVERED).count();
        hit as f64 / pixels.len() as f64
    }

    /// A lattice node counts as supported once about eight reference pixels reached it.
    pub fn support_threshold(&self) -> f32 {
        8.0
    }
}

/// A colour counts as covered when at least this share of its cell is supported.
pub const COVERED: f64 = 0.999;

/// Fit baseline + residual LUT to samples (x in working space, y display signal).
pub fn fit_model(samples: &[Sample], display: ColorSpace, opt: &FitOptions) -> (LookModel, FitResult) {
    let baseline = Baseline::fit(samples);
    let resid: Vec<Sample> = samples
        .iter()
        .map(|s| {
            let b = baseline.eval(s.x);
            Sample { x: s.x, y: [s.y[0] - b[0], s.y[1] - b[1], s.y[2] - b[2]], w: s.w }
        })
        .collect();
    let res = fit_lut(&resid, opt);
    (LookModel { baseline, lut: res.lut.clone(), display, support: res.support.clone(), strength: 1.0, neutral: crate::lookmatch::NeutralRender::new(display) }, res)
}

/// Is this signal value at (or within a code value of) the edge of its range?
fn clipped(v: Vec3) -> bool {
    v.iter().any(|c| *c <= 0.002 || *c >= 0.998)
}

/// Recover a look from matching reference frames: `src` is the ungraded reference
/// (camera signal), `graded` is the same pixels after grading (display signal).
pub fn fit_paired(
    src: &[Vec3],
    src_space: ColorSpace,
    graded: &[Vec3],
    display: ColorSpace,
    opt: &FitOptions,
) -> (LookModel, FitReport) {
    fit_paired_opts(src, src_space, graded, display, opt, true)
}

/// As [`fit_paired`]; `protect_skin` gives skin-tone pixels four times the weight,
/// so where the fit has to compromise it does not compromise on faces.
pub fn fit_paired_opts(
    src: &[Vec3],
    src_space: ColorSpace,
    graded: &[Vec3],
    display: ColorSpace,
    opt: &FitOptions,
    protect_skin: bool,
) -> (LookModel, FitReport) {
    assert_eq!(src.len(), graded.len(), "paired fit needs the same number of pixels in both frames");
    let conv = WorkingConverter::new(src_space);
    let labc = LabConverter::new(display);
    let mut fit_s = Vec::with_capacity(src.len());
    let mut hold = Vec::new();
    let mut hold_skin = Vec::new();
    for (i, (s, g)) in src.iter().zip(graded).enumerate() {
        if clipped(*s) {
            continue; // a clipped sensor value no longer says what the scene colour was
        }
        let unclipped = !clipped(*g);
        let skin = if unclipped { crate::lookmatch::skin_weight(labc.lab(*g)) } else { 0.0 };
        let mut w = if unclipped { 1.0 } else { 0.25 };
        if protect_skin {
            w *= 1.0 + 3.0 * skin;
        }
        let sample = Sample { x: conv.to_working(*s, [1.0; 3]), y: *g, w };
        // One pixel in 16 (hashed, so not a spatial pattern) is held out to measure the fit.
        if (i as u64).wrapping_mul(0x9E3779B97F4A7C15) >> 60 == 0 && unclipped {
            hold_skin.push(skin > 0.5);
            hold.push(sample);
        } else {
            fit_s.push(sample);
        }
    }
    let (model, res) = fit_model(&fit_s, display, opt);
    let des: Vec<f64> = hold.iter().map(|s| delta_e_2000(labc.lab(model.apply_working(s.x)), labc.lab(s.y))).collect();
    let visible = des.iter().filter(|d| **d > 2.0).count() as f64 / des.len().max(1) as f64;
    let inconsistent = res.robust_weights.iter().filter(|w| **w < 0.5).count() as f64 / res.robust_weights.len().max(1) as f64;
    let thr = model.support_threshold();
    let coverage = model.support.iter().filter(|s| **s > thr).count() as f64 / model.support.len() as f64;
    let skin_des: Vec<f64> = des.iter().zip(&hold_skin).filter(|(_, s)| **s).map(|(d, _)| *d).collect();
    let skin_holdout = if skin_des.len() >= 50 { Some(de_stats(skin_des)) } else { None };
    let holdout = de_stats(des);
    let mut notes = Vec::new();
    if fit_s.len() < 2000 {
        notes.push("Very few usable pixels; use larger or more frames.".to_string());
    }
    if inconsistent > 0.10 {
        notes.push("The same input colour maps to different outputs in more than 10 % of pixels. The reference grade probably contains local corrections (windows, masks, qualifiers with spatial blur), heavy grain or sharpening. Those cannot be reproduced by a LUT.".to_string());
    }
    (
        model,
        FitReport {
            mode: MatchMode::Paired,
            holdout,
            visible_fraction: visible,
            lattice_coverage: coverage,
            inconsistent_fraction: inconsistent,
            samples_used: fit_s.len(),
            skin_holdout,
            notes,
        },
    )
}

/// Colour difference between two sets of display pixels.
pub fn compare_display(a: &[Vec3], b: &[Vec3], display: ColorSpace) -> DeStats {
    let labc = LabConverter::new(display);
    de_stats(a.iter().zip(b).map(|(x, y)| delta_e_2000(labc.lab(*x), labc.lab(*y))).collect())
}

#[cfg(test)]
mod strength_tests {
    use super::*;
    use crate::synth::{scene_ap1, Scene};

    #[test]
    fn strength_blends_from_neutral_to_full() {
        let display = ColorSpace::rec709();
        let space = ColorSpace::from_preset("vlog-vgamut", crate::colorspace::SignalRange::Full).unwrap();
        let conv = crate::colorspace::WorkingConverter::new(space);
        let lin = scene_ap1(Scene::General, 4000, 3);
        let src: Vec<Vec3> = lin.iter().map(|l| conv.from_linear_ap1(*l)).collect();
        let graded: Vec<Vec3> = lin.iter().map(|l| crate::synth::Look::TealOrange.apply(*l)).collect();
        let render = crate::lookmatch::NeutralRender::new(display);
        let (mut m, _) = fit_paired(&src, space, &graded, display, &FitOptions::default());
        let w = [0.4, 0.38, 0.33];
        let full = m.apply_working(w);
        m.strength = 0.0;
        let none = m.apply_working(w);
        let n = render.render_working(w);
        for c in 0..3 {
            assert!((none[c] - n[c].clamp(0.0, 1.0)).abs() < 1e-9);
        }
        m.strength = 0.5;
        let half = m.apply_working(w);
        for c in 0..3 {
            assert!((half[c] - (none[c] + full[c]) / 2.0).abs() < 1e-6);
        }
    }
}
