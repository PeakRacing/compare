use std::path::{Path, PathBuf};
use std::time::Instant;

const WIDTH: usize = 16;

/// Read-only comparison of original bytes at identical offsets.
///
/// The index costs one bit per 16-byte row. A view can borrow just the rows
/// in its viewport; it does not need to allocate a hex string for each byte.
pub struct BinaryComparison {
    paths: [PathBuf; 2],
    bytes: [Vec<u8>; 2],
    changed: Vec<u64>,
    /// One bit for each nonempty word in `changed`.
    nonempty: Vec<u64>,
    rows: usize,
    changed_bytes: usize,
    elapsed_ms: u64,
}

#[derive(Debug)]
pub struct BinaryRow<'a> {
    pub offset: usize,
    pub bytes: [&'a [u8]; 2],
    pub mask: u16,
}

fn row(bytes: &[u8], index: usize) -> &[u8] {
    let start = index.saturating_mul(WIDTH).min(bytes.len());
    &bytes[start..start.saturating_add(WIDTH).min(bytes.len())]
}

fn mask(left: &[u8], right: &[u8]) -> u16 {
    if left == right {
        return 0;
    }
    (0..left.len().max(right.len())).fold(0, |bits, index| {
        bits | (u16::from(left.get(index) != right.get(index)) << index)
    })
}

fn boundary_bit(word: u64, previous: bool) -> Option<usize> {
    (word != 0).then(|| {
        if previous {
            63 - word.leading_zeros() as usize
        } else {
            word.trailing_zeros() as usize
        }
    })
}

fn masked_word(word: u64, bit: usize, previous: bool) -> u64 {
    word & if previous {
        u64::MAX >> (63 - bit)
    } else {
        u64::MAX << bit
    }
}

fn nearest_bit(words: &[u64], start: usize, previous: bool) -> Option<usize> {
    let index = start / 64;
    let first = masked_word(*words.get(index)?, start % 64, previous);
    if let Some(bit) = boundary_bit(first, previous) {
        return Some(index * 64 + bit);
    }
    if previous {
        (0..index)
            .rev()
            .find_map(|i| boundary_bit(words[i], true).map(|bit| i * 64 + bit))
    } else {
        (index + 1..words.len()).find_map(|i| boundary_bit(words[i], false).map(|bit| i * 64 + bit))
    }
}

/// Set the remaining valid bits, preserving earlier entries and zero padding.
fn mark_suffix(words: &mut [u64], start: usize, len: usize) {
    if start == len {
        return;
    }
    let (first, rest) = words[start / 64..].split_first_mut().unwrap();
    *first |= u64::MAX << (start % 64);
    rest.fill(u64::MAX);
    if !len.is_multiple_of(64) {
        *words.last_mut().unwrap() &= (1u64 << (len % 64)) - 1;
    }
}

impl BinaryComparison {
    pub fn open(paths: [PathBuf; 2]) -> Result<Self, String> {
        let started = Instant::now();
        let read = |path: &Path| ccmp_io::load_raw_file(path).map_err(|err| err.to_string());
        let (left, right) = rayon::join(|| read(&paths[0]), || read(&paths[1]));
        Ok(Self::from_bytes(paths, [left?, right?], started))
    }

    pub(crate) fn from_bytes(paths: [PathBuf; 2], bytes: [Vec<u8>; 2], started: Instant) -> Self {
        let mut comparison = Self::index(paths, bytes);
        comparison.elapsed_ms = started.elapsed().as_millis() as u64;
        comparison
    }

    fn index(paths: [PathBuf; 2], bytes: [Vec<u8>; 2]) -> Self {
        let [left, right] = bytes.each_ref();
        let longer_len = left.len().max(right.len());
        let rows = longer_len.div_ceil(WIDTH);
        let overlap_rows = left.len().min(right.len()).div_ceil(WIDTH);
        let mut changed = vec![0; rows.div_ceil(64)];
        let mut nonempty = vec![0; changed.len().div_ceil(64)];
        let mut changed_bytes = 0;
        // Skip equal 64 KiB blocks before examining individual changed rows.
        for block in (0..overlap_rows).step_by(4096) {
            let end = (block + 4096).min(overlap_rows);
            let section =
                |bytes: &[u8]| (block * WIDTH).min(bytes.len())..(end * WIDTH).min(bytes.len());
            if left[section(left)] == right[section(right)] {
                continue;
            }
            let mut group = 0;
            for index in block..end {
                let difference = mask(row(left, index), row(right, index));
                if difference != 0 {
                    changed[index / 64] |= 1u64 << (index % 64);
                    group |= 1u64 << (index / 64 % 64);
                    changed_bytes += difference.count_ones() as usize;
                }
            }
            nonempty[block / 4096] = group;
        }
        // The partial overlap row was counted above. Beyond it every byte
        // belongs to one file, so populate both navigation indexes directly.
        if overlap_rows < rows {
            changed_bytes += longer_len - overlap_rows * WIDTH;
            mark_suffix(&mut changed, overlap_rows, rows);
            mark_suffix(&mut nonempty, overlap_rows / 64, changed.len());
        }
        Self {
            paths,
            bytes,
            changed,
            nonempty,
            rows,
            changed_bytes,
            elapsed_ms: 0,
        }
    }

    pub fn paths(&self) -> &[PathBuf; 2] {
        &self.paths
    }

    pub fn sizes(&self) -> [usize; 2] {
        self.bytes.each_ref().map(Vec::len)
    }

    /// Borrow a selection from the immutable snapshot of one input.
    pub fn byte_range(&self, side: usize, range: std::ops::RangeInclusive<usize>) -> Option<&[u8]> {
        self.bytes.get(side)?.get(range)
    }

    pub fn row_count(&self) -> usize {
        self.rows
    }

    pub fn changed_bytes(&self) -> usize {
        self.changed_bytes
    }

    pub fn elapsed_ms(&self) -> u64 {
        self.elapsed_ms
    }

    pub fn row(&self, index: usize) -> Option<BinaryRow<'_>> {
        if index >= self.rows {
            return None;
        }
        let bytes = self.bytes.each_ref().map(|bytes| row(bytes, index));
        Some(BinaryRow {
            offset: index * WIDTH,
            bytes,
            mask: mask(bytes[0], bytes[1]),
        })
    }

    /// Find the nearest changed row, including `start`, with no wrapping.
    pub fn nearest(&self, start: usize, previous: bool) -> Option<usize> {
        if start >= self.rows {
            return None;
        }
        let word = start / 64;
        if let Some(bit) = boundary_bit(
            masked_word(self.changed[word], start % 64, previous),
            previous,
        ) {
            return Some(word * 64 + bit);
        }
        let next_word = if previous {
            word.checked_sub(1)?
        } else {
            (word + 1 < self.changed.len()).then_some(word + 1)?
        };
        let nonempty = nearest_bit(&self.nonempty, next_word, previous)?;
        boundary_bit(self.changed[nonempty], previous).map(|bit| nonempty * 64 + bit)
    }

    /// Find the change before or after the selected row, wrapping at the ends.
    pub fn adjacent(&self, selected: Option<usize>, previous: bool) -> Option<usize> {
        let edge = if previous {
            self.rows.checked_sub(1)?
        } else {
            0
        };
        selected
            .and_then(|index| {
                if previous {
                    index.checked_sub(1)
                } else {
                    index.checked_add(1)
                }
            })
            .and_then(|start| self.nearest(start, previous))
            .or_else(|| self.nearest(edge, previous))
    }

    pub fn row_for_offset(&self, offset: usize) -> Option<usize> {
        (offset < self.sizes().into_iter().max().unwrap_or(0)).then_some(offset / WIDTH)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unequal_tails_keep_exact_counts_and_navigation_on_either_side() {
        for prefix in [0, 1, 15, 16, 1023, 1024, 65535, 65536] {
            for extra in [1, 16, 1024, 65537] {
                for reverse in [false, true] {
                    let mut short = vec![1; prefix];
                    let long = vec![1; prefix + extra];
                    if prefix > 0 {
                        short[0] = 2;
                    }
                    let data = if reverse {
                        [long, short]
                    } else {
                        [short, long]
                    };
                    let cmp = BinaryComparison::index(["a".into(), "b".into()], data);
                    let last = (prefix + extra - 1) / WIDTH;
                    assert_eq!(cmp.changed_bytes(), extra + usize::from(prefix > 0));
                    assert_eq!(cmp.nearest(prefix / WIDTH, false), Some(prefix / WIDTH));
                    assert_eq!(cmp.nearest(last, true), Some(last));
                    assert_eq!(cmp.adjacent(Some(last), false), Some(0));
                    assert_eq!(cmp.adjacent(Some(0), true), Some(last));
                    assert_eq!(
                        cmp.changed
                            .iter()
                            .map(|w| w.count_ones() as usize)
                            .sum::<usize>(),
                        last + 1 - prefix / WIDTH + usize::from(prefix >= WIDTH)
                    );
                }
            }
        }
    }

    #[test]
    #[ignore = "manual in-memory binary tail indexing benchmark"]
    fn benchmark_binary_tail_index() {
        for _ in 0..20 {
            let inputs = [vec![0x42; 1025], vec![0x42; 64 * 1024 * 1024 + 1]];
            let start = Instant::now();
            let cmp = BinaryComparison::index(["a".into(), "b".into()], inputs);
            println!("index_us={}", start.elapsed().as_micros());
            assert_eq!(cmp.changed_bytes(), 64 * 1024 * 1024 - 1024);
        }
    }

    #[test]
    fn indexed_navigation_matches_the_linear_search_across_word_and_group_boundaries() {
        let mut left = vec![0x42; 16 * 16_400 + 1];
        let mut right = left.clone();
        for row in [0, 63, 64, 4095, 4096, 12_288, 16_399, 16_400] {
            right[row * 16] ^= 1;
        }
        left.truncate(left.len() - 1);
        let comparison = BinaryComparison::index(["left".into(), "right".into()], [left, right]);
        for row in 0..comparison.row_count() {
            for previous in [true, false] {
                assert_eq!(
                    comparison.nearest(row, previous),
                    nearest_bit(&comparison.changed, row, previous)
                );
            }
        }
        assert_eq!(comparison.adjacent(Some(16_400), false), Some(0));
        assert_eq!(comparison.adjacent(Some(0), true), Some(16_400));
        assert_eq!(comparison.row_for_offset(16 * 16_400 + 1), None);
    }

    #[test]
    #[ignore = "manual in-memory sparse binary navigation benchmark"]
    fn benchmark_binary_sparse_navigation() {
        use std::hint::black_box;
        const SIZE: usize = 64 * 1024 * 1024;
        const JUMPS: usize = 4096;
        let left = vec![0; SIZE];
        let mut right = left.clone();
        right[0] = 1;
        right[SIZE - 1] = 1;
        let comparison = BinaryComparison::index(["left".into(), "right".into()], [left, right]);
        for sample in 0..7 {
            for linear in if sample % 2 == 0 {
                [true, false]
            } else {
                [false, true]
            } {
                let started = Instant::now();
                for i in 0..JUMPS {
                    let row = black_box(comparison.rows / 2 + i);
                    let previous = i % 2 == 0;
                    let result = if linear {
                        nearest_bit(&comparison.changed, row, previous)
                    } else {
                        comparison.nearest(row, previous)
                    };
                    black_box(result);
                }
                println!(
                    "{sample},{linear},{:.4}",
                    started.elapsed().as_secs_f64() * 1000.
                );
            }
        }
    }

    #[test]
    fn indexes_differences_and_partial_final_rows_without_counting_padding() {
        let left = vec![0x42; 1700];
        let mut right = left.clone();
        right[17] = 0;
        right[1041] = 0;
        right.extend([0xAA, 0xBB]);
        let comparison = BinaryComparison::index(["left".into(), "right".into()], [left, right]);
        assert_eq!(comparison.changed_bytes(), 4);
        assert_eq!(comparison.nearest(0, false), Some(1));
        assert_eq!(comparison.nearest(2, false), Some(65));
        assert_eq!(comparison.nearest(64, true), Some(1));
        assert_eq!(comparison.adjacent(Some(106), false), Some(1));
        assert_eq!(comparison.adjacent(Some(1), true), Some(106));
        assert_eq!(comparison.row(65).unwrap().mask, 2);
        let last = comparison.row(106).unwrap();
        assert_eq!(last.offset, 1696);
        assert_eq!(last.mask, 0b110000);
        assert_eq!(comparison.row_for_offset(1701), Some(106));
        assert_eq!(comparison.row_for_offset(1702), None);
        assert!(comparison.row(107).is_none());
    }
}
