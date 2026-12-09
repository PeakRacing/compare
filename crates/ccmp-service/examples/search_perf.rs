//! Versioned backend search only; no window, debounce or disk reads in the samples.
//! Pass a fixture directory made by scripts/qa/text-fixtures.mjs.

use std::{
    env, fs,
    path::PathBuf,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

use ccmp_service::{
    AppState, DocumentVersion, LoadTextOptions, register_files,
    text_tools::{
        CurrentReplacement, PaneSearch, ReplacementSelection, SearchContext, SearchControl,
        SearchHit, SearchOptions, SearchOrigin, SearchPattern, WorkspaceSearch,
        prepare_replacement_tracking, search,
    },
};
use serde_json::json;

const RUNS: usize = 20;

fn main() -> Result<(), String> {
    let root = env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .ok_or("pass a text fixture directory")?;
    let paths = [
        root.join("left-65536-160.txt"),
        root.join("right-65536-160.txt"),
    ];
    let bytes = paths
        .each_ref()
        .map(|path| fs::metadata(path).map(|meta| meta.len()));
    let [left_bytes, right_bytes] = bytes;
    let bytes = [
        left_bytes.map_err(|e| e.to_string())?,
        right_bytes.map_err(|e| e.to_string())?,
    ];
    let state = AppState::new();
    let docs = register_files(
        &state,
        paths.each_ref().map(PathBuf::as_path),
        LoadTextOptions::default(),
        None,
    )?;
    let versions = docs.each_ref().map(|doc| DocumentVersion::from(&doc.meta));
    let cancel = AtomicBool::new(false);
    let scenarios = [
        (
            "literal-end-both-panes",
            "line 065535",
            false,
            SearchContext::AllPanes,
            2,
            2,
        ),
        (
            "literal-end-editor",
            "line 065535",
            false,
            SearchContext::Editor,
            1,
            1,
        ),
        (
            "lookaround-end-both-panes",
            r"(?<=line )(?<number>065535)(?= x)",
            true,
            SearchContext::AllPanes,
            2,
            2,
        ),
        (
            "backreference-both-panes",
            r"(?<=line )(06)\1(?=55 )",
            true,
            SearchContext::AllPanes,
            2,
            2,
        ),
        (
            "anchored-editor-last-line",
            r"^line 065535",
            true,
            SearchContext::Editor,
            1,
            1,
        ),
    ];
    let mut report = Vec::new();
    for (name, pattern, regex, context, panes, hits) in scenarios {
        let pattern = SearchPattern::new(
            pattern,
            SearchOptions {
                regex,
                case_sensitive: true,
                context,
                ..Default::default()
            },
        )
        .map_err(|e| format!("{name}: {e:?}"))?;
        let mut samples = Vec::with_capacity(RUNS);
        for sample in 0..=RUNS {
            let start = Instant::now();
            let result = search(
                &state,
                &versions[..panes],
                &pattern,
                &SearchControl::new(&cancel, Duration::from_secs(1)),
            )
            .map_err(|e| format!("{name}: {e:?}"))?;
            let elapsed = start.elapsed();
            assert_eq!(result.hits.len(), hits, "{name}");
            assert!(!result.truncated, "{name}");
            if sample > 0 {
                samples.push(elapsed.as_secs_f64() * 1000.0);
            }
        }
        report.push(summary(name, &bytes[..panes], hits, samples, None));
    }
    let end = bytes[0] as usize;
    let expected_line = end - 160..end - 149;
    let expected_number = end - 155..end - 149;
    for (name, query, regex, expected, is_view) in [
        (
            "dense-literal-previous",
            "x",
            false,
            end - 2..end - 1,
            false,
        ),
        (
            "line-regex-previous",
            r"^line \d{6}",
            true,
            expected_line,
            false,
        ),
        (
            "multiline-regex-previous",
            r"(?<=line )\d{6}(?=\s)",
            true,
            expected_number.clone(),
            false,
        ),
        (
            "multiline-regex-tail-view",
            r"(?<=line )\d{6}(?=\s)",
            true,
            expected_number,
            true,
        ),
    ] {
        let pattern = SearchPattern::new(
            query,
            SearchOptions {
                regex,
                case_sensitive: true,
                context: SearchContext::Editor,
                ..Default::default()
            },
        )
        .map_err(|e| format!("{name}: {e:?}"))?;
        let pane = PaneSearch::snapshot(
            &state,
            versions[0],
            pattern,
            &SearchControl::new(&cancel, Duration::from_secs(1)),
        )
        .map_err(|e| format!("{name}: {e:?}"))?;
        let mut first = None;
        let mut samples = Vec::with_capacity(RUNS);
        for sample in 0..=RUNS {
            let control = SearchControl::new(&cancel, Duration::from_secs(1));
            let start = Instant::now();
            if is_view {
                let ranges = pane
                    .visible(end - 32 * 160..end, &control)
                    .map_err(|e| format!("{name}: {e:?}"))?;
                assert_eq!(ranges.len(), 32, "{name}");
                assert_eq!(ranges.last(), Some(&expected), "{name}");
            } else {
                let result = pane
                    .navigate(end..end, false, false, &control)
                    .map_err(|e| format!("{name}: {e:?}"))?;
                assert_eq!(result, Some(expected.clone()), "{name}");
            }
            let elapsed = start.elapsed().as_secs_f64() * 1000.0;
            if sample == 0 {
                first = Some(elapsed);
            } else {
                samples.push(elapsed);
            }
        }
        report.push(summary(
            name,
            &bytes[..1],
            if is_view { 32 } else { 1 },
            samples,
            first,
        ));
    }
    report.extend(workspace_samples(&state, &versions, &bytes, &cancel)?);
    report.extend(unicode_samples(&cancel)?);
    report.extend(replace_selection_samples(
        &state,
        versions[0],
        bytes[0],
        &cancel,
    )?);
    let control = SearchControl::new(&cancel, Duration::from_secs(5));
    let query = SearchPattern::new(
        r"^line (\d+)(x)?",
        SearchOptions {
            case_sensitive: true,
            regex: true,
            context: SearchContext::Editor,
            ..Default::default()
        },
    )
    .map_err(|e| format!("{e:?}"))?;
    let source =
        PaneSearch::snapshot(&state, versions[0], query, &control).map_err(|e| format!("{e:?}"))?;
    for (name, row, next_row) in [
        ("replace-current-middle", 32768, 32769),
        ("replace-current-wrap", 65535, 0),
    ] {
        let range = row * 160..row * 160 + 11;
        let mut samples = Vec::with_capacity(RUNS);
        let mut first = None;
        for i in 0..=RUNS {
            let control = SearchControl::new(&cancel, Duration::from_secs(5));
            let start = Instant::now();
            let result = source
                .replace_current(range.clone(), "$1:$2", &control)
                .map_err(|e| format!("{e:?}"))?;
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            let CurrentReplacement::Edit { plan, next, .. } = result else {
                return Err(format!("{name}: missing edit"));
            };
            assert_eq!(plan.edit.insert, format!("{row:06}:undefined"));
            assert_eq!(next, Some(next_row * 160..next_row * 160 + 11));
            if i == 0 {
                first = Some(ms);
            } else {
                samples.push(ms);
            }
        }
        report.push(summary(name, &bytes[..1], 1, samples, first));
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn replace_selection_samples(
    state: &AppState,
    version: DocumentVersion,
    bytes: u64,
    cancel: &AtomicBool,
) -> Result<Vec<serde_json::Value>, String> {
    const LINES: usize = 65_536;
    const ROW: usize = LINES / 2;
    let at = ROW * 160 + 12;
    let expected = at - ROW - 1;
    let pattern = SearchPattern::new(
        "line ",
        SearchOptions {
            case_sensitive: true,
            context: SearchContext::Editor,
            ..Default::default()
        },
    )
    .map_err(|e| format!("{e:?}"))?;
    let mut samples = [Vec::new(), Vec::new()];
    for round in 0..=RUNS {
        for tracked in [round % 2 == 0, round % 2 != 0] {
            let mut selection = ReplacementSelection::new(at..at);
            let control = SearchControl::new(cancel, Duration::from_secs(5));
            let start = Instant::now();
            let plan = prepare_replacement_tracking(
                state,
                version,
                &pattern,
                "row ",
                None,
                tracked.then_some(&mut selection),
                &control,
            )
            .map_err(|e| format!("{e:?}"))?
            .ok_or("missing replacement")?;
            let elapsed = start.elapsed();
            assert_eq!(plan.count, LINES);
            assert_eq!(
                plan.edit.to - plan.edit.from - plan.edit.insert.len(),
                LINES
            );
            if tracked {
                assert_eq!(selection.after, [expected; 2]);
                assert_eq!(selection.redo, selection.after);
            }
            if round > 0 {
                samples[tracked as usize].push(elapsed.as_secs_f64() * 1000.);
            }
        }
    }
    Ok(["replace-all-untracked", "replace-all-with-selection"]
        .into_iter()
        .zip(samples)
        .map(|(name, times)| summary(name, &[bytes], LINES, times, None))
        .collect())
}

fn workspace_samples(
    state: &AppState,
    versions: &[DocumentVersion; 2],
    bytes: &[u64; 2],
    cancel: &AtomicBool,
) -> Result<Vec<serde_json::Value>, String> {
    let pattern = SearchPattern::new(
        r"(?<=line )\d{6}(?= )",
        SearchOptions {
            regex: true,
            ..Default::default()
        },
    )
    .map_err(|error| format!("{error:?}"))?;
    let end = bytes[0] as usize;
    let left = SearchHit {
        input: 0,
        range: end - 155..end - 149,
    };
    let right = SearchHit {
        input: 1,
        range: 5..11,
    };
    let mut report = Vec::new();
    for (name, forward) in [
        ("workspace-beyond-preview-next-pane", Some(true)),
        ("workspace-beyond-preview-previous-pane", Some(false)),
        ("workspace-beyond-preview-tail-view", None),
    ] {
        let control = SearchControl::new(cancel, Duration::from_secs(1));
        let workspace = WorkspaceSearch::snapshot(state, versions, pattern.clone(), &control)
            .map_err(|error| format!("{name}: {error:?}"))?;
        let preview = workspace
            .preview(&control)
            .map_err(|error| format!("{name}: {error:?}"))?;
        assert!(preview.truncated && preview.hits.iter().all(|hit| hit.input == 0));
        let mut first = None;
        let mut samples = Vec::with_capacity(RUNS);
        for sample in 0..=RUNS {
            let control = SearchControl::new(cancel, Duration::from_secs(1));
            let start = Instant::now();
            let elapsed = if let Some(forward) = forward {
                let (from, target) = if forward {
                    (&left, &right)
                } else {
                    (&right, &left)
                };
                let found = workspace
                    .navigate(Some(SearchOrigin::Match(from.clone())), forward, &control)
                    .map_err(|error| format!("{name}: {error:?}"))?;
                let elapsed = start.elapsed();
                assert_eq!(found.as_ref(), Some(target), "{name}");
                elapsed
            } else {
                let ranges = workspace
                    .visible(0, end - 32 * 160..end, &control)
                    .map_err(|error| format!("{name}: {error:?}"))?;
                let elapsed = start.elapsed();
                assert_eq!(ranges.len(), 32, "{name}");
                assert_eq!(ranges.last(), Some(&left.range), "{name}");
                elapsed
            }
            .as_secs_f64()
                * 1000.0;
            if sample == 0 {
                first = Some(elapsed);
            } else {
                samples.push(elapsed);
            }
        }
        report.push(summary(
            name,
            bytes,
            if forward.is_some() { 1 } else { 32 },
            samples,
            first,
        ));
    }
    Ok(report)
}

fn unicode_samples(cancel: &AtomicBool) -> Result<Vec<serde_json::Value>, String> {
    let temp = tempfile::tempdir().map_err(|error| error.to_string())?;
    let path = temp.path().join("mixed.txt");
    let row = format!("// 中文 é e\u{301} 🧪 {}\n", "x".repeat(132));
    let text = format!("{}ｆｉｎａｌ-é", row.repeat(65_536));
    fs::write(&path, &text).map_err(|error| error.to_string())?;
    let state = AppState::new();
    let [doc] = register_files(&state, [path.as_path()], LoadTextOptions::default(), None)?;
    let bytes = [text.len() as u64];
    let end = text.len();
    let expected = end - "ｆｉｎａｌ-é".len()..end;
    let mut report = Vec::new();
    for (name, query, navigation, expected) in [
        (
            "mixed-unicode-literal-end",
            "final-e\u{301}",
            false,
            expected,
        ),
        ("mixed-unicode-literal-next", "e\u{301}", true, 10..12),
    ] {
        let pattern = SearchPattern::new(
            query,
            SearchOptions {
                context: SearchContext::Editor,
                ..Default::default()
            },
        )
        .map_err(|error| format!("{name}: {error:?}"))?;
        let pane = PaneSearch::snapshot(
            &state,
            DocumentVersion::from(&doc.meta),
            pattern,
            &SearchControl::new(cancel, Duration::from_secs(1)),
        )
        .map_err(|error| format!("{name}: {error:?}"))?;
        let mut samples = Vec::with_capacity(RUNS);
        for sample in 0..=RUNS {
            let control = SearchControl::new(cancel, Duration::from_secs(1));
            let start = Instant::now();
            let found = if navigation {
                pane.navigate(0..0, false, true, &control)
            } else {
                pane.preview(&control).map(|result| {
                    assert!(!result.truncated, "{name}");
                    assert_eq!(result.hits.len(), 1, "{name}");
                    Some(result.hits[0].range.clone())
                })
            }
            .map_err(|error| format!("{name}: {error:?}"))?;
            let elapsed = start.elapsed();
            assert_eq!(found.as_ref(), Some(&expected), "{name}");
            if sample > 0 {
                samples.push(elapsed.as_secs_f64() * 1000.0);
            }
        }
        report.push(summary(name, &bytes, 1, samples, None));
    }
    Ok(report)
}

fn summary(
    name: &str,
    bytes: &[u64],
    hits: usize,
    samples: Vec<f64>,
    first: Option<f64>,
) -> serde_json::Value {
    let mut ordered = samples.clone();
    ordered.sort_by(f64::total_cmp);
    json!({
        "scenario": name, "input_bytes": bytes, "matches": hits,
        "first_ms": first, "samples_ms": samples,
        "median_ms": (ordered[RUNS / 2 - 1] + ordered[RUNS / 2]) / 2.,
        "p95_ms": ordered[(RUNS * 95).div_ceil(100) - 1]
    })
}
