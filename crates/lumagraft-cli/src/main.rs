//! Lumagraft command-line tool. Same engine as the desktop app; works offline.

use lumagraft_core::colorspace::{preset, ColorSpace, SignalRange, WorkingConverter, PRESETS};
use lumagraft_core::export::{report_text, write_bundle, ExportOptions};
use lumagraft_core::media::{self, Certainty, Tools};
use lumagraft_core::normalize::NormalizeOptions;
use lumagraft_core::session::{run_match, MatchRequest};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod selftest;

const HELP: &str = "\
Lumagraft: copy a colour grade from one clip to another. Runs fully offline.

USAGE
  lumagraft match --target CLIP --reference GRADED [--reference-source UNGRADED] --out DIR [options]
  lumagraft shots --hero CLIP --out DIR [--reference GRADED [--reference-source UNGRADED]] CLIP...
                                match every CLIP to the hero shot's exposure and white balance
  lumagraft resolve apply --lut FILE [--clip MEDIA]...   put a LUT on clips in the open Resolve timeline
                                (no --clip: the selected clips); --shots DIR applies a shot match
  lumagraft resolve install     add Lumagraft to Resolve's Workspace > Scripts menu
  lumagraft resolve clips       list the clips last sent from Resolve
  lumagraft probe CLIP          show the clip's camera, log curve and gamut as detected
  lumagraft presets             list supported camera / display formats
  lumagraft selftest            measure accuracy on built-in synthetic footage and print the results
  lumagraft demo-clips DIR      write three sample clips (reference before, reference graded, target) to try

MATCH OPTIONS
  --target CLIP             the clip (or still) to grade
  --reference GRADED        the graded clip (or still) whose look to copy
  --style ID                use a built-in look instead of a reference: clean, warm-print,
                            teal-amber, soft-muted, golden-hour, moody-cool, vivid-slide, mono
  --reference-source CLIP   the same reference BEFORE grading (enables exact, paired matching)
  --target-space ID         override detection, e.g. slog3-sgamut3cine (see `presets`)
  --source-space ID         format of --reference-source
  --display ID              format of the graded reference (default: detected, else rec709)
  --target-range full|video override the detected signal range of the target
  --out DIR                 folder to write the exports into
  --name NAME               name used in file names (default: the reference's file name)
  --frames N                frames sampled per clip (default 5)
  --editors LIST            comma list of resolve,premiere,capcut (default: all)
  --install-premiere-lut    also copy the LUT into Premiere Pro's Input LUT folder for this user
  --install-capcut-lut      also keep a copy of the CapCut LUT in ~/Movies (Mac) or Videos (Windows)/Lumagraft LUTs
  --strength PCT            how much of the look to use, 0-100 (default 100)
  --no-exposure             do not match exposure
  --no-white-balance        do not match white balance
  --no-skin                 do not give skin tones extra weight
  --preview                 also write before / after preview images of the target

SHOTS OPTIONS
  --hero CLIP               the shot the others are matched to
  --hero-space ID           override the hero's detected format
  --space ID                override the detected format of every other shot
  --reference GRADED        also copy this look onto every shot (as in `match`, with the hero as target)
  --reference-source CLIP   the reference before grading, for an exact look match
  --frames N                frames sampled per clip (default 5)
  --from-resolve            use the clips sent from Resolve (Workspace > Scripts >
                            Lumagraft - Send Clips); the first is the hero unless --hero is given
  --apply-in-resolve        put each shot's LUT on its clip in Resolve when done
  Writes shots/<clip>_to_hero.cube for each clip, <clip>_graded.cube when a look is
  given, shots.tsv for the editor bridges, and shot-report.txt.
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(|s| s.as_str()) {
        Some("match") => cmd_match(&args[1..]),
        Some("probe") => cmd_probe(&args[1..]),
        Some("shots") => cmd_shots(&args[1..]),
        Some("resolve") => cmd_resolve(&args[1..]),
        Some("presets") => {
            for p in PRESETS {
                println!("{:<20} {:<11} {}", p.id, p.maker, p.label);
            }
            Ok(())
        }
        Some("selftest") => selftest::run(),
        Some("demo-clips") => cmd_demo(&args[1..]),
        Some("--version") | Some("-V") => {
            println!("lumagraft {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        _ => {
            print!("{HELP}");
            Ok(())
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn parse_flags(args: &[String]) -> Result<(HashMap<String, String>, Vec<String>), String> {
    let switches = ["--no-exposure", "--no-white-balance", "--no-skin", "--preview", "--install-premiere-lut", "--install-capcut-lut", "--from-resolve", "--apply-in-resolve"];
    let mut flags = HashMap::new();
    let mut rest = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if switches.contains(&a.as_str()) {
            flags.insert(a.clone(), "1".to_string());
        } else if a.starts_with("--") {
            let v = args.get(i + 1).ok_or_else(|| format!("{a} needs a value"))?;
            flags.insert(a.clone(), v.clone());
            i += 1;
        } else {
            rest.push(a.clone());
        }
        i += 1;
    }
    Ok((flags, rest))
}

fn describe(info: &media::ClipInfo, det: &media::Detection) {
    println!("  file      : {}", info.path.display());
    println!("  video     : {}x{} {} {} {}-bit{}", info.width, info.height, info.codec, info.pix_fmt, info.bit_depth, if info.is_image { " (still)" } else { "" });
    if !info.camera.is_empty() {
        println!("  camera    : {}", info.camera);
    }
    let tag = |s: &str| if s.is_empty() { "untagged".to_string() } else { s.to_string() };
    println!("  file tags : transfer {}, primaries {}, range {}", tag(&info.color_transfer), tag(&info.color_primaries), tag(&info.color_range));
    match det.preset_id.and_then(preset) {
        Some(p) => println!("  detected  : {} [{}] ({})", p.label, p.id, match det.certainty {
            Certainty::Stated => "stated by the file",
            Certainty::Guessed => "best guess, please confirm",
            Certainty::Unknown => "unknown",
        }),
        None => println!("  detected  : nothing, choose with --target-space"),
    }
    println!("  levels    : {}", if det.range == SignalRange::Legal { "video" } else { "full" });
    println!("  evidence  : {}", det.evidence);
}

fn cmd_probe(args: &[String]) -> Result<(), String> {
    let path = args.first().ok_or("probe needs a file")?;
    let tools = Tools::locate()?;
    let info = media::probe(&tools, Path::new(path))?;
    let det = media::detect(&info);
    describe(&info, &det);
    Ok(())
}

fn resolve_space(label: &str, info: &media::ClipInfo, override_id: Option<&String>, range_override: Option<&String>, fallback: Option<&str>) -> Result<ColorSpace, String> {
    let det = media::detect(info);
    println!("{label}");
    describe(info, &det);
    let mut range = det.range;
    if let Some(r) = range_override {
        range = match r.as_str() {
            "full" => SignalRange::Full,
            "video" | "legal" => SignalRange::Legal,
            _ => return Err(format!("unknown range '{r}', use full or video")),
        };
    }
    let id = match override_id {
        Some(id) => id.as_str(),
        None => match det.preset_id.or(fallback) {
            Some(id) => id,
            None => return Err(format!("could not tell which log format {} uses; pass it explicitly (see `lumagraft presets`)", info.path.display())),
        },
    };
    let p = preset(id).ok_or_else(|| format!("unknown format '{id}' (see `lumagraft presets`)"))?;
    if override_id.is_some() {
        println!("  using     : {} (set by you)", p.label);
    }
    Ok(ColorSpace::new(p.curve, p.gamut, range))
}

fn cmd_match(args: &[String]) -> Result<(), String> {
    let (f, _) = parse_flags(args)?;
    let target = PathBuf::from(f.get("--target").ok_or("--target is required")?);
    let style = match f.get("--style") {
        Some(id) => Some(lumagraft_core::styles::style(id).ok_or_else(|| format!("unknown look '{id}' (one of: {})", lumagraft_core::styles::STYLES.iter().map(|s| s.id).collect::<Vec<_>>().join(", ")))?),
        None => None,
    };
    let reference = PathBuf::from(match (f.get("--reference"), style) {
        (Some(r), _) => r.clone(),
        (None, Some(st)) => st.id.to_string(),
        (None, None) => return Err("--reference (or --style) is required".into()),
    });
    let out = PathBuf::from(f.get("--out").ok_or("--out is required")?);
    let frames: usize = f.get("--frames").map(|s| s.parse().map_err(|_| "--frames needs a number")).transpose()?.unwrap_or(5);
    let tools = Tools::locate()?;

    let tinfo = media::probe(&tools, &target)?;
    let tspace = resolve_space("Target", &tinfo, f.get("--target-space"), f.get("--target-range"), None)?;
    let tsize = media::analysis_size(&tinfo, 640);
    let tpix = media::read_samples(&tools, &tinfo, &media::sample_times(&tinfo, frames), tsize)?;

    let (rpix, display, spix, src_space) = if let (Some(st), None) = (style, f.get("--reference")) {
        println!("  look      : {} (built in)", st.name);
        let (src, space, graded) = st.reference_pair();
        (graded, ColorSpace::rec709(), src, Some(space))
    } else {
    let rinfo = media::probe(&tools, &reference)?;
    let display = resolve_space("Reference (graded)", &rinfo, f.get("--display"), None, Some("rec709"))?;
    if !display.curve.is_display() {
        return Err("the graded reference must be in a display format (rec709, srgb, p3d65...)".into());
    }

    let rsize = media::analysis_size(&rinfo, 640);
    let rtimes = media::sample_times(&rinfo, frames);
    let rpix = media::read_samples(&tools, &rinfo, &rtimes, rsize)?;

    let mut src_space = None;
    let mut spix = Vec::new();
    if let Some(src) = f.get("--reference-source") {
        let sinfo = media::probe(&tools, Path::new(src))?;
        let sspace = resolve_space("Reference (before grading)", &sinfo, f.get("--source-space"), None, None)?;
        let a = sinfo.width as f64 / sinfo.height as f64;
        let b = rinfo.width as f64 / rinfo.height as f64;
        if (a / b - 1.0).abs() > 0.01 {
            return Err(format!("the reference before ({}x{}) and after ({}x{}) have different shapes; they must be the same frames, uncropped", sinfo.width, sinfo.height, rinfo.width, rinfo.height));
        }
        // Same timestamps and same pixel grid as the graded reference.
        spix = media::read_samples(&tools, &sinfo, &rtimes, rsize)?;
        src_space = Some(sspace);
    }
        (rpix, display, spix, src_space)
    };

    let req = MatchRequest {
        target: &tpix,
        target_space: tspace,
        reference: &rpix,
        display,
        reference_source: src_space.map(|s| (spix.as_slice(), s)),
        normalize: NormalizeOptions { exposure: style.is_none() && !f.contains_key("--no-exposure"), white_balance: style.is_none() && !f.contains_key("--no-white-balance"), max_stops: 3.0 },
        protect_skin: !f.contains_key("--no-skin"),
        lut_size: 33, fix: None,
    };
    let mut outcome = run_match(&req);
    if let Some(v) = f.get("--strength") {
        let pct: f64 = v.trim_end_matches('%').parse().map_err(|_| "--strength needs a percentage, e.g. 80")?;
        outcome.model.strength = (pct / 100.0).clamp(0.0, 1.0);
    }
    println!();
    print!("{}", report_text(&outcome, tspace, src_space));

    let editors = f.get("--editors").cloned().unwrap_or_else(|| "resolve,premiere,capcut".to_string());
    let name = f.get("--name").cloned().unwrap_or_else(|| reference.file_stem().and_then(|s| s.to_str()).unwrap_or("match").to_string());
    let opt = ExportOptions { name, resolve: editors.contains("resolve"), premiere: editors.contains("premiere"), capcut: editors.contains("capcut"), install_premiere_lut: f.contains_key("--install-premiere-lut"), install_capcut_lut: f.contains_key("--install-capcut-lut") };
    let mut files = write_bundle(&out, &outcome, tspace, src_space, &opt).map_err(|e| format!("could not write to {}: {e}", out.display()))?;
    if f.contains_key("--preview") {
        let frame = media::read_frame(&tools, &tinfo, media::sample_times(&tinfo, 1)[0], tsize.0, tsize.1)?;
        let conv = WorkingConverter::new(tspace);
        let after: Vec<_> = frame.pixels.iter().map(|p| outcome.model.apply_clip(&conv, *p, outcome.normalization.gains)).collect();
        // Weak-match mask: 255 where the reference never contained the target's colour.
        let weak = lumagraft_core::session::weak_mask(&outcome.model, tspace, outcome.normalization.gains, &frame.pixels);
        let mut pgm = format!("P5\n{} {}\n255\n", frame.width, frame.height).into_bytes();
        pgm.extend(weak.iter().map(|w| if *w { 255u8 } else { 0 }));
        let p = out.join("preview_weak.pgm");
        std::fs::write(&p, pgm).map_err(|e| e.to_string())?;
        files.push(p);
        for (name, px) in [("preview_before.ppm", &frame.pixels), ("preview_after.ppm", &after)] {
            let p = out.join(name);
            media::write_ppm(&p, frame.width, frame.height, px).map_err(|e| e.to_string())?;
            files.push(p);
        }
    }
    println!("\nWrote {} files to {}", files.len(), out.display());
    Ok(())
}

fn cmd_shots(args: &[String]) -> Result<(), String> {
    use lumagraft_core::shotmatch::{match_shot, shot_stats, write_shot_bundle, ShotOut};
    let (f, mut rest) = parse_flags(args)?;
    if f.contains_key("--from-resolve") {
        let sent = lumagraft_core::editors::resolve::sent_clips().map_err(|_| "no clips sent from Resolve yet: in Resolve choose Workspace > Scripts > Lumagraft - Send Clips to Lumagraft".to_string())?;
        let mut seen = std::collections::HashSet::new();
        rest.extend(sent.into_iter().map(|(p, _)| p.display().to_string()).filter(|p| seen.insert(p.clone())));
    }
    let hero = match f.get("--hero") {
        Some(h) => PathBuf::from(h),
        None if f.contains_key("--from-resolve") && !rest.is_empty() => PathBuf::from(rest.remove(0)),
        None => return Err("--hero is required".into()),
    };
    rest.retain(|p| Path::new(p) != hero);
    let out = PathBuf::from(f.get("--out").ok_or("--out is required")?);
    if rest.is_empty() {
        return Err("give at least one clip to match to the hero".into());
    }
    let frames: usize = f.get("--frames").map(|s| s.parse().map_err(|_| "--frames needs a number")).transpose()?.unwrap_or(5);
    let tools = Tools::locate()?;
    let read = |info: &media::ClipInfo| media::read_samples(&tools, info, &media::sample_times(info, frames), media::analysis_size(info, 480));
    let hinfo = media::probe(&tools, &hero)?;
    let hspace = resolve_space("Hero shot", &hinfo, f.get("--hero-space"), None, None)?;
    let hpix = read(&hinfo)?;
    let hstats = shot_stats(&hpix, hspace);
    let opt = NormalizeOptions::default();
    let mut shots = Vec::new();
    for clip in &rest {
        let p = PathBuf::from(clip);
        let info = media::probe(&tools, &p)?;
        let space = resolve_space("Shot", &info, f.get("--space"), None, None)?;
        let pix = read(&info)?;
        shots.push((p, space, match_shot(&hstats, &pix, space, &opt)));
    }
    let outcome = match f.get("--reference") {
        Some(r) => {
            let rinfo = media::probe(&tools, Path::new(r))?;
            let display = resolve_space("Reference (graded)", &rinfo, f.get("--display"), None, Some("rec709"))?;
            let rsize = media::analysis_size(&rinfo, 640);
            let rtimes = media::sample_times(&rinfo, frames);
            let rpix = media::read_samples(&tools, &rinfo, &rtimes, rsize)?;
            let src = match f.get("--reference-source") {
                Some(s) => {
                    let sinfo = media::probe(&tools, Path::new(s))?;
                    let sspace = resolve_space("Reference (before grading)", &sinfo, f.get("--source-space"), None, None)?;
                    Some((media::read_samples(&tools, &sinfo, &rtimes, rsize)?, sspace))
                }
                None => None,
            };
            let req = MatchRequest {
                target: &hpix,
                target_space: hspace,
                reference: &rpix,
                display,
                reference_source: src.as_ref().map(|(p, s)| (p.as_slice(), *s)),
                normalize: opt,
                protect_skin: true,
                lut_size: 33, fix: None,
            };
            let o = run_match(&req);
            println!();
            print!("{}", report_text(&o, hspace, src.as_ref().map(|(_, s)| *s)));
            Some(o)
        }
        None => None,
    };
    let outs: Vec<ShotOut> = shots.iter().map(|(p, s, r)| ShotOut { media_path: p, space: *s, result: r }).collect();
    let files = write_shot_bundle(&out, &hero, hspace, &outs, outcome.as_ref().map(|o| (&o.model, o.normalization.gains))).map_err(|e| format!("could not write to {}: {e}", out.display()))?;
    println!();
    print!("{}", std::fs::read_to_string(out.join("shot-report.txt")).unwrap_or_default());
    println!("\nWrote {} files to {}", files.len(), out.display());
    if f.contains_key("--apply-in-resolve") {
        resolve_apply_shots(&out)?;
    }
    Ok(())
}

fn resolve_apply_shots(dir: &Path) -> Result<(), String> {
    resolve_report(lumagraft_core::editors::resolve::apply_shots(dir).map_err(|e| format!("could not apply {}: {e}", dir.display()))?)
}

fn resolve_report(a: lumagraft_core::editors::resolve::Applied) -> Result<(), String> {
    use lumagraft_core::editors::resolve::Applied;
    match a {
        Applied::Done(r) => println!("\nResolve:\n{r}"),
        Applied::UseMenu(m) => println!("\n{m}"),
    }
    Ok(())
}

fn cmd_resolve(args: &[String]) -> Result<(), String> {
    use lumagraft_core::editors::resolve::{self as rv, Rule};
    match args.first().map(|s| s.as_str()) {
        Some("install") => {
            for p in rv::install_menu_scripts().map_err(|e| e.to_string())? {
                println!("installed {}", p.display());
            }
            println!("Restart Resolve once; the entries are under Workspace > Scripts.");
            Ok(())
        }
        Some("clips") => {
            for (p, name) in rv::sent_clips().map_err(|_| "no clips sent from Resolve yet".to_string())? {
                println!("{name}\t{}", p.display());
            }
            Ok(())
        }
        Some("apply") => {
            let rest = &args[1..];
            let mut lut = None;
            let mut clips = Vec::new();
            let mut shots = None;
            let mut i = 0;
            while i < rest.len() {
                let v = rest.get(i + 1).ok_or_else(|| format!("{} needs a value", rest[i]))?;
                match rest[i].as_str() {
                    "--lut" => lut = Some(PathBuf::from(v)),
                    "--clip" => clips.push(PathBuf::from(v)),
                    "--shots" => shots = Some(PathBuf::from(v)),
                    o => return Err(format!("unknown option {o}")),
                }
                i += 2;
            }
            if let Some(dir) = shots {
                return resolve_apply_shots(&dir);
            }
            let lut = lut.ok_or("--lut or --shots is required")?;
            if !lut.is_file() {
                return Err(format!("{} does not exist", lut.display()));
            }
            let rules: Vec<Rule> = if clips.is_empty() { vec![Rule { clip: None, lut: &lut, split: None, grade: None }] } else { clips.iter().map(|c| Rule { clip: Some(c.as_path()), lut: &lut, split: None, grade: None }).collect() };
            resolve_report(rv::apply(&rules).map_err(|e| e.to_string())?)
        }
        _ => Err("use: lumagraft resolve apply|install|clips".into()),
    }
}

/// Sample clips with a known look, for trying the tool without footage of your own.
fn cmd_demo(args: &[String]) -> Result<(), String> {
    use lumagraft_core::synth::{encode_camera, scene_image, Look, Scene};
    let dir = PathBuf::from(args.first().ok_or("demo-clips needs a folder")?);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let tools = Tools::locate().ok();
    let (w, h) = (1280usize, 720usize);
    let rs = ColorSpace::from_preset("slog3-sgamut3cine", SignalRange::Legal).unwrap();
    let ts = ColorSpace::from_preset("vlog-vgamut", SignalRange::Legal).unwrap();
    let rc = WorkingConverter::new(rs);
    let before = encode_camera(&scene_image(Scene::General, w, h, 3), rs, 0, 0.0, 1);
    let graded: Vec<_> = before.iter().map(|p| Look::TealOrange.apply(rc.to_linear_ap1(*p))).collect();
    let target = encode_camera(&scene_image(Scene::General, w, h, 8), ts, 0, 0.0, 2);
    for (name, px) in [("reference_before_S-Log3-Cine", &before), ("reference_graded_Rec709", &graded), ("target_V-Log", &target)] {
        let ppm = dir.join(format!("{name}.ppm"));
        media::write_ppm(&ppm, w, h, px).map_err(|e| e.to_string())?;
        if let Some(t) = &tools {
            let mov = dir.join(format!("{name}.mov"));
            let ok = media::tool_command(&t.ffmpeg)
                .args(["-v", "error", "-y", "-nostdin", "-loop", "1", "-framerate", "24", "-i"])
                .arg(&ppm)
                .args(["-t", "2", "-vf", "scale=out_color_matrix=bt709:out_range=tv", "-color_range", "tv", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-c:v", "prores_ks", "-profile:v", "3", "-pix_fmt", "yuv422p10le"])
                .arg(&mov)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                let _ = std::fs::remove_file(&ppm);
                println!("wrote {}", mov.display());
                continue;
            }
        }
        println!("wrote {}", ppm.display());
    }
    println!("\nThe graded reference uses the built-in teal-orange test look, so the right answer is known.");
    Ok(())
}
