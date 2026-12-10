//! Commands the user interface calls. `Session` holds the plain logic so it can
//! be tested without a window; the `#[tauri::command]` functions only forward.

use crate::image::data_url;
use lumagraft_core::accuracy;
use lumagraft_core::colorspace::{preset, ColorSpace, SignalRange, WorkingConverter, PRESETS};
use lumagraft_core::editors::{self, resolve::Applied};
use lumagraft_core::export::{capcut_lut_dir, report_text, safe_name, write_bundle, ExportOptions};
use lumagraft_core::shotmatch::{match_shot, shot_stats, write_shot_bundle, ShotOut};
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
    /// The person's exposure change for their footage, in stops.
    #[serde(default)]
    pub fix_stops: f64,
    /// Where they clicked something white or grey: [x, y] as fractions of the
    /// picture, and the time of the frame shown.
    #[serde(default)]
    pub fix_white: Option<[f64; 3]>,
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
    /// Name of the built-in look, when one is used instead of a reference.
    style: Option<String>,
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

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ShotsView {
    folder: String,
    report: String,
    count: usize,
    with_look: bool,
}

/// What an editor action did, in words for the person.
fn applied_text(a: Applied) -> String {
    match a {
        Applied::Done(r) => {
            // The bridge writes "stamp\napplied N\nlog..."; show the part after the stamp.
            let body: Vec<&str> = r.lines().skip(1).collect();
            format!("Done in Resolve.\n{}", body.join("\n"))
        }
        Applied::UseMenu(m) => format!("Lumagraft could not reach Resolve directly, so the grade is waiting for it.\n{m}"),
    }
}

#[derive(Default)]
pub struct Session {
    tools: Option<Tools>,
    clips: HashMap<String, Loaded>,
    matched: Option<Matched>,
    last_export: Option<(PathBuf, String)>,
    last_shots: Option<PathBuf>,
    /// More clips to grade besides the target (the hero): matched to it, then given the look.
    others: Vec<PathBuf>,
    /// A built-in look chosen instead of a reference clip.
    style: Option<String>,
    /// Add Lumagraft's film halation in Resolve (on the template's Halation node).
    halation: bool,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SendView {
    editor: String,
    /// One line: what happened.
    headline: String,
    /// What the person does next, if anything.
    steps: Vec<String>,
    /// Details (the bridge or installer output).
    detail: String,
    folder: String,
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
        let tspace = target.space().ok_or("Choose the target clip's log format.")?;
        let frames = opt.frames.clamp(1, 12);
        let style = self.style.as_deref().and_then(lumagraft_core::styles::style);

        let tsize = media::analysis_size(&target.info, ANALYSIS_WIDTH);
        let tpix = media::read_samples(&tools, &target.info, &media::sample_times(&target.info, frames), tsize)?;
        // A built-in look stands in for a reference clip with its ungraded version.
        let (rpix, display, spix, sspace) = if let Some(st) = style {
            let (src, space, graded) = st.reference_pair();
            (graded, ColorSpace::rec709(), src, Some(space))
        } else {
        let reference = self.clips.get("reference").ok_or("Add the graded reference, or pick a built-in look.")?;
        let display = reference.space().ok_or("Choose the reference's display format.")?;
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
            (rpix, display, spix, sspace)
        };
        // The person's own exposure / white-balance fix: the picked patch's colour.
        let white = match opt.fix_white {
            Some([x, y, t]) => {
                let (w, h) = media::analysis_size(&target.info, PREVIEW_WIDTH);
                let frame = media::read_frame(&tools, &target.info, t, w, h)?;
                let conv = WorkingConverter::new(tspace);
                let (cx, cy) = ((x.clamp(0.0, 1.0) * (w - 1) as f64).round() as i64, (y.clamp(0.0, 1.0) * (h - 1) as f64).round() as i64);
                let mut sum = [0.0; 3];
                let mut n = 0.0;
                for dy in -3..=3 {
                    for dx in -3..=3 {
                        let (px, py) = (cx + dx, cy + dy);
                        if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                            let l = conv.to_linear_ap1(frame.pixels[py as usize * w + px as usize]);
                            sum = [sum[0] + l[0], sum[1] + l[1], sum[2] + l[2]];
                            n += 1.0;
                        }
                    }
                }
                if sum.iter().any(|c| *c <= 1e-6 * n) {
                    return Err("That spot is too dark to read its colour. Click something white or light grey.".to_string());
                }
                Some([sum[0] / n, sum[1] / n, sum[2] / n])
            }
            None => None,
        };
        let fix = (white.is_some() || opt.fix_stops != 0.0).then(|| lumagraft_core::normalize::gains_from_fix(white, opt.fix_stops));
        let outcome = run_match(&MatchRequest {
            target: &tpix,
            target_space: tspace,
            reference: &rpix,
            display,
            reference_source: sspace.map(|s| (spix.as_slice(), s)),
            // A built-in look has no scene of its own to match exposure to.
            normalize: NormalizeOptions { exposure: opt.exposure && style.is_none(), white_balance: opt.white_balance && style.is_none(), max_stops: 3.0 },
            protect_skin: opt.skin,
            lut_size: 33, fix,
        });
        let time = media::sample_times(&target.info, 1)[0];
        let report = report_text(&outcome, tspace, sspace);
        self.matched = Some(Matched { outcome, target_space: tspace, source_space: sspace });
        let preview = self.render(&tools, time)?;
        let m = self.matched.as_ref().unwrap();
        let (c, r, n) = (&m.outcome.confidence, &m.outcome.report, &m.outcome.normalization);
        Ok(MatchView {
            mode: if r.mode == MatchMode::Paired { "paired" } else { "reference-only" }.to_string(),
            style: style.map(|s| s.name.to_string()),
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

    /// Use a built-in look instead of a reference clip (None: back to the reference).
    pub fn set_style(&mut self, id: Option<String>) -> Result<(), String> {
        if let Some(i) = &id {
            lumagraft_core::styles::style(i).ok_or(format!("unknown look '{i}'"))?;
        }
        self.style = id;
        self.matched = None;
        Ok(())
    }

    /// Add film halation when grading in Resolve. A creative add on its own node,
    /// left out of the match and the preview.
    pub fn set_halation(&mut self, on: bool) {
        self.halation = on;
    }

    fn job_options(&self) -> editors::resolve::JobOptions {
        editors::resolve::JobOptions { halation: self.halation }
    }

    /// How much of the look to use (0..1). Re-renders the preview; every export follows.
    pub fn set_strength(&mut self, strength: f64, time: f64) -> Result<PreviewView, String> {
        let m = self.matched.as_mut().ok_or("Run a match first.")?;
        m.outcome.model.strength = strength.clamp(0.0, 1.0);
        let tools = self.tools()?;
        self.render(&tools, time)
    }

    pub fn preview(&mut self, time: f64) -> Result<PreviewView, String> {
        let tools = self.tools()?;
        self.render(&tools, time)
    }

    pub fn export(&mut self, dir: &Path, name: &str, editors: &[String]) -> Result<Vec<String>, String> {
        let m = self.matched.as_ref().ok_or("Run a match before exporting.")?;
        let has = |e: &str| editors.iter().any(|x| x == e);
        self.last_export = None;
        let opt = ExportOptions { name: name.to_string(), resolve: has("resolve"), premiere: has("premiere"), capcut: has("capcut"), install_premiere_lut: has("premiere"), install_capcut_lut: has("capcut") };
        let files = write_bundle(dir, &m.outcome, m.target_space, m.source_space, &opt).map_err(|e| format!("Could not write to {}: {e}", dir.display()))?;
        self.last_export = Some((dir.to_path_buf(), name.to_string()));
        Ok(files.iter().map(|p| p.display().to_string()).collect())
    }

    /// Put the current match on the clips selected in Resolve's timeline (or the
    /// clip under the playhead), as a new colour version named "Lumagraft".
    pub fn apply_in_resolve(&self, name: &str) -> Result<String, String> {
        let m = self.matched.as_ref().ok_or("Run a match first.")?;
        let dir = editors::resolve::bridge_dir().join("luts");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mut lut = m.outcome.model.bake(m.target_space, m.outcome.normalization.gains, 65);
        lut.title = format!("Lumagraft {name}");
        let path = dir.join(format!("Lumagraft_{}.cube", safe_name(name)));
        std::fs::write(&path, lut.to_cube_string()).map_err(|e| e.to_string())?;
        // The same grade as two LUTs for a node tree: balance (exposure, white
        // balance) then the look. Used when a node template is saved in Resolve.
        let gains = m.outcome.normalization.gains;
        let balance = dir.join(format!("Lumagraft_{}_Balance.cube", safe_name(name)));
        let mut b = lumagraft_core::shotmatch::balance_lut(m.target_space, m.target_space, gains, 65);
        b.title = format!("Lumagraft {name}: balance");
        std::fs::write(&balance, b.to_cube_string()).map_err(|e| e.to_string())?;
        let look = dir.join(format!("Lumagraft_{}_Look.cube", safe_name(name)));
        let mut l = m.outcome.model.bake(m.target_space, [1.0; 3], 65);
        l.title = format!("Lumagraft {name}: look");
        std::fs::write(&look, l.to_cube_string()).map_err(|e| e.to_string())?;
        // And as editable nodes: CST, exposure + white balance and contrast +
        // saturation as CDL wheels, the look, the output transform.
        let grade = lumagraft_core::nodes::NodeGrade::build(&m.outcome.model, m.target_space, gains, 65)
            .write(&dir, &format!("Lumagraft_{}_Nodes", safe_name(name)))
            .map_err(|e| e.to_string())?;
        let a = editors::resolve::apply_with(&[editors::resolve::Rule { clip: None, lut: &path, split: Some((&balance, &look)), grade: Some(&grade) }], self.job_options()).map_err(|e| e.to_string())?;
        Ok(applied_text(a))
    }

    /// Clips sent from Resolve with Workspace > Scripts > "Lumagraft - Send Clips to Lumagraft".
    pub fn resolve_clips() -> Result<Vec<String>, String> {
        let clips = editors::resolve::sent_clips().map_err(|_| "No clips sent from Resolve yet. In Resolve, select the clips and choose Workspace > Scripts > Lumagraft - Send Clips to Lumagraft. (Restart Resolve once after installing Lumagraft so the entry appears.)".to_string())?;
        let mut seen = std::collections::HashSet::new();
        Ok(clips.into_iter().map(|(p, _)| p.display().to_string()).filter(|p| seen.insert(p.clone())).collect())
    }

    /// Match other shots to the target clip (the hero): exposure and white balance
    /// from the scene, plus the current look when there is one.
    pub fn match_shots(&mut self, shots: &[String], out: &Path) -> Result<ShotsView, String> {
        let tools = self.tools()?;
        let hero = self.clips.get("target").ok_or("Add the hero shot as the Target first: the other shots are matched to it.")?;
        let hspace = hero.space().ok_or("Choose the target clip's log format.")?;
        let hero_path = hero.info.path.clone();
        let shots: Vec<PathBuf> = shots.iter().map(PathBuf::from).filter(|p| *p != hero_path).collect();
        if shots.is_empty() {
            return Err("Add at least one other shot.".to_string());
        }
        let read = |info: &ClipInfo| media::read_samples(&tools, info, &media::sample_times(info, 5), media::analysis_size(info, 480));
        let hstats = shot_stats(&read(&hero.info)?, hspace);
        let opt = NormalizeOptions::default();
        let mut results = Vec::new();
        for p in &shots {
            let info = media::probe(&tools, p)?;
            let det = media::detect(&info);
            let mut space = det.preset_id.and_then(preset).map(|pr| ColorSpace::new(pr.curve, pr.gamut, det.range)).filter(|s| !s.curve.is_display());
            let mut assumed = false;
            if space.is_none() {
                space = Some(hspace);
                assumed = true;
            }
            let space = space.unwrap();
            let mut r = match_shot(&hstats, &read(&info)?, space, &opt);
            if assumed {
                r.notes.insert(0, "Camera format not recognised; assumed the same as the hero.".to_string());
            }
            results.push((p.clone(), space, r));
        }
        let outs: Vec<ShotOut> = results.iter().map(|(p, s, r)| ShotOut { media_path: p, space: *s, result: r }).collect();
        let look = self.matched.as_ref().map(|m| (&m.outcome.model, m.outcome.normalization.gains));
        write_shot_bundle(out, &hero_path, hspace, &outs, look).map_err(|e| format!("Could not write to {}: {e}", out.display()))?;
        self.last_shots = Some(out.to_path_buf());
        Ok(ShotsView {
            folder: out.display().to_string(),
            report: std::fs::read_to_string(out.join("shot-report.txt")).unwrap_or_default(),
            count: results.len(),
            with_look: look.is_some(),
        })
    }

    /// Put each matched shot's LUT on its clip in Resolve.
    pub fn apply_shots_in_resolve(&self) -> Result<String, String> {
        let dir = self.last_shots.as_ref().ok_or("Match the shots first.")?;
        editors::resolve::apply_shots_with(dir, self.job_options()).map(applied_text).map_err(|e| e.to_string())
    }

    /// Clips to grade besides the target. The target stays the hero shot.
    pub fn set_others(&mut self, paths: &[String]) -> usize {
        let hero = self.clips.get("target").map(|c| c.info.path.clone());
        let mut seen = std::collections::HashSet::new();
        self.others = paths.iter().map(PathBuf::from).filter(|p| Some(p) != hero.as_ref() && seen.insert(p.clone())).collect();
        self.others.len()
    }

    /// One click: write everything for `editor` into the Lumagraft library folder
    /// and put it in the editor as far as that editor allows.
    pub fn send(&mut self, editor: &str, name: &str) -> Result<SendView, String> {
        let dir = editors::library_dir().join(safe_name(name));
        self.export(&dir, name, &[editor.to_string()])?;
        let others: Vec<String> = self.others.iter().map(|p| p.display().to_string()).collect();
        let shots = if others.is_empty() { None } else { Some(self.match_shots(&others, &dir.join("Shots"))?) };
        let n = 1 + others.len();
        let folder = dir.display().to_string();
        let clips = if n == 1 { "the clip".to_string() } else { format!("{n} clips") };
        Ok(match editor {
            "resolve" => {
                let text = if shots.is_some() { self.apply_shots_in_resolve()? } else { self.apply_in_resolve(name)? };
                let done = text.starts_with("Done");
                let tree = "Want the match as nodes you can edit (CST, Exposure + White Balance and Contrast + Saturation on the wheels, windows, diffusion + halation, haze, curves, look, output)? Once, on any clip in Resolve: press Alt+S eight times so it has 9 nodes, then Workspace > Scripts > Lumagraft - Save Node Template. From then on every clip gets that tree with the match filled in.".to_string();
                SendView {
                    editor: editor.into(),
                    headline: if done { format!("Applied in Resolve to {clips}, as a new colour version \"Lumagraft\".") } else { "Resolve did not answer, so the grade is waiting for it.".into() },
                    steps: if done {
                        let mut v = vec!["Keep editing. To compare, switch the clip's colour version back to \"Version 1\".".to_string()];
                        if !editors::resolve::template_saved() {
                            v.push(tree.clone());
                        }
                        v
                    } else {
                        vec![
                            "In Resolve: Workspace > Scripts > Lumagraft - Apply Grade (restart Resolve once if the entry is missing).".into(),
                            "For one click next time (Resolve Studio): Preferences > System > General > External scripting using: Local.".into(),
                        ]
                    },
                    detail: text,
                    folder,
                }
            }
            "premiere" => {
                let ccx = dir.join("Premiere Pro").join("Lumagraft Panel.ccx");
                let (installed, detail) = match editors::premiere::install_panel(&ccx) {
                    Ok(t) => (true, t),
                    Err(e) => (false, e.to_string()),
                };
                let lut = if shots.is_some() { "each clip's LUT from the Shots folder" } else { "the Lumagraft LUT" };
                let mut steps = vec![];
                if !installed {
                    steps.push(format!("Install the panel once: double-click \"Lumagraft Panel.ccx\" in {}.", dir.join("Premiere Pro").display()));
                }
                steps.push("Restart Premiere Pro once so it lists the new LUT and panel.".into());
                steps.push(format!("On one clip: Lumetri Color > Basic Correction > Input LUT, choose {lut}."));
                if n > 1 || shots.is_none() {
                    steps.push("Many clips: Window > UXP Plugins > Lumagraft, select that clip, Learn, select the rest, Apply.".into());
                }
                SendView {
                    editor: editor.into(),
                    headline: if installed { "LUT and Lumagraft panel installed for Premiere Pro.".into() } else { "LUT installed for Premiere Pro.".into() },
                    steps,
                    detail,
                    folder,
                }
            }
            "capcut" => {
                // Opening the file manager is a convenience; the file is there either way.
                let shown = self.reveal_capcut().unwrap_or_else(|e| e);
                SendView {
                    editor: editor.into(),
                    headline: "The CapCut LUT is open in your file manager.".into(),
                    steps: vec![
                        "In CapCut: select the clip, Adjustment > LUT > Import, choose the highlighted file.".into(),
                        "Leave intensity at 100 and CapCut's own log conversion off.".into(),
                    ],
                    detail: shown,
                    folder,
                }
            }
            other => return Err(format!("unknown editor '{other}'")),
        })
    }

    /// Show the CapCut LUT from the last export in Finder or Explorer, ready to import.
    pub fn reveal_capcut(&self) -> Result<String, String> {
        let (dir, _) = self.last_export.as_ref().ok_or("Export for CapCut first.")?;
        let in_export = std::fs::read_dir(dir.join("CapCut")).map_err(|_| "This export has no CapCut folder.".to_string())?;
        let cube = in_export.filter_map(|e| e.ok()).map(|e| e.path()).find(|p| p.extension().map_or(false, |x| x == "cube")).ok_or("No CapCut LUT in the export.")?;
        let kept = capcut_lut_dir().map(|d| d.join(cube.file_name().unwrap())).filter(|p| p.is_file());
        let show = kept.unwrap_or(cube);
        editors::reveal(&show).map_err(|e| e.to_string())?;
        Ok(show.display().to_string())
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
/// `--style ID` opens with a built-in look instead of a reference (role "style").
#[tauri::command]
pub fn launch_files() -> Vec<(String, String)> {
    let args: Vec<String> = std::env::args().collect();
    let mut out = Vec::new();
    for role in ["style", "reference", "source", "target"] {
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

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct StyleView {
    id: String,
    name: String,
    blurb: String,
    swatch: String,
}

#[tauri::command(async)]
pub fn list_styles() -> Vec<StyleView> {
    lumagraft_core::styles::STYLES
        .iter()
        .map(|s| StyleView { id: s.id.into(), name: s.name.into(), blurb: s.blurb.into(), swatch: data_url(192, 108, &s.swatch(192, 108)) })
        .collect()
}

#[tauri::command(async)]
pub fn set_style(state: tauri::State<AppState>, id: Option<String>) -> Result<(), String> {
    lock(&state).set_style(id)
}

#[tauri::command(async)]
pub fn set_halation(state: tauri::State<AppState>, on: bool) {
    lock(&state).set_halation(on)
}

#[tauri::command(async)]
pub fn set_strength(state: tauri::State<AppState>, strength: f64, time: f64) -> Result<PreviewView, String> {
    lock(&state).set_strength(strength, time)
}

#[tauri::command(async)]
pub fn export_bundle(state: tauri::State<AppState>, dir: String, name: String, editors: Vec<String>) -> Result<Vec<String>, String> {
    lock(&state).export(&PathBuf::from(dir), &name, &editors)
}

#[tauri::command(async)]
pub fn apply_in_resolve(state: tauri::State<AppState>, name: String) -> Result<String, String> {
    lock(&state).apply_in_resolve(&name)
}

#[tauri::command(async)]
pub fn resolve_clips() -> Result<Vec<String>, String> {
    Session::resolve_clips()
}

#[tauri::command(async)]
pub fn match_shots(state: tauri::State<AppState>, shots: Vec<String>, dir: String) -> Result<ShotsView, String> {
    lock(&state).match_shots(&shots, &PathBuf::from(dir))
}

#[tauri::command(async)]
pub fn apply_shots_in_resolve(state: tauri::State<AppState>) -> Result<String, String> {
    lock(&state).apply_shots_in_resolve()
}

#[tauri::command]
pub fn reveal_capcut(state: tauri::State<AppState>) -> Result<String, String> {
    lock(&state).reveal_capcut()
}

#[tauri::command]
pub fn set_others(state: tauri::State<AppState>, paths: Vec<String>) -> usize {
    lock(&state).set_others(&paths)
}

#[tauri::command(async)]
pub fn send_to(state: tauri::State<AppState>, editor: String, name: String) -> Result<SendView, String> {
    lock(&state).send(&editor, &name)
}

#[tauri::command]
pub fn library_folder() -> String {
    editors::library_dir().display().to_string()
}

#[tauri::command]
pub fn reveal_path(path: String) -> Result<(), String> {
    editors::reveal(Path::new(&path)).map_err(|e| e.to_string())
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
        // Keep editor hand-offs inside the test folder. Only this test touches these variables.
        std::env::set_var("LUMAGRAFT_BRIDGE_DIR", dir.join("bridge"));
        std::env::set_var("LUMAGRAFT_RESOLVE_SCRIPTS", dir.join("scripts"));
        std::env::set_var("LUMAGRAFT_RESOLVE_PYTHON", dir.join("no-resolve-python"));
        std::env::set_var("LUMAGRAFT_CAPCUT_LUT_DIR", dir.join("capcut-luts"));
        std::env::set_var("LUMAGRAFT_LIBRARY", dir.join("library"));
        std::env::set_var("LUMAGRAFT_UPIA", dir.join("no-upia"));
        let rs = ColorSpace::from_preset("slog3-sgamut3cine", SignalRange::Legal).unwrap();
        let ts = ColorSpace::from_preset("clog3-cinema", SignalRange::Legal).unwrap();
        let rc = WorkingConverter::new(rs);
        let src = encode_camera(&scene_image(Scene::General, 640, 360, 3), rs, 0, 0.0, 1);
        let graded: Vec<_> = src.iter().map(|p| Look::WarmFade.apply(rc.to_linear_ap1(*p))).collect();
        let tgt = encode_camera(&scene_image(Scene::General, 640, 360, 8), ts, 0, 0.0, 2);
        let (a, b, c) = (clip(&dir, "ref_S-Log3-Cine.mov", &src), clip(&dir, "ref_graded.mov", &graded), clip(&dir, "shot_CLog3.mov", &tgt));

        let mut s = Session::default();
        let opts = MatchOptions { exposure: false, white_balance: false, skin: true, frames: 2, fix_stops: 0.0, fix_white: None };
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
        assert_eq!(est.exposure_stops, 0.0, "from the look alone nothing is guessed");
        // A built-in look instead of the reference: an exact fit of that look.
        assert!(s.set_style(Some("nope".into())).is_err());
        s.set_style(Some("warm-print".into())).unwrap();
        let built = s.run(opts).unwrap();
        assert_eq!(built.style.as_deref(), Some("Warm Print"));
        assert_eq!(built.mode, "paired");
        assert!(built.meets_thresholds, "built-in looks are reproduced exactly: mean {}", built.mean);
        assert_eq!(built.exposure_stops, 0.0, "no scene to match exposure to");
        s.set_style(None).unwrap();
        assert_eq!(list_styles().len(), 8);
        // The person's own fix: +1 stop and a white pick.
        let fixed = s.run(MatchOptions { fix_stops: 1.0, fix_white: Some([0.5, 0.5, est.preview.time]), ..opts }).unwrap();
        assert!((fixed.exposure_stops - 1.0).abs() < 1e-9 && fixed.wb_red > 0.0 && fixed.wb_blue > 0.0);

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
        let soft = s.set_strength(0.7, 0.8).unwrap();
        assert!(soft.after != p.after, "a weaker look changes the picture");
        assert_eq!(s.matched.as_ref().unwrap().outcome.model.strength, 0.7);
        s.set_strength(1.0, 0.8).unwrap();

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
        assert!(dir.join("capcut-luts").read_dir().unwrap().count() == 1, "CapCut LUT kept in its fixed folder");

        // Resolve not reachable: the grade waits in the job and the menu entry is installed.
        let msg = s.apply_in_resolve("Warm Fade").unwrap();
        assert!(msg.contains("Workspace > Scripts > Lumagraft - Apply Grade"), "{msg}");
        let job = std::fs::read_to_string(dir.join("bridge/job.tsv")).unwrap();
        assert!(job.lines().any(|l| l.starts_with("*\t") && l.contains("Lumagraft_Warm_Fade.cube\t") && l.contains("Lumagraft_Warm_Fade_Look.cube\t") && l.ends_with("Lumagraft_Warm_Fade_Nodes.lgrade")), "{job}");
        let grade = std::fs::read_to_string(dir.join("bridge/luts/Lumagraft_Warm_Fade_Nodes.lgrade")).unwrap();
        for role in ["cst\tlut\t", "balance\tcdl\t", "contrast\tcdl\t", "look\tlut\t", "output\tlut\t"] {
            assert!(grade.contains(role), "node grade has {role}: {grade}");
        }
        assert!(dir.join("scripts").join(lumagraft_core::editors::resolve::MENU_APPLY).is_file());
        assert!(!job.contains("!halation"), "halation is off unless asked for");
        s.set_halation(true);
        s.apply_in_resolve("Warm Fade").unwrap();
        let job = std::fs::read_to_string(dir.join("bridge/job.tsv")).unwrap();
        let h = job.lines().find(|l| l.starts_with("!halation\t")).expect("halation line");
        assert!(std::fs::read_to_string(h.split('\t').nth(1).unwrap()).unwrap().contains("DEFINE_UI_PARAMS(amount"));
        s.set_halation(false);

        // Shot matching: a second shot of the hero's scene, one stop under.
        let dark: Vec<_> = scene_image(Scene::General, 640, 360, 8).iter().map(|p| [p[0] * 0.5, p[1] * 0.5, p[2] * 0.5]).collect();
        let under = encode_camera(&dark, ts, 0, 0.0, 3);
        let d = clip(&dir, "shot2_CLog3.mov", &under);
        assert!(s.match_shots(&[c.display().to_string()], &dir.join("shots")).is_err(), "the hero alone is not a shot list");
        let sv = s.match_shots(&[d.display().to_string()], &dir.join("shots")).unwrap();
        assert_eq!(sv.count, 1);
        assert!(sv.with_look);
        assert!(sv.report.contains("+1.0"), "{}", sv.report);
        let msg = s.apply_shots_in_resolve().unwrap();
        assert!(msg.contains("Apply Grade"));
        let job = std::fs::read_to_string(dir.join("bridge/job.tsv")).unwrap();
        assert_eq!(job.lines().filter(|l| !l.starts_with('#')).count(), 2, "hero and shot each get their LUT: {job}");
        assert!(job.contains("_graded.cube"));

        // One click per editor, into the library folder, with the extra shot.
        assert_eq!(s.set_others(&[c.display().to_string(), d.display().to_string()]), 1, "the hero is not an extra shot");
        let r = s.send("resolve", "Warm Fade").unwrap();
        assert!(r.headline.contains("waiting"), "{}", r.headline);
        assert!(dir.join("library/Warm_Fade/Shots/shots.tsv").is_file());
        let p = s.send("premiere", "Warm Fade").unwrap();
        assert!(p.steps[0].contains("Lumagraft Panel.ccx"), "no installer here, so the manual install step is shown");
        assert!(dir.join("library/Warm_Fade/Premiere Pro/Lumagraft Panel.ccx").is_file());
        let k = s.send("capcut", "Warm Fade").unwrap();
        assert!(k.steps[0].contains("Import"));
        assert!(s.send("final-cut", "x").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
