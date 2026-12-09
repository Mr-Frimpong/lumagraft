//! Shot-to-shot matching against known truth: the same scene filmed with a
//! different camera, exposure and illuminant must come back to the hero shot.

use lumagraft_core::colorspace::{ColorSpace, SignalRange, WorkingConverter};
use lumagraft_core::lookmatch::NeutralRender;
use lumagraft_core::matcher::compare_display;
use lumagraft_core::math::Vec3;
use lumagraft_core::normalize::NormalizeOptions;
use lumagraft_core::shotmatch::{balance_lut, match_shot, shot_stats};
use lumagraft_core::synth::*;

fn space(id: &str) -> ColorSpace {
    ColorSpace::from_preset(id, SignalRange::Legal).unwrap()
}

fn lit(scene: &[Vec3], stops: f64, illum: Vec3) -> Vec<Vec3> {
    let g = 2f64.powf(stops);
    scene.iter().map(|p| [p[0] * g * illum[0], p[1] * g * illum[1], p[2] * g * illum[2]]).collect()
}

/// Render the hero and the balanced shot the same neutral way and compare.
fn error_after_balance(scene_hero: &[Vec3], scene_shot: &[Vec3], hero_id: &str, shot_id: &str, stops: f64, illum: Vec3, bits: u32) -> (lumagraft_core::lab::DeStats, Vec3) {
    let (hs, ss) = (space(hero_id), space(shot_id));
    let hero = encode_camera(scene_hero, hs, bits, 0.0, 1);
    let shot = encode_camera(&lit(scene_shot, stops, illum), ss, bits, 0.0, 2);
    let r = match_shot(&shot_stats(&hero, hs), &shot, ss, &NormalizeOptions::default());
    let lut = balance_lut(ss, hs, r.normalization.gains, 65);
    let display = ColorSpace::rec709();
    let render = NeutralRender::new(display);
    let hc = WorkingConverter::new(hs);
    // Truth: the shot's scene as the hero camera would have recorded it.
    let want: Vec<Vec3> = encode_camera(scene_shot, hs, bits, 0.0, 3).iter().map(|p| render.render_linear(hc.to_linear_ap1(*p))).collect();
    let got: Vec<Vec3> = shot.iter().map(|p| render.render_linear(hc.to_linear_ap1(lut.apply(*p)))).collect();
    (compare_display(&got, &want, display), r.normalization.gains)
}

#[test]
fn same_framing_other_camera_exposure_and_light() {
    let scene = scene_ap1(Scene::General, 40_000, 11);
    for (hero, shot, stops, illum) in [
        ("slog3-sgamut3cine", "vlog-vgamut", -1.3, [1.18, 1.0, 0.80]),
        ("logc4-awg4", "slog3-sgamut3cine", 0.9, [0.88, 1.0, 1.22]),
        ("vlog-vgamut", "clog3-cinema", -0.4, [1.05, 1.0, 0.95]),
    ] {
        let (s, gains) = error_after_balance(&scene, &scene, hero, shot, stops, illum, 10);
        let truth = [1.0 / (2f64.powf(stops) * illum[0]), 1.0 / 2f64.powf(stops), 1.0 / (2f64.powf(stops) * illum[2])];
        println!("{shot:>20} -> {hero:<20} mean {:.3} p99 {:.3}  gains {:.3?} truth {:.3?}", s.mean, s.p99, gains, truth);
        assert!(s.mean < 1.0 && s.p99 < 2.0, "{shot} -> {hero}: {s:?}");
    }
}

#[test]
fn different_angle_on_the_same_scene() {
    // Two overlapping crops of one scene: the statistics differ the way two
    // camera angles do. Judged on the shot's own pixels against truth.
    let (w, h) = (480usize, 270usize);
    let img = scene_image(Scene::General, w, h, 21);
    let crop = |x0: usize, x1: usize| -> Vec<Vec3> { (0..h).flat_map(|y| (x0..x1).map(move |x| (y, x))).map(|(y, x)| img[y * w + x]).collect() };
    let hero = crop(0, 320);
    let shot = crop(160, 480);
    let (s, _) = error_after_balance(&hero, &shot, "slog3-sgamut3cine", "vlog-vgamut", -1.0, [1.12, 1.0, 0.86], 10);
    println!("different angle: mean {:.3} p99 {:.3}", s.mean, s.p99);
    // Not exact: the two angles do not see the same colours. Published limit is looser.
    assert!(s.mean < 2.0 && s.p99 < 5.0, "{s:?}");
}

#[test]
fn reports_when_the_shot_is_unusable() {
    let hs = space("slog3-sgamut3cine");
    let hero = encode_camera(&scene_ap1(Scene::General, 5000, 1), hs, 10, 0.0, 1);
    let black = vec![[0.0, 0.0, 0.0]; 5000];
    let r = match_shot(&shot_stats(&hero, hs), &black, hs, &NormalizeOptions::default());
    assert_eq!(r.normalization.gains, [1.0; 3], "nothing usable must mean no change");
    assert!(!r.notes.is_empty());
}
