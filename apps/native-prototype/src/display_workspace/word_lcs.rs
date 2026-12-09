use std::collections::HashMap;

/// Return the same longest common subsequence as the desktop editor, preferring
/// deletion on ties. Each bit records a one-point increase along a DP row.
pub(super) fn matches(left: &[&str], right: &[&str]) -> Vec<(usize, usize)> {
    let blocks = right.len().div_ceil(64);
    let mut masks = HashMap::new();
    for &word in left {
        masks.entry(word).or_insert_with(|| vec![0u64; blocks]);
    }
    for (bit, word) in right.iter().rev().enumerate() {
        if let Some(mask) = masks.get_mut(word) {
            mask[bit / 64] |= 1 << (bit % 64);
        }
    }
    // Compute LCS lengths on reversed suffixes, 64 columns at a time.
    let mut rows = vec![0u64; (left.len() + 1) * blocks];
    for (i, word) in left.iter().enumerate().rev() {
        let (above, below) = rows.split_at_mut((i + 1) * blocks);
        let current = &mut above[i * blocks..];
        let mut carry = 1;
        let mut borrow = false;
        for ((cell, &old), &mask) in current.iter_mut().zip(&below[..blocks]).zip(&masks[word]) {
            let x = old | mask;
            let shifted = (old << 1) | carry;
            carry = old >> 63;
            let (difference, underflow) = x.overflowing_sub(shifted);
            let (difference, borrowed) = difference.overflowing_sub(u64::from(borrow));
            borrow = underflow || borrowed;
            *cell = x & !difference;
        }
    }
    let mut remaining: u32 = rows[..blocks].iter().map(|word| word.count_ones()).sum();
    let mut matched = Vec::with_capacity(remaining as usize);
    let mut j = 0;
    for (i, &word) in left.iter().enumerate() {
        if remaining == 0 {
            break;
        }
        let below = &rows[(i + 1) * blocks..(i + 2) * blocks];
        let bits = right.len() - j;
        let mut down: u32 = below[..bits / 64]
            .iter()
            .map(|word| word.count_ones())
            .sum();
        if bits % 64 != 0 {
            down += (below[bits / 64] & ((1 << (bits % 64)) - 1)).count_ones();
        }
        while j < right.len() {
            if word == right[j] {
                matched.push((i, j));
                remaining -= 1;
                j += 1;
                break;
            }
            if down == remaining {
                break;
            }
            let bit = right.len() - 1 - j;
            down -= ((below[bit / 64] >> (bit % 64)) & 1) as u32;
            j += 1;
        }
    }
    matched
}

#[cfg(test)]
mod tests {
    use super::matches;

    fn reference(a: &[&str], b: &[&str]) -> Vec<(usize, usize)> {
        let mut table = vec![vec![0; b.len() + 1]; a.len() + 1];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                table[i][j] = if a[i] == b[j] {
                    1 + table[i + 1][j + 1]
                } else {
                    table[i + 1][j].max(table[i][j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        let mut result = Vec::new();
        while i < a.len() && j < b.len() {
            if a[i] == b[j] {
                result.push((i, j));
                i += 1;
                j += 1;
            } else if table[i + 1][j] >= table[i][j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
        result
    }

    #[test]
    fn matches_desktop_tie_breaks_and_carries_across_machine_words() {
        let binary = |code: usize| {
            (0..code.ilog2())
                .map(|bit| if code & (1 << bit) == 0 { "甲" } else { "乙" })
                .collect::<Vec<_>>()
        };
        for a in (1..64).map(binary) {
            for b in (1..64).map(binary) {
                assert_eq!(matches(&a, &b), reference(&a, &b));
            }
        }
        let mut seed = 12345u32;
        let mut words = |len: usize| {
            (0..len)
                .map(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    ["旧", "新", "KEEP", "!", "🧪", " "][(seed >> 8) as usize % 6]
                })
                .collect::<Vec<_>>()
        };
        for n in [1, 63, 64, 65, 127, 128, 129, 499, 500] {
            for m in [3, 63, 64, 65, 500] {
                let (a, b) = (words(n), words(m));
                assert_eq!(matches(&a, &b), reference(&a, &b));
            }
        }
    }
}
