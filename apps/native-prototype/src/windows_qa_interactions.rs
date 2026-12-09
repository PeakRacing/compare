//! Matched edit and scroll measurements from the full Windows workbench.

use std::time::{Duration, Instant};

use gpui_kit::{
    App, AsyncWindowContext, Context, Entity, EntityInputHandler as _, PlatformInput, ScrollDelta,
    ScrollEvent, Window, component::input::RopeExt, point, px,
};
use serde_json::{Value, json};

use super::{BackgroundQa, Workbench};
use crate::{Side, Workspace, geometry};

const EDIT_ROW: usize = 1;
const CHANGE_LINES: u32 = 1_030;
const EDITS: u64 = 20;
const SCROLLS: usize = 70;
const SCROLL_ROWS: f32 = 4.;

pub(super) fn start(
    qa: BackgroundQa,
    view: Entity<Workspace>,
    window: &mut Window,
    cx: &mut Context<Workbench>,
) {
    cx.spawn_in(window, async move |_, cx| match exercise(&view, cx).await {
        Ok(samples) => qa.report(
            "interactions-ready",
            json!({ "pid": std::process::id(), "data": samples }),
        ),
        Err(message) => qa.report("error", json!({ "message": message })),
    })
    .detach();
}

async fn exercise(view: &Entity<Workspace>, cx: &mut AsyncWindowContext) -> Result<Value, String> {
    let (offset, initial_versions, original) = cx
        .update(|_, cx| {
            let view = view.read(cx);
            let [left, right] = Side::ALL.map(|side| view.pane(side).editor.read(cx));
            if left.text().len() != 3_200_000
                || right.text().len() != 3_207_210
                || view.projected_rows(cx).is_some()
                || view.display.wrap
                || !view.sync_scroll()
            {
                return Err(
                    "interaction QA requires the fixed unwrapped 100,000-line pair with sync"
                        .to_owned(),
                );
            }
            let versions = versions(view).ok_or("missing input versions")?;
            Ok((
                left.text().line_start_offset(EDIT_ROW),
                versions,
                [left.text().clone(), right.text().clone()],
            ))
        })
        .map_err(|error| error.to_string())??;
    let mut edits = Vec::new();
    for step in 1..=EDITS {
        let insert = step % 2 == 1;
        let expected = [initial_versions[0] + step, initial_versions[1]];
        let started = cx
            .update(|window, cx| {
                let editor = view.read(cx).pane(Side::Left).editor.clone();
                // The fixture has only ASCII before the edited character.
                let end = offset + usize::from(!insert);
                let started = Instant::now();
                editor.update(cx, |state, cx| {
                    state.replace_text_in_range(
                        Some(offset..end),
                        if insert { "!" } else { "" },
                        window,
                        cx,
                    );
                });
                started
            })
            .map_err(|error| error.to_string())?;
        let (elapsed, backend) = painted(cx, |window, cx| {
            let view = view.read(cx);
            let (_, diff) = view.diff.as_ref()?;
            let added = CHANGE_LINES + u32::from(insert);
            if versions(view) != Some(expected)
                || diff.added != added
                || diff.removed != added
                || !view.pair_frame_is_current(false, window, cx)
            {
                return None;
            }
            let [left, right] = Side::ALL.map(|side| view.pane(side).editor.read(cx));
            if left.text().get_byte(offset) != Some(if insert { b'!' } else { b'l' })
                || right.text().get_byte(offset) != Some(b'l')
                || !geometry::Viewport::new(left)?.rows().contains(&EDIT_ROW)
                || !geometry::Viewport::new(right)?.rows().contains(&EDIT_ROW)
            {
                return None;
            }
            let changed_row = diff
                .chunks
                .iter()
                .position(|chunk| (chunk.base_start..chunk.base_end).contains(&(EDIT_ROW as u32)));
            match (insert, changed_row) {
                (false, None) => (),
                (true, Some(index)) if view.gutter.bands.iter().any(|band| band.index == index) => {
                    ()
                }
                _ => return None,
            }
            Some((started.elapsed(), diff.elapsed_ms))
        })
        .await
        .map_err(|error| format!("edit {step}: {error}"))?;
        edits.push(json!({
            "to_paint_ms": ms(elapsed), "compare_ms": backend, "versions": expected,
            "changed_lines": CHANGE_LINES + u32::from(insert),
        }));
    }
    let restored = cx
        .update(|_, cx| {
            Side::ALL
                .iter()
                .zip(&original)
                .all(|(&side, text)| view.read(cx).pane(side).editor.read(cx).text() == text)
        })
        .map_err(|error| error.to_string())?;
    if !restored {
        return Err("alternating edits did not restore the original text".to_owned());
    }

    let mut scrolls = Vec::new();
    for step in 1..=SCROLLS {
        let (before, started) = cx
            .update(|window, cx| {
                let workspace = view.read(cx);
                let before = scroll_rows(workspace, cx)?;
                let editor = workspace.pane(Side::Left).editor.read(cx);
                let event = PlatformInput::Scroll(ScrollEvent {
                    position: editor.input_bounds().center(),
                    delta: ScrollDelta::Pixels(point(
                        px(0.),
                        -(editor.line_height()? * SCROLL_ROWS),
                    )),
                    ..Default::default()
                });
                view.update(cx, |workspace, _| {
                    workspace.scroll_cpu_sample = Some(Duration::ZERO)
                });
                let started = Instant::now();
                window.dispatch_event(event, cx);
                Some((before, started))
            })
            .map_err(|error| error.to_string())?
            .ok_or("scroll viewport missing")?;
        let (after, elapsed, handler) = painted(cx, |_, cx| {
            let workspace = view.read(cx);
            let after = scroll_rows(workspace, cx)?;
            let handler = workspace
                .scroll_cpu_sample
                .filter(|sample| !sample.is_zero())?;
            after
                .iter()
                .zip(before)
                .all(|(now, prior)| (now - prior - SCROLL_ROWS).abs() <= 0.15)
                .then(|| (after, started.elapsed(), handler))
        })
        .await
        .map_err(|error| format!("scroll {step}: {error}"))?;
        cx.update(|_, cx| view.update(cx, |workspace, _| workspace.scroll_cpu_sample = None))
            .map_err(|error| error.to_string())?;
        scrolls.push(json!({
            "handler_ms": ms(handler), "to_paint_ms": ms(elapsed), "rows": after,
        }));
    }
    Ok(json!({
        "initial_versions": initial_versions, "text_restored": restored, "edits": edits, "scrolls": scrolls,
    }))
}

fn versions(workspace: &Workspace) -> Option<[u64; 2]> {
    Some([
        workspace.pane(Side::Left).doc.as_ref()?.version,
        workspace.pane(Side::Right).doc.as_ref()?.version,
    ])
}

fn scroll_rows(workspace: &Workspace, cx: &App) -> Option<[f32; 2]> {
    let [left, right] = Side::ALL.map(|side| workspace.pane(side).editor.read(cx));
    Some([
        (-left.scroll_offset().y / left.line_height()?) as f32,
        (-right.scroll_offset().y / right.line_height()?) as f32,
    ])
}

async fn painted<T>(
    cx: &mut AsyncWindowContext,
    mut sample: impl FnMut(&Window, &App) -> Option<T>,
) -> Result<T, String> {
    let end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < end {
        let (sender, receiver) = async_channel::bounded(1);
        cx.update(|window, _| {
            window.on_next_frame(move |_, _| {
                let _ = sender.try_send(());
            });
        })
        .map_err(|error| error.to_string())?;
        receiver.recv().await.map_err(|error| error.to_string())?;
        if let Some(result) = cx
            .update(|window, cx| sample(window, cx))
            .map_err(|error| error.to_string())?
        {
            return Ok(result);
        }
    }
    Err("timed out before the matching frame".to_owned())
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.
}
