//! Measure bulk merge with sparse and dense, non-overlapping changes.

use std::hint::black_box;
use std::time::Instant;

use ccmp_core::merge::auto_merge;

fn sample(lines: usize, stride: usize) -> [String; 4] {
    let mut input = [String::new(), String::new(), String::new(), String::new()];
    for row in 0..lines {
        let unchanged = format!("{row:06} unchanged value\n");
        let left = format!("{row:06} changed in local\n");
        let right = format!("{row:06} changed in remote\n");
        let local = row % stride == 1;
        let remote = row % stride == stride / 2 + 1;
        input[0].push_str(&unchanged);
        input[1].push_str(if local { &left } else { &unchanged });
        input[2].push_str(if remote { &right } else { &unchanged });
        input[3].push_str(if local {
            &left
        } else if remote {
            &right
        } else {
            &unchanged
        });
    }
    input
}

fn main() {
    let repetitions = std::env::args()
        .nth(1)
        .map_or(20, |arg| arg.parse::<usize>().expect("sample count"));
    assert!(repetitions > 0);
    for (name, lines, stride) in [
        ("dense-10k", 10_000, 8),
        ("dense-100k", 100_000, 8),
        ("sparse-100k", 100_000, 2_000),
    ] {
        let [base, local, remote, expected] = sample(lines, stride);
        let run = || auto_merge(black_box(&base), black_box(&local), black_box(&remote));
        let warmup = run();
        assert_eq!(warmup.text, expected);
        assert_eq!(warmup.unresolved, 0);
        assert_eq!(warmup.applied, lines / stride * 2);
        let mut ms = Vec::with_capacity(repetitions);
        for _ in 0..repetitions {
            let start = Instant::now();
            let result = black_box(run());
            ms.push(start.elapsed().as_secs_f64() * 1_000.0);
            assert_eq!(result.text, expected);
            assert_eq!(result.unresolved, 0);
            assert_eq!(result.applied, warmup.applied);
        }
        print!("{name} raw_ms=");
        for (index, value) in ms.iter().enumerate() {
            print!("{}{value:.3}", if index == 0 { "" } else { "," });
        }
        ms.sort_unstable_by(f64::total_cmp);
        let median = (ms[(repetitions - 1) / 2] + ms[repetitions / 2]) / 2.0;
        let p95 = ms[(repetitions * 95).div_ceil(100) - 1];
        println!(" median={median:.3} p95={p95:.3}");
    }
}
