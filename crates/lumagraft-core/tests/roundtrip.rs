//! Round-trip recovery: grade a synthetic reference with a known look, let
//! Lumagraft recover it from the before/after pixels, then apply the recovered
//! look to different footage from a different camera and compare with the truth.
//!
//! Published thresholds (DECISIONS.md D2): mean ΔE2000 < 1.0, 99th percentile < 2.0.

use lumagraft_core::colorspace::{working_to_lin, ColorSpace, SignalRange, WorkingConverter};
use lumagraft_core::fit::FitOptions;
use lumagraft_core::lab::DeStats;
use lumagraft_core::lut::Lut3D;
use lumagraft_core::matcher::{compare_display, fit_paired};
use lumagraft_core::math::Vec3;
use lumagraft_core::synth::*;

pub const MEAN_MAX: f64 = 1.0;
pub const P99_MAX: f64 = 2.0;

fn cam(id: &str) -> ColorSpace {
    ColorSpace::from_preset(id, SignalRange::Legal).unwrap()
}

fn show(label: &str, s: &DeStats) {
    println!("{label:<58} mean {:.3}  p95 {:.3}  p99 {:.3}  max {:.3}  (n={})", s.mean, s.p95, s.p99, s.max, s.n);
}

fn truth(look: Look, lin: &[Vec3]) -> Vec<Vec3> {
    lin.iter().map(|p| look.apply(*p)).collect()
}

/// What the camera actually recorded, back in scene-linear (so quantisation is part of the scene).
fn as_recorded(signal: &[Vec3], space: ColorSpace) -> Vec<Vec3> {
    let c = WorkingConverter::new(space);
    signal.iter().map(|p| c.to_linear_ap1(*p)).collect()
}

#[test]
fn recovers_known_looks_same_camera() {
    let display = ColorSpace::rec709();
    let space = cam("slog3-sgamut3cine");
    for look in ALL_LOOKS {
        let ref_src = encode_camera(&scene_ap1(Scene::General, 150_000, 1), space, 10, 0.0, 1);
        let ref_graded: Vec<Vec3> = truth(look, &as_recorded(&ref_src, space)).iter().map(|p| p.map(|v| quantise(v, 10))).collect();
        let (model, report) = fit_paired(&ref_src, space, &ref_graded, display, &FitOptions::default());
        // New footage, same camera, different pixels.
        let tgt = encode_camera(&scene_ap1(Scene::General, 60_000, 99), space, 10, 0.0, 2);
        let conv = WorkingConverter::new(space);
        let got: Vec<Vec3> = tgt.iter().map(|p| model.apply_clip(&conv, *p, [1.0; 3])).collect();
        let want = truth(look, &as_recorded(&tgt, space));
        let s = compare_display(&got, &want, display);
        show(&format!("paired / {} / S-Log3 -> S-Log3", look.name()), &s);
        show("   reported hold-out", &report.holdout);
        assert!(s.mean < MEAN_MAX && s.p99 < P99_MAX, "{}: {s:?}", look.name());
        // The tool's own estimate must be honest: close to the real error.
        assert!((report.holdout.mean - s.mean).abs() < 0.25, "hold-out {:?} vs real {:?}", report.holdout, s);
    }
}

#[test]
fn recovered_look_transfers_to_other_cameras() {
    let display = ColorSpace::rec709();
    let ref_space = cam("slog3-sgamut3cine");
    let look = Look::TealOrange;
    let ref_src = encode_camera(&scene_ap1(Scene::General, 150_000, 3), ref_space, 10, 0.0, 3);
    let ref_graded: Vec<Vec3> = truth(look, &as_recorded(&ref_src, ref_space)).iter().map(|p| p.map(|v| quantise(v, 10))).collect();
    let (model, _) = fit_paired(&ref_src, ref_space, &ref_graded, display, &FitOptions::default());
    for id in ["vlog-vgamut", "clog3-cinema", "logc4-awg4", "log3g10-rwg", "bmdfilm5-wg", "nlog", "flog2-fgamut", "logc3-awg3", "clog2-cinema"] {
        let space = cam(id);
        let tgt = encode_camera(&scene_ap1(Scene::General, 40_000, 7), space, 10, 0.0, 4);
        let want = truth(look, &as_recorded(&tgt, space));
        // Through the exported 65-point .cube, exactly as an editor would apply it.
        let cube = Lut3D::parse_cube(&model.bake(space, [1.0; 3], 65).to_cube_string()).unwrap();
        let got: Vec<Vec3> = tgt.iter().map(|p| cube.apply(*p)).collect();
        let s = compare_display(&got, &want, display);
        show(&format!("paired / teal-orange / S-Log3 ref -> {id} via .cube"), &s);
        assert!(s.mean < MEAN_MAX && s.p99 < P99_MAX, "{id}: {s:?}");
    }
}

#[test]
fn colorchecker_accuracy() {
    let display = ColorSpace::rec709();
    let space = cam("slog3-sgamut3cine");
    for look in ALL_LOOKS {
        let ref_src = encode_camera(&scene_ap1(Scene::General, 150_000, 5), space, 10, 0.0, 5);
        let ref_graded: Vec<Vec3> = truth(look, &as_recorded(&ref_src, space)).iter().map(|p| p.map(|v| quantise(v, 10))).collect();
        let (model, _) = fit_paired(&ref_src, space, &ref_graded, display, &FitOptions::default());
        // A chart shot on a different camera at three exposures.
        let tspace = cam("vlog-vgamut");
        let mut chart = Vec::new();
        for stops in [-2.0, 0.0, 1.5] {
            chart.extend(colorchecker_ap1(stops));
        }
        let rec = encode_camera(&chart, tspace, 10, 0.0, 6);
        let cube = model.bake(tspace, [1.0; 3], 65);
        let got: Vec<Vec3> = rec.iter().map(|p| cube.apply(*p)).collect();
        let want = truth(look, &as_recorded(&rec, tspace));
        let s = compare_display(&got, &want, display);
        show(&format!("ColorChecker x3 exposures / {}", look.name()), &s);
        assert!(s.mean < MEAN_MAX && s.max < P99_MAX, "{}: {s:?}", look.name());
    }
}

#[test]
fn recovers_a_real_cube_lut() {
    // The grade is a 33-point .cube applied by tetrahedral interpolation to S-Log3,
    // the way an editor applies a creative LUT.
    let display = ColorSpace::rec709();
    let space = cam("slog3-sgamut3cine");
    let conv = WorkingConverter::new(space);
    let known = Lut3D::from_fn(33, |p| Look::WarmFade.apply(conv.to_linear_ap1(p)));
    let ref_src = encode_camera(&scene_ap1(Scene::General, 150_000, 11), space, 10, 0.0, 11);
    let ref_graded: Vec<Vec3> = ref_src.iter().map(|p| known.apply(*p).map(|v| quantise(v.clamp(0.0, 1.0), 10))).collect();
    let (model, report) = fit_paired(&ref_src, space, &ref_graded, display, &FitOptions::default());
    let tgt = encode_camera(&scene_ap1(Scene::General, 60_000, 12), space, 10, 0.0, 12);
    let cube = model.bake(space, [1.0; 3], 65);
    let got: Vec<Vec3> = tgt.iter().map(|p| cube.apply(*p)).collect();
    let want: Vec<Vec3> = tgt.iter().map(|p| known.apply(*p).map(|v| v.clamp(0.0, 1.0))).collect();
    let s = compare_display(&got, &want, display);
    show("known 33-pt .cube recovered and re-exported", &s);
    show("   reported hold-out", &report.holdout);
    assert!(s.mean < MEAN_MAX && s.p99 < P99_MAX, "{s:?}");
    let _ = working_to_lin;
}

#[test]
fn survives_8_bit_noisy_reference() {
    // 8-bit graded reference with noise, as from a compressed delivery file.
    let display = ColorSpace::rec709();
    let space = cam("slog3-sgamut3cine");
    let look = Look::TealOrange;
    let clean = scene_ap1(Scene::General, 200_000, 21);
    let ref_src = encode_camera(&clean, space, 10, 0.004, 21);
    let mut rng = Rng(5);
    let ref_graded: Vec<Vec3> =
        truth(look, &as_recorded(&ref_src, space)).iter().map(|p| p.map(|v| quantise((v + 0.006 * rng.normal()).clamp(0.0, 1.0), 8))).collect();
    let (model, report) = fit_paired(&ref_src, space, &ref_graded, display, &FitOptions::default());
    let tgt = encode_camera(&scene_ap1(Scene::General, 60_000, 22), space, 10, 0.0, 22);
    let conv = WorkingConverter::new(space);
    let got: Vec<Vec3> = tgt.iter().map(|p| model.apply_clip(&conv, *p, [1.0; 3])).collect();
    let want = truth(look, &as_recorded(&tgt, space));
    let s = compare_display(&got, &want, display);
    show("paired / 8-bit noisy reference", &s);
    show("   reported hold-out (includes the noise itself)", &report.holdout);
    assert!(s.mean < MEAN_MAX && s.p99 < P99_MAX, "{s:?}");
}
