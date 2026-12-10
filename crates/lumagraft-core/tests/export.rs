//! Export checks: the generated DCTL is compiled as C and compared number for
//! number with the Rust pipeline, and the exported files reproduce the match.

use lumagraft_core::colorspace::{ColorSpace, SignalRange, WorkingConverter, PRESETS};
use lumagraft_core::export::*;
use lumagraft_core::lut::Lut3D;
use lumagraft_core::matcher::compare_display;
use lumagraft_core::math::Vec3;
use lumagraft_core::normalize::{Normalization, NormalizeOptions};
use lumagraft_core::session::{run_match, MatchRequest};
use lumagraft_core::synth::*;
use std::process::Command;

const HARNESS: &str = r#"
#include <math.h>
#include <stdio.h>
typedef struct { float x, y, z; } float3;
static float3 make_float3(float x, float y, float z) { float3 r = {x, y, z}; return r; }
#define __DEVICE__ static
#define DEFINE_UI_PARAMS(name, label, type, def, ...) static float name = def;
#define DEFINE_LUT(a, b)
#define APPLY_LUT(r, g, b, L) make_float3(r, g, b)
#define _powf powf
#define _expf expf
#define _sqrtf sqrtf
#define _log2f log2f
#define _fmaxf fmaxf
#define DCTLUI_SLIDER_FLOAT 0
#include "under_test.dctl"
int main(void) {
    float r, g, b;
    while (scanf("%f %f %f", &r, &g, &b) == 3) {
        float3 o = transform(1, 1, 0, 0, r, g, b);
        printf("%.9g %.9g %.9g\n", o.x, o.y, o.z);
    }
    return 0;
}
"#;

#[test]
fn dctl_matches_rust_for_every_camera() {
    if Command::new("cc").arg("--version").output().is_err() {
        eprintln!("no C compiler; skipping DCTL arithmetic check");
        return;
    }
    let dir = std::env::temp_dir().join(format!("lumagraft_dctl_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let norm = Normalization { gains: [1.3 * 0.9, 1.3, 1.3 * 1.15], exposure_stops: 1.3f64.log2(), wb: [0.9, 1.0, 1.15] };
    let mut rng = Rng(3);
    let inputs: Vec<Vec3> = (0..400).map(|_| [rng.range(0.02, 0.98), rng.range(0.02, 0.98), rng.range(0.02, 0.98)]).collect();
    let stdin: String = inputs.iter().map(|p| format!("{} {} {}\n", p[0], p[1], p[2])).collect();
    let mut checked = 0;
    for p in PRESETS {
        for range in [SignalRange::Legal, SignalRange::Full] {
            let space = ColorSpace::new(p.curve, p.gamut, range);
            std::fs::write(dir.join("under_test.dctl"), dctl_source(space, &norm, "look.cube", "Rec.709")).unwrap();
            std::fs::write(dir.join("h.c"), HARNESS).unwrap();
            let exe = dir.join("h");
            let out = Command::new("cc").args(["-O1", "-o"]).arg(&exe).arg(dir.join("h.c")).arg("-lm").output().unwrap();
            assert!(out.status.success(), "{}: DCTL failed to compile as C:\n{}", p.id, String::from_utf8_lossy(&out.stderr));
            let mut child = Command::new(&exe).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
            use std::io::Write;
            child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
            let res = child.wait_with_output().unwrap();
            let text = String::from_utf8(res.stdout).unwrap();
            let conv = WorkingConverter::new(space);
            for (line, inp) in text.lines().zip(&inputs) {
                let v: Vec<f64> = line.split_whitespace().map(|t| t.parse().unwrap()).collect();
                let want = conv.to_working(*inp, norm.gains);
                for k in 0..3 {
                    if want[k].is_finite() {
                        // float32 arithmetic in the DCTL vs f64 here
                        assert!((v[k] - want[k]).abs() < 2e-4 * (1.0 + want[k].abs()), "{} {:?}: DCTL {} vs Rust {} for input {:?}", p.id, range, v[k], want[k], inp);
                    }
                }
                checked += 1;
            }
        }
    }
    println!("DCTL arithmetic verified on {checked} colours across {} camera presets", PRESETS.len());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bundle_files_reproduce_the_match() {
    let display = ColorSpace::rec709();
    let rspace = ColorSpace::from_preset("slog3-sgamut3cine", SignalRange::Legal).unwrap();
    let tspace = ColorSpace::from_preset("vlog-vgamut", SignalRange::Legal).unwrap();
    let look = Look::TealOrange;
    let rc = WorkingConverter::new(rspace);
    let tc = WorkingConverter::new(tspace);
    let ref_src = encode_camera(&scene_ap1(Scene::General, 120_000, 1), rspace, 10, 0.0, 1);
    let ref_graded: Vec<Vec3> = ref_src.iter().map(|p| look.apply(rc.to_linear_ap1(*p))).collect();
    let tgt = encode_camera(&scene_ap1(Scene::General, 50_000, 2), tspace, 10, 0.0, 2);
    let outcome = run_match(&MatchRequest {
        target: &tgt,
        target_space: tspace,
        reference: &ref_graded,
        display,
        reference_source: Some((&ref_src, rspace)),
        normalize: NormalizeOptions { exposure: false, white_balance: false, max_stops: 3.0 },
        protect_skin: true,
        lut_size: 33, fix: None,
    });
    assert!(outcome.confidence.meets_thresholds, "{:?}", outcome.report.holdout);
    assert_eq!(outcome.confidence.label, "Exact match");
    let dir = std::env::temp_dir().join(format!("lumagraft_bundle_{}", std::process::id()));
    let files = write_bundle(&dir, &outcome, tspace, Some(rspace), &ExportOptions { name: "Test Look".into(), resolve: true, premiere: true, capcut: true, install_premiere_lut: false, install_capcut_lut: false }).unwrap();
    assert!(files.len() >= 10);
    let want: Vec<Vec3> = tgt.iter().map(|p| look.apply(tc.to_linear_ap1(*p))).collect();
    let read = |rel: &str| Lut3D::parse_cube(&std::fs::read_to_string(dir.join(rel)).unwrap()).unwrap();

    // Combined LUTs for each editor.
    for (rel, mean_max, p99_max) in [
        ("DaVinci Resolve/Lumagraft_Test_Look_vlog_Panasonic_V-Gamut.cube", 1.0, 2.0),
        ("Premiere Pro/Lumagraft_Test_Look_vlog_Panasonic_V-Gamut.cube", 1.0, 2.0),
        ("CapCut/Lumagraft_Test_Look_vlog_Panasonic_V-Gamut_33.cube", 1.0, 2.0),
    ] {
        let lut = read(rel);
        let got: Vec<Vec3> = tgt.iter().map(|p| lut.apply(*p)).collect();
        let s = compare_display(&got, &want, display);
        println!("{rel:<70} mean {:.3} p99 {:.3}", s.mean, s.p99);
        assert!(s.mean < mean_max && s.p99 < p99_max, "{rel}: {s:?}");
    }
    // DCTL path: analytic camera decode, then the working-space look LUT.
    let look_lut = read("DaVinci Resolve/Lumagraft_Test_Look_Look_ACEScct.cube");
    let got: Vec<Vec3> = tgt.iter().map(|p| look_lut.apply(tc.to_working(*p, [1.0; 3]))).collect();
    let s = compare_display(&got, &want, display);
    println!("{:<70} mean {:.3} p99 {:.3}", "DCTL + look LUT", s.mean, s.p99);
    assert!(s.mean < 1.0 && s.p99 < 2.0, "{s:?}");
    // Premiere: the panel ships as a folder and as an installable .ccx, and nothing was installed outside `dir`.
    assert!(files.iter().all(|f| f.starts_with(&dir)));
    let panel = dir.join("Premiere Pro/Lumagraft Panel");
    for (rel, data) in lumagraft_core::export::PREMIERE_PANEL {
        assert_eq!(&std::fs::read(panel.join(rel)).unwrap()[..], *data, "{rel}");
    }
    let manifest = std::fs::read_to_string(panel.join("manifest.json")).unwrap();
    assert!(manifest.contains("\"premierepro\"") && manifest.contains("\"domains\": []"), "panel must target Premiere and allow no network");
    let readme = std::fs::read_to_string(dir.join("Premiere Pro/README.txt")).unwrap();
    assert!(readme.contains("Lumagraft_Test_Look_vlog_Panasonic_V-Gamut") && readme.contains("by hand"), "{readme}");
    let ccx = dir.join("Premiere Pro/Lumagraft Panel.ccx");
    if let Ok(out) = std::process::Command::new("unzip").arg("-t").arg(&ccx).output() {
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && text.contains("No errors detected"), "{text}");
        assert!(text.contains("manifest.json") && text.contains("icons/panel@2x.png"), "{text}");
    } else {
        println!("unzip not found: .ccx archive not checked by an independent tool");
    }
    let report = std::fs::read_to_string(dir.join("report.txt")).unwrap();
    assert!(report.contains("PASS") && report.contains("Exact match"), "{report}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cube_format_round_trips() {
    let lut = Lut3D::from_fn(9, |p| [p[0] * 0.9 + 0.01, p[1].powf(1.2), 1.0 - p[2]]);
    let back = Lut3D::parse_cube(&lut.to_cube_string()).unwrap();
    assert_eq!(back.size, 9);
    for (a, b) in lut.data.iter().zip(&back.data) {
        for k in 0..3 {
            assert!((a[k] - b[k]).abs() < 1e-6);
        }
    }
    // Red varies fastest in the file, per the .cube specification.
    let text = lut.to_cube_string();
    let rows: Vec<&str> = text.lines().filter(|l| l.chars().next().map_or(false, |c| c.is_ascii_digit())).collect();
    assert!(rows[1].starts_with("0.1225"), "second entry should step red: {}", rows[1]);
    assert!(Lut3D::parse_cube("LUT_3D_SIZE 2\n0 0 0\n").is_err());
}

#[test]
fn premiere_lut_folder_and_install() {
    use lumagraft_core::export::{capcut_lut_dir_for, install_lut, premiere_lut_dir_for};
    use std::path::PathBuf;
    let env = |k: &str| match k {
        "HOME" => Some(PathBuf::from("/Users/a")),
        "APPDATA" => Some(PathBuf::from("C:/Users/a/AppData/Roaming")),
        "USERPROFILE" => Some(PathBuf::from("C:/Users/a")),
        _ => None,
    };
    assert_eq!(premiere_lut_dir_for("macos", env), Some(PathBuf::from("/Users/a/Library/Application Support/Adobe/Common/LUTs/Technical")));
    assert_eq!(premiere_lut_dir_for("windows", env), Some(PathBuf::from("C:/Users/a/AppData/Roaming/Adobe/Common/LUTs/Technical")));
    assert_eq!(premiere_lut_dir_for("linux", env), None);
    assert_eq!(premiere_lut_dir_for("macos", |_| None), None);
    assert_eq!(capcut_lut_dir_for("macos", env), Some(PathBuf::from("/Users/a/Movies/Lumagraft LUTs")));
    assert_eq!(capcut_lut_dir_for("windows", env), Some(PathBuf::from("C:/Users/a/Videos/Lumagraft LUTs")));
    assert_eq!(capcut_lut_dir_for("linux", env), None);

    let dir = std::env::temp_dir().join(format!("lumagraft_install_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cube = dir.join("Lumagraft_X.cube");
    std::fs::write(&cube, "LUT_3D_SIZE 2\n").unwrap();
    let dest = install_lut(&cube, &dir.join("Adobe/Common/LUTs/Technical")).unwrap();
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), "LUT_3D_SIZE 2\n");
    assert!(dest.ends_with("Adobe/Common/LUTs/Technical/Lumagraft_X.cube"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Runs the panel's own test (logic against stand-ins for Premiere's API) when Node is installed.
#[test]
fn premiere_panel_logic() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../integrations/premiere-uxp");
    match std::process::Command::new("node").arg("--test").arg(root.join("test/panel.test.js")).output() {
        Ok(out) => assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)),
        Err(_) => println!("node not found: panel logic test skipped"),
    }
}
