// Copyright 2026 WHP contributors
// SPDX-License-Identifier: Apache-2.0

//! Fatal-signal diagnostics using the native libc sigaction ABI.
//! Never interpose on an existing runtime or application signal handler.

use std::io;
use std::mem;
use std::ptr;

/// Query and install only during single-threaded daemon startup, before
/// Tokio workers or other signal-registration code can run.
pub(crate) fn install() {
    for signal in [libc::SIGSEGV, libc::SIGBUS, libc::SIGILL] {
        match install_if_default(signal) {
            Ok(true) => {}
            Ok(false) => log::debug!("preserving existing signal disposition for {signal}"),
            Err(error) => log::warn!("could not register diagnostic for signal {signal}: {error}"),
        }
    }
}

fn install_if_default(signal: libc::c_int) -> io::Result<bool> {
    // SAFETY: libc's sigaction is a C ABI record with integer/pointer fields.
    // The query writes the previous disposition into valid local storage.
    let mut previous: libc::sigaction = unsafe { mem::zeroed() };
    if unsafe { libc::sigaction(signal, ptr::null(), &mut previous) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if previous.sa_sigaction != libc::SIG_DFL {
        return Ok(false);
    }

    // SAFETY: initialize the mask using libc, not assumptions about sigset_t.
    let mut action: libc::sigaction = unsafe { mem::zeroed() };
    if unsafe { libc::sigemptyset(&mut action.sa_mask) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // A one-argument C handler matches sa_handler when SA_SIGINFO is clear.
    // Use the native alternate stack if one is already installed.
    action.sa_sigaction = (diagnostic as *const ()).expose_provenance();
    action.sa_flags = libc::SA_ONSTACK | libc::SA_RESTART;
    if unsafe { libc::sigaction(signal, &action, ptr::null_mut()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(true)
}

extern "C" fn diagnostic(signal: libc::c_int) {
    let message: &[u8] = match signal {
        libc::SIGSEGV => b"sccache: SIGSEGV received\n",
        libc::SIGBUS => b"sccache: SIGBUS received\n",
        libc::SIGILL => b"sccache: SIGILL received\n",
        _ => b"sccache: diagnostic signal received\n",
    };

    // SAFETY: all calls below are async-signal-safe. No allocation, locks,
    // formatting, or mutable static state. Restore default explicitly:
    // Darwin does not honor SA_RESETHAND for every fatal signal.
    // Re-deliver even for an externally raised signal so it cannot be
    // accidentally swallowed. The second delivery may lose original siginfo.
    unsafe {
        let mut action: libc::sigaction = mem::zeroed();
        action.sa_sigaction = libc::SIG_DFL;
        if libc::sigemptyset(&mut action.sa_mask) != 0
            || libc::sigaction(signal, &action, ptr::null_mut()) != 0
        {
            libc::_exit(128 + signal);
        }
        libc::write(libc::STDERR_FILENO, message.as_ptr().cast(), message.len());
        if libc::raise(signal) != 0 {
            libc::_exit(128 + signal);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;
    use std::process::Command;
    use std::sync::atomic::{AtomicBool, Ordering};

    const CHILD_MODE: &str = "WHP_SIGACTION_TEST_CHILD";

    fn run_child(test: &str, mode: &str) -> std::process::Output {
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture"])
            .env(CHILD_MODE, mode)
            .output()
            .unwrap()
    }

    fn setup_user_signal() {
        // SAFETY: this is an isolated test process, never the parent harness.
        unsafe {
            let mut set: libc::sigset_t = mem::zeroed();
            assert_eq!(libc::sigemptyset(&mut set), 0);
            assert_eq!(libc::sigaddset(&mut set, libc::SIGUSR1), 0);
            assert_eq!(
                libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, ptr::null_mut()),
                0
            );
            let mut action: libc::sigaction = mem::zeroed();
            action.sa_sigaction = libc::SIG_DFL;
            assert_eq!(libc::sigemptyset(&mut action.sa_mask), 0);
            assert_eq!(libc::sigaction(libc::SIGUSR1, &action, ptr::null_mut()), 0);
        }
    }

    #[test]
    fn test_sigaction_default_disposition() {
        if std::env::var(CHILD_MODE).as_deref() == Ok("default") {
            setup_user_signal();
            assert!(install_if_default(libc::SIGUSR1).unwrap());
            // SAFETY: the child owns its signal disposition and mask.
            unsafe { libc::raise(libc::SIGUSR1) };
            panic!("default signal was swallowed");
        }

        let output = run_child(
            "crash_signal::tests::test_sigaction_default_disposition",
            "default",
        );
        assert_eq!(output.status.signal(), Some(libc::SIGUSR1));
        assert!(String::from_utf8_lossy(&output.stderr).contains("diagnostic signal received"));
    }

    #[test]
    fn test_sigaction_preserves_custom_disposition() {
        if std::env::var(CHILD_MODE).as_deref() == Ok("custom") {
            setup_user_signal();
            static CALLED: AtomicBool = AtomicBool::new(false);
            extern "C" fn custom(
                _signal: libc::c_int,
                _info: *mut libc::siginfo_t,
                _context: *mut libc::c_void,
            ) {
                CALLED.store(true, Ordering::Relaxed);
            }
            // SAFETY: child-only registration with the three-argument ABI.
            unsafe {
                let mut action: libc::sigaction = mem::zeroed();
                action.sa_sigaction = (custom as *const ()).expose_provenance();
                action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
                assert_eq!(libc::sigemptyset(&mut action.sa_mask), 0);
                assert_eq!(libc::sigaction(libc::SIGUSR1, &action, ptr::null_mut()), 0);
                assert!(!install_if_default(libc::SIGUSR1).unwrap());
                let mut current: libc::sigaction = mem::zeroed();
                assert_eq!(libc::sigaction(libc::SIGUSR1, ptr::null(), &mut current), 0);
                assert_eq!(current.sa_flags & action.sa_flags, action.sa_flags);
                assert_eq!(libc::raise(libc::SIGUSR1), 0);
            }
            assert!(CALLED.load(Ordering::Relaxed));
            return;
        }

        let output = run_child(
            "crash_signal::tests::test_sigaction_preserves_custom_disposition",
            "custom",
        );
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn test_sigaction_matches_macos_sdk() {
        let directory = tempfile::tempdir().unwrap();
        let program = directory.path().join("sigaction-abi");
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/darwin_sigaction_abi.c");
        let compile = Command::new("xcrun")
            .args(["--sdk", "macosx", "clang", "-std=c11", "-Wall", "-Werror"])
            .arg(source)
            .arg("-o")
            .arg(&program)
            .output()
            .unwrap();
        assert!(
            compile.status.success(),
            "{}",
            String::from_utf8_lossy(&compile.stderr)
        );
        let output = Command::new(program).output().unwrap();
        assert!(output.status.success());
        let native: Vec<usize> = std::str::from_utf8(&output.stdout)
            .unwrap()
            .split_whitespace()
            .map(|field| field.parse().unwrap())
            .collect();
        let rust = [
            mem::size_of::<libc::sigaction>(),
            mem::align_of::<libc::sigaction>(),
            mem::offset_of!(libc::sigaction, sa_sigaction),
            mem::offset_of!(libc::sigaction, sa_mask),
            mem::offset_of!(libc::sigaction, sa_flags),
            mem::size_of::<libc::sigset_t>(),
            libc::SA_SIGINFO as usize,
            libc::SA_ONSTACK as usize,
            libc::SA_RESTART as usize,
        ];
        assert_eq!(native.as_slice(), rust.as_slice());
    }
}
