//! Visual arrow movement within a left-to-right editor paragraph. Byte offsets
//! stay logical. Association distinguishes coincident positions at run edges.
use std::ops::Range;
use unicode_bidi::{Level, ParagraphBidiInfo};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Cursor {
    pub byte: usize,
    pub assoc: i8,
    pub level: Option<u8>,
}

impl Cursor {
    pub fn at(byte: usize, len: usize) -> Self {
        Self {
            byte,
            assoc: if byte == 0 {
                -1
            } else if byte == len {
                1
            } else {
                0
            },
            level: None,
        }
    }
}

struct Run {
    bytes: Range<usize>,
    level: u8,
}

impl Run {
    fn edge(&self, right: bool) -> usize {
        if right == (self.level % 2 == 0) {
            self.bytes.end
        } else {
            self.bytes.start
        }
    }
}

pub(super) struct Motion {
    runs: Vec<Run>,
    logical: Vec<usize>,
    boundaries: Vec<usize>,
    len: usize,
}

impl Motion {
    pub fn new(text: &str) -> Self {
        let info = ParagraphBidiInfo::new(text, Some(Level::ltr()));
        let runs = if text.is_empty() {
            Vec::new()
        } else {
            let (levels, order) = info.visual_runs(0..text.len());
            order
                .into_iter()
                .map(|bytes| Run {
                    level: levels[bytes.start].number(),
                    bytes,
                })
                .collect()
        };
        let mut logical: Vec<_> = (0..runs.len()).collect();
        logical.sort_unstable_by_key(|&i| runs[i].bytes.start);
        Self {
            logical,
            runs,
            boundaries: text
                .grapheme_indices(true)
                .map(|(i, _)| i)
                .chain([text.len()])
                .collect(),
            len: text.len(),
        }
    }

    pub fn visual_edge(&self, cursor: Cursor) -> Option<(usize, i8)> {
        if cursor.byte == 0 && cursor.assoc < 0 {
            let run = self.runs.first()?;
            return Some((run.edge(false), if run.level % 2 == 0 { 1 } else { -1 }));
        }
        if cursor.byte == self.len && cursor.assoc > 0 {
            let run = self.runs.last()?;
            return Some((run.edge(true), if run.level % 2 == 0 { -1 } else { 1 }));
        }
        Some((cursor.byte, cursor.assoc))
    }

    pub fn step(&self, cursor: Cursor, right: bool) -> Option<Cursor> {
        let mut byte = cursor.byte;
        let mut index = if byte == 0 && cursor.assoc < 0 {
            if !right {
                return None;
            }
            byte = self.runs.first()?.edge(false);
            0
        } else if byte == self.len && cursor.assoc > 0 {
            if right {
                return None;
            }
            byte = self.runs.last()?.edge(true);
            self.runs.len() - 1
        } else {
            let first = self
                .logical
                .partition_point(|&i| self.runs[i].bytes.end < byte);
            self.logical[first..]
                .iter()
                .copied()
                .take_while(|&i| self.runs[i].bytes.start <= byte)
                .min_by_key(|&i| {
                    let run = &self.runs[i];
                    (
                        Some(run.level) != cursor.level,
                        match cursor.assoc {
                            -1 => u8::from(run.bytes.start == byte),
                            1 => u8::from(run.bytes.end == byte),
                            _ => run.level,
                        },
                        i,
                    )
                })?
        };
        let adjacent = |i: usize| {
            if right {
                i.checked_add(1)
            } else {
                i.checked_sub(1)
            }
        };
        if byte == self.runs[index].edge(right) {
            index = adjacent(index)?;
            byte = self.runs.get(index)?.edge(!right);
        }
        let run = &self.runs[index];
        let increasing = right == (run.level % 2 == 0);
        let at = if increasing {
            *self
                .boundaries
                .get(self.boundaries.partition_point(|&b| b <= byte))?
        } else {
            self.boundaries[self
                .boundaries
                .partition_point(|&b| b < byte)
                .checked_sub(1)?]
        }
        .clamp(run.bytes.start, run.bytes.end);
        if at == run.edge(right) {
            let Some(next) = adjacent(index).and_then(|i| self.runs.get(i)) else {
                return Some(Cursor::at(if right { self.len } else { 0 }, self.len));
            };
            if next.level + u8::from(!right) < run.level {
                return Some(Cursor {
                    byte: next.edge(!right),
                    assoc: if right == (next.level % 2 == 0) {
                        1
                    } else {
                        -1
                    },
                    level: Some(next.level),
                });
            }
        }
        Some(Cursor {
            byte: at,
            assoc: if increasing { -1 } else { 1 },
            level: Some(run.level),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visual_boundary_affinity_matches_codemirror() {
        let fixtures: serde_json::Value =
            serde_json::from_str(include_str!("../../../../tests/fixtures/editor-bidi.json"))
                .unwrap();
        for fixture in fixtures.as_array().unwrap() {
            let Some(steps) = fixture["steps"].as_array() else {
                continue;
            };
            let doc = fixture["doc"].as_str().unwrap();
            let motion = Motion::new(doc);
            let decode = |value: &serde_json::Value| {
                let units = value[0].as_u64().unwrap() as usize;
                let mut seen = 0;
                let byte = doc
                    .char_indices()
                    .find_map(|(i, ch)| {
                        let at = seen;
                        seen += ch.len_utf16();
                        (at == units).then_some(i)
                    })
                    .unwrap_or(doc.len());
                Cursor {
                    byte,
                    assoc: value[1].as_i64().unwrap() as i8,
                    level: value[2].as_u64().map(|n| n as u8),
                }
            };
            for case in steps {
                for (key, right) in [("left", false), ("right", true)] {
                    assert_eq!(
                        motion.step(decode(&case["start"]), right),
                        Some(decode(&case[key])),
                        "{} {case} {key}",
                        fixture["name"]
                    );
                }
            }
        }
    }
}
