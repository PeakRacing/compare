use std::{
    num::NonZeroU32,
    time::{Duration, Instant},
};

use gpui_kit::RenderImage;
use image::Delay;

pub(super) fn frame_delay(delay: Delay) -> Duration {
    let delay = Duration::from(delay);
    // Match Chromium's treatment of very short raster frame delays.
    if delay <= Duration::from_millis(10) {
        Duration::from_millis(100)
    } else {
        delay
    }
}

pub(super) struct Playback {
    frame_ends_ns: Box<[u64]>,
    final_frame_start_ns: Option<u128>,
    elapsed: Duration,
    started: Option<Instant>,
    pub(super) frame: usize,
}

impl Playback {
    pub(super) fn new(image: &RenderImage, plays: Option<NonZeroU32>) -> Option<Self> {
        if image.frame_count() < 2 {
            return None;
        }
        let mut total = 0;
        let frame_ends_ns: Box<[u64]> = (0..image.frame_count())
            .map(|frame| {
                total += frame_delay(image.delay(frame)).as_nanos() as u64;
                total
            })
            .collect();
        let final_frame_start_ns = plays.map(|plays| {
            u128::from(plays.get() - 1) * u128::from(total)
                + u128::from(frame_ends_ns[frame_ends_ns.len() - 2])
        });
        Some(Self {
            frame_ends_ns,
            final_frame_start_ns,
            elapsed: Duration::ZERO,
            started: None,
            frame: 0,
        })
    }

    pub(super) fn pause(&mut self, now: Instant) {
        if let Some(started) = self.started.take() {
            self.elapsed += now.saturating_duration_since(started);
        }
    }

    pub(super) fn advance(&mut self, now: Instant) -> Option<Instant> {
        let started = *self.started.get_or_insert(now);
        let elapsed = (self.elapsed + now.saturating_duration_since(started)).as_nanos();
        let last = self.frame_ends_ns.len() - 1;
        if self
            .final_frame_start_ns
            .is_some_and(|start| elapsed >= start)
        {
            self.frame = last;
            return None;
        }
        let within_cycle = (elapsed % u128::from(self.frame_ends_ns[last])) as u64;
        self.frame = self
            .frame_ends_ns
            .partition_point(|&end| end <= within_cycle);
        let remaining = self.frame_ends_ns[self.frame] - within_cycle;
        Some(now + Duration::from_nanos(remaining))
    }
}
