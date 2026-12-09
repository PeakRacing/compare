//! Measure full-content folder scanning without renderer or fixture generation.
use std::{path::PathBuf, time::Instant};

fn main() {
    let mut args = std::env::args_os().skip(1).peekable();
    let stages = args.next_if(|arg| arg == "--stages").is_some();
    let preview = args.next_if(|arg| arg == "--preview").is_some();
    let roots: Vec<_> = args.map(PathBuf::from).collect();
    assert!(
        (2..=3).contains(&roots.len()),
        "usage: scan_perf [--stages] [--preview] left right [third]"
    );
    for _ in 0..3 {
        let mut updates = Vec::new();
        let start = Instant::now();
        let options = ccmp_fs::ScanOptions::default();
        let scan = if preview {
            ccmp_fs::scan_with_root_updates(&roots, &options, 256, &mut |page| {
                let elapsed = start.elapsed();
                let known = page
                    .rows
                    .iter()
                    .filter(|r| r.states[..roots.len()].iter().all(Option::is_some))
                    .count();
                updates.push((elapsed, page.rows.len(), known));
            })
        } else {
            ccmp_fs::scan(&roots, &options)
        }
        .expect("scan");
        assert!(scan.problems.is_empty(), "{:?}", scan.problems);
        println!("{} rows, {} ms", scan.len(), scan.elapsed_ms);
        for (elapsed, listed, known) in updates {
            println!(
                "preview_us={} rows={listed} confirmed={known}",
                elapsed.as_micros()
            );
        }
        if stages {
            let times = &scan.timings;
            println!(
                "stage_us walk={} build={} compare={} index={} files={} modified={}",
                times.walk.as_micros(),
                times.build.as_micros(),
                times.compare.as_micros(),
                times.index.as_micros(),
                scan.counts.files,
                scan.counts.modified
            );
        }
    }
}
