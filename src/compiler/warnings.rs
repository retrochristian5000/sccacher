// Copyright 2016 Mozilla Foundation
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

// Classify syntax only. The compiler owns the warning vocabulary, precedence,
// applicability, and diagnostic text. Never rewrite an option or reject an
// unfamiliar diagnostic name based on this classification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WarningOption {
    Promote,
    Demote,
    Enable,
    Disable,
    SuppressAll,
    ToolForwarding,
}

unsafe extern "C" {
    fn sccache_warning_classify(arg: *const u8, len: usize) -> std::ffi::c_int;
}

pub(super) fn classify(arg: &std::ffi::OsStr) -> Option<WarningOption> {
    classify_bytes(arg.as_encoded_bytes())
}

pub(super) fn classify_bytes(arg: &[u8]) -> Option<WarningOption> {
    use WarningOption::*;

    // SAFETY: the slice is valid for len bytes for the entire call. C only
    // reads the supplied bytes, never requires NUL termination, and retains
    // no pointer or allocation. The integer ABI is defined in the C source.
    match unsafe { sccache_warning_classify(arg.as_ptr(), arg.len()) } {
        0 => None,
        1 => Some(Promote),
        2 => Some(Demote),
        3 => Some(Enable),
        4 => Some(Disable),
        5 => Some(SuppressAll),
        6 => Some(ToolForwarding),
        value => unreachable!("invalid native warning classifier result: {value}"),
    }
}

#[cfg(test)]
mod tests {
    use super::WarningOption::*;
    use super::{classify, classify_bytes};
    use std::ffi::OsStr;

    #[test]
    fn test_warning_option_templates() {
        for (arg, expected) in [
            ("-W", Enable),
            ("-Wall", Enable),
            ("-Wframe-larger-than=4096", Enable),
            ("-Werror", Promote),
            ("-Werror=unknown-future-warning", Promote),
            ("-Werror=", Promote),
            ("-Wno-error", Demote),
            ("-Wno-error=undef", Demote),
            ("-Wno-unused-parameter", Disable),
            ("-Wno-unknown-warning-option", Disable),
            ("-w", SuppressAll),
            ("-pedantic", Enable),
            ("-pedantic-errors", Promote),
            ("-Wa,-fatal-warnings", ToolForwarding),
            ("-Wl,--fatal-warnings", ToolForwarding),
            ("-Wp,-Wundef", ToolForwarding),
        ] {
            assert_eq!(classify(OsStr::new(arg)), Some(expected), "{arg}");
        }

        for arg in [
            "",
            "foo.c",
            "-DWARNING=1",
            "-fdiagnostics-color",
            "--",
            "-Xclang",
        ] {
            assert_eq!(classify(OsStr::new(arg)), None, "{arg}");
        }
    }

    #[test]
    fn test_warning_option_native_bytes() {
        let cases: &[(&[u8], Option<super::WarningOption>)] = &[
            (b"", None),
            (b"-", None),
            (b"-Werror", Some(Promote)),
            (b"-Werror=\xff", Some(Promote)),
            (b"-Werror\0", Some(Enable)),
            (b"-Wno-error=\xfe", Some(Demote)),
            (b"-Wno-error-extra", Some(Disable)),
            (b"-Wp,\xff", Some(ToolForwarding)),
            (b"-Wa", Some(Enable)),
            (b"-W\0\xff", Some(Enable)),
            (b"-pedantic\xff", None),
        ];
        for &(arg, expected) in cases {
            assert_eq!(classify_bytes(arg), expected, "{arg:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn test_warning_option_preserves_non_utf8_os_argument() {
        use std::os::unix::ffi::OsStrExt;

        let bytes = b"-Werror=\xff";
        let arg = OsStr::from_bytes(bytes);
        assert_eq!(classify(arg), Some(Promote));
        assert_eq!(arg.as_bytes(), bytes);
    }
}
