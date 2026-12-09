use lumagraft_core::accuracy;

pub fn run() -> Result<(), String> {
    let markdown = std::env::args().any(|a| a == "--markdown");
    if !markdown {
        println!("Measuring accuracy on built-in synthetic footage (about a minute)...\n");
    }
    let mut group = "";
    let rows = accuracy::run(|r| {
        if markdown {
            return;
        }
        if r.group != group {
            group = r.group;
            println!("\n{group}");
        }
        let res = match r.pass {
            Some(true) => "PASS",
            Some(false) => "FAIL",
            None => "(reported)",
        };
        println!("  {:<58} mean {:>5.2}  p99 {:>5.2}  worst {:>6.2}  {res}", r.case, r.stats.mean, r.stats.p99, r.stats.max);
    });
    if markdown {
        print!("{}", accuracy::markdown(&rows));
        return Ok(());
    }
    let judged = rows.iter().filter(|r| r.pass.is_some()).count();
    let failed = rows.iter().filter(|r| r.pass == Some(false)).count();
    println!("\n{} of {judged} threshold tests pass (mean dE2000 < 1.0 and 99th percentile < 2.0).", judged - failed);
    println!("Reference-only rows are estimates and are reported, not judged.");
    if failed > 0 {
        return Err(format!("{failed} accuracy tests failed"));
    }
    Ok(())
}
