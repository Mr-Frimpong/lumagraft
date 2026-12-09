//! Reading clips: metadata, camera / log detection, and frame decoding.
//!
//! Decoding is done by an `ffmpeg` / `ffprobe` pair found next to the app (the
//! installers bundle them) or on the PATH. Both run locally as child processes;
//! nothing is uploaded and no network access is involved.

use crate::colorspace::{preset, ColorSpace, SignalRange};
use crate::math::Vec3;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Debug, Default)]
pub struct ClipInfo {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub codec: String,
    pub pix_fmt: String,
    pub bit_depth: u32,
    pub duration: f64,
    pub frame_rate: String,
    pub color_range: String,
    pub color_transfer: String,
    pub color_primaries: String,
    pub color_matrix: String,
    pub is_image: bool,
    /// All container / stream tags, lower-cased keys.
    pub tags: BTreeMap<String, String>,
    pub camera: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Certainty {
    /// The file's own metadata names the log curve.
    Stated,
    /// Inferred from weaker hints (camera model, file name, standard video tags).
    Guessed,
    /// Nothing found; the user must choose.
    Unknown,
}

#[derive(Clone, Debug)]
pub struct Detection {
    pub preset_id: Option<&'static str>,
    pub certainty: Certainty,
    pub range: SignalRange,
    /// What the decision was based on, for display next to the result.
    pub evidence: String,
}

#[derive(Clone, Debug)]
pub struct Tools {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

/// A command for one of the bundled tools. On Windows it is started without a
/// console window, which would otherwise flash up for every frame read by the app.
pub fn tool_command(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

impl Tools {
    /// Look beside the running executable first (bundled copies), then on the PATH.
    pub fn locate() -> Result<Tools, String> {
        let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()));
        let find = |name: &str| -> Option<PathBuf> {
            let file = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
            if let Ok(p) = std::env::var(format!("LUMAGRAFT_{}", name.to_uppercase())) {
                return Some(PathBuf::from(p));
            }
            if let Some(d) = &exe_dir {
                // "": beside the exe; Windows installers put resources in bin/; macOS in
                // Contents/Resources/bin; Linux .deb/AppImage in ../lib/Lumagraft/bin.
                for sub in ["", "bin", "../Resources", "../Resources/bin", "resources", "resources/bin", "../lib/Lumagraft/bin"] {
                    let c = d.join(sub).join(&file);
                    if c.is_file() {
                        return Some(c);
                    }
                }
            }
            std::env::var_os("PATH").and_then(|paths| std::env::split_paths(&paths).map(|p| p.join(&file)).find(|c| c.is_file()))
        };
        match (find("ffmpeg"), find("ffprobe")) {
            (Some(ffmpeg), Some(ffprobe)) => Ok(Tools { ffmpeg, ffprobe }),
            _ => Err("ffmpeg and ffprobe were not found next to Lumagraft or on the PATH.".to_string()),
        }
    }
}

pub fn probe(tools: &Tools, path: &Path) -> Result<ClipInfo, String> {
    let out = tool_command(&tools.ffprobe)
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries"])
        .arg("stream=codec_name,width,height,pix_fmt,bits_per_raw_sample,r_frame_rate,nb_frames,duration,color_range,color_transfer,color_primaries,color_space:stream_tags:format=duration,format_name:format_tags")
        .args(["-of", "default=noprint_wrappers=1"])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not run ffprobe: {e}"))?;
    if !out.status.success() {
        return Err(format!("ffprobe could not read {}: {}", path.display(), String::from_utf8_lossy(&out.stderr).trim()));
    }
    let mut info = ClipInfo { path: path.to_path_buf(), ..Default::default() };
    let mut format_name = String::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.trim();
        if v.is_empty() || v == "N/A" || v == "unknown" {
            continue;
        }
        match k {
            "codec_name" => info.codec = v.to_string(),
            "width" => info.width = v.parse().unwrap_or(0),
            "height" => info.height = v.parse().unwrap_or(0),
            "pix_fmt" => info.pix_fmt = v.to_string(),
            "bits_per_raw_sample" => info.bit_depth = v.parse().unwrap_or(0),
            "r_frame_rate" => info.frame_rate = v.to_string(),
            "duration" => {
                if info.duration == 0.0 {
                    info.duration = v.parse().unwrap_or(0.0)
                }
            }
            "color_range" => info.color_range = v.to_string(),
            "color_transfer" => info.color_transfer = v.to_string(),
            "color_primaries" => info.color_primaries = v.to_string(),
            "color_space" => info.color_matrix = v.to_string(),
            "format_name" => format_name = v.to_string(),
            _ => {
                if let Some(tag) = k.strip_prefix("TAG:") {
                    info.tags.insert(tag.to_ascii_lowercase(), v.to_string());
                }
            }
        }
    }
    if info.width == 0 {
        return Err(format!("{} has no video or image stream", path.display()));
    }
    if info.bit_depth == 0 {
        info.bit_depth = pix_fmt_depth(&info.pix_fmt);
    }
    info.is_image = format_name.contains("image2") || format_name.contains("_pipe") || info.duration <= 0.0;
    let make = info.tags.iter().find(|(k, _)| k.ends_with("make")).map(|(_, v)| v.clone()).unwrap_or_default();
    let model = info.tags.iter().find(|(k, _)| k.ends_with("model") || k.ends_with("model_name")).map(|(_, v)| v.clone()).unwrap_or_default();
    info.camera = format!("{make} {model}").trim().to_string();
    Ok(info)
}

fn pix_fmt_depth(p: &str) -> u32 {
    for d in [16u32, 14, 12, 10, 9] {
        if p.contains(&format!("p{d}")) || p.contains(&format!("{d}le")) || p.contains(&format!("{d}be")) {
            return d;
        }
    }
    if p.contains("48") || p.contains("64") {
        16
    } else {
        8
    }
}

/// Text markers that camera makers embed in their files, most specific first.
/// (needle in lower case, preset id, description)
const MARKERS: &[(&str, &str, &str)] = &[
    ("s-log3-cine", "slog3-sgamut3cine", "Sony metadata: S-Log3 / S-Gamut3.Cine"),
    ("s-gamut3-cine", "slog3-sgamut3cine", "Sony metadata: S-Gamut3.Cine"),
    ("s-gamut3.cine", "slog3-sgamut3cine", "Sony metadata: S-Gamut3.Cine"),
    ("s-log3", "slog3-sgamut3", "Sony metadata: S-Log3"),
    ("slog3", "slog3-sgamut3cine", "S-Log3 named in metadata"),
    ("logc4", "logc4-awg4", "ARRI metadata: LogC4"),
    ("log-c4", "logc4-awg4", "ARRI metadata: LogC4"),
    ("awg4", "logc4-awg4", "ARRI metadata: ARRI Wide Gamut 4"),
    ("log-c", "logc3-awg3", "ARRI metadata: Log C"),
    ("logc3", "logc3-awg3", "ARRI metadata: LogC3"),
    ("canon log 3", "clog3-cinema", "Canon metadata: Canon Log 3"),
    ("canonlog3", "clog3-cinema", "Canon metadata: Canon Log 3"),
    ("clog3", "clog3-cinema", "Canon Log 3 named in metadata"),
    ("canon log 2", "clog2-cinema", "Canon metadata: Canon Log 2"),
    ("canonlog2", "clog2-cinema", "Canon metadata: Canon Log 2"),
    ("clog2", "clog2-cinema", "Canon Log 2 named in metadata"),
    ("v-log", "vlog-vgamut", "Panasonic metadata: V-Log"),
    ("vlog", "vlog-vgamut", "V-Log named in metadata"),
    ("n-log", "nlog", "Nikon metadata: N-Log"),
    ("nlog", "nlog", "N-Log named in metadata"),
    ("f-log2", "flog2-fgamut", "Fujifilm metadata: F-Log2"),
    ("flog2", "flog2-fgamut", "F-Log2 named in metadata"),
    ("f-log", "flog-fgamut", "Fujifilm metadata: F-Log"),
    ("log3g10", "log3g10-rwg", "RED metadata: Log3G10"),
    ("redwidegamut", "log3g10-rwg", "RED metadata: REDWideGamutRGB"),
    ("blackmagic design film", "bmdfilm5-wg", "Blackmagic metadata: Film"),
    ("bmdfilm", "bmdfilm5-wg", "Blackmagic Film named in metadata"),
    ("apple log", "applelog", "Apple metadata: Apple Log"),
    ("applelog", "applelog", "Apple Log named in metadata"),
    ("davinci intermediate", "di-dwg", "DaVinci Intermediate named in metadata"),
    ("acescct", "acescct", "ACEScct named in metadata"),
];

fn scan_text(hay: &str) -> Option<(&'static str, &'static str)> {
    let hay = hay.to_ascii_lowercase();
    MARKERS.iter().find(|(needle, _, _)| hay.contains(needle)).map(|(_, id, why)| (*id, *why))
}

/// Stricter scan for text pulled out of the file body, where compressed picture
/// data can spell a short word by chance: only needles of six characters or more.
fn scan_embedded(hay: &str) -> Option<(&'static str, &'static str)> {
    let hay = hay.to_ascii_lowercase();
    MARKERS.iter().filter(|(needle, _, _)| needle.len() >= 6).find(|(needle, _, _)| hay.contains(needle)).map(|(_, id, why)| (*id, *why))
}

/// Printable text found in the first and last few megabytes of the file, where
/// cameras keep their XML / key-value metadata (Sony's NRT XML, for example).
fn embedded_text(path: &Path) -> String {
    const CHUNK: u64 = 3 * 1024 * 1024;
    let mut text = String::new();
    let Ok(mut f) = std::fs::File::open(path) else { return text };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut grab = |f: &mut std::fs::File, start: u64, n: u64| {
        use std::io::{Seek, SeekFrom};
        if f.seek(SeekFrom::Start(start)).is_err() {
            return;
        }
        let mut buf = vec![0u8; n as usize];
        let got = f.read(&mut buf).unwrap_or(0);
        let mut run = String::new();
        for &b in &buf[..got] {
            if (0x20..0x7f).contains(&b) {
                run.push(b as char);
            } else {
                if run.len() >= 5 {
                    text.push_str(&run);
                    text.push('\n');
                }
                run.clear();
            }
        }
    };
    grab(&mut f, 0, CHUNK.min(len));
    if len > CHUNK {
        grab(&mut f, len - CHUNK.min(len), CHUNK.min(len));
    }
    text
}

/// Work out the clip's log curve, gamut and signal range from its metadata.
pub fn detect(info: &ClipInfo) -> Detection {
    let range = if info.color_range == "pc" || info.color_range == "jpeg" || info.pix_fmt.starts_with("rgb") || info.pix_fmt.starts_with("gbr") || info.pix_fmt.starts_with("yuvj") {
        SignalRange::Full
    } else {
        SignalRange::Legal
    };
    // 1. Explicit metadata: tags reported by ffprobe, then text embedded by the camera.
    let tag_text: String = info.tags.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
    if let Some((id, why)) = scan_text(&tag_text) {
        return Detection { preset_id: Some(id), certainty: Certainty::Stated, range, evidence: format!("{why} (file tags)") };
    }
    if !info.is_image {
        if let Some((id, why)) = scan_embedded(&embedded_text(&info.path)) {
            return Detection { preset_id: Some(id), certainty: Certainty::Stated, range, evidence: format!("{why} (camera metadata block)") };
        }
    }
    // 2. File name. Checked before the standard tags because cameras routinely tag
    //    log footage as Rec.709.
    if let Some(name) = info.path.file_name().and_then(|n| n.to_str()) {
        if let Some((id, why)) = scan_text(name) {
            return Detection { preset_id: Some(id), certainty: Certainty::Guessed, range, evidence: format!("The file name mentions it ({}). The file itself does not say.", why.split(": ").last().unwrap_or(why).trim_end_matches(" named in metadata")) };
        }
    }
    // 3. Standard video tags that identify a display encoding.
    let t = info.color_transfer.as_str();
    let p = info.color_primaries.as_str();
    if matches!(t, "bt709" | "smpte170m" | "bt470bg" | "iec61966-2-4") && (p.is_empty() || p == "bt709" || p == "smpte170m") {
        return Detection { preset_id: Some("rec709"), certainty: Certainty::Guessed, range, evidence: "Tagged Rec.709. Note: many cameras tag log footage as Rec.709 too; check the picture profile.".to_string() };
    }
    if t == "iec61966-2-1" {
        return Detection { preset_id: Some("srgb"), certainty: Certainty::Stated, range, evidence: "Tagged sRGB".to_string() };
    }
    if t == "smpte2084" || t == "arib-std-b67" {
        return Detection { preset_id: None, certainty: Certainty::Unknown, range, evidence: "HDR (PQ / HLG) footage is not supported yet; choose the nearest log format or convert first.".to_string() };
    }
    // 4. Stills with no tags are almost always sRGB / Rec.709.
    if info.is_image {
        return Detection { preset_id: Some("srgb"), certainty: Certainty::Guessed, range, evidence: "Still image without colour tags; assumed sRGB.".to_string() };
    }
    Detection { preset_id: None, certainty: Certainty::Unknown, range, evidence: "The file does not say which log curve it uses. Choose the camera's picture profile.".to_string() }
}

pub fn detection_space(d: &Detection) -> Option<ColorSpace> {
    d.preset_id.and_then(preset).map(|p| ColorSpace::new(p.curve, p.gamut, d.range))
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<Vec3>,
}

/// Decode one frame at `time` seconds, scaled to `width` (area-averaged), as RGB
/// in `[0, 1]` with video levels already expanded.
pub fn read_frame(tools: &Tools, info: &ClipInfo, time: f64, width: usize, height: usize) -> Result<Frame, String> {
    // Be explicit about the YUV matrix: with no tag, HD and larger means BT.709.
    let matrix = match info.color_matrix.as_str() {
        "bt2020nc" | "bt2020c" | "bt2020_ncl" => "bt2020",
        "smpte170m" | "bt470bg" | "bt601" => "bt601",
        "" | "unknown" if info.height < 720 && !info.pix_fmt.contains("rgb") => "bt601",
        _ => "bt709",
    };
    let in_range = if info.color_range == "pc" || info.pix_fmt.starts_with("yuvj") { "pc" } else { "tv" };
    let is_rgb = info.pix_fmt.starts_with("rgb") || info.pix_fmt.starts_with("gbr") || info.pix_fmt.starts_with("bgr");
    let scale = if is_rgb {
        format!("scale={width}:{height}:flags=area+accurate_rnd")
    } else {
        format!("scale={width}:{height}:flags=area+accurate_rnd+full_chroma_int:in_color_matrix={matrix}:in_range={in_range}:out_range=pc")
    };
    let mut cmd = tool_command(&tools.ffmpeg);
    cmd.args(["-v", "error", "-nostdin"]);
    if !info.is_image && time > 0.0 {
        cmd.args(["-ss", &format!("{time:.3}")]);
    }
    // Planar gbrp16le, not packed rgb48le: FFmpeg 8.0's packed rgb48 path with
    // area + full_chroma_int + accurate_rnd at the native size turns 8-bit 4:2:0
    // (most H.264/HEVC) into wrong colours (mean error 0.21 against 0.004).
    // The planar path is correct in FFmpeg 6.1 to 8.0 (see DECISIONS.md D32).
    cmd.arg("-i").arg(&info.path).args(["-frames:v", "1", "-vf", &scale, "-pix_fmt", "gbrp16le", "-f", "rawvideo", "-"]);
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| format!("could not run ffmpeg: {e}"))?;
    let need = width * height * 6;
    if !out.status.success() || out.stdout.len() < need {
        return Err(format!("could not decode a frame from {}: {}", info.path.display(), String::from_utf8_lossy(&out.stderr).trim()));
    }
    let d = &out.stdout;
    let n = width * height;
    // Planes in G, B, R order.
    let v = |plane: usize, i: usize| {
        let o = (plane * n + i) * 2;
        u16::from_le_bytes([d[o], d[o + 1]]) as f64 / 65535.0
    };
    let pixels = (0..n).map(|i| [v(2, i), v(0, i), v(1, i)]).collect();
    Ok(Frame { width, height, pixels })
}

/// Analysis size for a clip: `max_width` wide (or the native width if smaller), even height.
pub fn analysis_size(info: &ClipInfo, max_width: usize) -> (usize, usize) {
    let w = (info.width as usize).min(max_width).max(2);
    let h = ((info.height as f64 * w as f64 / info.width as f64 / 2.0).round() as usize * 2).max(2);
    (w, h)
}

/// `count` timestamps spread across the clip, avoiding the very first and last frames.
pub fn sample_times(info: &ClipInfo, count: usize) -> Vec<f64> {
    if info.is_image || info.duration <= 0.0 || count <= 1 {
        return vec![if info.is_image { 0.0 } else { info.duration.max(0.0) * 0.5 }];
    }
    (0..count).map(|i| info.duration * (i as f64 + 0.5) / count as f64).collect()
}

/// Read several frames and concatenate their pixels.
pub fn read_samples(tools: &Tools, info: &ClipInfo, times: &[f64], size: (usize, usize)) -> Result<Vec<Vec3>, String> {
    let mut all = Vec::new();
    for t in times {
        all.extend(read_frame(tools, info, *t, size.0, size.1)?.pixels);
    }
    Ok(all)
}

/// Write an 8-bit PNG-free preview: binary PPM (readable everywhere, no dependencies).
pub fn write_ppm(path: &Path, width: usize, height: usize, pixels: &[Vec3]) -> std::io::Result<()> {
    let mut buf = format!("P6\n{width} {height}\n65535\n").into_bytes();
    for p in pixels {
        for c in p {
            let v = (c.clamp(0.0, 1.0) * 65535.0).round() as u16;
            buf.extend_from_slice(&v.to_be_bytes());
        }
    }
    std::fs::write(path, buf)
}
