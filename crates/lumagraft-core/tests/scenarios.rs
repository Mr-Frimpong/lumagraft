//! Scenario tests: the situations editors actually meet. Cameras and log
//! formats, day / night / mixed light, skin tones, a video or a still as the
//! look, extreme looks, wrongly exposed footage, and each editor's LUT format.
//!
//! Paired rows (the look's clip before and after grading is known) are held to
//! the accuracy target, mean ΔE2000 < 1.0 and p99 < 2.0. Rows where only the
//! graded look is known are estimates: they are reported as measured, with a
//! loose bound that only catches regressions.
//!
//! `LUMAGRAFT_WRITE_DOCS=1 cargo test --release --test scenarios -- --nocapture`
//! rewrites docs/SCENARIOS.md from the numbers measured here.

use lumagraft_core::colorspace::{ColorSpace, LabConverter, SignalRange, WorkingConverter, PRESETS};
use lumagraft_core::fit::FitOptions;
use lumagraft_core::lab::{de_stats, delta_e_2000, DeStats};
use lumagraft_core::lookmatch::{fit_reference_only, skin_weight, NeutralRender, RefOnlyOptions, TransferMethod};
use lumagraft_core::lut::Lut3D;
use lumagraft_core::matcher::{compare_display, fit_paired, LookModel};
use lumagraft_core::math::Vec3;
use lumagraft_core::normalize::{match_gains, scene_stats, NormalizeOptions};
use lumagraft_core::synth::*;

const MEAN: f64 = 1.0;
const P99: f64 = 2.0;

fn cam(id: &str) -> ColorSpace {
    ColorSpace::from_preset(id, SignalRange::Legal).unwrap()
}
fn grade(look: Look, signal: &[Vec3], space: ColorSpace) -> Vec<Vec3> {
    let c = WorkingConverter::new(space);
    signal.iter().map(|p| look.apply(c.to_linear_ap1(*p))).collect()
}
fn q(v: Vec<Vec3>, bits: u32) -> Vec<Vec3> {
    v.into_iter().map(|p| p.map(|c| quantise(c.clamp(0.0, 1.0), bits))).collect()
}
fn scale(v: &[Vec3], g: Vec3) -> Vec<Vec3> {
    v.iter().map(|p| [p[0] * g[0], p[1] * g[1], p[2] * g[2]]).collect()
}

/// Scene-linear content for each lighting / subject scenario.
fn scene(name: &str, n: usize, seed: u64) -> Vec<Vec3> {
    match name {
        "day exterior" => scene_ap1(Scene::DayExterior, n, seed),
        "warm interior" => scene_ap1(Scene::WarmInterior, n, seed),
        // Night street: everything 3 stops down, a few bright practicals.
        "night, low light" => {
            let mut rng = Rng(seed ^ 9);
            scene_ap1(Scene::General, n, seed)
                .into_iter()
                .map(|p| {
                    let g = if rng.uniform() < 0.03 { 2.0 } else { 0.125 };
                    [p[0] * g * 1.1, p[1] * g, p[2] * g * 0.85]
                })
                .collect()
        }
        // Tungsten practicals and daylight from a window in the same frame.
        "mixed tungsten + daylight" => {
            let mut rng = Rng(seed ^ 5);
            scene_ap1(Scene::General, n, seed)
                .into_iter()
                .map(|p| if rng.uniform() < 0.5 { [p[0] * 1.35, p[1], p[2] * 0.62] } else { [p[0] * 0.86, p[1], p[2] * 1.22] })
                .collect()
        }
        _ => scene_ap1(Scene::General, n, seed),
    }
}

/// Faces: mostly one skin tone under varied light, the rest a normal scene.
fn skin_scene(tone: &str, n: usize, seed: u64) -> Vec<Vec3> {
    let cc = colorchecker_ap1(0.0);
    let (dark, light) = (cc[0], cc[1]);
    let base = match tone {
        "light skin" => light,
        "dark skin" => [dark[0] * 0.75, dark[1] * 0.75, dark[2] * 0.75],
        _ => [(dark[0] + light[0]) * 0.5, (dark[1] + light[1]) * 0.5, (dark[2] + light[2]) * 0.5],
    };
    let mut rng = Rng(seed);
    let rest = scene_ap1(Scene::General, n, seed + 1);
    rest.into_iter()
        .map(|p| {
            if rng.uniform() < 0.6 {
                let g = 2f64.powf(rng.normal() * 0.9);
                let t = 1.0 + 0.05 * rng.normal();
                [base[0] * g * t, base[1] * g, base[2] * g / t]
            } else {
                p
            }
        })
        .collect()
}

struct Row {
    group: &'static str,
    case: String,
    how: &'static str,
    s: DeStats,
    pass: Option<bool>,
}

struct Report(Vec<Row>);

impl Report {
    fn judged(&mut self, group: &'static str, case: String, how: &'static str, s: DeStats) {
        let pass = s.mean < MEAN && s.p99 < P99;
        println!("{group:<34} {case:<52} {how:<26} mean {:>5.2} p99 {:>5.2} {}", s.mean, s.p99, if pass { "PASS" } else { "FAIL" });
        self.0.push(Row { group, case, how, s, pass: Some(pass) });
    }
    fn measured(&mut self, group: &'static str, case: String, how: &'static str, s: DeStats, bound: f64) {
        println!("{group:<34} {case:<52} {how:<26} mean {:>5.2} p99 {:>5.2} (estimate)", s.mean, s.p99);
        if std::env::var_os("LUMAGRAFT_NO_BOUNDS").is_none() { assert!(s.mean < bound, "{group} / {case} / {how}: mean {:.2} above the regression bound {bound}", s.mean); }
        self.0.push(Row { group, case, how, s, pass: None });
    }
}

/// Paired model for each look: the look's clip, S-Log3, before and after grading (10-bit).
fn paired_models(looks: &[Look]) -> Vec<(Look, LookModel)> {
    let rs = cam("slog3-sgamut3cine");
    let src = encode_camera(&scene_ap1(Scene::General, 150_000, 1), rs, 10, 0.0, 1);
    looks
        .iter()
        .map(|l| {
            let (m, _) = fit_paired(&src, rs, &q(grade(*l, &src, rs), 10), ColorSpace::rec709(), &FitOptions::default());
            (*l, m)
        })
        .collect()
}

/// Through the exported .cube, as an editor applies it.
fn via_cube(model: &LookModel, space: ColorSpace, gains: Vec3, size: usize, tgt: &[Vec3]) -> Vec<Vec3> {
    let lut = Lut3D::parse_cube(&model.bake(space, gains, size).to_cube_string()).unwrap();
    tgt.iter().map(|p| lut.apply(*p)).collect()
}

/// The match as Resolve's editable node tree: LUTs through .cube text, CDL values
/// through the 6-decimal text the bridge passes to SetCDL.
fn via_nodes(model: &LookModel, space: ColorSpace, gains: Vec3, tgt: &[Vec3]) -> Vec<Vec3> {
    use lumagraft_core::nodes::{Cdl, NodeGrade};
    let mut g = NodeGrade::build(model, space, gains, 65);
    let rt = |l: &Lut3D| Lut3D::parse_cube(&l.to_cube_string()).unwrap();
    let cdl = |c: &Cdl| {
        let (sl, of, pw, sat) = c.resolve_fields();
        let v = |t: &str| -> Vec3 {
            let n: Vec<f64> = t.split(' ').map(|x| x.parse().unwrap()).collect();
            [n[0], n[1], n[2]]
        };
        Cdl { slope: v(&sl), offset: v(&of), power: v(&pw), sat: format!("{sat:.6}").parse().unwrap() }
    };
    g = NodeGrade { cst: rt(&g.cst), balance: cdl(&g.balance), contrast: cdl(&g.contrast), look: rt(&g.look), output: rt(&g.output) };
    tgt.iter().map(|p| g.apply(*p)).collect()
}

fn ref_only(look: Look, reference_lin: &[Vec3], ref_bits: u32, tgt: &[Vec3], tspace: ColorSpace) -> DeStats {
    let got = ref_only_with(look, reference_lin, ref_bits, tgt, tspace, [1.0; 3]);
    compare_display(&got, &grade(look, tgt, tspace), ColorSpace::rec709())
}

/// Matched from the graded look alone, with exposure / white-balance gains on the footage.
fn ref_only_with(look: Look, reference_lin: &[Vec3], ref_bits: u32, tgt: &[Vec3], tspace: ColorSpace, gains: Vec3) -> Vec<Vec3> {
    let rs = cam("slog3-sgamut3cine");
    let reference = q(grade(look, &encode_camera(reference_lin, rs, 10, 0.0, 1), rs), ref_bits);
    let (model, _) = fit_reference_only(tgt, tspace, gains, &reference, ColorSpace::rec709(), &RefOnlyOptions::default(), TransferMethod::Auto);
    let conv = WorkingConverter::new(tspace);
    tgt.iter().map(|p| model.apply_clip(&conv, *p, gains)).collect()
}

/// A frame grab: one image's worth of pixels, 8-bit.
fn still(seed: u64) -> Vec<Vec3> {
    scene_image(Scene::General, 480, 270, seed)
}

#[test]
fn scenarios() {
    let display = ColorSpace::rec709();
    let mut r = Report(Vec::new());
    let everyday = paired_models(&ALL_LOOKS);
    let extreme = paired_models(&EXTREME_LOOKS);
    let teal = &everyday[1].1;
    let vlog = cam("vlog-vgamut");

    // 1. Every camera and log format, through the 65-point .cube.
    for p in PRESETS.iter().filter(|p| !p.curve.is_display()) {
        let space = cam(p.id);
        let tgt = encode_camera(&scene_ap1(Scene::General, 40_000, 7), space, 10, 0.0, 4);
        let s = compare_display(&via_cube(teal, space, [1.0; 3], 65, &tgt), &grade(Look::TealOrange, &tgt, space), display);
        r.judged("Cameras and log formats", format!("{} {}", p.maker, p.label), "look clip known, .cube", s);
    }

    // 2. Lighting of your footage (look from a daylight clip).
    for light in ["day exterior", "warm interior", "night, low light", "mixed tungsten + daylight"] {
        let noise = if light.starts_with("night") { 0.006 } else { 0.0 };
        let tgt = encode_camera(&scene(light, 40_000, 11), vlog, 10, noise, 6);
        let want = grade(Look::TealOrange, &tgt, vlog);
        let s = compare_display(&via_cube(teal, vlog, [1.0; 3], 65, &tgt), &want, display);
        r.judged("Lighting of your footage", light.to_string(), "look clip known, .cube", s);
        let s = ref_only(Look::TealOrange, &scene_ap1(Scene::General, 60_000, 31), 10, &tgt, vlog);
        r.measured("Lighting of your footage", light.to_string(), "graded video only", s, 6.0);
        let s = ref_only(Look::TealOrange, &still(3), 8, &tgt, vlog);
        r.measured("Lighting of your footage", light.to_string(), "graded still only", s, 8.5);
    }

    // 3. Skin tones, judged on the skin pixels.
    let labc = LabConverter::new(display);
    let neutral = NeutralRender::new(display);
    for tone in ["light skin", "medium skin", "dark skin"] {
        let lin = skin_scene(tone, 40_000, 21);
        let tgt = encode_camera(&lin, vlog, 10, 0.0, 8);
        let is_skin: Vec<bool> = lin.iter().map(|p| skin_weight(labc.lab(neutral.render_linear(*p))) > 0.5).collect();
        let want = grade(Look::TealOrange, &tgt, vlog);
        let skin_de = |got: &[Vec3]| de_stats(got.iter().zip(&want).zip(&is_skin).filter(|(_, s)| **s).map(|((a, b), _)| delta_e_2000(labc.lab(*a), labc.lab(*b))).collect());
        r.judged("Skin tones (skin pixels only)", tone.to_string(), "look clip known, .cube", skin_de(&via_cube(teal, vlog, [1.0; 3], 65, &tgt)));
        let rs = cam("slog3-sgamut3cine");
        let reference = q(grade(Look::TealOrange, &encode_camera(&skin_scene("medium skin", 60_000, 5), rs, 10, 0.0, 1), rs), 10);
        let (m, _) = fit_reference_only(&tgt, vlog, [1.0; 3], &reference, display, &RefOnlyOptions::default(), TransferMethod::Auto);
        let got: Vec<Vec3> = tgt.iter().map(|p| m.apply_clip(&WorkingConverter::new(vlog), *p, [1.0; 3])).collect();
        r.measured("Skin tones (skin pixels only)", tone.to_string(), "graded video only", skin_de(&got), 6.0);
    }

    // 4. What the look comes from, for every look including extreme ones.
    for (look, model) in everyday.iter().chain(extreme.iter()) {
        let tgt = encode_camera(&scene_ap1(Scene::General, 40_000, 99), vlog, 10, 0.0, 2);
        let want = grade(*look, &tgt, vlog);
        let s = compare_display(&via_cube(model, vlog, [1.0; 3], 65, &tgt), &want, display);
        let kind = if EXTREME_LOOKS.contains(look) { "Extreme looks" } else { "Everyday looks" };
        // Bounds: about 1.5x what was measured on 2026-12-10, to catch regressions.
        let (b_sim, b_other, b_still) = if EXTREME_LOOKS.contains(look) { (21.0, 24.0, 21.0) } else { (3.0, 6.5, 8.5) };
        r.judged(kind, look.name().to_string(), "look clip known, .cube", s);
        r.judged(kind, look.name().to_string(), "look clip known, Resolve editable nodes", compare_display(&via_nodes(model, vlog, [1.0; 3], &tgt), &want, display));
        // Look dialled back to 75 %: the exports must carry exactly what the preview shows.
        let mut softer = model.clone();
        softer.strength = 0.75;
        let conv = WorkingConverter::new(vlog);
        let shown: Vec<Vec3> = tgt.iter().map(|p| softer.apply_clip(&conv, *p, [1.0; 3])).collect();
        r.judged(kind, look.name().to_string(), "look at 75 %, .cube vs preview", compare_display(&via_cube(&softer, vlog, [1.0; 3], 65, &tgt), &shown, display));
        r.judged(kind, look.name().to_string(), "look at 75 %, Resolve nodes vs preview", compare_display(&via_nodes(&softer, vlog, [1.0; 3], &tgt), &shown, display));
        let s = ref_only(*look, &scene_ap1(Scene::General, 60_000, 31), 10, &tgt, vlog);
        r.measured(kind, look.name().to_string(), "graded video, similar scene", s, b_sim);
        let day = encode_camera(&scene_ap1(Scene::DayExterior, 40_000, 98), vlog, 10, 0.0, 3);
        let s = ref_only(*look, &scene_ap1(Scene::WarmInterior, 60_000, 32), 10, &day, vlog);
        r.measured(kind, look.name().to_string(), "graded video, other scene", s, b_other);
        let s = ref_only(*look, &still(4), 8, &tgt, vlog);
        r.measured(kind, look.name().to_string(), "graded still only", s, b_still);
    }

    // 5. Footage shot too dark / too bright / with the wrong white balance.
    let rs = cam("slog3-sgamut3cine");
    let ref_src = encode_camera(&scene_ap1(Scene::General, 150_000, 41), rs, 10, 0.0, 1);
    let rstats = scene_stats(&ref_src.iter().map(|p| WorkingConverter::new(rs).to_linear_ap1(*p)).collect::<Vec<_>>(), 30.0);
    for (label, g) in [("1.5 stops under, tungsten cast", [0.35 * 1.25, 0.35, 0.35 * 0.78]), ("1 stop over, daylight cast", [2.0 * 0.85, 2.0, 2.0 * 1.2]), ("correct", [1.0, 1.0, 1.0])] {
        let truth = scene_ap1(Scene::General, 40_000, 42);
        let tgt = encode_camera(&scale(&truth, g), vlog, 10, 0.0, 2);
        let tc = WorkingConverter::new(vlog);
        let ts = scene_stats(&tgt.iter().map(|p| tc.to_linear_ap1(*p)).collect::<Vec<_>>(), 30.0);
        let n = match_gains(&ts, &rstats, &NormalizeOptions::default());
        let want: Vec<Vec3> = truth.iter().map(|p| Look::TealOrange.apply(*p)).collect();
        let s = compare_display(&via_cube(teal, vlog, n.gains, 65, &tgt), &want, display);
        r.judged("Exposure and white balance fixed", label.to_string(), "look clip known, .cube", s);
        // Resolve node tree: the same grade as a balance LUT, then the look LUT.
        let bal = Lut3D::parse_cube(&lumagraft_core::shotmatch::balance_lut(vlog, vlog, n.gains, 65).to_cube_string()).unwrap();
        let look = Lut3D::parse_cube(&teal.bake(vlog, [1.0; 3], 65).to_cube_string()).unwrap();
        let got: Vec<Vec3> = tgt.iter().map(|p| look.apply(bal.apply(*p))).collect();
        r.judged("Exposure and white balance fixed", label.to_string(), "Resolve node tree, 2 LUTs", compare_display(&got, &want, display));
        r.judged("Exposure and white balance fixed", label.to_string(), "Resolve editable nodes", compare_display(&via_nodes(teal, vlog, n.gains, &tgt), &want, display));
        // Graded look only. Without a fix the footage keeps its exposure and cast;
        // with the person's fix (something grey picked, exposure set) it gets them
        // corrected first. The pick is simulated as an 18% grey card in the scene.
        for (how, lin, bits, seed) in [("graded video", scene_ap1(Scene::General, 60_000, 31), 10, 0u64), ("graded still", still(4), 8, 1)] {
            let _ = seed;
            let got = ref_only_with(Look::TealOrange, &lin, bits, &tgt, vlog, [1.0; 3]);
            r.measured("Exposure and white balance fixed", label.to_string(), format!("{how}, no fix").leak(), compare_display(&got, &want, display), 25.0);
            let grey = [0.18 * g[0], 0.18 * g[1], 0.18 * g[2]];
            let fix = lumagraft_core::normalize::gains_from_fix(Some(grey), -g[1].log2());
            let got = ref_only_with(Look::TealOrange, &lin, bits, &tgt, vlog, fix.gains);
            r.measured("Exposure and white balance fixed", label.to_string(), format!("{how}, grey picked + exposure set").leak(), compare_display(&got, &want, display), 8.0);
        }
    }

    // 6. Each editor's file: Resolve and Premiere get 65-point, CapCut 33-point.
    for (look, model) in [&everyday[1], &everyday[3], &extreme[2]] {
        let tgt = encode_camera(&scene_ap1(Scene::General, 40_000, 55), vlog, 10, 0.0, 9);
        let want = grade(*look, &tgt, vlog);
        for (editor, size) in [("DaVinci Resolve (.cube 65)", 65), ("Premiere Pro (.cube 65)", 65), ("CapCut (.cube 33)", 33)] {
            let s = compare_display(&via_cube(model, vlog, [1.0; 3], size, &tgt), &want, display);
            r.judged("Each editor's LUT", format!("{} look", look.name()), editor, s);
        }
    }

    if std::env::var_os("LUMAGRAFT_WRITE_DOCS").is_some() {
        let mut md = String::from("# Scenario results\n\nGenerated by `crates/lumagraft-core/tests/scenarios.rs` (`LUMAGRAFT_WRITE_DOCS=1 cargo test --release --test scenarios`). Synthetic footage with known answers; no real camera files.\n\nΔE2000 between Lumagraft's result and the true look on your footage. **Look clip known** = the look's clip is given before and after grading (exact mode), held to mean < 1.0 and p99 < 2.0. **Graded video / still only** = only the graded look is given, an estimate: reported as measured.\n");
        let mut group = "";
        for row in &r.0 {
            if row.group != group {
                group = row.group;
                md += &format!("\n## {group}\n\n| Case | From | Mean ΔE | 99th pct | Result |\n|---|---|---:|---:|---|\n");
            }
            let res = match row.pass { Some(true) => "pass", Some(false) => "**fail**", None => "estimate" };
            md += &format!("| {} | {} | {:.2} | {:.2} | {} |\n", row.case, row.how, row.s.mean, row.s.p99, res);
        }
        std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/SCENARIOS.md"), md).unwrap();
    }
    let failed: Vec<String> = r.0.iter().filter(|x| x.pass == Some(false)).map(|x| format!("{} / {} / {}", x.group, x.case, x.how)).collect();
    assert!(failed.is_empty(), "exact-mode scenarios outside the target:\n{}", failed.join("\n"));
}
