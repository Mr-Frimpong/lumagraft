//! Talking to the editors directly. Everything here is local: files in the
//! user's own folders and the editors' own scripting runtimes. No network.

pub mod resolve {
    //! DaVinci Resolve. Lumagraft writes a job (which LUT goes on which clip),
    //! then runs the bridge script with Resolve's own Python (21.1+), which puts
    //! each LUT on its clip in a new colour version. If Resolve does not accept
    //! outside scripts, the same script is in Workspace > Scripts > Utility.
    use std::io;
    use std::path::{Path, PathBuf};

    pub const BRIDGE_PY: &str = include_str!("../../../integrations/resolve/lumagraft_bridge.py");
    /// Lumagraft's own film halation, a DCTL with sliders (Amount, Threshold,
    /// Radius, Warmth). The bridge puts it on the "Diffusion + Halation" node.
    pub const HALATION_DCTL: &str = include_str!("../../../integrations/resolve/dctl/Lumagraft_Halation.dctl");

    /// Extras for a job, beyond the match itself.
    #[derive(Clone, Copy, Debug, Default)]
    pub struct JobOptions {
        /// Add film halation on the node labelled Halation/Diffusion, when the
        /// clip's node tree has one. A creative add: off by default, since it
        /// changes the picture away from the matched reference.
        pub halation: bool,
    }
    pub const MENU_APPLY: &str = "Lumagraft - Apply Grade.py";
    pub const MENU_SEND: &str = "Lumagraft - Send Clips to Lumagraft.py";
    pub const MENU_TEMPLATE: &str = "Lumagraft - Save Node Template.py";

    fn env_path(k: &str) -> Option<PathBuf> {
        std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from)
    }

    /// Where jobs, results and clip lists are exchanged (same rule as the script).
    pub fn bridge_dir() -> PathBuf {
        if let Some(p) = env_path("LUMAGRAFT_BRIDGE_DIR") {
            return p;
        }
        let base = match std::env::consts::OS {
            "macos" => env_path("HOME").unwrap_or_default().join("Library").join("Application Support"),
            "windows" => env_path("APPDATA").or_else(|| env_path("USERPROFILE")).unwrap_or_default(),
            _ => env_path("XDG_DATA_HOME").unwrap_or_else(|| env_path("HOME").unwrap_or_default().join(".local").join("share")),
        };
        base.join("Lumagraft").join("resolve-bridge")
    }

    /// The per-user Scripts/Utility folder Resolve lists under Workspace > Scripts.
    pub fn scripts_dir() -> Option<PathBuf> {
        if let Some(p) = env_path("LUMAGRAFT_RESOLVE_SCRIPTS") {
            return Some(p);
        }
        let base = match std::env::consts::OS {
            "macos" => env_path("HOME")?.join("Library/Application Support/Blackmagic Design/DaVinci Resolve/Fusion/Scripts"),
            "windows" => env_path("APPDATA")?.join("Blackmagic Design").join("DaVinci Resolve").join("Support").join("Fusion").join("Scripts"),
            _ => env_path("HOME")?.join(".local/share/DaVinciResolve/Fusion/Scripts"),
        };
        Some(base.join("Utility"))
    }

    /// Resolve's own Python (Resolve 21.1 and later).
    pub fn resolve_python() -> Option<PathBuf> {
        if let Some(p) = env_path("LUMAGRAFT_RESOLVE_PYTHON") {
            return Some(p);
        }
        let candidates: &[&str] = match std::env::consts::OS {
            "macos" => &["/Applications/DaVinci Resolve/DaVinci Resolve.app/Contents/Applications/ResolvePython"],
            "windows" => &["C:\\Program Files\\Blackmagic Design\\DaVinci Resolve\\ResolvePython\\ResolvePython.exe"],
            _ => &["/opt/resolve/bin/ResolvePython"],
        };
        candidates.iter().map(PathBuf::from).find(|p| p.is_file())
    }

    /// Put the two menu entries into Resolve's Scripts menu. Returns their paths.
    pub fn install_menu_scripts() -> io::Result<Vec<PathBuf>> {
        let dir = scripts_dir().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no home folder"))?;
        std::fs::create_dir_all(&dir)?;
        let mut out = Vec::new();
        for (name, mode) in [(MENU_APPLY, "apply"), (MENU_SEND, "send"), (MENU_TEMPLATE, "template")] {
            let p = dir.join(name);
            std::fs::write(&p, format!("LUMAGRAFT_MENU_MODE = \"{mode}\"\n{BRIDGE_PY}"))?;
            out.push(p);
        }
        Ok(out)
    }

    /// Whether a node template has been saved in Resolve ("Lumagraft - Save Node Template").
    pub fn template_saved() -> bool {
        bridge_dir().join("node-template.drx").is_file()
    }

    /// One LUT for one clip (`clip` = media file path), or for the selected clips (`None`).
    /// `split` is the same grade as two LUTs, (balance, look), for a node tree.
    pub struct Rule<'a> {
        pub clip: Option<&'a Path>,
        pub lut: &'a Path,
        pub split: Option<(&'a Path, &'a Path)>,
        /// The same grade as editable nodes (a `.lgrade` file from `nodes::NodeGrade::write`).
        pub grade: Option<&'a Path>,
    }

    fn abs(p: &Path) -> String {
        std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()).display().to_string()
    }

    /// Write the job the bridge reads. Returns its path.
    pub fn write_job(rules: &[Rule]) -> io::Result<PathBuf> {
        write_job_with(rules, JobOptions::default())
    }

    /// The job with extras: a `!halation` line names the halation DCTL.
    pub fn write_job_with(rules: &[Rule], opts: JobOptions) -> io::Result<PathBuf> {
        let dir = bridge_dir();
        std::fs::create_dir_all(&dir)?;
        let mut s = String::from("# Lumagraft job: media path (or * for the selected clips), LUT, [balance LUT, look LUT, [node grade]]\n");
        if opts.halation {
            let p = dir.join("Lumagraft_Halation.dctl");
            std::fs::write(&p, HALATION_DCTL)?;
            s.push_str(&format!("!halation\t{}\n", abs(&p)));
        }
        for r in rules {
            let clip = r.clip.map(abs).unwrap_or_else(|| "*".to_string());
            if clip.contains('\t') || clip.contains('\n') {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "file names with tabs or line breaks are not supported"));
            }
            let (b, l) = r.split.map(|(b, l)| (abs(b), abs(l))).unwrap_or_default();
            match r.grade {
                Some(g) => s.push_str(&format!("{clip}\t{}\t{b}\t{l}\t{}\n", abs(r.lut), abs(g))),
                None if r.split.is_some() => s.push_str(&format!("{clip}\t{}\t{b}\t{l}\n", abs(r.lut))),
                None => s.push_str(&format!("{clip}\t{}\n", abs(r.lut))),
            }
        }
        let p = dir.join("job.tsv");
        std::fs::write(&p, s)?;
        let _ = std::fs::remove_file(dir.join("result.txt"));
        Ok(p)
    }

    /// One line of a shot-match folder's `shots.tsv`, as a job rule.
    pub struct ShotRule {
        pub clip: PathBuf,
        /// The graded LUT when there is one, else the balance LUT.
        pub lut: PathBuf,
        /// (balance, look) when the look is there as its own LUT.
        pub split: Option<(PathBuf, PathBuf)>,
        /// The editable node grade, when there is a look.
        pub grade: Option<PathBuf>,
    }

    impl ShotRule {
        pub fn rule(&self) -> Rule<'_> {
            Rule { clip: Some(&self.clip), lut: &self.lut, split: self.split.as_ref().map(|(b, k)| (b.as_path(), k.as_path())), grade: self.grade.as_deref() }
        }
    }

    pub fn rules_from_shots(manifest: &str) -> Vec<ShotRule> {
        manifest
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .filter_map(|l| {
                let f: Vec<&str> = l.split('\t').collect();
                let some = |i: usize| f.get(i).filter(|s| !s.is_empty()).map(PathBuf::from);
                let lut = some(2).or(some(1))?;
                let split = some(1).zip(some(3));
                Some(ShotRule { clip: PathBuf::from(f[0]), lut, split, grade: some(4) })
            })
            .collect()
    }

    pub enum Applied {
        /// Resolve applied it; the bridge's report.
        Done(String),
        /// Could not reach Resolve from outside; the menu entry will do it.
        UseMenu(String),
    }

    /// Install the menu scripts, write the job, then try to apply it at once
    /// through Resolve's Python. Falls back to the menu entry.
    pub fn apply(rules: &[Rule]) -> io::Result<Applied> {
        apply_with(rules, JobOptions::default())
    }

    /// [`apply`] with extras such as halation.
    pub fn apply_with(rules: &[Rule], opts: JobOptions) -> io::Result<Applied> {
        let menu = install_menu_scripts();
        let job = write_job_with(rules, opts)?;
        let how_menu = || {
            let where_ = match &menu {
                Ok(_) => "Workspace > Scripts > Lumagraft - Apply Grade".to_string(),
                Err(e) => format!("the Lumagraft script (could not install it: {e})"),
            };
            format!("In Resolve, open the timeline and choose {where_}.")
        };
        let Some(py) = resolve_python() else {
            return Ok(Applied::UseMenu(how_menu()));
        };
        let script = bridge_dir().join("lumagraft_bridge.py");
        std::fs::write(&script, BRIDGE_PY)?;
        let out = crate::media::tool_command(&py).arg(&script).arg(&job).stdin(std::process::Stdio::null()).output();
        let report = std::fs::read_to_string(bridge_dir().join("result.txt")).ok();
        match (out, report) {
            (Ok(o), Some(r)) if o.status.success() => Ok(Applied::Done(r)),
            (Ok(o), Some(r)) => Ok(Applied::Done(format!("{r}{}", String::from_utf8_lossy(&o.stdout)))),
            (Ok(o), None) => Ok(Applied::UseMenu(format!(
                "{}\n(Resolve did not answer: {} Is Resolve open, and is Preferences > System > General > External scripting set to Local?)",
                how_menu(),
                String::from_utf8_lossy(&o.stdout).trim()
            ))),
            (Err(_), _) => Ok(Applied::UseMenu(how_menu())),
        }
    }

    /// Apply a shot-match folder (its `shots.tsv`) to the matching clips in Resolve.
    pub fn apply_shots(dir: &Path) -> io::Result<Applied> {
        apply_shots_with(dir, JobOptions::default())
    }

    /// [`apply_shots`] with extras such as halation.
    pub fn apply_shots_with(dir: &Path, opts: JobOptions) -> io::Result<Applied> {
        let manifest = std::fs::read_to_string(dir.join("shots.tsv"))?;
        let shots = rules_from_shots(&manifest);
        let rules: Vec<Rule> = shots.iter().map(|s| s.rule()).collect();
        apply_with(&rules, opts)
    }

    /// Clips sent from Resolve with "Send Clips to Lumagraft": (media path, clip name).
    pub fn sent_clips() -> io::Result<Vec<(PathBuf, String)>> {
        let text = std::fs::read_to_string(bridge_dir().join("clips.tsv"))?;
        Ok(text
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .map(|l| {
                let f: Vec<&str> = l.split('\t').collect();
                (PathBuf::from(f[0]), f.get(4).unwrap_or(&"").to_string())
            })
            .collect())
    }
}

pub mod premiere {
    //! Premiere Pro. The helper panel is installed with Adobe's own command-line
    //! installer (UPIA), which Creative Cloud puts on every machine with Premiere.
    use std::io;
    use std::path::{Path, PathBuf};

    /// Adobe's Unified Plugin Installer Agent, if Creative Cloud is installed.
    pub fn upia() -> Option<PathBuf> {
        if let Some(p) = std::env::var_os("LUMAGRAFT_UPIA").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(p));
        }
        let p = match std::env::consts::OS {
            "macos" => PathBuf::from("/Library/Application Support/Adobe/Adobe Desktop Common/RemoteComponents/UPI/UnifiedPluginInstallerAgent/UnifiedPluginInstallerAgent.app/Contents/MacOS/UnifiedPluginInstallerAgent"),
            "windows" => PathBuf::from(std::env::var_os("CommonProgramFiles").unwrap_or_else(|| "C:\\Program Files\\Common Files".into()))
                .join("Adobe\\Adobe Desktop Common\\RemoteComponents\\UPI\\UnifiedPluginInstallerAgent\\UnifiedPluginInstallerAgent.exe"),
            _ => return None,
        };
        p.is_file().then_some(p)
    }

    /// Install the panel from its `.ccx`. Adobe shows its own confirmation for
    /// plugins from outside the marketplace. Returns what the installer said.
    pub fn install_panel(ccx: &Path) -> io::Result<String> {
        let exe = upia().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Adobe's plugin installer was not found (it comes with Creative Cloud)"))?;
        let flag = if std::env::consts::OS == "windows" { "/install" } else { "--install" };
        let out = crate::media::tool_command(&exe).arg(flag).arg(ccx).output()?;
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)).trim().to_string();
        if out.status.success() {
            Ok(text)
        } else {
            Err(io::Error::new(io::ErrorKind::Other, if text.is_empty() { format!("installer exit code {:?}", out.status.code()) } else { text }))
        }
    }
}

/// Where Lumagraft keeps what it sends to editors without asking for a folder:
/// `~/Movies/Lumagraft` on macOS, `Videos\\Lumagraft` on Windows and Linux.
pub fn library_dir() -> std::path::PathBuf {
    use std::path::PathBuf;
    if let Some(p) = std::env::var_os("LUMAGRAFT_LIBRARY").filter(|v| !v.is_empty()) {
        return PathBuf::from(p);
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    home.join(if cfg!(target_os = "macos") { "Movies" } else { "Videos" }).join("Lumagraft")
}

/// Show a file in the system file manager (Finder, Explorer), selected where the
/// system allows it. Used to hand a LUT to editors without a plugin API (CapCut).
pub fn reveal(path: &std::path::Path) -> std::io::Result<()> {
    let mut c = match std::env::consts::OS {
        "macos" => {
            let mut c = std::process::Command::new("open");
            c.arg("-R").arg(path);
            c
        }
        "windows" => {
            let mut c = std::process::Command::new("explorer");
            c.arg(format!("/select,{}", path.display()));
            c
        }
        _ => {
            let mut c = std::process::Command::new("xdg-open");
            c.arg(if path.is_dir() { path } else { path.parent().unwrap_or(path) });
            c
        }
    };
    // Explorer returns 1 even on success, so only a failure to start counts.
    c.spawn().map(|_| ())
}
