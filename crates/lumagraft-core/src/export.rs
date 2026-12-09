//! Export for each editor.
//!
//! * DaVinci Resolve: a DCTL that performs the camera decode and normalisation
//!   analytically and then applies the look LUT (so the two stay separate), a
//!   single combined `.cube`, and a script that has Resolve itself save a
//!   PowerGrade (`.drx`).
//! * Premiere Pro: a combined `.cube` for Lumetri.
//! * CapCut: a combined `.cube` to import by hand (CapCut has no plugin API).

use crate::colorspace::{ColorSpace, SignalRange, WORKING_GAMUT};
use crate::gamut::rgb_to_rgb;
use crate::lut::Lut3D;
use crate::matcher::LookModel;
use crate::normalize::Normalization;
use crate::session::MatchOutcome;
use crate::transfer::Curve;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The look alone as a LUT: working space (ACEScct / AP1) in, display out.
pub fn look_lut(model: &LookModel, size: usize) -> Lut3D {
    let mut lut = Lut3D::from_fn(size, |p| model.apply_working(p));
    lut.title = format!("Lumagraft look: ACEScct AP1 to {}", model.display.label());
    lut
}

/// DCTL source for decoding one curve: a function `float lg_decode(float y)`.
fn dctl_decode(curve: Curve) -> String {
    let body = match curve {
        Curve::Linear => "return y;".to_string(),
        Curve::SLog3 => "if (y >= 171.2102946929f / 1023.0f) return _powf(10.0f, (y * 1023.0f - 420.0f) / 261.5f) * 0.19f - 0.01f;\n    return (y * 1023.0f - 95.0f) * 0.01125f / (171.2102946929f - 95.0f);".to_string(),
        Curve::ArriLogC3 => "if (y > 5.367655f * 0.010591f + 0.092809f) return (_powf(10.0f, (y - 0.385537f) / 0.247190f) - 0.052272f) / 5.555556f;\n    return (y - 0.092809f) / 5.367655f;".to_string(),
        Curve::ArriLogC4 => "const float a = (262144.0f - 16.0f) / 117.45f;\n    const float b = (1023.0f - 95.0f) / 1023.0f;\n    const float c = 95.0f / 1023.0f;\n    const float s = (7.0f * 0.6931471805599453f * _powf(2.0f, 7.0f - 14.0f * c / b)) / (a * b);\n    const float t = (_powf(2.0f, 14.0f * (-c / b) + 6.0f) - 64.0f) / a;\n    if (y >= 0.0f) return (_powf(2.0f, 14.0f * (y - c) / b + 6.0f) - 64.0f) / a;\n    return y * s + t;".to_string(),
        Curve::CanonLog2 => "float x;\n    if (y < 0.092864125f) x = -(_powf(10.0f, (0.092864125f - y) / 0.24136077f) - 1.0f) / 87.09937546f;\n    else x = (_powf(10.0f, (y - 0.092864125f) / 0.24136077f) - 1.0f) / 87.09937546f;\n    return x * 0.9f;".to_string(),
        Curve::CanonLog3 => "float x;\n    if (y < 0.097465473f) x = -(_powf(10.0f, (0.12783901f - y) / 0.36726845f) - 1.0f) / 14.98325f;\n    else if (y <= 0.15277891f) x = (y - 0.12512219f) / 1.9754798f;\n    else x = (_powf(10.0f, (y - 0.12240537f) / 0.36726845f) - 1.0f) / 14.98325f;\n    return x * 0.9f;".to_string(),
        Curve::VLog => "if (y < 0.181f) return (y - 0.125f) / 5.6f;\n    return _powf(10.0f, (y - 0.598206f) / 0.241514f) - 0.00873f;".to_string(),
        Curve::Log3G10 => "float x;\n    if (y < 0.0f) x = y / 15.1927f;\n    else x = (_powf(10.0f, y / 0.224282f) - 1.0f) / 155.975327f;\n    return x - 0.01f;".to_string(),
        Curve::NLog => "if (y < 452.0f / 1023.0f) { float t = y * 1023.0f / 650.0f; return t * t * t - 0.0075f; }\n    return _expf((y * 1023.0f - 619.0f) / 150.0f);".to_string(),
        Curve::FLog => "if (y >= 0.100537775223865f) return (_powf(10.0f, (y - 0.790453f) / 0.344676f) - 0.009468f) / 0.555556f;\n    return (y - 0.092864f) / 8.735631f;".to_string(),
        Curve::FLog2 => "if (y >= 0.100686685370811f) return (_powf(10.0f, (y - 0.384316f) / 0.245281f) - 0.064829f) / 5.555556f;\n    return (y - 0.092864f) / 8.799461f;".to_string(),
        Curve::BmdFilmGen5 => "if (y < 8.283605932402494f * 0.005f + 0.09246575342465753f) return (y - 0.09246575342465753f) / 8.283605932402494f;\n    return _expf((y - 0.5300133392291939f) / 0.08692876065491224f) - 0.005494072432257808f;".to_string(),
        Curve::AppleLog => "const float pt = 47.28711236f * (0.01f + 0.05641088f) * (0.01f + 0.05641088f);\n    if (y >= pt) return _powf(2.0f, (y - 0.69336945f) / 0.08550479f) - 0.00964052f;\n    if (y >= 0.0f) return _sqrtf(y / 47.28711236f) - 0.05641088f;\n    return -0.05641088f;".to_string(),
        Curve::DavinciIntermediate => "if (y <= 0.02740668f) return y / 10.44426855f;\n    return _powf(2.0f, y / 0.07329248f - 7.0f) - 0.0075f;".to_string(),
        Curve::AcesCct => "if (y <= 0.155251141552511f) return (y - 0.0729055341958355f) / 10.5402377416545f;\n    return _powf(2.0f, y * 17.52f - 9.72f);".to_string(),
        Curve::Gamma24 => "return _powf(_fmaxf(y, 0.0f), 2.4f);".to_string(),
        Curve::Gamma22 => "return _powf(_fmaxf(y, 0.0f), 2.2f);".to_string(),
        Curve::Srgb => "y = _fmaxf(y, 0.0f);\n    if (y <= 0.04045f) return y / 12.92f;\n    return _powf((y + 0.055f) / 1.055f, 2.4f);".to_string(),
    };
    format!("__DEVICE__ float lg_decode(float y)\n{{\n    {body}\n}}\n")
}

/// A DCTL that converts the target camera to the working space (with exposure and
/// white-balance controls preset to the normalisation Lumagraft found) and then
/// applies the look LUT stored next to it.
pub fn dctl_source(target: ColorSpace, norm: &Normalization, look_cube_file: &str, display_label: &str) -> String {
    let m = rgb_to_rgb(&target.gamut, &WORKING_GAMUT).0;
    let legal = target.curve.code_value_domain() && target.range == SignalRange::Legal;
    let mut s = String::new();
    let _ = writeln!(s, "// Lumagraft input transform + look");
    let _ = writeln!(s, "// Input : {} ({} levels)", target.label(), if target.range == SignalRange::Legal { "video" } else { "full" });
    let _ = writeln!(s, "// Output: {display_label}");
    let _ = writeln!(s, "// Step 1 decodes the camera's log with the manufacturer's formula into scene-linear ACES AP1.");
    let _ = writeln!(s, "// Step 2 applies exposure and white balance. Step 3 applies the look LUT ({look_cube_file}),");
    let _ = writeln!(s, "// which must stay in the same folder as this file.");
    let _ = writeln!(s);
    let _ = writeln!(s, "DEFINE_UI_PARAMS(p_exposure, Exposure (stops), DCTLUI_SLIDER_FLOAT, {:.4}, -4.0, 4.0, 0.01)", norm.exposure_stops);
    let _ = writeln!(s, "DEFINE_UI_PARAMS(p_wb_r, White balance red gain, DCTLUI_SLIDER_FLOAT, {:.5}, 0.4, 2.5, 0.001)", norm.wb[0]);
    let _ = writeln!(s, "DEFINE_UI_PARAMS(p_wb_b, White balance blue gain, DCTLUI_SLIDER_FLOAT, {:.5}, 0.4, 2.5, 0.001)", norm.wb[2]);
    let _ = writeln!(s, "DEFINE_UI_PARAMS(p_strength, Look strength, DCTLUI_SLIDER_FLOAT, 1.0, 0.0, 1.0, 0.01)");
    let _ = writeln!(s, "DEFINE_LUT(LG_LOOK, {look_cube_file})");
    let _ = writeln!(s);
    s.push_str(&dctl_decode(target.curve));
    let _ = writeln!(s);
    let _ = writeln!(s, "__DEVICE__ float lg_acescct(float x)\n{{\n    if (x <= 0.0078125f) return 10.5402377416545f * x + 0.0729055341958355f;\n    return (_log2f(x) + 9.72f) / 17.52f;\n}}\n");
    let _ = writeln!(s, "__DEVICE__ float3 lg_to_working(float3 in, float exposure, float wb_r, float wb_b)\n{{");
    if legal {
        let _ = writeln!(s, "    // video-level signal back to 10-bit code value / 1023, as the formula expects");
        let _ = writeln!(s, "    float r = lg_decode((in.x * 876.0f + 64.0f) / 1023.0f);");
        let _ = writeln!(s, "    float g = lg_decode((in.y * 876.0f + 64.0f) / 1023.0f);");
        let _ = writeln!(s, "    float b = lg_decode((in.z * 876.0f + 64.0f) / 1023.0f);");
    } else {
        let _ = writeln!(s, "    float r = lg_decode(in.x);\n    float g = lg_decode(in.y);\n    float b = lg_decode(in.z);");
    }
    let _ = writeln!(s, "    // {} to ACES AP1 (Bradford adapted)", target.gamut.name);
    for (i, ch) in ["ar", "ag", "ab"].iter().enumerate() {
        let _ = writeln!(s, "    float {ch} = {:.10}f * r + {:.10}f * g + {:.10}f * b;", m[i][0], m[i][1], m[i][2]);
    }
    let _ = writeln!(s, "    float gain = _powf(2.0f, exposure);");
    let _ = writeln!(s, "    return make_float3(lg_acescct(ar * gain * wb_r), lg_acescct(ag * gain), lg_acescct(ab * gain * wb_b));\n}}\n");
    let _ = writeln!(s, "__DEVICE__ float3 transform(int p_Width, int p_Height, int p_X, int p_Y, float p_R, float p_G, float p_B)\n{{");
    let _ = writeln!(s, "    float3 w = lg_to_working(make_float3(p_R, p_G, p_B), p_exposure, p_wb_r, p_wb_b);");
    let _ = writeln!(s, "    float3 graded = APPLY_LUT(w.x, w.y, w.z, LG_LOOK);");
    let _ = writeln!(s, "    if (p_strength >= 1.0f) return graded;");
    let _ = writeln!(s, "    float3 base = make_float3(p_R, p_G, p_B);");
    let _ = writeln!(s, "    return make_float3(base.x + (graded.x - base.x) * p_strength, base.y + (graded.y - base.y) * p_strength, base.z + (graded.z - base.z) * p_strength);\n}}");
    s
}

/// Script run inside DaVinci Resolve to save the match as a PowerGrade (.drx).
pub fn resolve_powergrade_script(combined_cube: &str, name: &str) -> String {
    format!(
        r#"#!/usr/bin/env python
"""Lumagraft: save this match as a DaVinci Resolve PowerGrade (.drx).

Run it from Resolve: Workspace > Scripts, or Workspace > Console (Py3) with
    exec(open(r"<path to this file>").read())

What it does, on the clip under the playhead in the current timeline:
  1. copies the LUT next to this script into Resolve's LUT folder,
  2. applies it to node 1 of the clip,
  3. grabs a still and exports it as a .drx into this script's folder.
Drag the .drx into a PowerGrade album to keep it. Works offline.
"""
import os, shutil, sys

LUT_FILE = r"{combined_cube}"
NAME = r"{name}"

def main():
    here = os.path.dirname(os.path.abspath(globals().get("__file__", sys.argv[0] if sys.argv else ".")))
    try:
        res = resolve  # provided by Resolve's console / script menu
    except NameError:
        import DaVinciResolveScript as dvr
        res = dvr.scriptapp("Resolve")
    if res is None:
        raise SystemExit("DaVinci Resolve is not running.")
    project = res.GetProjectManager().GetCurrentProject()
    timeline = project.GetCurrentTimeline() if project else None
    item = timeline.GetCurrentVideoItem() if timeline else None
    if item is None:
        raise SystemExit("Open a timeline and park the playhead on the clip to grade.")

    lut_dirs = {{
        "darwin": "/Library/Application Support/Blackmagic Design/DaVinci Resolve/LUT",
        "win32": os.path.join(os.environ.get("PROGRAMDATA", r"C:\ProgramData"), "Blackmagic Design", "DaVinci Resolve", "Support", "LUT"),
    }}
    lut_dir = lut_dirs.get(sys.platform, os.path.expanduser("~/.local/share/DaVinciResolve/LUT"))
    dest_dir = os.path.join(lut_dir, "Lumagraft")
    os.makedirs(dest_dir, exist_ok=True)
    dest = os.path.join(dest_dir, LUT_FILE)
    shutil.copyfile(os.path.join(here, LUT_FILE), dest)
    project.RefreshLUTList()

    res.OpenPage("color")
    # Resolve 19 and later set LUTs on the clip's node graph; older versions on the clip.
    graph = item.GetNodeGraph() if hasattr(item, "GetNodeGraph") else None
    applied = graph.SetLUT(1, dest) if graph is not None else item.SetLUT(1, dest)
    if not applied:
        raise SystemExit("Resolve refused the LUT: " + dest)
    still = timeline.GrabStill()
    if still is None:
        raise SystemExit("LUT applied, but Resolve could not grab a still. Grab one by hand and export it as .drx.")
    album = project.GetGallery().GetCurrentStillAlbum()
    album.SetLabel(still, NAME)
    if album.ExportStills([still], here, NAME + "_", "drx"):
        print("PowerGrade saved in " + here)
    else:
        print("LUT applied and still grabbed; export the still as .drx from the Gallery by right-clicking it.")

main()
"#
    )
}

pub fn safe_name(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    let s = s.trim_matches('_').to_string();
    if s.is_empty() {
        "match".to_string()
    } else {
        s
    }
}

pub struct ExportOptions {
    pub name: String,
    pub resolve: bool,
    pub premiere: bool,
    pub capcut: bool,
    /// Also copy the Premiere LUT into Premiere's Input LUT folder
    /// (see [`premiere_lut_dir`]), so it shows up in Lumetri's dropdown.
    pub install_premiere_lut: bool,
    /// Also copy the CapCut LUT into a fixed "Lumagraft LUTs" folder
    /// (see [`capcut_lut_dir`]), so CapCut's import keeps finding it after the
    /// export folder is moved or deleted.
    pub install_capcut_lut: bool,
}

/// The Premiere Pro helper panel, embedded so export works offline.
pub const PREMIERE_PANEL: &[(&str, &[u8])] = &[
    ("manifest.json", include_bytes!("../../../integrations/premiere-uxp/manifest.json")),
    ("index.html", include_bytes!("../../../integrations/premiere-uxp/index.html")),
    ("index.js", include_bytes!("../../../integrations/premiere-uxp/index.js")),
    ("icons/panel.png", include_bytes!("../../../integrations/premiere-uxp/icons/panel.png")),
    ("icons/panel@2x.png", include_bytes!("../../../integrations/premiere-uxp/icons/panel@2x.png")),
    ("icons/plugin.png", include_bytes!("../../../integrations/premiere-uxp/icons/plugin.png")),
    ("icons/plugin@2x.png", include_bytes!("../../../integrations/premiere-uxp/icons/plugin@2x.png")),
];

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// A zip archive with stored (uncompressed) entries. A UXP `.ccx` package is a
/// zip of the plugin folder; storing avoids needing a compression library.
pub fn zip_stored(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    // Fixed timestamp (2026-01-01 00:00) so the same input gives the same bytes.
    let (time, date) = (0u16, ((2026u16 - 1980) << 9) | (1 << 5) | 1);
    for (name, data) in files {
        let offset = out.len() as u32;
        let crc = crc32(data);
        let (n, len) = (name.as_bytes(), data.len() as u32);
        out.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
        for v in [20u16, 0, 0, time, date] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in [crc, len, len] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&(n.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(n);
        out.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
        for v in [20u16, 20, 0, 0, time, date] {
            central.extend_from_slice(&v.to_le_bytes());
        }
        for v in [crc, len, len] {
            central.extend_from_slice(&v.to_le_bytes());
        }
        for v in [n.len() as u16, 0, 0, 0, 0] {
            central.extend_from_slice(&v.to_le_bytes());
        }
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(n);
    }
    let (start, size, count) = (out.len() as u32, central.len() as u32, files.len() as u16);
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
    for v in [0u16, 0, count, count] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// Where Premiere Pro looks for Input LUTs for the current user (Adobe's
/// documented per-user folder). `None` on systems Premiere does not run on.
pub fn premiere_lut_dir() -> Option<PathBuf> {
    premiere_lut_dir_for(std::env::consts::OS, |k| std::env::var_os(k).map(PathBuf::from))
}

/// Testable form of [`premiere_lut_dir`].
pub fn premiere_lut_dir_for(os: &str, env: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    let base = match os {
        "macos" => env("HOME")?.join("Library").join("Application Support"),
        "windows" => env("APPDATA")?,
        _ => return None,
    };
    Some(base.join("Adobe").join("Common").join("LUTs").join("Technical"))
}

/// A fixed folder for LUTs imported into CapCut: `~/Movies/Lumagraft LUTs` on
/// macOS, `%USERPROFILE%\\Videos\\Lumagraft LUTs` on Windows. CapCut (desktop) has
/// no plugin API and keeps its imported LUTs in undocumented storage, so
/// Lumagraft puts the file somewhere stable and the import click stays manual.
pub fn capcut_lut_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("LUMAGRAFT_CAPCUT_LUT_DIR") {
        return Some(PathBuf::from(d));
    }
    capcut_lut_dir_for(std::env::consts::OS, |k| std::env::var_os(k).map(PathBuf::from))
}

/// Testable form of [`capcut_lut_dir`].
pub fn capcut_lut_dir_for(os: &str, env: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    let base = match os {
        "macos" => env("HOME")?.join("Movies"),
        "windows" => env("USERPROFILE")?.join("Videos"),
        _ => return None,
    };
    Some(base.join("Lumagraft LUTs"))
}

/// Copy a `.cube` into `lut_dir`, creating it if needed. Returns the new path.
pub fn install_lut(cube: &Path, lut_dir: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(lut_dir)?;
    let dest = lut_dir.join(cube.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a file"))?);
    fs::copy(cube, &dest)?;
    Ok(dest)
}

/// Human-readable match report.
pub fn report_text(outcome: &MatchOutcome, target: ColorSpace, reference_source: Option<ColorSpace>) -> String {
    let mut s = String::new();
    let c = &outcome.confidence;
    let r = &outcome.report;
    let _ = writeln!(s, "Lumagraft match report");
    let _ = writeln!(s, "======================");
    let _ = writeln!(s, "Result      : {} (confidence {:.0} / 100)", c.label, c.score);
    let _ = writeln!(s, "Mode        : {}", match r.mode {
        crate::matcher::MatchMode::Paired => "paired (reference before + after)",
        crate::matcher::MatchMode::ReferenceOnly => "reference only (estimate)",
    });
    let _ = writeln!(s, "Target      : {} ({} levels)", target.label(), if target.range == SignalRange::Legal { "video" } else { "full" });
    if let Some(rs) = reference_source {
        let _ = writeln!(s, "Reference   : {} graded to {}", rs.label(), outcome.model.display.label());
    } else {
        let _ = writeln!(s, "Reference   : graded image in {}", outcome.model.display.label());
    }
    let n = &outcome.normalization;
    let _ = writeln!(s, "Normalised  : exposure {:+.2} stops, white balance R x{:.3}  B x{:.3}", n.exposure_stops, n.wb[0], n.wb[2]);
    let _ = writeln!(s, "Fit error   : mean dE2000 {:.2}, 95th pct {:.2}, 99th pct {:.2}, max {:.2} ({} held-out pixels)", r.holdout.mean, r.holdout.p95, r.holdout.p99, r.holdout.max, r.holdout.n);
    if r.mode == crate::matcher::MatchMode::Paired {
        let _ = writeln!(s, "Thresholds  : mean < {:.1} and 99th pct < {:.1}: {}", crate::session::THRESHOLD_MEAN, crate::session::THRESHOLD_P99, if c.meets_thresholds { "PASS" } else { "FAIL" });
    } else {
        let _ = writeln!(s, "Thresholds  : not applicable in this mode (no ground truth to measure against)");
    }
    let _ = writeln!(s, "Coverage    : {:.0} % of the target's colours were present in the reference", 100.0 * outcome.target_coverage);
    let _ = writeln!(s, "Pixels used : {}", r.samples_used);
    let _ = writeln!(s);
    for reason in &c.reasons {
        let _ = writeln!(s, "- {reason}");
    }
    let _ = writeln!(s);
    let _ = writeln!(s, "A LUT reproduces a global colour transform. It cannot reproduce power windows, masks,\ntracked or keyed corrections, grain, sharpening, glow or noise reduction in the reference.");
    s
}

/// Write everything for the chosen editors into `dir`. Returns the files written.
pub fn write_bundle(dir: &Path, outcome: &MatchOutcome, target: ColorSpace, reference_source: Option<ColorSpace>, opt: &ExportOptions) -> io::Result<Vec<PathBuf>> {
    let name = safe_name(&opt.name);
    let cam = safe_name(&format!("{}_{}", target.curve.id(), target.gamut.name));
    let gains = outcome.normalization.gains;
    let mut written = Vec::new();
    let mut extra: Vec<PathBuf> = Vec::new();
    let mut put = |path: PathBuf, text: String| -> io::Result<()> {
        if let Some(p) = path.parent() {
            fs::create_dir_all(p)?;
        }
        fs::write(&path, text)?;
        written.push(path);
        Ok(())
    };
    let combined = |size: usize, with_norm: bool| {
        let mut l = outcome.model.bake(target, if with_norm { gains } else { [1.0; 3] }, size);
        l.title = format!("Lumagraft {name}: {} to {}{}", target.label(), outcome.model.display.label(), if with_norm { "" } else { " (look only)" });
        l.to_cube_string()
    };
    put(dir.join("report.txt"), report_text(outcome, target, reference_source))?;
    if opt.resolve {
        let d = dir.join("DaVinci Resolve");
        let look_file = format!("Lumagraft_{name}_Look_ACEScct.cube");
        let cube_file = format!("Lumagraft_{name}_{cam}.cube");
        put(d.join(&look_file), look_lut(&outcome.model, 65).to_cube_string())?;
        put(d.join(format!("Lumagraft_{name}.dctl")), dctl_source(target, &outcome.normalization, &look_file, &outcome.model.display.label()))?;
        put(d.join(&cube_file), combined(65, true))?;
        put(d.join(format!("Lumagraft_{name}_{cam}_LookOnly.cube")), combined(65, false))?;
        put(d.join("Save as PowerGrade.py"), resolve_powergrade_script(&cube_file, &format!("Lumagraft_{name}")))?;
        put(d.join("README.txt"), format!(
"Lumagraft for DaVinci Resolve\n\nThree ways to use this match, pick one:\n\n1. PowerGrade (.drx)\n   Park the playhead on the clip, then run \"Save as PowerGrade.py\" from Workspace > Scripts\n   (copy it to Resolve's Scripts/Utility folder first) or paste it into Workspace > Console.\n   Resolve applies the LUT, grabs a still and saves a .drx in this folder.\n   Lumagraft cannot write a .drx by itself: the format is Resolve's own and only Resolve writes it.\n\n2. DCTL (keeps the camera conversion separate from the look, with exposure and white balance sliders)\n   Copy Lumagraft_{name}.dctl AND {look_file} together into Resolve's LUT folder\n   (Project Settings > Color Management > Open LUT Folder), refresh, then add a DCTL effect to a node.\n   DCTL needs Resolve Studio.\n\n3. Plain LUT\n   {cube_file} goes from the camera's log straight to the graded picture.\n   The _LookOnly version leaves out this clip's exposure and white balance correction, for reuse on other clips.\n\nSet the clip's data levels to match the report ({} levels) and do not add another input transform before the LUT.\n",
            if target.range == SignalRange::Legal { "video" } else { "full" }))?;
    }
    if opt.premiere {
        let d = dir.join("Premiere Pro");
        let cube_file = format!("Lumagraft_{name}_{cam}.cube");
        let lut_name = cube_file.trim_end_matches(".cube").to_string();
        put(d.join(&cube_file), combined(65, true))?;
        let mut put_bytes = |path: PathBuf, data: &[u8]| -> io::Result<()> {
            if let Some(p) = path.parent() {
                fs::create_dir_all(p)?;
            }
            fs::write(&path, data)?;
            extra.push(path);
            Ok(())
        };
        for (rel, data) in PREMIERE_PANEL {
            put_bytes(d.join("Lumagraft Panel").join(rel), data)?;
        }
        put_bytes(d.join("Lumagraft Panel.ccx"), &zip_stored(PREMIERE_PANEL))?;
        // Installing is a convenience; a failure (no permission, no Premiere) must not fail the export.
        let installed = if opt.install_premiere_lut {
            premiere_lut_dir().and_then(|lut_dir| install_lut(&d.join(&cube_file), &lut_dir).ok())
        } else {
            None
        };
        let step1 = match &installed {
            Some(p) => format!("1. The LUT is already installed for Premiere:\n   {}\n   Restart Premiere Pro once so it appears in the Input LUT list.", p.display()),
            None => format!("1. Install the LUT: copy {cube_file} into Premiere's Input LUT folder (create it if missing), then restart Premiere Pro.\n   macOS:   ~/Library/Application Support/Adobe/Common/LUTs/Technical\n   Windows: C:\\Users\\<you>\\AppData\\Roaming\\Adobe\\Common\\LUTs\\Technical\n   (Or skip this and use Input LUT > Browse... in step 3.)"),
        };
        if let Some(p) = installed {
            extra.push(p);
        }
        put(d.join("README.txt"), format!(
"Lumagraft for Premiere Pro\n\n{step1}\n\n2. Select the clips in the timeline and add Lumetri Color.\n   With the Lumagraft panel (optional, Premiere Pro 25.6 or later): Window > UXP Plugins > Lumagraft,\n   then click \"Add Lumetri Color\".\n   To install the panel, double-click \"Lumagraft Panel.ccx\" (Creative Cloud installs it and warns that it is\n   not from the marketplace), or load the \"Lumagraft Panel\" folder with Adobe's UXP Developer Tool.\n   Without the panel: drag Lumetri Color onto the clips from the Effects panel.\n\n3. In Lumetri Color > Basic Correction > Input LUT, choose {lut_name}.\n   This click is always done by hand: Premiere's plugin API (UXP) has no way to set the Input LUT.\n   Use Input LUT, not Creative > Look: the file expects the camera's untouched log signal.\n\n4. Turn off any automatic log conversion for the clip first\n   (Modify > Interpret Footage > Color: no input LUT, no colour space override),\n   otherwise the log is converted twice.\n\nMany clips: set the LUT once as the clip's Input LUT instead (Project panel, right-click the clip >\nModify > Interpret Footage, Input LUT > Browse, choose {cube_file}). Then in the Lumagraft panel select\nthat clip in the timeline, click Learn, select the other clips and click Apply: the panel sets the same\nInput LUT on all of them in one undo step. Use either this or Lumetri's Input LUT for a clip, not both.\n\nThe panel has been tested against stand-ins for Premiere's API, not inside Premiere Pro itself.\nIf it reports an error, steps 1, 3 and 4 work without it.\n"))?;
    }
    if opt.capcut {
        let d = dir.join("CapCut");
        let cube_file = format!("Lumagraft_{name}_{cam}_33.cube");
        // 33 points: the size every CapCut build accepts.
        put(d.join(&cube_file), combined(33, true))?;
        let installed = if opt.install_capcut_lut {
            capcut_lut_dir().and_then(|lut_dir| install_lut(&d.join(&cube_file), &lut_dir).ok())
        } else {
            None
        };
        let where_ = match &installed {
            Some(p) => format!("{} (a copy Lumagraft keeps there, so it still works if you move this folder)", p.display()),
            None => cube_file.clone(),
        };
        if let Some(p) = installed {
            extra.push(p);
        }
        put(d.join("README.txt"), format!(
"Lumagraft for CapCut\n\nCapCut has no plugin system, so the LUT has to be imported by hand, once, in the desktop app:\n\n1. Select the clip, open Adjustment > LUT, click Import and choose\n   {where_}.\n2. Double-click the LUT to apply it to the clip, and leave Intensity at 100.\n3. Leave CapCut's own log / colour-space conversion for the clip off, so the LUT sees the camera's log signal.\n\nLUT import is a CapCut desktop feature; the mobile and web versions may not offer it.\nCapCut applies LUTs at lower precision than Resolve or Premiere, so expect small differences in very saturated colours.\n"))?;
    }
    written.extend(extra);
    Ok(written)
}
