//! Commands the user interface calls. `Session` holds the plain logic so it can
//! be tested without a window; the `#[tauri::command]` functions only forward.

use crate::image::data_url;
use lumagraft_core::accuracy;
use lumagraft_core::colorspace::{preset, ColorSpace, SignalRange, WorkingConverter, PRESETS};
use lumagraft_core::export::{report_text, write_bundle, ExportOptions};
use lumagraft_core::matcher::MatchMode;
use lumagraft_core::media::{self, Certainty, ClipInfo, Frame, Tools};
use lumagraft_core::normalize::NormalizeOptions;
use lumagraft_core::session::{run_match, weak_mask, MatchOutcome, MatchRequest, THRESHOLD_MEAN, THRESHOLD_P99};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const PREVIEW_WIDTH: usize = 960;
const ANALYSIS_WIDTH: usize = 640;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct PresetView {
    id: &'static str,
    label: &'static str,
    maker: &'static str,
    display: bool,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ClipView {
    role: String,
    path: String,
    name: String,
    width: u32,
    height: u32,
    codec: String,
    pix_fmt: String,
    bit_depth: u32,
    duration: f64,
    is_image: bool,
    camera: String,
    tag_transfer: String,
    tag_primaries: String,
    tag_range: String,
    preset_id: Option<String>,
    curve: String,
    gamut: String,
    range: String,
    certainty: String,
    evidence: String,
    chosen_by_user: bool,
    thumb: String,
}

struct Loaded {
    info: ClipInfo,
    preset_id: Option<&'static str>,
    range: SignalRange,
    certainty: Certainty,
    evidence: String,
    chosen_by_user: bool,
    thumb: String,
}

impl Loaded {
    fn space(&self) -> Option<ColorSpace> {
        self.preset_id.and_then(preset).map(|p| ColorSpace::new(p.curve, p.gamut, self.range))
    }
    fn view(&self, role: &str) -> ClipView {
        let p = self.preset_id.and_then(preset);
        let or = |s: &str| if s.is_empty() { "untagged".to_string() } else { s.to_string() };
        ClipView {
            role: role.to_string(),
            path: self.info.path.display().to_string(),
            name: self.info.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
            width: self.info.width,
            height: self.info.height,
            codec: self.info.codec.clone(),
            pix_fmt: self.info.pix_fmt.clone(),
            bit_depth: self.info.bit_depth,
            duration: self.info.duration,
            is_image: self.info.is_image,
            camera: self.info.camera.clone(),
            tag_transfer: or(&self.info.color_transfer),
            tag_primaries: or(&self.info.color_primaries),
            tag_range: or(&self.info.color_range),
            preset_id: self.preset_id.map(|s| s.to_string()),
            curve: p.map(|p| p.curve.name().to_string()).unwrap_or_default(),
            gamut: p.map(|p| p.gamut.name.to_string()).unwrap_or_default(),
            range: if self.range == SignalRange::Legal { "video" } else { "full" }.to_string(),
            certainty: match (&self.certainty, self.chosen_by_user) {
                (_, true) => "chosen",
                (Certainty::Stated, _) => "stated",
                (Certainty::Guessed, _) => "guessed",
                (Certainty::Unknown, _) => "unknown",
            }
            .to_string(),
            evidence: self.evidence.clone(),
            chosen_by_user: self.chosen_by_user,
            thumb: self.thumb.clone(),
        }
    }
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub struct MatchOptions {
    pub exposure: bool,
    pub white_balance: bool,
    pub skin: bool,
    pub frames: usize,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct PreviewView {
    width: usize,
    height: usize,
    time: f64,
    before: String,
    after: String,
    /// Share of this frame flagged as weak, and a translucent overlay marking it.
    weak_fraction: f64,
    weak: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MatchView {
    mode: String,
    label: String,
    score: f64,
    meets_thresholds: bool,
    threshold_mean: f64,
    threshold_p99: f64,
    mean: f64,
    p95: f64,
    p99: f64,
    skin_mean: Option<f64>,
    coverage: f64,
    exposure_stops: f64,
    wb_red: f64,
    wb_blue: f64,
    reasons: Vec<String>,
    report: String,
    preview: PreviewView,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AccuracyRow {
    group: String,
    case: String,
    mean: f64,
    p99: f64,
    worst: f64,
    result: String,
}

struct Matched {
    outcome: MatchOutcome,
    target_space: ColorSpace,
    source_space: Option<ColorSpace>,
}

#[derive(Default)]
pub struct Session {
    tools: Option<Tools>,
    clips: HashMap<String, Loaded>,
    matched: Option<Matched>,
}

impl Session {
    fn tools(&mut self) -> Result<Tools, String> {
        if self.tools.is_none() {
            self.tools = Some(Tools::locate()?);
        }
        Ok(self.tools.clone().unwrap())
    }

    pub fn load(&mut self, role: &str, path: &Path) -> Result<ClipView, String> {
        if !["target", "reference", "source"].contains(&role) {
            return Err(format!("unknown slot '{role}'"));
        }
        let tools = self.tools()?;
        let info = media::probe(&tools, path)?;
        let mut det = media::detect(&info);
        // The graded reference must be a display format; default to Rec.709 when untagged.
        if role == "reference" && det.preset_id.and_then(preset).map_or(true, |p| !p.curve.is_display()) {
            det.preset_id = Some("rec709");
            det.certainty = Certainty::Guessed;
            det.evidence = "Assumed Rec.709 gamma 2.4, the usual format of a graded picture.".to_string();
        }
        let (w, h) = media::analysis_size(&info, 480);
        let t = media::sample_times(&info, 1)[0];
        let frame = media::read_frame(&tools, &info, t, w, h)?;
        let loaded = Loaded {
            info,
            preset_id: det.preset_id,
            range: det.range,
            certainty: det.certainty,
            evidence: det.evidence,
            chosen_by_user: false,
            thumb: data_url(frame.width, frame.height, &frame.pixels),
        };
        let view = loaded.view(role);
        self.clips.insert(role.to_string(), loaded);
        self.matched = None;
        Ok(view)
    }

    pub fn set_space(&mut self, role: &str, preset_id: &str, range: &str) -> Result<ClipView, String> {
        let p = preset(preset_id).ok_or_else(|| format!("unknown format '{preset_id}'"))?;
        if role == "reference" && !p.curve.is_display() {
            return Err("The graded reference must be a display format such as Rec.709.".to_string());
        }
        let clip = self.clips.get_mut(role).ok_or("no clip loaded in that slot")?;
        clip.preset_id = Some(p.id);
        clip.range = if range == "full" { SignalRange::Full } else { SignalRange::Legal };
        clip.chosen_by_user = true;
        clip.evidence = "Set by you.".to_string();
        self.matched = None;
        Ok(clip.view(role))
    }

    pub fn clear(&mut self, role: &str) {
        self.clips.remove(role);
        self.matched = None;
    }

    fn render(&self, tools: &Tools, time: f64) -> Result<PreviewView, String> {
        let m = self.matched.as_ref().ok_or("run a match first")?;
        let target = self.clips.get("target").ok_or("no target clip")?;
        let (w, h) = media::analysis_size(&target.info, PREVIEW_WIDTH);
        let frame: Frame = media::read_frame(tools, &target.info, time, w, h)?;
        let conv = WorkingConverter::new(m.target_space);
        let gains = m.outcome.normalization.gains;
        let after: Vec<_> = frame.pixels.iter().map(|p| m.outcome.model.apply_clip(&conv, *p, gains)).collect();
        let weak = weak_mask(&m.outcome.model, m.target_space, gains, &frame.pixels);
        let weak_fraction = weak.iter().filter(|w| **w).count() as f64 / weak.len().max(1) as f64;
        // Overlay: the graded picture with weak areas tinted magenta.
        let overlay: Vec<_> = after.iter().zip(&weak).map(|(p, w)| if *w { [p[0] * 0.45 + 0.55, p[1] * 0.45, p[2] * 0.45 + 0.50] } else { *p }).collect();
        Ok(PreviewView {
            width: w,
            height: h,
            time,
            before: data_url(w, h, &frame.pixels),
            after: data_url(w, h, &after),
            weak_fraction,
            weak: data_url(w, h, &overlay),
        })
    }

    pub fn run(&mut self, opt: MatchOptions) -> Result<MatchView, String> {
        let tools = self.tools()?;
        let target = self.clips.get("target").ok_or("Add the clip you want to grade.")?;
        let reference = self.clips.get("reference").ok_or("Add the graded reference.")?;
        let tspace = target.space().ok_or("Choose the target clip's log format.")?;
        let display = reference.space().ok_or("Choose the reference's display format.")?;
        let frames = opt.frames.clamp(1, 12);

        let tsize = media::analysis_size(&target.info, ANALYSIS_WIDTH);
        let tpix = media::read_samples(&tools, &target.info, &media::sample_times(&target.info, frames), tsize)?;
        let rsize = media::analysis_size(&reference.info, ANALYSIS_WIDTH);
        let rtimes = media::sample_times(&reference.info, frames);
        let rpix = media::read_samples(&tools, &reference.info, &rtimes, rsize)?;

        let mut spix = Vec::new();
        let mut sspace = None;
        if let Some(src) = self.clips.get("source") {
            let s = src.space().ok_or("Choose the log format of the reference before grading.")?;
            let a = src.info.width as f64 / src.info.height as f64;
            let b = reference.info.width as f64 / reference.info.height as f64;
            if (a / b - 1.0).abs() > 0.01 {
                return Err("The reference before and after grading have different shapes. They need to be the same frames, uncropped.".to_string());
            }
            if !src.info.is_image && !reference.info.is_image && (src.info.duration - reference.info.duration).abs() > 0.5 {
                return Err("The reference before and after grading have different lengths. They need to be the same clip.".to_string());
            }
            spix = media::read_samples(&tools, &src.info, &rtimes, rsize)?;
            sspace = Some(s);
        }
        let outcome = run_match(&MatchRequest {
            target: &tpix,
            target_space: tspace,
            reference: &rpix,
            display,
            reference_source: sspace.map(|s| (spix.as_slice(), s)),
            normalize: NormalizeOptions { exposure: opt.exposure, white_balance: opt.white_balance, max_stops: 3.0 },
            protect_skin: opt.skin,
            lut_size: 33,
        });
        let time = media::sample_times(&target.info, 1)[0];
        let report = report_text(&outcome, tspace, sspace);
        self.matched = Some(Matched { outcome, target_space: tspace, source_space: sspace });
        let preview = self.render(&tools, time)?;
        let m = self.matched.as_ref().unwrap();
        let (c, r, n) = (&m.outcome.confidence, &m.outcome.report, &m.outcome.normalization);
        Ok(MatchView {
            mode: if r.mode == MatchMode::Paired { "paired" } else { "reference-only" }.to_string(),
            label: c.label.to_string(),
            score: c.score,
            meets_thresholds: c.meets_thresholds,
            threshold_mean: THRESHOLD_MEAN,
            threshold_p99: THRESHOLD_P99,
            mean: r.holdout.mean,
            p95: r.holdout.p95,
            p99: r.holdout.p99,
            skin_mean: r.skin_holdout.map(|s| s.mean),
            coverage: m.outcome.target_coverage,
            exposure_stops: n.exposure_stops,
            wb_red: n.wb[0],
            wb_blue: n.wb[2],
            reasons: c.reasons.clone(),
            report,
            preview,
        })
    }

    pub fn preview(&mut self, time: f64) -> Result<PreviewView, String> {
        let tools = self.tools()?;
        self.render(&tools, time)
    }

    pub fn export(&self, dir: &Path, name: &str, editors: &[String]) -> Result<Vec<String>, String> {
        let m = self.matched.as_ref().ok_or("Run a match before exporting.")?;
        let has = |e: &str| editors.iter().any(|x| x == e);
        let opt = ExportOptions { name: name.to_string(), resolve: has("resolve"), premiere: has("premiere"), capcut: has("capcut"), install_premiere_lut: has("premiere") };
        let files = write_bundle(dir, &m.outcome, m.target_space, m.source_space, &opt).map_err(|e| format!("Could not write to {}: {e}", dir.display()))?;
        Ok(files.iter().map(|p| p.display().to_string()).collect())
    }
}

#[derive(Default)]
pub struct AppState(pub Mutex<Session>);

fn lock<'a>(state: &'a tauri::State<'a, AppState>) -> std::sync::MutexGuard<'a, Session> {
    state.0.lock().unwrap_or_else(|e| e.into_inner())
}

#[tauri::command]
pub fn list_presets() -> Vec<PresetView> {
    PRESETS.iter().map(|p| PresetView { id: p.id, label: p.label, maker: p.maker, display: p.curve.is_display() }).collect()
}

/// Clips named on the command line (`--reference`, `--source`, `--target`), so the
/// app can be opened on a set of files from a script or a file manager action.
#[tauri::command]
pub fn launch_files() -> Vec<(String, String)> {
    let args: Vec<String> = std::env::args().collect();
    let mut out = Vec::new();
    for role in ["reference", "source", "target"] {
        if let Some(i) = args.iter().position(|a| a == &format!("--{role}")) {
            if let Some(p) = args.get(i + 1) {
                out.push((role.to_string(), p.clone()));
            }
        }
    }
    out
}

#[tauri::command]
pub fn tool_status(state: tauri::State<AppState>) -> Result<String, String> {
    lock(&state).tools().map(|t| t.ffmpeg.display().to_string())
}

#[tauri::command(async)]
pub fn load_clip(state: tauri::State<AppState>, role: String, path: String) -> Result<ClipView, String> {
    lock(&state).load(&role, &PathBuf::from(path))
}

#[tauri::command]
pub fn set_space(state: tauri::State<AppState>, role: String, preset_id: String, range: String) -> Result<ClipView, String> {
    lock(&state).set_space(&role, &preset_id, &range)
}

#[tauri::command]
pub fn clear_clip(state: tauri::State<AppState>, role: String) {
    lock(&state).clear(&role)
}

#[tauri::command(async)]
pub fn match_now(state: tauri::State<AppState>, options: MatchOptions) -> Result<MatchView, String> {
    lock(&state).run(options)
}

#[tauri::command(async)]
pub fn preview_at(state: tauri::State<AppState>, time: f64) -> Result<PreviewView, String> {
    lock(&state).preview(time)
}

#[tauri::command(async)]
pub fn export_bundle(state: tauri::State<AppState>, dir: String, name: String, editors: Vec<String>) -> Result<Vec<String>, String> {
    lock(&state).export(&PathBuf::from(dir), &name, &editors)
}

#[tauri::command(async)]
pub fn self_test() -> Vec<AccuracyRow> {
    accuracy::run(|_| {})
        .into_iter()
        .map(|r| AccuracyRow {
            group: r.group.to_string(),
            case: r.case,
            mean: r.stats.mean,
            p99: r.stats.p99,
            worst: r.stats.max,
            result: match r.pass {
                Some(true) => "pass",
                Some(false) => "fail",
                None => "reported",
            }
            .to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumagraft_core::synth::*;
    use std::process::Command;

    fn clip(dir: &Path, name: &str, signal: &[lumagraft_core::math::Vec3]) -> PathBuf {
        let ppm = dir.join(format!("{name}.ppm"));
        media::write_ppm(&ppm, 640, 360, signal).unwrap();
        let out = dir.join(name);
        let ok = Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-loop", "1", "-framerate", "24", "-i"])
            .arg(&ppm)
            .args(["-t", "1", "-vf", "scale=out_color_matrix=bt709:out_range=tv", "-color_range", "tv", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-c:v", "prores_ks", "-profile:v", "3", "-pix_fmt", "yuv422p10le"])
            .arg(&out)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        out
    }

    /// The whole app flow without a window: load three clips, match, scrub, export.
    #[test]
    fn session_flow() {
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            eprintln!("ffmpeg not installed; skipping");
            return;
        }
        let dir = std::env::temp_dir().join(format!("lumagraft_app_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let rs = ColorSpace::from_preset("slog3-sgamut3cine", SignalRange::Legal).unwrap();
        let ts = ColorSpace::from_preset("clog3-cinema", SignalRange::Legal).unwrap();
        let rc = WorkingConverter::new(rs);
        let src = encode_camera(&scene_image(Scene::General, 640, 360, 3), rs, 0, 0.0, 1);
        let graded: Vec<_> = src.iter().map(|p| Look::WarmFade.apply(rc.to_linear_ap1(*p))).collect();
        let tgt = encode_camera(&scene_image(Scene::General, 640, 360, 8), ts, 0, 0.0, 2);
        let (a, b, c) = (clip(&dir, "ref_S-Log3-Cine.mov", &src), clip(&dir, "ref_graded.mov", &graded), clip(&dir, "shot_CLog3.mov", &tgt));

        let mut s = Session::default();
        let opts = MatchOptions { exposure: false, white_balance: false, skin: true, frames: 2 };
        assert!(s.run(opts).is_err(), "matching with nothing loaded must explain what is missing");
        let rv = s.load("reference", &b).unwrap();
        assert_eq!(rv.preset_id.as_deref(), Some("rec709"));
        let tv = s.load("target", &c).unwrap();
        assert_eq!(tv.preset_id.as_deref(), Some("clog3-cinema"));
        assert!(tv.thumb.starts_with("data:image/bmp;base64,"));

        // Reference only: an estimate, never "exact".
        let est = s.run(opts).unwrap();
        assert_eq!(est.mode, "reference-only");
        assert_eq!(est.label, "Estimate");
        assert!(!est.meets_thresholds && est.score <= 60.0);

        // Add the ungraded reference: exact, paired.
        let sv = s.load("source", &a).unwrap();
        assert_eq!(sv.preset_id.as_deref(), Some("slog3-sgamut3cine"));
        let m = s.run(opts).unwrap();
        assert_eq!(m.mode, "paired");
        assert!(m.meets_thresholds, "mean {} p99 {}", m.mean, m.p99);
        assert_eq!(m.label, "Exact match");
        assert!(m.preview.after.len() > 1000 && m.preview.width == 640);
        let p = s.preview(0.8).unwrap();
        assert!((p.time - 0.8).abs() < 1e-9);

        // A log format is refused for the graded reference; overriding the target works.
        assert!(s.set_space("reference", "vlog-vgamut", "video").is_err());
        assert!(s.export(&dir.join("x"), "n", &["resolve".into()]).is_ok());
        let v = s.set_space("target", "clog2-cinema", "full").unwrap();
        assert_eq!(v.certainty, "chosen");
        assert!(s.export(&dir.join("y"), "n", &["resolve".into()]).is_err(), "changing a format must invalidate the old match");

        s.set_space("target", "clog3-cinema", "video").unwrap();
        s.run(opts).unwrap();
        let files = s.export(&dir.join("out"), "Warm Fade", &["resolve".into(), "capcut".into()]).unwrap();
        assert!(files.iter().any(|f| f.ends_with(".dctl")) && files.iter().any(|f| f.contains("CapCut")));
        assert!(!files.iter().any(|f| f.contains("Premiere")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
