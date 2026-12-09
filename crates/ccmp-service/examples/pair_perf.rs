//! Backend-only Release measurements using scripts/qa/text-fixtures.mjs.
//! No UI, IPC, OS cache flush, or debounce is included.

use std::{
    error::Error,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use ccmp_core::SyncPoint;
use ccmp_service::{
    AppState, AutoFileOptions, BinaryComparison, DetectedFilePair, DiffResult, LoadTextOptions,
    PairOptions, Utf8Edit, compare_pair, detect_file_pair, register_files,
};
use serde::Serialize;

const OPEN_RUNS: usize = 20;
const EDIT_RUNS: usize = 40;

struct Pair {
    app: Arc<AppState>,
    ids: [u64; 2],
    versions: [u64; 2],
}

impl Pair {
    fn load(paths: [&Path; 2]) -> Result<Self, String> {
        let app = AppState::new();
        let [left, right] = register_files(&app, paths, LoadTextOptions::default(), None)?;
        Ok(Self {
            app,
            ids: [left.meta.doc_id, right.meta.doc_id],
            versions: [left.meta.version, right.meta.version],
        })
    }

    fn compare(&self, options: PairOptions<'_>) -> Result<DiffResult, String> {
        compare_pair(&self.app, self.ids, Some(self.versions), options)
    }

    fn edit_left(&mut self, insert: bool) -> Result<(), String> {
        let result = self.app.apply_utf8_edits(
            self.ids[0],
            self.versions[0],
            &[Utf8Edit {
                from: 0,
                to: usize::from(!insert),
                insert: if insert { "!".into() } else { String::new() },
            }],
        )?;
        if !result.applied {
            return Err("benchmark edit was stale".into());
        }
        self.versions[0] = result.version;
        Ok(())
    }
}

#[derive(Serialize)]
struct Stats {
    median_ms: f64,
    p95_ms: f64,
    samples_ms: Vec<f64>,
}

impl Stats {
    fn new(samples: impl Iterator<Item = Duration>) -> Self {
        let samples_ms: Vec<_> = samples.map(|t| t.as_secs_f64() * 1000.).collect();
        let mut ordered = samples_ms.clone();
        ordered.sort_by(f64::total_cmp);
        let n = ordered.len();
        let median_ms = (ordered[(n - 1) / 2] + ordered[n / 2]) / 2.;
        let p95_ms = ordered[(n * 95).div_ceil(100) - 1];
        Self {
            median_ms,
            p95_ms,
            samples_ms,
        }
    }
}

#[derive(Serialize)]
struct Measurement {
    scenario: &'static str,
    paths: [PathBuf; 2],
    input_bytes: [u64; 2],
    operation: &'static str,
    prepare: Stats,
    compare: Stats,
    total: Stats,
}

fn measurement(
    scenario: &'static str,
    paths: [&Path; 2],
    operation: &'static str,
    run: impl FnOnce(&mut Vec<[Duration; 3]>) -> Result<(), String>,
) -> Result<Measurement, Box<dyn Error>> {
    let input_bytes = [fs::metadata(paths[0])?.len(), fs::metadata(paths[1])?.len()];
    let mut samples = Vec::new();
    run(&mut samples)?;
    let times = |column: usize| Stats::new(samples.iter().map(move |row| row[column]));
    Ok(Measurement {
        scenario,
        paths: paths.map(Path::to_owned),
        input_bytes,
        operation,
        prepare: times(0),
        compare: times(1),
        total: times(2),
    })
}

// text-fixtures.mjs changes each nonzero multiple of 97. Check every range
// outside the timed interval so a coarser or stale diff cannot pass on speed.
fn verify_periodic_changes(diff: &DiffResult, lines: u32, edited_first: bool) {
    let expected = edited_first
        .then_some(0)
        .into_iter()
        .chain((97..lines).step_by(97));
    assert!(
        diff.chunks
            .iter()
            .map(|c| (
                c.kind,
                c.base_start,
                c.base_end,
                c.target_start,
                c.target_end
            ))
            .eq(expected.map(|i| ("replace", i, i + 1, i, i + 1))),
        "unexpected diff for {lines} lines, first edited: {edited_first}"
    );
}

fn opens(
    scenario: &'static str,
    paths: [&Path; 2],
    periodic_lines: Option<u32>,
) -> Result<Measurement, Box<dyn Error>> {
    measurement(scenario, paths, "decode_and_register", |samples| {
        for _ in 0..OPEN_RUNS {
            let start = Instant::now();
            let pair = Pair::load(paths)?;
            let compare_start = Instant::now();
            let diff = pair.compare(PairOptions::default())?;
            let end = Instant::now();
            assert!(!diff.chunks.is_empty(), "expected differing fixtures");
            if let Some(lines) = periodic_lines {
                verify_periodic_changes(&diff, lines, false);
            }
            samples.push([compare_start - start, end - compare_start, end - start]);
        }
        Ok(())
    })
}

fn edits(
    scenario: &'static str,
    paths: [&Path; 2],
    options: PairOptions<'_>,
    periodic_lines: Option<u32>,
) -> Result<Measurement, Box<dyn Error>> {
    measurement(scenario, paths, "apply_single_utf8_edit", |samples| {
        let mut pair = Pair::load(paths)?;
        let base_count = pair.compare(options)?.chunks.len();
        for i in 0..EDIT_RUNS {
            let insert = i % 2 == 0;
            let start = Instant::now();
            pair.edit_left(insert)?;
            let compare_start = Instant::now();
            let diff = pair.compare(options)?;
            let end = Instant::now();
            assert_eq!(diff.chunks.len(), base_count + usize::from(insert));
            if let Some(lines) = periodic_lines {
                verify_periodic_changes(&diff, lines, insert);
            }
            samples.push([compare_start - start, end - compare_start, end - start]);
        }
        Ok(())
    })
}

#[derive(Serialize)]
struct DetectMeasurement {
    scenario: &'static str,
    input_bytes: [u64; 2],
    decode_then_reopen: Stats,
    reuse_first_read: Stats,
}

fn detect_benchmark(root: &Path) -> Result<[DetectMeasurement; 2], Box<dyn Error>> {
    let text = ["left-65536-160.txt", "right-65536-160.txt"].map(|name| root.join(name));
    let temporary = tempfile::tempdir_in(root)?;
    let binary = ["left.bin", "right.bin"].map(|name| temporary.path().join(name));
    for (source, target) in text.iter().zip(&binary) {
        let mut bytes = fs::read(source)?;
        if bytes.len() < 2 {
            return Err("generate the fixed 10 MiB fixtures first".into());
        }
        bytes[..2].copy_from_slice(&[0x80, 0]);
        fs::write(target, bytes)?;
    }

    let measure = |scenario, paths: &[PathBuf; 2], expected_binary| -> Result<_, Box<dyn Error>> {
        let input_bytes = [
            fs::metadata(&paths[0])?.len(),
            fs::metadata(&paths[1])?.len(),
        ];
        let inputs = paths.each_ref().map(PathBuf::as_path);
        let mut samples = [Vec::new(), Vec::new()];
        for run in 0..=OPEN_RUNS {
            // Warm both paths once, then alternate which one runs first.
            for method in [run % 2, 1 - run % 2] {
                let state = AppState::new();
                let start = Instant::now();
                let pair = if method == 1 {
                    detect_file_pair(&state, inputs, AutoFileOptions::default(), None)?
                } else {
                    match register_files(&state, inputs, LoadTextOptions::default(), None) {
                        Ok(docs) => DetectedFilePair::Text(docs),
                        Err(error) if error.starts_with("binary-input:") => {
                            DetectedFilePair::Binary(BinaryComparison::open(paths.clone())?)
                        }
                        Err(error) => return Err(error.into()),
                    }
                };
                let elapsed = start.elapsed();
                assert_eq!(matches!(pair, DetectedFilePair::Binary(_)), expected_binary);
                if run > 0 {
                    samples[method].push(elapsed);
                }
            }
        }
        let [old, new] = samples.map(|values| Stats::new(values.into_iter()));
        Ok(DetectMeasurement {
            scenario,
            input_bytes,
            decode_then_reopen: old,
            reuse_first_read: new,
        })
    };
    Ok([
        measure("auto_text", &text, false)?,
        measure("auto_binary", &binary, true)?,
    ])
}

#[derive(Serialize)]
struct LineEndingMeasurement {
    scenario: &'static str,
    input_bytes: usize,
    fingerprint: ccmp_io::FileFingerprint,
    decode: Stats,
    open: Option<Measurement>,
}

fn line_ending_benchmark(root: &Path) -> Result<Vec<LineEndingMeasurement>, Box<dyn Error>> {
    let reference = fs::read_to_string(root.join("left-65536-160.txt"))?;
    if reference.len() != 10 * 1024 * 1024 || reference.contains('\r') {
        return Err("expected a 10 MiB LF fixture".into());
    }
    let temporary = tempfile::tempdir_in(root)?;
    let empty = temporary.path().join("empty.txt");
    fs::write(&empty, b"")?;
    let mut report = Vec::new();
    for scenario in ["lf", "crlf", "mixed", "cr", "dense_crlf", "dense_mixed"] {
        let input = match scenario {
            "lf" => reference.clone(),
            "crlf" => reference.replace('\n', "\r\n"),
            "cr" => reference.replace('\n', "\r"),
            "mixed" => {
                let mut mixed = String::with_capacity(reference.len());
                for (index, line) in reference.split_inclusive('\n').enumerate() {
                    if let Some(body) = line.strip_suffix('\n') {
                        mixed.push_str(body);
                        mixed.push_str(["\r\n", "\n", "\r"][index % 3]);
                    } else {
                        mixed.push_str(line);
                    }
                }
                mixed
            }
            "dense_crlf" => "\r\n".repeat(5 * 1024 * 1024),
            "dense_mixed" => "中\r\n\n\r🧪".repeat(10 * 1024 * 1024 / 11),
            _ => unreachable!(),
        };
        let bytes = input.as_bytes();
        let decoded = ccmp_io::load_bytes(bytes, Default::default());
        let (encoded, lossy) = ccmp_io::encode_text_with_endings(
            &decoded.text,
            decoded.eol,
            &decoded.encoding,
            decoded.bom,
            decoded.mixed_endings.as_deref(),
        )?;
        assert!(!decoded.lossy && !lossy);
        assert!(encoded == bytes, "round-trip mismatch for {scenario}");
        drop((decoded, encoded));
        for _ in 0..3 {
            std::hint::black_box(ccmp_io::load_bytes(bytes, Default::default()));
        }
        let decode = Stats::new((0..OPEN_RUNS).map(|_| {
            let start = Instant::now();
            let decoded = ccmp_io::load_bytes(std::hint::black_box(bytes), Default::default());
            let elapsed = start.elapsed();
            std::hint::black_box(decoded);
            elapsed
        }));
        let open = if scenario.starts_with("dense_") {
            None
        } else {
            let path = temporary.path().join(format!("{scenario}.txt"));
            fs::write(&path, bytes)?;
            Some(opens(scenario, [&path, &empty], None)?)
        };
        report.push(LineEndingMeasurement {
            scenario,
            input_bytes: bytes.len(),
            fingerprint: ccmp_io::fingerprint(bytes),
            decode,
            open,
        });
    }
    Ok(report)
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let usage = "usage: pair_perf [--detect-format|--line-endings|--text-filters] <fixture-directory> [report.json]";
    let first = args.next().ok_or(usage)?;
    let detect = first == Path::new("--detect-format");
    let line_endings = first == Path::new("--line-endings");
    let filters = first == Path::new("--text-filters");
    let root = if detect || line_endings || filters {
        args.next().ok_or(usage)?
    } else {
        first
    };
    let output = args.next();
    if args.next().is_some() {
        return Err(usage.into());
    }
    if detect {
        return write_report(output, &detect_benchmark(&root)?);
    }
    if line_endings {
        return write_report(output, &line_ending_benchmark(&root)?);
    }
    let paths = |lines| {
        [
            root.join(format!("left-{lines}-32.txt")),
            root.join(format!("right-{lines}-32.txt")),
        ]
    };
    let ten = paths(10_000);
    let hundred = paths(100_000);
    if filters {
        let inputs = hundred.each_ref().map(PathBuf::as_path);
        let control = PairOptions::default();
        let patterns = [r"x+$".to_owned(), r"^timestamp=[0-9]{10}\s+".to_owned()];
        let filtered = PairOptions {
            text_filters: &patterns,
            ..control
        };
        let sync_points = [SyncPoint {
            base: 50_000,
            target: 50_000,
        }];
        return write_report(
            output,
            &[
                edits("unfiltered_100000", inputs, control, Some(100_000))?,
                edits("filtered_100000", inputs, filtered, None)?,
                edits(
                    "filtered_anchored_100000",
                    inputs,
                    PairOptions {
                        compare_eol: true,
                        sync_points: &sync_points,
                        ..filtered
                    },
                    None,
                )?,
            ],
        );
    }
    let large = [root.join("left-65536-160.txt"), root.join("empty.txt")];
    if fs::metadata(&large[0])?.len() != 10 * 1024 * 1024 || fs::metadata(&large[1])?.len() != 0 {
        return Err("expected a 10 MiB fixture and an empty file".into());
    }
    let report = [
        opens(
            "open_10000",
            ten.each_ref().map(PathBuf::as_path),
            Some(10_000),
        )?,
        opens(
            "open_100000",
            hundred.each_ref().map(PathBuf::as_path),
            Some(100_000),
        )?,
        opens("open_10_mib", large.each_ref().map(PathBuf::as_path), None)?,
        edits(
            "edit_10000",
            ten.each_ref().map(PathBuf::as_path),
            PairOptions::default(),
            Some(10_000),
        )?,
        edits(
            "edit_100000",
            hundred.each_ref().map(PathBuf::as_path),
            PairOptions::default(),
            Some(100_000),
        )?,
        opens(
            "open_10_mib_pair",
            [&large[0], &root.join("right-65536-160.txt")],
            Some(65_536),
        )?,
    ];
    write_report(output, &report)
}

fn write_report(output: Option<PathBuf>, report: &impl Serialize) -> Result<(), Box<dyn Error>> {
    let mut writer: Box<dyn Write> = match output {
        Some(path) => Box::new(File::create(path)?),
        None => Box::new(io::stdout().lock()),
    };
    serde_json::to_writer_pretty(&mut writer, report)?;
    writer.write_all(b"\n")?;
    Ok(())
}
