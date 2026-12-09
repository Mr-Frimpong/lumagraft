//! End to end through real video files: synthetic frames are encoded with ffmpeg
//! into camera-style clips (10-bit 4:2:2 ProRes, 8-bit H.264), then the
//! `lumagraft` binary probes, matches and exports, and the exported LUT is
//! checked against the known truth. Skipped when ffmpeg is not installed.

use lumagraft_core::colorspace::{ColorSpace, SignalRange, WorkingConverter};
use lumagraft_core::lut::Lut3D;
use lumagraft_core::matcher::compare_display;
use lumagraft_core::math::Vec3;
use lumagraft_core::media::{self, Tools};
use lumagraft_core::synth::*;
use std::path::{Path, PathBuf};
use std::process::Command;

const W: usize = 640;
const H: usize = 360;

fn scene_image(scene: Scene, seed: u64) -> Vec<Vec3> {
    lumagraft_core::synth::scene_image(scene, W, H, seed)
}

fn encode_clip(dir: &Path, name: &str, signal: &[Vec3], codec: &[&str]) -> PathBuf {
    let ppm = dir.join(format!("{name}.ppm"));
    media::write_ppm(&ppm, W, H, signal).unwrap();
    let out = dir.join(name);
    let st = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-loop", "1", "-framerate", "24", "-i"])
        .arg(&ppm)
        .args(["-t", "0.5", "-vf", "scale=out_color_matrix=bt709:out_range=tv:flags=accurate_rnd+full_chroma_int", "-color_range", "tv", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709"])
        .args(codec)
        .arg(&out)
        .status()
        .unwrap();
    assert!(st.success(), "ffmpeg failed to encode {name}");
    out
}

fn run(args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_lumagraft")).args(args).output().unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "lumagraft {args:?} failed:\n{text}");
    text
}

#[test]
fn match_through_real_video_files() {
    if Command::new("ffmpeg").arg("-version").output().is_err() {
        eprintln!("ffmpeg not installed; skipping end-to-end test");
        return;
    }
    let dir = std::env::temp_dir().join(format!("lumagraft_e2e_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let display = ColorSpace::rec709();
    let rspace = ColorSpace::from_preset("slog3-sgamut3cine", SignalRange::Legal).unwrap();
    let tspace = ColorSpace::from_preset("vlog-vgamut", SignalRange::Legal).unwrap();
    let look = Look::TealOrange;
    let prores: &[&str] = &["-c:v", "prores_ks", "-profile:v", "3", "-pix_fmt", "yuv422p10le"];
    let h264: &[&str] = &["-c:v", "libx264", "-crf", "12", "-pix_fmt", "yuv420p"];

    let ref_scene = scene_image(Scene::General, 5);
    let ref_signal = encode_camera(&ref_scene, rspace, 0, 0.0, 1);
    let rc = WorkingConverter::new(rspace);
    let ref_graded: Vec<Vec3> = ref_signal.iter().map(|p| look.apply(rc.to_linear_ap1(*p))).collect();
    let tgt_scene = scene_image(Scene::General, 9);
    let tgt_signal = encode_camera(&tgt_scene, tspace, 0, 0.0, 2);

    let src_clip = encode_clip(&dir, "A001_S-Log3-Cine_before.mov", &ref_signal, prores);
    let tgt_clip = encode_clip(&dir, "B002_V-Log_target.mov", &tgt_signal, prores);

    // The clips are tagged Rec.709, as cameras usually tag log footage; the file
    // name must win over that tag. The graded reference is detected from the tag.
    let probe = run(&["probe", src_clip.to_str().unwrap()]);
    assert!(probe.contains("slog3-sgamut3cine") && probe.contains("video"), "{probe}");
    assert!(run(&["probe", tgt_clip.to_str().unwrap()]).contains("vlog-vgamut"));

    // The decoded target frame is what Lumagraft (and an editor) actually sees.
    let tools = Tools::locate().unwrap();
    let tinfo = media::probe(&tools, &tgt_clip).unwrap();
    let frame = media::read_frame(&tools, &tinfo, 0.0, W, H).unwrap();
    let tc = WorkingConverter::new(tspace);
    let want: Vec<Vec3> = frame.pixels.iter().map(|p| look.apply(tc.to_linear_ap1(*p))).collect();
    // The codec round trip itself must be close to lossless for the test to mean anything.
    let codec_err: f64 = frame.pixels.iter().zip(&tgt_signal).map(|(a, b)| (a[1] - b[1]).abs()).sum::<f64>() / frame.pixels.len() as f64;
    assert!(codec_err < 0.004, "decoded target differs from what was encoded: {codec_err}");

    for (label, graded_codec, name, mean_max, p99_max) in [("10-bit ProRes reference", prores, "graded_prores.mov", 1.0, 2.0), ("8-bit H.264 reference", h264, "graded_h264.mp4", 1.0, 2.0)] {
        let graded_clip = encode_clip(&dir, name, &ref_graded, graded_codec);
        let out = dir.join(format!("out_{name}"));
        let text = run(&[
            "match", "--target", tgt_clip.to_str().unwrap(), "--reference", graded_clip.to_str().unwrap(), "--reference-source", src_clip.to_str().unwrap(),
            "--out", out.to_str().unwrap(), "--name", "e2e", "--frames", "1", "--no-exposure", "--no-white-balance", "--preview",
        ]);
        assert!(text.contains("paired"), "{text}");
        let fit_line = text.lines().find(|l| l.starts_with("Fit error")).unwrap_or("").to_string();
        let cube = Lut3D::parse_cube(&std::fs::read_to_string(out.join("DaVinci Resolve/Lumagraft_e2e_vlog_Panasonic_V-Gamut.cube")).unwrap()).unwrap();
        let got: Vec<Vec3> = frame.pixels.iter().map(|p| cube.apply(*p)).collect();
        let all = compare_display(&got, &want, display);
        // Judge the colours the reference contained; the rest is reported as weak.
        let weak_file = std::fs::read(out.join("preview_weak.pgm")).unwrap();
        let weak = &weak_file[weak_file.len() - W * H..];
        let (g, w): (Vec<Vec3>, Vec<Vec3>) = got.iter().zip(&want).zip(weak).filter(|(_, k)| **k == 0).map(|((a, b), _)| (*a, *b)).unzip();
        let s = compare_display(&g, &w, display);
        println!("{label:<26} exported LUT vs truth, colours the reference contained ({:.0} %): mean {:.2} p99 {:.2}", 100.0 * g.len() as f64 / got.len() as f64, s.mean, s.p99);
        println!("{:<26} whole frame including flagged colours: mean {:.2} p99 {:.2}", "", all.mean, all.p99);
        println!("{:<26} {fit_line}", "");
        assert!(g.len() * 2 > got.len(), "less than half the frame covered");
        assert!(s.mean < mean_max && s.p99 < p99_max, "{label}: {s:?}\n{text}");
        assert!(all.mean < 2.0, "{label}: whole frame {all:?}");
        assert!(out.join("preview_after.ppm").is_file() && out.join("CapCut/README.txt").is_file() && out.join("DaVinci Resolve/Lumagraft_e2e.dctl").is_file());
    }

    // Reference-only mode runs and says plainly that it is an estimate.
    let graded_clip = dir.join("graded_prores.mov");
    let out = dir.join("out_refonly");
    let text = run(&["match", "--target", tgt_clip.to_str().unwrap(), "--reference", graded_clip.to_str().unwrap(), "--out", out.to_str().unwrap(), "--frames", "1"]);
    assert!(text.contains("reference only (estimate)") && text.contains("not applicable"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

fn have_ffmpeg() -> bool {
    Command::new("ffmpeg").arg("-version").output().is_ok()
}

/// Shot-to-shot matching through real files: the same scene filmed on a second
/// camera, a stop under and in warmer light, must come back to the hero.
#[test]
fn shot_match_through_real_video_files() {
    if !have_ffmpeg() {
        eprintln!("ffmpeg not installed; skipping");
        return;
    }
    let dir = std::env::temp_dir().join(format!("lumagraft_shots_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let hs = ColorSpace::from_preset("slog3-sgamut3cine", SignalRange::Legal).unwrap();
    let ss = ColorSpace::from_preset("vlog-vgamut", SignalRange::Legal).unwrap();
    let prores: &[&str] = &["-c:v", "prores_ks", "-profile:v", "3", "-pix_fmt", "yuv422p10le"];
    let scene = scene_image(Scene::General, 13);
    let warm_under: Vec<Vec3> = scene.iter().map(|p| [p[0] * 0.5 * 1.15, p[1] * 0.5, p[2] * 0.5 * 0.82]).collect();
    let hero = encode_clip(&dir, "A001_S-Log3-Cine_hero.mov", &encode_camera(&scene, hs, 0, 0.0, 1), prores);
    let shot = encode_clip(&dir, "B007_V-Log_wide.mov", &encode_camera(&warm_under, ss, 0, 0.0, 2), prores);
    let out = dir.join("out");
    let text = run(&["shots", "--hero", hero.to_str().unwrap(), "--out", out.to_str().unwrap(), "--frames", "1", shot.to_str().unwrap()]);
    assert!(text.contains("B007_V-Log_wide") && text.contains("+1.00 stops"), "{text}");
    let manifest = std::fs::read_to_string(out.join("shots.tsv")).unwrap();
    assert_eq!(manifest.lines().filter(|l| !l.starts_with('#')).count(), 2, "{manifest}");

    // Balanced shot vs hero, both decoded from the files and rendered the same neutral way.
    let tools = Tools::locate().unwrap();
    let frame = |p: &Path| media::read_frame(&tools, &media::probe(&tools, p).unwrap(), 0.0, W, H).unwrap().pixels;
    let lut = Lut3D::parse_cube(&std::fs::read_to_string(out.join("shots/B007_V-Log_wide_to_hero.cube")).unwrap()).unwrap();
    let render = lumagraft_core::lookmatch::NeutralRender::new(ColorSpace::rec709());
    let hc = WorkingConverter::new(hs);
    let got: Vec<Vec3> = frame(&shot).iter().map(|p| render.render_linear(hc.to_linear_ap1(lut.apply(*p)))).collect();
    let want: Vec<Vec3> = frame(&hero).iter().map(|p| render.render_linear(hc.to_linear_ap1(*p))).collect();
    let s = compare_display(&got, &want, ColorSpace::rec709());
    println!("shot match through ProRes files: mean {:.3} p99 {:.3}", s.mean, s.p99);
    assert!(s.mean < 1.0 && s.p99 < 2.0, "{s:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A still photo or exported frame as the look (no clip, no before/after).
#[test]
fn still_image_as_the_reference() {
    if !have_ffmpeg() {
        eprintln!("ffmpeg not installed; skipping");
        return;
    }
    let dir = std::env::temp_dir().join(format!("lumagraft_still_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let rs = ColorSpace::from_preset("slog3-sgamut3cine", SignalRange::Legal).unwrap();
    let ts = ColorSpace::from_preset("vlog-vgamut", SignalRange::Legal).unwrap();
    let look = Look::TealOrange;
    let rc = WorkingConverter::new(rs);
    let graded: Vec<Vec3> = encode_camera(&scene_image(Scene::General, 5), rs, 0, 0.0, 1).iter().map(|p| look.apply(rc.to_linear_ap1(*p))).collect();
    let ppm = dir.join("look.ppm");
    media::write_ppm(&ppm, W, H, &graded).unwrap();
    let tgt = encode_clip(&dir, "C010_V-Log.mov", &encode_camera(&scene_image(Scene::General, 9), ts, 0, 0.0, 2), &["-c:v", "prores_ks", "-profile:v", "3", "-pix_fmt", "yuv422p10le"]);
    for ext in ["png", "jpg"] {
        let still = dir.join(format!("look.{ext}"));
        let q: &[&str] = if ext == "jpg" { &["-q:v", "2"] } else { &[] };
        assert!(Command::new("ffmpeg").args(["-v", "error", "-y", "-i"]).arg(&ppm).args(q).arg(&still).status().unwrap().success());
        let out = dir.join(format!("out_{ext}"));
        let text = run(&["match", "--target", tgt.to_str().unwrap(), "--reference", still.to_str().unwrap(), "--display", "rec709", "--out", out.to_str().unwrap(), "--frames", "1", "--name", "still"]);
        assert!(text.contains("reference only (estimate)") && text.contains("Estimate"), "{text}");
        // Judge against the true look on the target (a similar scene, so an estimate can get close).
        let tools = Tools::locate().unwrap();
        let frame = media::read_frame(&tools, &media::probe(&tools, &tgt).unwrap(), 0.0, W, H).unwrap();
        let lut = Lut3D::parse_cube(&std::fs::read_to_string(out.join("DaVinci Resolve/Lumagraft_still_vlog_Panasonic_V-Gamut.cube")).unwrap()).unwrap();
        let tc = WorkingConverter::new(ts);
        let got: Vec<Vec3> = frame.pixels.iter().map(|p| lut.apply(*p)).collect();
        let want: Vec<Vec3> = frame.pixels.iter().map(|p| look.apply(tc.to_linear_ap1(*p))).collect();
        let s = compare_display(&got, &want, ColorSpace::rec709());
        println!("still reference ({ext}): estimate vs true look on a similar scene: mean {:.2} p99 {:.2}", s.mean, s.p99);
        // Measured 2026-12-09: mean 4.1 (PNG). An estimate, not a match; this guards against regressions.
        assert!(s.mean < 6.0, "{ext}: {s:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
