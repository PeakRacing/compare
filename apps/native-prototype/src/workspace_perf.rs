//! Diagnostic timing of the real GPUI workspace on its deterministic test
//! platform. No windows, GPU presentation, or real debounce delay are timed.

use std::{
    env, fs,
    path::PathBuf,
    time::{Duration, Instant},
};

use gpui_kit::{
    App, AppContext, PlatformInput, ScrollDelta, ScrollEvent, TestAppContext, Window, point, px,
};
use serde_json::{Value, json};

use crate::{Side, Workspace};

use super::Harness;

const SCROLL_SAMPLES: usize = 70;
const EDIT_SAMPLES: usize = 20;
const FIRST_CHANGE: usize = 7;
const INSERT_AT: u32 = 40_000;
const INSERT_LINES: u32 = 96;
const DEBOUNCE: Duration = Duration::from_millis(80);

#[gpui_test_core::test]
#[ignore = "diagnostic timing of a single 10 MiB change on the test platform"]
fn large_block_copy_headless_perf(cx: &mut TestAppContext) {
    use ccmp_service::CopyDirection;
    use gpui_kit::component::input::Undo;

    let [left, right] = ['L', 'R'].map(|fill| {
        let line = fill.to_string().repeat(159) + "\n";
        format!("anchor\n{}end", line.repeat(65_536))
    });
    let mut runs = Vec::new();
    for background in [false, true, true, false] {
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        let (mut handler, mut committed) = (Vec::new(), Vec::new());
        for _ in 0..6 {
            let start = Instant::now();
            handler.push(h.update(cx, |view, window, cx| {
                let (stamp, diff) = view.diff.as_ref().unwrap();
                assert_eq!(diff.chunks.len(), 1);
                let stamp = *stamp;
                let handler_start = Instant::now();
                if background {
                    view.copy(stamp, 0, Side::Left, window, cx);
                } else {
                    // Former dispatch path: prepare and apply in the handler.
                    let edit = view
                        .state
                        .prepare_copy(
                            stamp.docs.ids,
                            stamp.docs.versions,
                            &diff.chunks[0],
                            CopyDirection::LeftToRight,
                        )
                        .unwrap()
                        .unwrap();
                    view.replace_range(Side::Right, edit, window, cx);
                }
                ms(handler_start.elapsed())
            }));
            cx.run_until_parked();
            committed.push(ms(start.elapsed()));
            h.assert_text(cx, Side::Right, &left);
            h.update(cx, |view, window, cx| view.edit_action(&Undo, window, cx));
            cx.run_until_parked();
            h.assert_text(cx, Side::Right, &right);
            cx.executor().advance_clock(DEBOUNCE);
            cx.run_until_parked();
        }
        runs.push(json!({
            "background_preparation": background,
            "handler_ms": stats(handler),
            "to_executor_idle_ms": stats(committed),
        }));
        cx.update_window(h.handle, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
    }
    println!(
        "{}",
        json!({"change_bytes_per_side": 65_536 * 160, "runs": runs})
    );
}

#[derive(Clone, Copy)]
enum Mode {
    Mapped,
    Aligned,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Self::Mapped => "mapped",
            Self::Aligned => "aligned",
        }
    }

    fn aligned(self) -> bool {
        matches!(self, Self::Aligned)
    }
}

#[derive(Default)]
struct Frame {
    callbacks_ms: f64,
    draw_ms: f64,
    callbacks: usize,
}

fn ms(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.
}

fn frame(h: &Harness, cx: &mut TestAppContext) -> Frame {
    let sample = cx
        .update_window(h.handle, |_, window, cx| {
            let t = Instant::now();
            let callbacks = window.simulate_next_frame(cx);
            let callbacks_ms = ms(t.elapsed());
            let t = Instant::now();
            window.refresh();
            window.draw(cx).clear(cx);
            Frame {
                callbacks_ms,
                draw_ms: ms(t.elapsed()),
                callbacks,
            }
        })
        .unwrap();
    cx.run_until_parked();
    sample
}

fn painted_current(view: &Workspace, mode: Mode, window: &Window, cx: &App) -> bool {
    (mode.aligned() || view.gutter.layout.is_some())
        && view.pair_frame_is_current(mode.aligned(), window, cx)
}

fn settle(h: &Harness, mode: Mode, cx: &mut TestAppContext) -> (Frame, usize) {
    let mut total = Frame::default();
    for count in 1..=16 {
        let next = frame(h, cx);
        total.callbacks_ms += next.callbacks_ms;
        total.draw_ms += next.draw_ms;
        total.callbacks += next.callbacks;
        if h.update(cx, |view, window, cx| {
            painted_current(view, mode, window, cx)
        }) {
            return (total, count);
        }
    }
    h.update(cx, |view, _, _| {
        panic!(
            "{} did not paint the current comparison (calculating: {}, changes: {}, visible bands: {})",
            mode.name(), view.calculating, view.change_count(), view.gutter.bands.len(),
        )
    })
}

fn stats(values: Vec<f64>) -> Value {
    let mut ordered = values.clone();
    ordered.sort_unstable_by(f64::total_cmp);
    let count = ordered.len();
    assert!(count > 0);
    json!({
        "median": (ordered[(count - 1) / 2] + ordered[count / 2]) * 0.5,
        "p95": ordered[(count * 95).div_ceil(100) - 1],
        "samples": values,
    })
}

fn wheel(h: &Harness, mode: Mode, cx: &mut TestAppContext) -> f64 {
    cx.update_window(h.handle, |_, window, cx| {
        let view = h.workspace.read(cx);
        let editor = view.pane(Side::Right).editor.read(cx);
        let bounds = if mode.aligned() {
            view.alignment
                .measured_viewport(Side::Right)
                .unwrap()
                .bounds
        } else {
            editor.input_bounds()
        };
        let delta = -(editor.line_height().unwrap() * 3.25);
        let event = PlatformInput::Scroll(ScrollEvent {
            position: bounds.center(),
            delta: ScrollDelta::Pixels(point(px(0.), delta)),
            ..Default::default()
        });
        let started = Instant::now();
        window.dispatch_event(event, cx);
        ms(started.elapsed())
    })
    .unwrap()
}

fn scroll(h: &Harness, mode: Mode, cx: &mut TestAppContext) -> Value {
    for _ in 0..6 {
        wheel(h, mode, cx);
        frame(h, cx);
    }
    h.update(cx, |view, window, cx| {
        let (_, diff) = view.diff.as_ref().unwrap();
        let insertion = diff
            .chunks
            .iter()
            .position(|chunk| {
                chunk.base_start == INSERT_AT
                    && chunk.base_end == INSERT_AT
                    && chunk.target_end - chunk.target_start == INSERT_LINES
            })
            .expect("generated comparison must contain the insertion");
        view.jump_to_change(insertion, window, cx);
    });
    frame(h, cx);
    frame(h, cx);
    let right_y = |cx: &mut TestAppContext| {
        h.update(cx, |view, _, cx| {
            if mode.aligned() {
                view.alignment.measured_viewport(Side::Right).unwrap().top
            } else {
                let editor = view.pane(Side::Right).editor.read(cx);
                f64::from(-editor.scroll_offset().y / editor.line_height().unwrap())
            }
        })
    };
    let mut prior = right_y(cx);
    let mut gap_samples = 0;
    let mut events = Vec::new();
    let mut sync = Vec::new();
    let mut callbacks = Vec::new();
    let mut drawn = Vec::new();
    for _ in 0..SCROLL_SAMPLES {
        h.update(cx, |view, _, _| {
            view.scroll_cpu_sample = Some(Duration::ZERO)
        });
        events.push(wheel(h, mode, cx));
        let sample = frame(h, cx);
        assert!(
            sample.callbacks > 0,
            "the benchmark did not drive the workspace frame"
        );
        sync.push(h.update(cx, |view, _, _| {
            let duration = view.scroll_cpu_sample.take().unwrap();
            assert!(!duration.is_zero(), "the scroll path was not reached");
            ms(duration)
        }));
        callbacks.push(sample.callbacks_ms);
        drawn.push(sample.draw_ms);
        let after = right_y(cx);
        assert!(
            after > prior,
            "{} wheel input did not move the right pane: {prior} -> {after}",
            mode.name()
        );
        prior = after;
        if mode.aligned() {
            let gap = h.update(cx, |view, _, cx| {
                let left = view.alignment.measured_viewport(Side::Left).unwrap();
                let right = view.alignment.measured_viewport(Side::Right).unwrap();
                assert_eq!(left.top, right.top);
                let rows = view.projected_rows(cx).unwrap();
                left.visible()
                    .all(|i| rows.logical(Side::Left.index(), i).is_none())
            });
            gap_samples += usize::from(gap);
        }
    }
    if mode.aligned() {
        assert!(
            gap_samples > 0,
            "did not exercise a fully blank left viewport"
        );
    }
    json!({
        "event_ms": stats(events), "sync_handler_ms": stats(sync),
        "frame_callbacks_ms": stats(callbacks), "test_draw_ms": stats(drawn),
        "fully_blank_left_frames": mode.aligned().then_some(gap_samples),
    })
}

struct EditSample {
    input_ms: f64,
    timer_and_worker_ms: f64,
    backend_ms: f64,
    frames: Frame,
    to_draw_ms: f64,
    frame_count: usize,
}

fn edit(
    h: &Harness,
    mode: Mode,
    insert: bool,
    count: usize,
    cx: &mut TestAppContext,
) -> EditSample {
    let t = Instant::now();
    h.input(cx, Side::Left, |input, window, cx| {
        let (end, text) = if insert { (0, "!") } else { (1, "") };
        input.replace_text_in_range(Some(0..end), text, window, cx);
    });
    let input_ms = ms(t.elapsed());
    h.update(cx, |view, _, _| {
        assert_eq!(
            view.pane(Side::Left).doc.as_ref().unwrap().version as usize,
            count
        );
        assert!(view.calculating && view.diff.is_none());
    });
    let t = Instant::now();
    cx.executor().advance_clock(DEBOUNCE);
    cx.run_until_parked();
    let timer_and_worker_ms = ms(t.elapsed());
    let (frames, n) = settle(h, mode, cx);
    let to_draw_ms = ms(t.elapsed()) + input_ms;
    let backend_ms = h.update(cx, |view, _, _| {
        let (_, diff) = view.diff.as_ref().unwrap();
        diff.elapsed_ms as f64
    });
    EditSample {
        input_ms,
        timer_and_worker_ms,
        backend_ms,
        frames,
        to_draw_ms,
        frame_count: n,
    }
}

fn edits(h: &Harness, mode: Mode, cx: &mut TestAppContext) -> Value {
    h.update(cx, |view, window, cx| {
        view.focus_active(window, cx);
        for &side in view.sides() {
            view.pane(side).editor.update(cx, |state, cx| {
                state.set_selected_range(0..0, cx);
                state.set_scroll_offset(point(px(0.), px(0.)), cx);
            });
        }
        if mode.aligned() {
            view.align_jump_to_change(0, cx);
        }
    });
    settle(h, mode, cx);
    let base = h.update(cx, |view, _, _| {
        view.pane(Side::Left).doc.as_ref().unwrap().version as usize
    });
    for i in 0..4 {
        edit(h, mode, i % 2 == 0, base + i + 1, cx);
    }
    let samples: Vec<_> = (0..EDIT_SAMPLES)
        .map(|i| edit(h, mode, i % 2 == 0, base + 5 + i, cx))
        .collect();
    let collect = |f: fn(&EditSample) -> f64| stats(samples.iter().map(f).collect());
    json!({
        "apply_input_ms": collect(|sample| sample.input_ms),
        "virtual_timer_and_worker_ms": collect(|sample| sample.timer_and_worker_ms),
        "diff_service_ms_whole": collect(|sample| sample.backend_ms),
        "frame_callbacks_ms": collect(|sample| sample.frames.callbacks_ms),
        "test_draw_ms": collect(|sample| sample.frames.draw_ms),
        "input_to_draw_excluding_real_debounce_ms": collect(|sample| sample.to_draw_ms),
        "frames": samples.iter().map(|sample| sample.frame_count).collect::<Vec<_>>(),
    })
}

#[gpui_test_core::test]
#[ignore = "manual Windows Release headless timing; requires the generated text fixtures"]
fn native_text_headless_perf(cx: &mut TestAppContext) {
    let root = PathBuf::from(
        env::var_os("CCMP_NATIVE_BENCH_FIXTURES")
            .expect("set CCMP_NATIVE_BENCH_FIXTURES to the output of text-fixtures.mjs"),
    );
    let output = PathBuf::from(
        env::var_os("CCMP_NATIVE_BENCH_OUTPUT")
            .expect("set CCMP_NATIVE_BENCH_OUTPUT to the raw report's filename"),
    );
    let left = fs::read_to_string(root.join("left-100000-32.txt")).unwrap();
    let mut right = fs::read_to_string(root.join("right-100000-32.txt")).unwrap();
    assert_eq!(left.lines().count(), 100_000);
    assert_eq!(right.lines().count(), 100_000);
    // Alternating the first byte between edited and identical would otherwise
    // leave no visible difference every other time (the next is at row 97).
    let first = right
        .split_inclusive('\n')
        .take(FIRST_CHANGE)
        .map(str::len)
        .sum();
    right.insert_str(first, "persistent change ");
    let at = right
        .split_inclusive('\n')
        .take(INSERT_AT as usize)
        .map(str::len)
        .sum();
    let block: String = (0..INSERT_LINES)
        .map(|i| format!("inserted line {i:04}\n"))
        .collect();
    right.insert_str(at, &block);
    let mut rounds = Vec::new();
    for order in [[Mode::Mapped, Mode::Aligned], [Mode::Aligned, Mode::Mapped]] {
        let mut samples = serde_json::Map::new();
        for mode in order {
            let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
            h.update(cx, |view, window, cx| {
                let display = ccmp_config::native::TextPreferences {
                    align_changes: mode.aligned(),
                    ..view.display
                };
                view.apply_display(display, window, cx);
            });
            cx.run_until_parked();
            settle(&h, mode, cx);
            h.update(cx, |view, _, _| {
                assert!(!view.display.wrap);
                assert!(view.sync_scroll());
                assert_eq!(
                    view.pane(Side::Left).doc.as_ref().unwrap().line_count,
                    100_001
                );
            });
            let scrolling = scroll(&h, mode, cx);
            let editing = edits(&h, mode, cx);
            h.assert_text(cx, Side::Left, &left);
            h.assert_text(cx, Side::Right, &right);
            assert_eq!(fs::read(&h.paths[0]).unwrap(), left.as_bytes());
            assert_eq!(fs::read(&h.paths[1]).unwrap(), right.as_bytes());
            samples.insert(
                mode.name().into(),
                json!({"scroll": scrolling, "edit": editing}),
            );
            cx.update_window(h.handle, |_, window, _| window.remove_window())
                .unwrap();
            cx.run_until_parked();
        }
        rounds.push(json!({"order": order.map(Mode::name), "measurements": samples}));
    }
    let report = json!({
        "platform": "Windows, GPUI test platform, no real window or presentation",
        "source_fixtures": root,
        "workload": {"lines": [100_000, 100_000 + INSERT_LINES], "bytes": [left.len(), right.len()],
            "insert_at": INSERT_AT, "visible_difference_at": FIRST_CHANGE, "width": 960, "height": 600, "wrap": false,
            "debounce_ms_advanced_virtually": DEBOUNCE.as_millis(), "wheel_rows": 3.25},
        "rounds": rounds,
    });
    fs::write(&output, serde_json::to_string_pretty(&report).unwrap()).unwrap();
    println!("Native headless timing samples: {}", output.display());
}
