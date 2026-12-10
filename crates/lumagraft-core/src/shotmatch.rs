//! Shot-to-shot matching: bring every clip in a scene to one hero shot.
//!
//! Each shot is decoded with its own camera's published formulas, then brought
//! to the hero's exposure and white balance with per-channel gains in
//! scene-linear light. That is how a change of exposure or illuminant actually
//! acts on a camera sensor, so for shots of the same scene the correction is
//! exact up to how well the scene statistics agree, and it works across
//! different cameras because the gamut conversion is part of the decode.
//!
//! What it does not do: copy contrast or creative colour between scenes that
//! look different. That is a look, and belongs to the look match.

use crate::colorspace::{ColorSpace, WorkingConverter};
use crate::lut::Lut3D;
use crate::math::Vec3;
use crate::normalize::{match_gains, scene_stats, Normalization, NormalizeOptions, SceneStats};

/// Statistics of one clip, in scene-linear AP1.
pub fn shot_stats(pixels: &[Vec3], space: ColorSpace) -> SceneStats {
    let conv = WorkingConverter::new(space);
    let lin: Vec<Vec3> = pixels.iter().map(|p| conv.to_linear_ap1(*p)).collect();
    scene_stats(&lin, space.curve.decode(1.0).abs().max(1.0))
}

#[derive(Clone, Debug)]
pub struct ShotResult {
    pub normalization: Normalization,
    /// Pixels the estimate could use (not black, not clipped).
    pub usable: usize,
    /// Plain-language caveats for the report.
    pub notes: Vec<String>,
}

/// Gains that bring `shot` to the hero's exposure and white balance.
pub fn match_shot(hero: &SceneStats, shot_pixels: &[Vec3], shot_space: ColorSpace, opt: &NormalizeOptions) -> ShotResult {
    let s = shot_stats(shot_pixels, shot_space);
    let n = match_gains(&s, hero, opt);
    let mut notes = Vec::new();
    if s.usable < 1000 {
        notes.push(format!("Only {} usable pixels (the rest are black or clipped); the match is rough.", s.usable));
    }
    if n.exposure_stops.abs() >= opt.max_stops - 1e-9 {
        notes.push(format!("Exposure change hit the {:.0}-stop limit; check this shot by eye.", opt.max_stops));
    }
    if n.wb.iter().any(|g| (*g - 0.5).abs() < 1e-9 || (*g - 2.0).abs() < 1e-9) {
        notes.push("White balance change hit its limit; the shots may be lit very differently.".to_string());
    }
    ShotResult { normalization: n, usable: s.usable, notes }
}

/// A LUT from the shot's camera signal to the hero camera's signal, with the
/// shot's gains applied. It goes first, before the hero's own grade, so one
/// grade then fits every shot.
pub fn balance_lut(shot_space: ColorSpace, hero_space: ColorSpace, gains: Vec3, size: usize) -> Lut3D {
    let from = WorkingConverter::new(shot_space);
    let to = WorkingConverter::new(hero_space);
    let mut lut = Lut3D::from_fn(size, |p| {
        let l = from.to_linear_ap1(p);
        let v = to.from_linear_ap1([l[0] * gains[0], l[1] * gains[1], l[2] * gains[2]]);
        [v[0].clamp(0.0, 1.0), v[1].clamp(0.0, 1.0), v[2].clamp(0.0, 1.0)]
    });
    lut.title = format!("Lumagraft shot match: {} to {}", shot_space.label(), hero_space.label());
    lut
}

/// One shot to write out.
pub struct ShotOut<'a> {
    /// The clip's file, as the editor knows it (used to find it on the timeline).
    pub media_path: &'a std::path::Path,
    pub space: ColorSpace,
    pub result: &'a ShotResult,
}

fn file_stem_safe(p: &std::path::Path) -> String {
    let s: String = p.file_stem().and_then(|s| s.to_str()).unwrap_or("shot").chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    s.trim_matches('_').to_string()
}

/// Write, per shot, a balance LUT (shot camera -> hero camera) and, when a look
/// is given, the full LUT (shot camera -> graded picture). Also writes
/// `shots.tsv`, which the editor bridges read to put each LUT on its clip, and a
/// report. `look` is the match whose target was the hero, with its gains.
pub fn write_shot_bundle(
    dir: &std::path::Path,
    hero_path: &std::path::Path,
    hero_space: ColorSpace,
    shots: &[ShotOut],
    look: Option<(&crate::matcher::LookModel, Vec3)>,
) -> std::io::Result<Vec<std::path::PathBuf>> {
    use std::fmt::Write as _;
    let lut_dir = dir.join("shots");
    std::fs::create_dir_all(&lut_dir)?;
    let mut written = Vec::new();
    let mut manifest = String::from("# Lumagraft shot match: media path, balance LUT, graded LUT, look LUT for after the balance, editable node grade (tab separated)\n");
    // The look alone, in the hero's camera signal: balance LUT then this = graded LUT.
    let look_only = match look {
        Some((model, hero_gains)) => {
            let p = lut_dir.join("look_after_balance.cube");
            let mut l = model.bake(hero_space, hero_gains, 65);
            l.title = format!("Lumagraft look ({}), after a shot's balance LUT", hero_space.label());
            std::fs::write(&p, l.to_cube_string())?;
            written.push(p.clone());
            std::fs::canonicalize(&p).unwrap_or(p).display().to_string()
        }
        None => String::new(),
    };
    let mut report = String::new();
    let _ = writeln!(report, "Lumagraft shot match\n====================\nHero shot : {} ({})\n", hero_path.display(), hero_space.label());
    let mut used = std::collections::HashSet::new();
    let mut entries: Vec<(&std::path::Path, ColorSpace, Vec3, Option<&ShotResult>)> = vec![(hero_path, hero_space, [1.0; 3], None)];
    entries.extend(shots.iter().map(|s| (s.media_path, s.space, s.result.normalization.gains, Some(s.result))));
    for (path, space, gains, result) in entries {
        let mut stem = file_stem_safe(path);
        let base = stem.clone();
        let mut k = 2;
        while !used.insert(stem.clone()) {
            stem = format!("{base}_{k}");
            k += 1;
        }
        let balance = lut_dir.join(format!("{stem}_to_hero.cube"));
        std::fs::write(&balance, balance_lut(space, hero_space, gains, 65).to_cube_string())?;
        written.push(balance.clone());
        let (graded, nodes) = match look {
            Some((model, hero_gains)) => {
                let g = [gains[0] * hero_gains[0], gains[1] * hero_gains[1], gains[2] * hero_gains[2]];
                let p = lut_dir.join(format!("{stem}_graded.cube"));
                let mut l = model.bake(space, g, 65);
                l.title = format!("Lumagraft shot match + look: {} ({})", stem, space.label());
                std::fs::write(&p, l.to_cube_string())?;
                written.push(p.clone());
                // The same grade as editable Resolve nodes.
                let grade = crate::nodes::NodeGrade::build(model, space, g, 65).write(&lut_dir, &format!("{stem}_nodes"))?;
                written.push(grade.clone());
                (p.display().to_string(), grade.display().to_string())
            }
            None => (String::new(), String::new()),
        };
        let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let _ = writeln!(manifest, "{}\t{}\t{}\t{}\t{}", abs.display(), std::fs::canonicalize(&balance).unwrap_or(balance).display(), graded, look_only, nodes);
        match result {
            None => {
                let _ = writeln!(report, "{stem}: hero, unchanged");
            }
            Some(r) => {
                let n = &r.normalization;
                let _ = writeln!(report, "{stem}: {} | exposure {:+.2} stops, white balance R x{:.3} B x{:.3}", space.label(), n.exposure_stops, n.wb[0], n.wb[2]);
                for note in &r.notes {
                    let _ = writeln!(report, "    - {note}");
                }
            }
        }
    }
    let _ = writeln!(report, "\nShot matching sets exposure and white balance from the scene, the way a change of\nlight or exposure acts on a sensor. Shots of the same scene from the same angle match\nwithin mean dE2000 1.0 in tests; other angles see different colours, so expect about 1-2.\nIt does not copy contrast or creative colour between different-looking scenes:\nuse the look match for that.");
    for (name, text) in [("shots.tsv", manifest), ("shot-report.txt", report)] {
        let p = dir.join(name);
        std::fs::write(&p, text)?;
        written.push(p);
    }
    Ok(written)
}
