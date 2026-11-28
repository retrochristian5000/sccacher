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

pub(super) fn classify(arg: &str) -> Option<WarningOption> {
    use WarningOption::*;

    match arg {
        "-w" => Some(SuppressAll),
        "-Werror" | "-pedantic-errors" => Some(Promote),
        "-Wno-error" => Some(Demote),
        "-pedantic" => Some(Enable),
        _ if arg.starts_with("-Wa,") || arg.starts_with("-Wl,") || arg.starts_with("-Wp,") => {
            Some(ToolForwarding)
        }
        _ if arg.starts_with("-Werror=") => Some(Promote),
        _ if arg.starts_with("-Wno-error=") => Some(Demote),
        _ if arg.starts_with("-Wno-") => Some(Disable),
        _ if arg.starts_with("-W") => Some(Enable),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::WarningOption::*;
    use super::classify;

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
            assert_eq!(classify(arg), Some(expected), "{arg}");
        }

        for arg in [
            "",
            "foo.c",
            "-DWARNING=1",
            "-fdiagnostics-color",
            "--",
            "-Xclang",
        ] {
            assert_eq!(classify(arg), None, "{arg}");
        }
    }
}
