use criterion::{Criterion, criterion_group, criterion_main};

use ccmp_core::{Algorithm, DiffSide, diff_pair};

fn synthetic(lines: usize) -> String {
    let mut out = String::with_capacity(lines * 40);
    for i in 0..lines {
        out.push_str(&format!("line {i} some ordinary content\n"));
    }
    out
}

fn bench_pair(c: &mut Criterion) {
    for &lines in &[1_000usize, 10_000, 100_000] {
        let mut right = synthetic(lines);
        right.push_str("one extra line\n");
        // Mutate ~1% of the lines so the diff has real work to do.
        let mut changed = String::with_capacity(right.len());
        for (i, line) in right.lines().enumerate() {
            if i % 100 == 0 && i > 0 {
                changed.push_str("changed line content\n");
            } else {
                changed.push_str(line);
                changed.push('\n');
            }
        }
        let base = DiffSide::new(right);
        let target = DiffSide::new(changed);
        let mut group = c.benchmark_group(format!("pair_{lines}"));
        group.bench_function("histogram", |b| {
            b.iter(|| {
                diff_pair(
                    std::hint::black_box(&base),
                    std::hint::black_box(&target),
                    Algorithm::Histogram,
                )
            })
        });
        group.finish();
    }
}

criterion_group!(benches, bench_pair);
criterion_main!(benches);
