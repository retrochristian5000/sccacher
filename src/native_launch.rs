// Copyright 2026 WHP contributors
// SPDX-License-Identifier: Apache-2.0

//! Native process-launch diagnostics. Keep the standard process owner and
//! its spawn policy; inspect native errors only after a failed launch.

use std::ffi::OsStr;
use std::io;

#[cfg(unix)]
unsafe extern "C" {
    fn sccache_launch_error_class(error: std::ffi::c_int) -> std::ffi::c_int;
    fn sccache_launch_arg_max() -> std::ffi::c_long;
}

#[cfg(unix)]
fn hint(error: &io::Error) -> Option<String> {
    // SAFETY: the native functions take/return scalar values only, and the
    // error class is derived from the saved OS error, not ambient errno.
    let class = unsafe { sccache_launch_error_class(error.raw_os_error()?) };
    Some(match class {
        1 => {
            // SAFETY: sysconf is queried in the parent, outside a signal handler.
            let limit = unsafe { sccache_launch_arg_max() };
            if limit > 0 {
                format!(
                    "argument or environment size exceeds an OS limit (ARG_MAX: {limit} bytes; additional limits may apply)"
                )
            } else {
                "argument or environment size exceeds an OS limit".into()
            }
        }
        2 => "check executable, interpreter and working-directory paths".into(),
        3 => "check executable and directory permissions".into(),
        4 => "check executable format and host architecture".into(),
        5 => "check process and thread resource limits".into(),
        6 => "the OS reported insufficient memory for process creation".into(),
        7 => "check process and system file-descriptor limits".into(),
        _ => return None,
    })
}

#[cfg(not(unix))]
fn hint(_error: &io::Error) -> Option<String> {
    None
}

/// Preserve the original io::Error for callers; never dump argv or envp.
pub(crate) fn annotate(tool: &str, program: &OsStr, error: io::Error) -> anyhow::Error {
    let mut message = format!("failed to execute {tool} {program:?}");
    if let Some(hint) = hint(&error) {
        message.push_str(": ");
        message.push_str(&hint);
    }
    // Only resource-related failures warrant a Foundation query. The
    // original errno stays authoritative; these values are advisory.
    #[cfg(target_os = "macos")]
    if matches!(error.raw_os_error(), Some(libc::EAGAIN | libc::ENOMEM))
        && let Some(context) = crate::macos_host::resource_context()
    {
        message.push_str("; ");
        message.push_str(&context);
    }

    anyhow::Error::new(error).context(message)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn test_native_launch_error_classes() {
        for (errno, expected) in [
            (libc::E2BIG, "argument or environment size"),
            (libc::ENOENT, "executable, interpreter"),
            (libc::EACCES, "permissions"),
            (libc::ENOEXEC, "executable format"),
            (libc::EAGAIN, "resource limits"),
            (libc::ENOMEM, "insufficient memory"),
            (libc::EMFILE, "file-descriptor limits"),
            (libc::ENFILE, "file-descriptor limits"),
        ] {
            let error = annotate(
                "compiler",
                OsStr::new("clang"),
                io::Error::from_raw_os_error(errno),
            );
            assert!(error.to_string().contains(expected));
            assert_eq!(
                error.downcast_ref::<io::Error>().unwrap().raw_os_error(),
                Some(errno)
            );
        }
        assert!(hint(&io::Error::from_raw_os_error(libc::EINVAL)).is_none());
        assert!(hint(&io::Error::other("unknown")).is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn test_native_launch_macos_resource_context() {
        for errno in [libc::EAGAIN, libc::ENOMEM] {
            let error = annotate(
                "compiler",
                OsStr::new("clang"),
                io::Error::from_raw_os_error(errno),
            );
            assert!(error.to_string().contains("macOS host context (not a cause)"));
            assert_eq!(
                error.downcast_ref::<io::Error>().unwrap().raw_os_error(),
                Some(errno)
            );
        }
        let missing = annotate(
            "compiler",
            OsStr::new("clang"),
            io::Error::from_raw_os_error(libc::ENOENT),
        );
        assert!(!missing.to_string().contains("macOS host context"));
    }
}
