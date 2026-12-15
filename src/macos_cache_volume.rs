// Copyright 2026 WHP contributors
// SPDX-License-Identifier: Apache-2.0

//! Read-only, best-effort volume context for failed macOS cache writes.

use std::ffi::{CString, c_char, c_uint};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

unsafe extern "C" {
    fn sccache_macos_cache_volume(
        path: *const c_char,
        available: *mut u64,
        opportunistic: *mut u64,
    ) -> c_uint;
}

const FILESYSTEM_AVAILABLE: c_uint = 1;
const OPPORTUNISTIC_CAPACITY: c_uint = 2;
const CASE_SENSITIVE: c_uint = 1 << 2;
const CASE_PRESERVING: c_uint = 1 << 4;
const ENCRYPTED: c_uint = 1 << 6;

fn volume_boolean(mask: c_uint, known: c_uint) -> &'static str {
    if mask & known == 0 {
        "unknown"
    } else if mask & (known << 1) != 0 {
        "yes"
    } else {
        "no"
    }
}

pub(crate) fn volume_context(path: &Path) -> Option<String> {
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut available = 0;
    let mut opportunistic = 0;
    // SAFETY: path is a live, NUL-terminated native filesystem byte string;
    // outputs are distinct initialized scalars. The bridge retains no
    // pointers and contains both C++ and Objective-C exceptions.
    let mask = unsafe {
        sccache_macos_cache_volume(path.as_ptr(), &mut available, &mut opportunistic)
    };
    let mut fields = Vec::new();
    if mask & FILESYSTEM_AVAILABLE != 0 {
        fields.push(format!("filesystem available bytes={available}"));
    }
    if mask & OPPORTUNISTIC_CAPACITY != 0 {
        fields.push(format!("opportunistic capacity estimate bytes={opportunistic}"));
    }
    if mask == 0 {
        return None;
    }
    fields.push(format!("case-sensitive={}", volume_boolean(mask, CASE_SENSITIVE)));
    fields.push(format!("case-preserving={}", volume_boolean(mask, CASE_PRESERVING)));
    fields.push(format!("volume encrypted={}", volume_boolean(mask, ENCRYPTED)));
    Some(format!("macOS cache volume context (advisory): {}", fields.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn test_macos_cache_volume_existing_directory() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("cache with spaces é");
        std::fs::create_dir(&directory).unwrap();
        let context = volume_context(&directory).expect("filesystem capacity");
        assert!(context.contains("filesystem available bytes="));
        assert!(context.contains("case-sensitive="));
        assert!(context.contains("case-preserving="));
        assert!(context.contains("volume encrypted="));
        assert!(!context.contains("cache with spaces"));
    }

    #[test]
    fn test_volume_boolean_validity() {
        for known in [CASE_SENSITIVE, CASE_PRESERVING, ENCRYPTED] {
            assert_eq!(volume_boolean(0, known), "unknown");
            assert_eq!(volume_boolean(known << 1, known), "unknown");
            assert_eq!(volume_boolean(known, known), "no");
            assert_eq!(volume_boolean(known | (known << 1), known), "yes");
        }
    }

    #[test]
    fn test_macos_cache_volume_invalid_arguments() {
        let mut available = 42;
        let mut opportunistic = 42;
        // SAFETY: the bridge rejects null pointers before accessing them.
        let mask = unsafe {
            sccache_macos_cache_volume(
                std::ptr::null(),
                &mut available,
                &mut opportunistic,
            )
        };
        assert_eq!(mask, 0);
        assert_eq!((available, opportunistic), (42, 42));
        assert!(volume_context(Path::new(OsStr::from_bytes(b"bad\0path"))).is_none());
        assert!(volume_context(Path::new("")).is_none());
    }
}
