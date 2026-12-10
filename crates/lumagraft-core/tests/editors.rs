//! Editor bridges: files written where the editors look, and the bridge script's
//! own tests (run with Python when it is installed).
use lumagraft_core::editors::resolve::*;
use std::path::Path;

#[test]
fn resolve_job_menu_and_shots() {
    let tmp = std::env::temp_dir().join(format!("lumagraft_editors_{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    // Single-threaded on purpose: these set process environment variables.
    std::env::set_var("LUMAGRAFT_BRIDGE_DIR", tmp.join("bridge"));
    std::env::set_var("LUMAGRAFT_RESOLVE_SCRIPTS", tmp.join("Scripts/Utility"));
    std::env::set_var("LUMAGRAFT_RESOLVE_PYTHON", tmp.join("no-such-python"));

    let menu = install_menu_scripts().unwrap();
    assert_eq!(menu.len(), 3);
    assert!(std::fs::read_to_string(tmp.join("Scripts/Utility").join(MENU_TEMPLATE)).unwrap().starts_with("LUMAGRAFT_MENU_MODE = \"template\""));
    let apply_menu = std::fs::read_to_string(tmp.join("Scripts/Utility").join(MENU_APPLY)).unwrap();
    assert!(apply_menu.starts_with("LUMAGRAFT_MENU_MODE = \"apply\"\n") && apply_menu.contains("def apply_job"));
    assert!(std::fs::read_to_string(tmp.join("Scripts/Utility").join(MENU_SEND)).unwrap().starts_with("LUMAGRAFT_MENU_MODE = \"send\""));

    let clip = tmp.join("A001.mov");
    let lut = tmp.join("look.cube");
    std::fs::write(&clip, "").unwrap();
    std::fs::write(&lut, "").unwrap();
    let grade = tmp.join("look.lgrade");
    std::fs::write(&grade, "").unwrap();
    let job = write_job(&[Rule { clip: Some(&clip), lut: &lut, split: None, grade: None }, Rule { clip: None, lut: &lut, split: Some((&clip, &lut)), grade: None }, Rule { clip: None, lut: &lut, split: None, grade: Some(&grade) }]).unwrap();
    let text = std::fs::read_to_string(job).unwrap();
    let lines: Vec<&str> = text.lines().skip(1).collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[0].ends_with("look.cube") && lines[0].contains("A001.mov\t"));
    assert!(lines[1].starts_with("*\t"));
    assert_eq!(lines[1].split('\t').count(), 4, "split rules carry balance and look");
    let f: Vec<&str> = lines[2].split('\t').collect();
    assert_eq!(f.len(), 5, "node grades go in the fifth column");
    assert!(f[2].is_empty() && f[3].is_empty() && f[4].ends_with("look.lgrade"));

    // No Resolve Python: the answer is the menu entry, not an error.
    match apply(&[Rule { clip: None, lut: &lut, split: None, grade: None }]).unwrap() {
        Applied::UseMenu(msg) => assert!(msg.contains("Lumagraft - Apply Grade"), "{msg}"),
        Applied::Done(_) => panic!("there is no Resolve here"),
    }

    let rules = rules_from_shots("# header\n/a/A.mov\t/s/A_to_hero.cube\t\n/a/B.mov\t/s/B_to_hero.cube\t/s/B_graded.cube\t/s/look.cube\t/s/B_nodes.lgrade\n");
    assert_eq!(rules[0].lut, Path::new("/s/A_to_hero.cube"));
    assert!(rules[0].split.is_none() && rules[0].grade.is_none());
    assert_eq!(rules[1].lut, Path::new("/s/B_graded.cube"));
    assert_eq!(rules[1].split.as_ref().unwrap().1, Path::new("/s/look.cube"));
    assert_eq!(rules[1].grade.as_deref(), Some(Path::new("/s/B_nodes.lgrade")));
    assert!(!template_saved());

    std::fs::write(tmp.join("bridge/clips.tsv"), "# h\n/m/A001.mov\t1\t99\t25\tA001\n").unwrap();
    assert_eq!(sent_clips().unwrap(), vec![(std::path::PathBuf::from("/m/A001.mov"), "A001".to_string())]);
    let _ = std::fs::remove_dir_all(&tmp);
}

/// The bridge's own tests against a stand-in for Resolve's API.
#[test]
fn resolve_bridge_script_logic() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../integrations/resolve/test/test_bridge.py");
    for py in ["python3", "python"] {
        if let Ok(out) = std::process::Command::new(py).arg(&script).output() {
            assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            return;
        }
    }
    println!("python not found: bridge script test skipped");
}
