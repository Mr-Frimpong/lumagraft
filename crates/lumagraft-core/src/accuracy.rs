//! The published accuracy suite. `lumagraft selftest` runs it on the user's own
//! machine and `docs/ACCURACY.md` is generated from it, so the numbers in the
//! documentation are whatever this code actually measures.

use crate::colorspace::{ColorSpace, SignalRange, WorkingConverter, PRESETS};
use crate::fit::FitOptions;
use crate::lab::DeStats;
use crate::lookmatch::{fit_reference_only, RefOnlyOptions, TransferMethod};
use crate::lut::Lut3D;
use crate::matcher::{compare_display, fit_paired};
use crate::math::Vec3;
use crate::session::{THRESHOLD_MEAN, THRESHOLD_P99};
use crate::synth::*;

pub struct Row {
    pub group: &'static str,
    pub case: String,
    pub stats: DeStats,
    /// `Some(pass)` when the published thresholds apply, `None` for report-only rows.
    pub pass: Option<bool>,
}

fn cam(id: &str) -> ColorSpace {
    ColorSpace::from_preset(id, SignalRange::Legal).unwrap()
}

fn grade(look: Look, signal: &[Vec3], space: ColorSpace) -> Vec<Vec3> {
    let c = WorkingConverter::new(space);
    signal.iter().map(|p| look.apply(c.to_linear_ap1(*p))).collect()
}

fn q10(v: Vec<Vec3>) -> Vec<Vec3> {
    v.into_iter().map(|p| p.map(|c| quantise(c, 10))).collect()
}

fn judged(s: &DeStats) -> Option<bool> {
    Some(s.mean < THRESHOLD_MEAN && s.p99 < THRESHOLD_P99)
}

/// Run the whole suite. `progress` is called with each finished row.
pub fn run(mut progress: impl FnMut(&Row)) -> Vec<Row> {
    let display = ColorSpace::rec709();
    let ref_space = cam("slog3-sgamut3cine");
    let mut rows: Vec<Row> = Vec::new();
    let mut push = |rows: &mut Vec<Row>, r: Row| {
        progress(&r);
        rows.push(r);
    };

    // 1. Round trip of each known look; target is new footage from the same camera.
    let ref_src = encode_camera(&scene_ap1(Scene::General, 150_000, 1), ref_space, 10, 0.0, 1);
    let mut models = Vec::new();
    for look in ALL_LOOKS {
        let (model, _) = fit_paired(&ref_src, ref_space, &q10(grade(look, &ref_src, ref_space)), display, &FitOptions::default());
        let tgt = encode_camera(&scene_ap1(Scene::General, 60_000, 99), ref_space, 10, 0.0, 2);
        let lut = model.bake(ref_space, [1.0; 3], 65);
        let got: Vec<Vec3> = tgt.iter().map(|p| lut.apply(*p)).collect();
        let s = compare_display(&got, &grade(look, &tgt, ref_space), display);
        push(&mut rows, Row { group: "Round trip, known look (paired)", case: format!("{} look, S-Log3 footage", look.name()), pass: judged(&s), stats: s });
        models.push((look, model));
    }

    // 2. The same recovered look applied to every supported camera through the exported .cube.
    let (look, model) = &models[1];
    for p in PRESETS.iter().filter(|p| !p.curve.is_display() && p.id != "slog3-sgamut3cine") {
        let space = cam(p.id);
        let tgt = encode_camera(&scene_ap1(Scene::General, 40_000, 7), space, 10, 0.0, 4);
        let lut = Lut3D::parse_cube(&model.bake(space, [1.0; 3], 65).to_cube_string()).unwrap();
        let got: Vec<Vec3> = tgt.iter().map(|q| lut.apply(*q)).collect();
        let s = compare_display(&got, &grade(*look, &tgt, space), display);
        push(&mut rows, Row { group: "Re-targeted to another camera via .cube (paired)", case: format!("S-Log3 reference to {}", p.label), pass: judged(&s), stats: s });
    }

    // 3. ColorChecker at three exposures, shot on a different camera.
    for (look, model) in &models {
        let space = cam("vlog-vgamut");
        let mut chart = Vec::new();
        for stops in [-2.0, 0.0, 1.5] {
            chart.extend(colorchecker_ap1(stops));
        }
        let rec = encode_camera(&chart, space, 10, 0.0, 6);
        let lut = model.bake(space, [1.0; 3], 65);
        let got: Vec<Vec3> = rec.iter().map(|p| lut.apply(*p)).collect();
        let s = compare_display(&got, &grade(*look, &rec, space), display);
        // 72 patches: judge the worst patch against the 99th-percentile threshold.
        let pass = Some(s.mean < THRESHOLD_MEAN && s.max < THRESHOLD_P99);
        push(&mut rows, Row { group: "ColorChecker, 24 patches x 3 exposures (paired)", case: format!("{} look, V-Log chart", look.name()), pass, stats: s });
    }

    // 4. A real 33-point .cube as the unknown grade.
    {
        let conv = WorkingConverter::new(ref_space);
        let known = Lut3D::from_fn(33, |p| Look::WarmFade.apply(conv.to_linear_ap1(p)));
        let graded: Vec<Vec3> = ref_src.iter().map(|p| known.apply(*p).map(|v| quantise(v.clamp(0.0, 1.0), 10))).collect();
        let (model, _) = fit_paired(&ref_src, ref_space, &graded, display, &FitOptions::default());
        let tgt = encode_camera(&scene_ap1(Scene::General, 60_000, 12), ref_space, 10, 0.0, 12);
        let lut = model.bake(ref_space, [1.0; 3], 65);
        let got: Vec<Vec3> = tgt.iter().map(|p| lut.apply(*p)).collect();
        let want: Vec<Vec3> = tgt.iter().map(|p| known.apply(*p).map(|v| v.clamp(0.0, 1.0))).collect();
        let s = compare_display(&got, &want, display);
        push(&mut rows, Row { group: "Round trip, known LUT file (paired)", case: "33-point .cube recovered and re-exported at 65 points".into(), pass: judged(&s), stats: s });
    }

    // 5. Degraded reference: 8-bit with noise.
    {
        let look = Look::TealOrange;
        let src = encode_camera(&scene_ap1(Scene::General, 200_000, 21), ref_space, 10, 0.004, 21);
        let mut rng = Rng(5);
        let graded: Vec<Vec3> = grade(look, &src, ref_space).iter().map(|p| p.map(|v| quantise((v + 0.006 * rng.normal()).clamp(0.0, 1.0), 8))).collect();
        let (model, _) = fit_paired(&src, ref_space, &graded, display, &FitOptions::default());
        let tgt = encode_camera(&scene_ap1(Scene::General, 60_000, 22), ref_space, 10, 0.0, 22);
        let conv = WorkingConverter::new(ref_space);
        let got: Vec<Vec3> = tgt.iter().map(|p| model.apply_clip(&conv, *p, [1.0; 3])).collect();
        let s = compare_display(&got, &grade(look, &tgt, ref_space), display);
        push(&mut rows, Row { group: "Degraded reference (paired)", case: "8-bit graded reference with noise on both frames".into(), pass: judged(&s), stats: s });
    }

    // 6. Image-like footage with limited colour variety, where the target contains
    //    colours the reference never showed. Split by Lumagraft's own coverage flag.
    for (rscene, tscene, label) in [
        (Scene::General, Scene::General, "similar scenes"),
        (Scene::DayExterior, Scene::General, "day exterior reference, mixed target"),
        (Scene::WarmInterior, Scene::DayExterior, "warm interior reference, day exterior target"),
    ] {
        let look = Look::TealOrange;
        let tspace = cam("vlog-vgamut");
        let src = encode_camera(&scene_image(rscene, 640, 360, 15), ref_space, 10, 0.0, 1);
        let (model, _) = fit_paired(&src, ref_space, &q10(grade(look, &src, ref_space)), display, &FitOptions::default());
        let tgt = encode_camera(&scene_image(tscene, 640, 360, 19), tspace, 10, 0.0, 2);
        let conv = WorkingConverter::new(tspace);
        let want = grade(look, &tgt, tspace);
        let mut parts: [(Vec<Vec3>, Vec<Vec3>); 2] = Default::default();
        for (p, w) in tgt.iter().zip(&want) {
            let wk = conv.to_working(*p, [1.0; 3]);
            let k = if model.support_at(wk) >= crate::matcher::COVERED { 0 } else { 1 };
            parts[k].0.push(model.apply_working(wk));
            parts[k].1.push(*w);
        }
        let pct = 100.0 * parts[0].0.len() as f64 / tgt.len() as f64;
        let c = compare_display(&parts[0].0, &parts[0].1, display);
        push(&mut rows, Row { group: "Target with colours the reference lacks (paired)", case: format!("{label}: colours the reference contained ({pct:.0} % of the frame)"), pass: judged(&c), stats: c });
        if !parts[1].0.is_empty() {
            let u = compare_display(&parts[1].0, &parts[1].1, display);
            push(&mut rows, Row { group: "Target with colours the reference lacks (paired)", case: format!("{label}: colours it did not contain ({:.0} %), flagged as weak", 100.0 - pct), pass: None, stats: u });
        }
    }

    // 7. Reference only. Reported as measured; the thresholds do not apply.
    let ref_only = |look: Look, a: Scene, b: Scene| {
        let tspace = cam("vlog-vgamut");
        let reference = grade(look, &encode_camera(&scene_ap1(a, 120_000, 31), ref_space, 10, 0.0, 1), ref_space);
        let tgt = encode_camera(&scene_ap1(b, 120_000, 77), tspace, 10, 0.0, 2);
        let (model, _) = fit_reference_only(&tgt, tspace, [1.0; 3], &reference, display, &RefOnlyOptions::default(), TransferMethod::OptimalTransport);
        let conv = WorkingConverter::new(tspace);
        let got: Vec<Vec3> = tgt.iter().map(|p| model.apply_clip(&conv, *p, [1.0; 3])).collect();
        compare_display(&got, &grade(look, &tgt, tspace), display)
    };
    for look in ALL_LOOKS {
        let s = ref_only(look, Scene::General, Scene::General);
        push(&mut rows, Row { group: "Reference only, similar scenes (estimate)", case: format!("{} look", look.name()), pass: None, stats: s });
    }
    for (a, b, label) in [
        (Scene::General, Scene::WarmInterior, "mixed reference, warm interior target"),
        (Scene::WarmInterior, Scene::DayExterior, "warm interior reference, day exterior target"),
        (Scene::DayExterior, Scene::WarmInterior, "day exterior reference, warm interior target"),
    ] {
        let s = ref_only(Look::TealOrange, a, b);
        push(&mut rows, Row { group: "Reference only, different scenes (estimate)", case: label.into(), pass: None, stats: s });
    }
    rows
}

pub fn markdown(rows: &[Row]) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    let judged: Vec<&Row> = rows.iter().filter(|r| r.pass.is_some()).collect();
    let passed = judged.iter().filter(|r| r.pass == Some(true)).count();
    let _ = writeln!(s, "# Lumagraft accuracy\n");
    let _ = writeln!(s, "Generated by `lumagraft selftest --markdown`. Every number below is measured by that command, on synthetic footage with a known correct answer; run it yourself to reproduce them.\n");
    let _ = writeln!(s, "**Thresholds:** mean ΔE2000 below {THRESHOLD_MEAN:.1} and 99th percentile below {THRESHOLD_P99:.1}. A ΔE2000 of 1 is about the smallest colour difference a person can see side by side.\n");
    let _ = writeln!(s, "**Result:** {passed} of {} threshold tests pass.\n", judged.len());
    let mut group = "";
    for r in rows {
        if r.group != group {
            group = r.group;
            let _ = writeln!(s, "\n## {group}\n\n| Case | Mean | 95th pct | 99th pct | Worst | Result |\n|---|---|---|---|---|---|");
        }
        let res = match r.pass {
            Some(true) => "pass",
            Some(false) => "FAIL",
            None => "reported only",
        };
        let _ = writeln!(s, "| {} | {:.2} | {:.2} | {:.2} | {:.2} | {res} |", r.case, r.stats.mean, r.stats.p95, r.stats.p99, r.stats.max);
    }
    s.push_str(LIMITS);
    s
}

pub const LIMITS: &str = "
## What these numbers do and do not cover

- **Paired mode** (you supply the reference before and after grading) is the mode the thresholds apply to. The grade is recovered from matching pixels, so it can be checked.
- **Reference-only mode** (you supply only the graded reference) is an estimate. Nothing in the graded picture says how it looked before grading, so there is no exact answer to recover. With similar scenes the estimate is close; with very different scenes it copies the reference's overall brightness and palette, and the error against \"the same grade applied to your footage\" is large. Those rows are published as measured and are not held to the thresholds.
- **The thresholds hold for colours the reference contained.** If the target has colours the reference never showed (a blue sky when the reference is a warm interior), nothing in the reference says what the grade does to them. Lumagraft extends the look from the nearest colours it did see, flags those areas as weak in the preview, and reports the share of the frame affected. The rows marked \"flagged as weak\" show how large that error is: typically ΔE 1 to 2 on average, with a 99th percentile up to 8. A reference with more colour variety, or more reference frames, is the fix.
- **A LUT is a global colour transform.** Power windows, masks, tracked or keyed corrections with soft edges, grain, sharpening, glow and noise reduction in the reference cannot be recovered or reproduced. When Lumagraft sees the same input colour mapped to different outputs it says so in the report.
- **Synthetic, not camera, footage.** The suite builds footage from the manufacturers' formulas, so it proves the maths and the export files. It does not prove that a particular camera body follows its published formula, or that an editor's own decoding of a file matches ffmpeg's. Tests on real ColorChecker footage and renders compared across Resolve, Premiere and CapCut still need real clips and those applications.
- **CapCut** gets a 33-point `.cube` to import by hand. It has no plugin API, and applies LUTs at lower precision.
";
