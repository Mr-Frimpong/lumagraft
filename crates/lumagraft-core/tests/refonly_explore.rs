use lumagraft_core::colorspace::{ColorSpace, SignalRange, WorkingConverter};
use lumagraft_core::lookmatch::*;
use lumagraft_core::matcher::compare_display;
use lumagraft_core::math::Vec3;
use lumagraft_core::synth::*;
fn cam(id: &str) -> ColorSpace { ColorSpace::from_preset(id, SignalRange::Legal).unwrap() }
fn graded(look: Look, signal: &[Vec3], space: ColorSpace) -> Vec<Vec3> { let c = WorkingConverter::new(space); signal.iter().map(|p| look.apply(c.to_linear_ap1(*p))).collect() }
#[test]
#[ignore]
fn explore() {
    let display = ColorSpace::rec709();
    let rspace = cam("slog3-sgamut3cine");
    let tspace = cam("vlog-vgamut");
    let cases = [(Scene::General, Scene::General), (Scene::WarmInterior, Scene::WarmInterior), (Scene::DayExterior, Scene::DayExterior), (Scene::WarmInterior, Scene::DayExterior), (Scene::DayExterior, Scene::WarmInterior), (Scene::General, Scene::WarmInterior), (Scene::General, Scene::DayExterior)];
    for look in ALL_LOOKS {
        for (a, b) in cases {
            let reference = graded(look, &encode_camera(&scene_ap1(a, 60_000, 31), rspace, 10, 0.0, 1), rspace);
            let tgt = encode_camera(&scene_ap1(b, 60_000, 77), tspace, 10, 0.0, 2);
            let truth = graded(look, &tgt, tspace);
            let conv = WorkingConverter::new(tspace);
            let mut line = format!("{:<12} {:>13?} -> {:<13?}", look.name(), a, b);
            {
                // scene distance after the content-robust transfer
                let labc = lumagraft_core::colorspace::LabConverter::new(display);
                let render = NeutralRender::new(display);
                let x: Vec<Vec3> = tgt.iter().step_by(10).map(|p| labc.lab(render.render_working(conv.to_working(*p, [1.0; 3])))).collect();
                let r: Vec<Vec3> = reference.iter().step_by(10).map(|p| labc.lab(*p)).collect();
                let na = neutral_axis_transfer(&x, &r, 0.0);
                line += &format!(" d0 {:>5.1} dNA {:>5.1}", distribution_distance(&x, &r), distribution_distance(&na, &r));
            }
            for m in [TransferMethod::OptimalTransport, TransferMethod::NeutralAxis(0.0), TransferMethod::Auto] {
                let (model, _) = fit_reference_only(&tgt, tspace, [1.0; 3], &reference, display, &RefOnlyOptions::default(), m);
                let got: Vec<Vec3> = tgt.iter().map(|p| model.apply_clip(&conv, *p, [1.0; 3])).collect();
                let s = compare_display(&got, &truth, display);
                line += &format!(" | {:>5.2}", s.mean);
            }
            println!("{line}");
        }
    }
}
