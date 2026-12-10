//! Reference-only matching and normalisation. These are estimates; the numbers
//! printed here are published as measured, with loose regression bounds, and are
//! NOT held to the paired-mode thresholds.

use lumagraft_core::colorspace::{ColorSpace, SignalRange, WorkingConverter};
use lumagraft_core::fit::FitOptions;
use lumagraft_core::lab::DeStats;
use lumagraft_core::lookmatch::*;
use lumagraft_core::matcher::{compare_display, fit_paired};
use lumagraft_core::math::Vec3;
use lumagraft_core::normalize::*;
use lumagraft_core::synth::*;

fn cam(id: &str) -> ColorSpace {
    ColorSpace::from_preset(id, SignalRange::Legal).unwrap()
}
fn show(label: &str, s: &DeStats) {
    println!("{label:<62} mean {:.2}  median {:.2}  p95 {:.2}  p99 {:.2}", s.mean, s.median, s.p95, s.p99);
}
fn graded(look: Look, signal: &[Vec3], space: ColorSpace) -> Vec<Vec3> {
    let c = WorkingConverter::new(space);
    signal.iter().map(|p| look.apply(c.to_linear_ap1(*p))).collect()
}

fn run(look: Look, ref_scene: Scene, tgt_scene: Scene, method: TransferMethod) -> DeStats {
    let display = ColorSpace::rec709();
    let rspace = cam("slog3-sgamut3cine");
    let tspace = cam("vlog-vgamut");
    let reference = graded(look, &encode_camera(&scene_ap1(ref_scene, 120_000, 31), rspace, 10, 0.0, 1), rspace);
    let tgt = encode_camera(&scene_ap1(tgt_scene, 120_000, 77), tspace, 10, 0.0, 2);
    let (model, _) = fit_reference_only(&tgt, tspace, [1.0; 3], &reference, display, &RefOnlyOptions::default(), method);
    let conv = WorkingConverter::new(tspace);
    let got: Vec<Vec3> = tgt.iter().map(|p| model.apply_clip(&conv, *p, [1.0; 3])).collect();
    compare_display(&got, &graded(look, &tgt, tspace), display)
}

#[test]
fn similar_scenes_beat_the_reinhard_baseline() {
    for look in ALL_LOOKS {
        let ot = run(look, Scene::General, Scene::General, TransferMethod::OptimalTransport);
        let rh = run(look, Scene::General, Scene::General, TransferMethod::Reinhard);
        show(&format!("reference-only / {} / similar scenes / transport", look.name()), &ot);
        show(&format!("reference-only / {} / similar scenes / Reinhard", look.name()), &rh);
        assert!(ot.mean < rh.mean, "{}: transport {:.2} should beat Reinhard {:.2}", look.name(), ot.mean, rh.mean);
        assert!(ot.mean < 3.0, "{}: regression bound, mean {:.2}", look.name(), ot.mean);
    }
}

#[test]
fn different_scenes_are_reported_not_promised() {
    for (a, b) in [(Scene::WarmInterior, Scene::DayExterior), (Scene::DayExterior, Scene::WarmInterior), (Scene::General, Scene::WarmInterior)] {
        let s = run(Look::TealOrange, a, b, TransferMethod::OptimalTransport);
        show(&format!("reference-only / teal-orange / {a:?} ref -> {b:?} target / transport"), &s);
        let auto = run(Look::TealOrange, a, b, TransferMethod::Auto);
        show(&format!("reference-only / teal-orange / {a:?} ref -> {b:?} target / auto"), &auto);
        // Full transport copies the other scene's colours (measured 14-33); the
        // automatic choice copies only the grade (measured 2.9-3.9).
        assert!(auto.mean < 5.0 && auto.mean < s.mean / 3.0, "auto {:.2} vs transport {:.2}", auto.mean, s.mean);
    }
}

#[test]
fn auto_keeps_full_transport_for_alike_scenes() {
    for look in ALL_LOOKS {
        let ot = run(look, Scene::General, Scene::General, TransferMethod::OptimalTransport);
        let auto = run(look, Scene::General, Scene::General, TransferMethod::Auto);
        assert!((auto.mean - ot.mean).abs() < 0.05, "{}: auto {:.2} transport {:.2}", look.name(), auto.mean, ot.mean);
    }
}

#[test]
fn skin_weight_selects_skin_patches() {
    let display = ColorSpace::rec709();
    let labc = lumagraft_core::colorspace::LabConverter::new(display);
    let render = NeutralRender::new(display);
    let cc = colorchecker_ap1(0.0);
    let w: Vec<f64> = cc.iter().map(|p| skin_weight(labc.lab(render.render_linear(*p)))).collect();
    assert!(w[0] > 0.5 && w[1] > 0.5, "dark skin {:.2}, light skin {:.2}", w[0], w[1]);
    for i in [2, 3, 4, 5, 7, 9, 12, 13, 17, 18, 19, 20, 21, 22, 23] {
        assert!(w[i] < 0.2, "{} wrongly treated as skin ({:.2})", COLORCHECKER_NAMES[i], w[i]);
    }
}

#[test]
fn normalisation_recovers_exposure_and_white_balance() {
    // Same kind of scene; the target is 1.3 stops under and has a warm cast.
    let display = ColorSpace::rec709();
    let rspace = cam("slog3-sgamut3cine");
    let tspace = cam("clog3-cinema");
    let look = Look::TealOrange;
    let ref_lin = scene_ap1(Scene::General, 150_000, 41);
    let cast = [1.22, 1.0, 0.80];
    let under = 2f64.powf(-1.3);
    let tgt_true = scene_ap1(Scene::General, 80_000, 42);
    let tgt_shot: Vec<Vec3> = tgt_true.iter().map(|p| [p[0] * under * cast[0], p[1] * under, p[2] * under * cast[2]]).collect();
    let ref_src = encode_camera(&ref_lin, rspace, 10, 0.0, 1);
    let tgt = encode_camera(&tgt_shot, tspace, 10, 0.0, 2);

    let rc = WorkingConverter::new(rspace);
    let tc = WorkingConverter::new(tspace);
    let rs = scene_stats(&ref_src.iter().map(|p| rc.to_linear_ap1(*p)).collect::<Vec<_>>(), 30.0);
    let ts = scene_stats(&tgt.iter().map(|p| tc.to_linear_ap1(*p)).collect::<Vec<_>>(), 30.0);
    let norm = match_gains(&ts, &rs, &NormalizeOptions::default());
    println!("exposure {:+.2} stops (true +1.30), wb gains R {:.3} B {:.3} (true {:.3}, {:.3})", norm.exposure_stops, norm.wb[0], norm.wb[2], 1.0 / cast[0], 1.0 / cast[2]);
    assert!((norm.exposure_stops - 1.3).abs() < 0.05);
    assert!((norm.wb[0] * cast[0] - 1.0).abs() < 0.05 && (norm.wb[2] * cast[2] - 1.0).abs() < 0.05);

    // With normalisation, the copied look lands close to grading the correctly shot scene.
    let ref_graded = graded(look, &ref_src, rspace);
    let (model, _) = fit_paired(&ref_src, rspace, &ref_graded, display, &FitOptions::default());
    let want: Vec<Vec3> = tgt_true.iter().map(|p| look.apply(*p)).collect();
    let with: Vec<Vec3> = tgt.iter().map(|p| model.apply_clip(&tc, *p, norm.gains)).collect();
    let without: Vec<Vec3> = tgt.iter().map(|p| model.apply_clip(&tc, *p, [1.0; 3])).collect();
    let a = compare_display(&with, &want, display);
    let b = compare_display(&without, &want, display);
    show("paired + normalisation vs correctly shot target", &a);
    show("paired, no normalisation (lighting error copied)", &b);
    assert!(a.mean < 1.0 && a.mean < b.mean / 4.0);
}
