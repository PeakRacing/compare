use std::ops::Range;
use std::time::{Duration, Instant};

use crate::ChunkView;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairSide {
    Left,
    Right,
}

impl PairSide {
    pub const ALL: [Self; 2] = [Self::Left, Self::Right];

    pub const fn index(self) -> usize {
        match self {
            Self::Left => 0,
            Self::Right => 1,
        }
    }

    pub const fn other(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

impl ChunkView {
    pub fn lines(&self, side: PairSide) -> Range<u32> {
        match side {
            PairSide::Left => self.base_start..self.base_end,
            PairSide::Right => self.target_start..self.target_end,
        }
    }
}

/// Map a fractional source line to the other pane. Changes are ordered and
/// disjoint on both sides. Equal runs preserve offsets; positions within a
/// changed run interpolate between its ends. At a zero-width insertion, map
/// the following unchanged line to its counterpart after the inserted run.
pub fn map_pair_line(changes: &[ChunkView], from: PairSide, line: f64) -> f64 {
    map_line(
        changes,
        line,
        |chunk| chunk.lines(from),
        |chunk| chunk.lines(from.other()),
    )
}

pub(crate) fn map_line<T>(
    changes: &[T],
    line: f64,
    source: impl Fn(&T) -> Range<u32>,
    target: impl Fn(&T) -> Range<u32>,
) -> f64 {
    let next = changes.partition_point(|chunk| f64::from(source(chunk).end) <= line);
    if let Some(chunk) = changes.get(next) {
        let src = source(chunk);
        if f64::from(src.start) <= line {
            return interpolate_line(line, src, target(chunk));
        }
    }
    if let Some(previous) = next.checked_sub(1).and_then(|index| changes.get(index)) {
        return f64::from(target(previous).end) + line - f64::from(source(previous).end);
    }
    line
}

pub(crate) fn interpolate_line(line: f64, src: Range<u32>, dst: Range<u32>) -> f64 {
    f64::from(dst.start)
        + (line - f64::from(src.start)) * f64::from(dst.end - dst.start)
            / f64::from(src.end - src.start)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PairRevision {
    /// Document IDs are never reused, so the pair also identifies its session.
    pub ids: [u64; 2],
    pub versions: [u64; 2],
    pub compare_eol: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffRequest<R> {
    pub revision: R,
    sequence: u64,
    due: Instant,
}

/// A single background comparison plus the latest debounced request. This
/// state machine has no executor dependency; the caller schedules the wakeup.
pub struct LatestDiff<R> {
    sequence: u64,
    running: Option<DiffRequest<R>>,
    pending: Option<DiffRequest<R>>,
}

pub type LatestPairDiff = LatestDiff<PairRevision>;

impl<R> Default for LatestDiff<R> {
    fn default() -> Self {
        Self {
            sequence: 0,
            running: None,
            pending: None,
        }
    }
}

impl<R: Copy + Eq> LatestDiff<R> {
    pub const DEBOUNCE: Duration = Duration::from_millis(80);

    pub fn invalidate(&mut self) {
        self.sequence += 1;
        self.pending = None;
    }

    pub fn submit(&mut self, revision: R, now: Instant) {
        self.submit_at(revision, now + Self::DEBOUNCE);
    }

    pub fn submit_now(&mut self, revision: R, now: Instant) {
        self.submit_at(revision, now);
    }

    /// Whether a worker is already computing exactly the result that would
    /// be published for this revision.
    pub fn running_current(&self, revision: R) -> bool {
        self.running
            .is_some_and(|work| work.sequence == self.sequence && work.revision == revision)
    }

    fn submit_at(&mut self, revision: R, due: Instant) {
        self.invalidate();
        self.pending = Some(DiffRequest {
            revision,
            sequence: self.sequence,
            due,
        });
    }

    pub fn ready_in(&self, now: Instant) -> Option<Duration> {
        if self.running.is_some() {
            return None;
        }
        Some(self.pending?.due.saturating_duration_since(now))
    }

    pub fn take_ready(&mut self, now: Instant) -> Option<DiffRequest<R>> {
        if !self.ready_in(now)?.is_zero() {
            return None;
        }
        self.running = self.pending.take();
        self.running
    }

    pub fn finish(&mut self, request: DiffRequest<R>, current: Option<R>) -> bool {
        if self.running != Some(request) {
            return false;
        }
        self.running = None;
        request.sequence == self.sequence && Some(request.revision) == current
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bursts_and_reopened_sessions_publish_only_the_latest_diff() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut work = LatestPairDiff::default();
        let mut revision = PairRevision {
            ids: [1, 2],
            versions: [3, 4],
            compare_eol: false,
        };
        work.submit(revision, start);
        assert!(work.take_ready(at(79)).is_none());
        let old = work.take_ready(at(80)).unwrap();
        assert!(work.running_current(revision));
        revision.versions[0] += 1;
        work.submit(revision, at(90));
        assert!(!work.running_current(old.revision));
        assert!(!work.running_current(revision));
        revision.ids = [5, 6];
        revision.compare_eol = true;
        work.submit(revision, at(110));
        assert!(work.take_ready(at(180)).is_none(), "one in flight");
        assert!(!work.finish(old, Some(revision)));
        assert_eq!(work.ready_in(at(180)), Some(Duration::from_millis(10)));
        let latest = work.take_ready(at(190)).unwrap();
        assert_eq!(latest.revision, revision);
        assert!(work.running_current(revision));
        assert!(work.finish(latest, Some(revision)));
        assert!(!work.running_current(revision));
        assert!(work.take_ready(at(1000)).is_none());
    }

    #[test]
    fn map_preserves_equal_runs_and_handles_insertions_deletions_and_wrap_fractions() {
        let changes = [
            ChunkView {
                kind: "insert",
                base_start: 3,
                base_end: 3,
                target_start: 3,
                target_end: 5,
            },
            ChunkView {
                kind: "replace",
                base_start: 5,
                base_end: 7,
                target_start: 7,
                target_end: 8,
            },
            ChunkView {
                kind: "delete",
                base_start: 10,
                base_end: 12,
                target_start: 11,
                target_end: 11,
            },
        ];
        let left = |line| map_pair_line(&changes, PairSide::Left, line);
        let right = |line| map_pair_line(&changes, PairSide::Right, line);
        assert_eq!(left(2.5), 2.5);
        assert_eq!(left(3.0), 5.0);
        assert_eq!(left(6.0), 7.5);
        assert_eq!(left(11.0), 11.0);
        assert_eq!(left(12.5), 11.5);
        assert_eq!(right(4.0), 3.0);
        assert_eq!(right(7.5), 6.0);
        assert_eq!(right(11.0), 12.0);
    }
}
