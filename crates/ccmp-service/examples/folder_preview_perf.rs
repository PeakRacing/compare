//! Time opening an overwrite confirmation, after the folder scan, in a temporary tree.
use std::{fs, time::Instant};

use ccmp_service::{FolderScanOptions, FolderStore};
use serde_json::json;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let sample = tempfile::tempdir()?;
    let roots = ["left", "right"].map(|side| sample.path().join(side));
    for (i, root) in roots.iter().enumerate() {
        let folder = root.join("src");
        fs::create_dir_all(&folder)?;
        let bytes = [i as u8; 1024];
        for file in 0..1000 {
            fs::write(folder.join(format!("file-{file:04}")), bytes)?;
        }
        fs::write(root.join("ten-mib.bin"), vec![i as u8; 10 * 1024 * 1024])?;
    }
    let store = FolderStore::default();
    let summary = store.open(roots.to_vec(), FolderScanOptions::default())?;
    let mut samples = Vec::new();
    for row in &summary.children {
        store.preview(summary.revision(), row.id, 0, Some(1))?;
        let mut milliseconds = Vec::new();
        for _ in 0..20 {
            let started = Instant::now();
            store.preview(summary.revision(), row.id, 0, Some(1))?;
            milliseconds.push(started.elapsed().as_secs_f64() * 1000.);
        }
        let mut sorted = milliseconds.clone();
        sorted.sort_by(f64::total_cmp);
        samples.push(json!({
            "entry": row.name,
            "warm_preview_ms": milliseconds,
            "median_ms": (sorted[9] + sorted[10]) / 2.,
            "p95_ms": sorted[18],
        }));
    }
    println!("{}", serde_json::to_string_pretty(&samples)?);
    Ok(())
}
