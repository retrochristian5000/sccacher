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

use std::path::Path;

/// Recognize LLD's driver names without resolving symlinks: the selected
/// driver can depend on the original executable name.
pub(crate) fn is_lld(executable: &Path) -> bool {
    let Some(name) = executable.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    #[cfg(windows)]
    let lower_name = name.to_ascii_lowercase();
    #[cfg(windows)]
    let name = lower_name.as_str();

    let name = name.strip_suffix(".exe").unwrap_or(name);
    ["lld", "ld.lld", "ld64.lld", "lld-link", "wasm-ld", "rust-lld"]
        .iter()
        .any(|driver| {
            name == *driver
                || name
                    .strip_prefix(*driver)
                    .and_then(|suffix| suffix.strip_prefix('-'))
                    .is_some_and(|version| {
                        version.split('.').all(|part| {
                            !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())
                        })
                    })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lld_driver_names() {
        for name in [
            "lld",
            "ld.lld",
            "ld64.lld",
            "lld-link",
            "wasm-ld",
            "rust-lld",
            "ld.lld-20",
            "ld64.lld-20.1",
            "lld-link.exe",
        ] {
            assert!(is_lld(Path::new(name)), "{name}");
        }

        for name in [
            "clang",
            "clang++",
            "ld",
            "link",
            "lldb",
            "llvm-ar",
            "ld.lld-wrapper",
            "lld-",
            "lld-20.",
        ] {
            assert!(!is_lld(Path::new(name)), "{name}");
        }
    }
}
