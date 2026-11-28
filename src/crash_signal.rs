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
    // Darwin delivers the original siginfo before default-signal redelivery.
    // Keep the one-argument callback on other Unix targets.
    action.sa_flags = libc::SA_ONSTACK | libc::SA_RESTART;
    #[cfg(target_os = "macos")]
    {
        action.sa_sigaction = (diagnostic_with_info as *const ()).expose_provenance();
        action.sa_flags |= libc::SA_SIGINFO;
    }
    #[cfg(not(target_os = "macos"))]
    {
        action.sa_sigaction = (diagnostic as *const ()).expose_provenance();
    }
    if unsafe { libc::sigaction(signal, &action, ptr::null_mut()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(true)
}

// Convert a signed C integer into a caller-owned buffer without allocation
// or formatting machinery in a signal handler.
#[cfg(target_os = "macos")]
fn signal_number(value: libc::c_int, buffer: &mut [u8; 12]) -> &[u8] {
    let mut magnitude = value.unsigned_abs();
    let mut start = buffer.len();
    loop {
        start -= 1;
        buffer[start] = b'0' + (magnitude % 10) as u8;
        magnitude /= 10;
        if magnitude == 0 {
            break;
        }
    }
    if value < 0 {
        start -= 1;
        buffer[start] = b'-';
    }
    &buffer[start..]
}

#[cfg(target_os = "macos")]
extern "C" fn diagnostic_with_info(
    signal: libc::c_int,
    info: *mut libc::siginfo_t,
    context: *mut libc::c_void,
) {
    // SAFETY: SA_SIGINFO supplies a live native siginfo_t for this callback.
    // Read only its common prefix, not signal-specific union fields.
    unsafe {
        if !info.is_null() && (*info).si_signo == signal {
            let code = (*info).si_code;
            let prefix = b"sccache: original signal code ";
            let mut digits = [0u8; 12];
            let digits = signal_number(code, &mut digits);
            // One bounded stack record avoids interleaving the prefix and code.
            let mut line = [0u8; 48];
            let end = prefix.len() + digits.len();
            line[..prefix.len()].copy_from_slice(prefix);
            line[prefix.len()..end].copy_from_slice(digits);
            line[end] = b'\n';
            libc::write(libc::STDERR_FILENO, line.as_ptr().cast(), end + 1);
        }
    }
    // SAFETY: Darwin's SA_SIGINFO callback supplies a live ucontext_t.
    // Inspect its metadata only; never dereference or modify machine registers.
    let context_message = unsafe { crate::darwin_mcontext::describe(context) };
    unsafe {
        libc::write(
            libc::STDERR_FILENO,
            context_message.as_ptr().cast(),
            context_message.len(),
        );
    }
    diagnostic(signal);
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
        #[cfg(target_os = "macos")]
        {
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains("original signal code "));
            assert!(
                stderr.contains("machine context: base-sized")
                    || stderr.contains("machine context: extended"),
                "{stderr}"
            );
        }
    }

    #[test]
    fn test_sigaction_preserves_custom_disposition() {
        if std::env::var(CHILD_MODE).as_deref() == Ok("custom") {
            setup_user_signal();
            static CALLED: AtomicBool = AtomicBool::new(false);
            extern "C" fn custom(
                signal: libc::c_int,
                info: *mut libc::siginfo_t,
                _context: *mut libc::c_void,
            ) {
                // SAFETY: libc supplies a live siginfo for SA_SIGINFO.
                let matched = !info.is_null()
                    && signal == libc::SIGUSR1
                    && unsafe { (*info).si_signo == signal };
                CALLED.store(matched, Ordering::Relaxed);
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
    fn test_siginfo_signal_number() {
        for value in [0, 1, -1, i32::MIN, i32::MAX] {
            let mut buffer = [0u8; 12];
            assert_eq!(signal_number(value, &mut buffer), value.to_string().as_bytes());
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn test_siginfo_matches_macos_sdk() {
        let directory = tempfile::tempdir().unwrap();
        let program = directory.path().join("siginfo-abi");
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/darwin_siginfo_abi.c");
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
        let (header, sample) = output.stdout.split_at(
            output.stdout.iter().position(|&byte| byte == b'\n').unwrap(),
        );
        let native: Vec<usize> = std::str::from_utf8(header)
            .unwrap()
            .split_whitespace()
            .map(|field| field.parse().unwrap())
            .collect();
        let rust = [
            mem::size_of::<libc::siginfo_t>(),
            mem::align_of::<libc::siginfo_t>(),
            mem::offset_of!(libc::siginfo_t, si_signo),
            mem::offset_of!(libc::siginfo_t, si_errno),
            mem::offset_of!(libc::siginfo_t, si_code),
            mem::offset_of!(libc::siginfo_t, si_pid),
            mem::offset_of!(libc::siginfo_t, si_uid),
            mem::offset_of!(libc::siginfo_t, si_status),
            mem::offset_of!(libc::siginfo_t, si_addr),
            mem::size_of::<libc::sigval>(),
            mem::align_of::<libc::sigval>(),
        ];
        assert_eq!(native.as_slice(), rust.as_slice());
        let sample = &sample[1..];
        assert_eq!(sample.len(), mem::size_of::<libc::siginfo_t>());
        let mut info = mem::MaybeUninit::<libc::siginfo_t>::uninit();
        // SAFETY: the SDK fixture initialized every byte of a native
        // siginfo_t, with null fault address and a synthetic non-dereferenced
        // signal value. Layout and length were checked above.
        let info = unsafe {
            ptr::copy_nonoverlapping(sample.as_ptr(), info.as_mut_ptr().cast(), sample.len());
            info.assume_init()
        };
        assert_eq!(info.si_signo, libc::SIGUSR1);
        assert_eq!(info.si_errno, 17);
        assert_eq!(info.si_code, -19);
        assert_eq!(info.si_pid, 123);
        assert_eq!(info.si_uid, 456);
        assert_eq!(info.si_status, 7);
        assert!(info.si_addr.is_null());
        // SAFETY: these fields are initialized by the synthetic SDK fixture.
        unsafe {
            assert_eq!(info.si_pid(), 123);
            assert_eq!(info.si_uid(), 456);
            assert_eq!(info.si_status(), 7);
            assert!(info.si_addr().is_null());
            assert_eq!(info.si_value().sival_ptr.addr(), 0x1234);
        }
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
