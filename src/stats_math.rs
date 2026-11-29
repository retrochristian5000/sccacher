// Copyright 2026 WHP contributors
// SPDX-License-Identifier: Apache-2.0

use std::time::Duration;

/// Divide by the complete request count, preserving nanosecond truncation.
/// Duration's maximum total nanoseconds fit within u128; its quotient can
/// never exceed the input duration for a nonzero count.
pub(crate) fn average_duration(total: Duration, count: u64) -> Duration {
    if count == 0 {
        return Duration::ZERO;
    }
    let nanos = total.as_nanos() / u128::from(count);
    Duration::new(
        (nanos / 1_000_000_000) as u64,
        (nanos % 1_000_000_000) as u32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_average_duration_full_width() {
        assert_eq!(average_duration(Duration::MAX, 0), Duration::ZERO);
        assert_eq!(average_duration(Duration::MAX, 1), Duration::MAX);
        assert_eq!(
            average_duration(Duration::from_secs(1 << 32), 1 << 32),
            Duration::from_secs(1)
        );
        assert_eq!(
            average_duration(Duration::from_secs((1 << 32) + 1), (1 << 32) + 1),
            Duration::from_secs(1)
        );
        assert_eq!(
            average_duration(Duration::MAX, u64::MAX),
            Duration::from_secs(1)
        );
        assert_eq!(
            average_duration(Duration::new(1, 1), 3),
            Duration::from_nanos(333_333_333)
        );
        assert_eq!(average_duration(Duration::from_nanos(1), 2), Duration::ZERO);
    }

    // Explicit opt-in keeps a Fortran compiler out of normal Rust builds and
    // tests. The Linux CI job supplies GNU Fortran and runs this comparison.
    #[test]
    #[ignore = "requires GNU Fortran with 128-bit integers"]
    fn test_average_duration_fortran_reference() {
        use std::fmt::Write as _;
        use std::path::Path;
        use std::process::Command;

        let fc = std::env::var_os("SCCACHE_TEST_FC").unwrap_or_else(|| "gfortran".into());
        let temp = tempfile::tempdir().unwrap();
        let executable = temp.path().join(if cfg!(windows) {
            "duration_reference.exe"
        } else {
            "duration_reference"
        });
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/duration_reference.f90");
        let compiled = Command::new(fc)
            .args([
                "-std=f2008",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fcheck=all",
                "-ftrapv",
            ])
            .arg(source)
            .arg("-o")
            .arg(&executable)
            .output()
            .expect("could not launch GNU Fortran reference compiler");
        assert!(
            compiled.status.success(),
            "{}",
            String::from_utf8_lossy(&compiled.stderr)
        );

        let values = [
            0,
            1,
            2,
            u64::from(u32::MAX),
            1 << 32,
            (1 << 32) + 1,
            i64::MAX as u64,
            1 << 63,
            u64::MAX,
        ];
        let mut cases = Vec::new();
        for seconds in values {
            for nanos in [0, 1, 999_999_999] {
                for count in values {
                    cases.push((Duration::new(seconds, nanos), count));
                }
            }
        }
        // Deterministic full-width cases, including values above i64::MAX.
        let mut state = 721_u64;
        let mut next = || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            state
        };
        for _ in 0..10_000 {
            let seconds = next();
            let nanos = (next() % 1_000_000_000) as u32;
            let count = next();
            cases.push((Duration::new(seconds, nanos), count));
        }
        let mut input = String::new();
        let mut expected = String::new();
        for (duration, count) in cases {
            writeln!(
                input,
                "{} {} {count}",
                duration.as_secs(),
                duration.subsec_nanos()
            )
            .unwrap();
            let average = average_duration(duration, count);
            writeln!(
                expected,
                "{} {}",
                average.as_secs(),
                average.subsec_nanos()
            )
            .unwrap();
        }
        let input_path = temp.path().join("cases.txt");
        std::fs::write(&input_path, input).unwrap();
        let result = Command::new(executable)
            .stdin(std::fs::File::open(input_path).unwrap())
            .output()
            .expect("could not run Fortran duration reference");
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(String::from_utf8(result.stdout).unwrap(), expected);
    }
}
