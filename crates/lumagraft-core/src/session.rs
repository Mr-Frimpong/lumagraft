//! One call that runs a whole match: normalise, fit, score. The CLI and the
//! desktop app both go through here so they cannot disagree.

use crate::colorspace::{ColorSpace, LabConverter, WorkingConverter};
use crate::fit::FitOptions;
use crate::lookmatch::{fit_reference_only, RefOnlyOptions, TransferMethod};
use crate::matcher::{fit_paired_opts, FitReport, LookModel, MatchMode};
use crate::math::Vec3;
use crate::normalize::{match_gains, scene_stats, Normalization, NormalizeOptions};

pub struct MatchRequest<'a> {
    /// Target clip pixels (camera signal).
    pub target: &'a [Vec3],
    pub target_space: ColorSpace,
    /// Graded reference pixels (display signal).
    pub reference: &'a [Vec3],
    pub display: ColorSpace,
    /// The reference before grading, pixel-aligned with `reference`, if available.
    pub reference_source: Option<(&'a [Vec3], ColorSpace)>,
    pub normalize: NormalizeOptions,
    pub protect_skin: bool,
    pub lut_size: usize,
    /// The person's own exposure and white-balance fix for the footage (see
    /// `normalize::gains_from_fix`). With a reference before grading it goes on
    /// top of the automatic match; with the graded look alone it is the only
    /// fix, because there the lighting cannot be told apart from the scene.
    pub fix: Option<Normalization>,
}

#[derive(Clone, Debug)]
pub struct Confidence {
    /// 0..100.
    pub score: f64,
    pub label: &'static str,
    /// True when the fit meets the published thresholds (paired mode only).
    pub meets_thresholds: bool,
    pub reasons: Vec<String>,
}

pub struct MatchOutcome {
    pub model: LookModel,
    pub report: FitReport,
    pub normalization: Normalization,
    /// Share of the target's pixels whose colours the reference actually contained.
    pub target_coverage: f64,
    pub confidence: Confidence,
}

pub const THRESHOLD_MEAN: f64 = 1.0;
pub const THRESHOLD_P99: f64 = 2.0;

pub fn score(report: &FitReport, target_coverage: f64) -> Confidence {
    let mut reasons = Vec::new();
    let h = &report.holdout;
    match report.mode {
        MatchMode::Paired => {
            let fit = 1.0 / (1.0 + (h.mean / 2.0).powi(2));
            let tail = 1.0 / (1.0 + (h.p99 / 6.0).powi(2));
            let cov = 0.4 + 0.6 * target_coverage;
            let score = 100.0 * fit * tail * cov;
            let meets = h.n > 0 && h.mean < THRESHOLD_MEAN && h.p99 < THRESHOLD_P99;
            reasons.push(format!("Fit error on held-out reference pixels: mean ΔE {:.2}, 99th percentile {:.2}.", h.mean, h.p99));
            if let Some(s) = &report.skin_holdout {
                reasons.push(format!("Skin tones: mean ΔE {:.2}, 99th percentile {:.2}.", s.mean, s.p99));
            }
            reasons.push(format!("{:.0} % of the target's colours were present in the reference.", 100.0 * target_coverage));
            if target_coverage < 0.9 {
                reasons.push("Colours the reference never showed are extended from the nearest ones it did; check those areas by eye.".to_string());
            }
            reasons.extend(report.notes.iter().cloned());
            let label = if meets && target_coverage >= 0.9 {
                "Exact match"
            } else if h.mean < 2.0 && target_coverage >= 0.6 {
                "Close match"
            } else if h.mean < 4.0 {
                "Approximate"
            } else {
                "Weak"
            };
            Confidence { score, label, meets_thresholds: meets, reasons }
        }
        MatchMode::ReferenceOnly => {
            // No ground truth exists in this mode, so the score is capped: it can
            // say the estimate is stable, never that it is exact.
            let stable = 1.0 / (1.0 + (h.mean / 4.0).powi(2));
            let score = 60.0 * stable * (0.5 + 0.5 * target_coverage);
            reasons.push("Estimate from the graded reference alone; no before/after frames to verify against.".to_string());
            reasons.extend(report.notes.iter().cloned());
            Confidence { score, label: "Estimate", meets_thresholds: false, reasons }
        }
    }
}

pub fn run_match(req: &MatchRequest) -> MatchOutcome {
    let tconv = WorkingConverter::new(req.target_space);
    let fit_opt = FitOptions { size: req.lut_size, ..FitOptions::default() };
    let clip = req.target_space.curve.decode(1.0).abs().max(1.0);
    let (model, report, normalization) = match req.reference_source {
        Some((src, src_space)) => {
            let (model, report) = fit_paired_opts(src, src_space, req.reference, req.display, &fit_opt, req.protect_skin);
            // Bring the target to the reference source's exposure and white balance.
            let sconv = WorkingConverter::new(src_space);
            let rs = scene_stats(&src.iter().map(|p| sconv.to_linear_ap1(*p)).collect::<Vec<_>>(), src_space.curve.decode(1.0).abs().max(1.0));
            let ts = scene_stats(&req.target.iter().map(|p| tconv.to_linear_ap1(*p)).collect::<Vec<_>>(), clip);
            let n = match_gains(&ts, &rs, &req.normalize);
            (model, report, req.fix.map(|f| n.then(&f)).unwrap_or(n))
        }
        None => {
            // From the graded look alone a dark clip cannot be told apart from a
            // dark scene (measured: guessing the exposure from the look's picture
            // went wrong as often as right, D45), so only the person's own fix is
            // applied, before the look is matched.
            let opt = RefOnlyOptions { protect_skin: req.protect_skin, ..RefOnlyOptions::default() };
            let n = req.fix.unwrap_or_else(Normalization::none);
            let (model, report) = fit_reference_only(req.target, req.target_space, n.gains, req.reference, req.display, &opt, TransferMethod::Auto);
            (model, report, n)
        }
    };
    let target_coverage = model.coverage_of(&tconv, req.target, normalization.gains);
    let confidence = score(&report, target_coverage);
    MatchOutcome { model, report, normalization, target_coverage, confidence }
}

/// Per-pixel "weak match" mask for the preview: true where the target colour had
/// no support in the reference.
pub fn weak_mask(model: &LookModel, target_space: ColorSpace, gains: Vec3, pixels: &[Vec3]) -> Vec<bool> {
    let conv = WorkingConverter::new(target_space);
    pixels.iter().map(|p| model.support_at(conv.to_working(*p, gains)) < crate::matcher::COVERED).collect()
}

/// ΔE2000 between two display images, for the app's comparison read-out.
pub fn display_delta(a: &[Vec3], b: &[Vec3], display: ColorSpace) -> Vec<f64> {
    let l = LabConverter::new(display);
    a.iter().zip(b).map(|(x, y)| crate::lab::delta_e_2000(l.lab(*x), l.lab(*y))).collect()
}
