// Copyright 2026 WHP contributors
// SPDX-License-Identifier: Apache-2.0

//! Signal state inherited from whoever started sccache. Ignored dispositions
//! and the blocked mask survive exec, and the server outlives the client that
//! started it, so its compilers would carry that one client's state forever.

use std::io;
use std::mem;
use std::ptr;

/// With SIGCHLD ignored, the kernel reaps children itself and waiting for a
/// compiler (or the daemonizing fork) fails with ECHILD, so a compile that
/// succeeded is reported as a failure. Only an ignored disposition is reset;
/// an installed handler is left alone.
pub(crate) fn reset_ignored_child_signal() {
    if let Err(error) = reset_if_ignored(libc::SIGCHLD) {
        log::warn!("could not reset ignored SIGCHLD: {error}");
    }
}

/// Run in the detached server before it starts threads. SIGPIPE keeps the
/// Rust runtime's disposition; closed client sockets must not kill the server.
pub(crate) fn reset_for_daemon() {
    for signal in [libc::SIGHUP, libc::SIGINT, libc::SIGQUIT, libc::SIGTERM] {
        if let Err(error) = reset_if_ignored(signal) {
            log::warn!("could not reset ignored signal {signal}: {error}");
        }
    }
    if let Err(error) = unblock_all() {
        log::warn!("could not clear the inherited signal mask: {error}");
    }
}

fn reset_if_ignored(signal: libc::c_int) -> io::Result<()> {
    // SAFETY: sigaction with a null new action only writes the current
    // disposition into valid local storage.
    let mut current: libc::sigaction = unsafe { mem::zeroed() };
    if unsafe { libc::sigaction(signal, ptr::null(), &mut current) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if current.sa_sigaction != libc::SIG_IGN {
        return Ok(());
    }
    let mut action: libc::sigaction = unsafe { mem::zeroed() };
    action.sa_sigaction = libc::SIG_DFL;
    // SAFETY: the mask is initialized by libc and the record is fully set.
    if unsafe { libc::sigemptyset(&mut action.sa_mask) } != 0
        || unsafe { libc::sigaction(signal, &action, ptr::null_mut()) } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn unblock_all() -> io::Result<()> {
    // SAFETY: the set is initialized by libc before use.
    let mut set: libc::sigset_t = unsafe { mem::zeroed() };
    if unsafe { libc::sigemptyset(&mut set) } != 0 {
        return Err(io::Error::last_os_error());
    }
    match unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, &set, ptr::null_mut()) } {
        0 => Ok(()),
        error => Err(io::Error::from_raw_os_error(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    const CHILD_MODE: &str = "WHP_INHERITED_SIGNALS_TEST_CHILD";

    fn disposition(signal: libc::c_int) -> libc::sighandler_t {
        // SAFETY: query only.
        let mut current: libc::sigaction = unsafe { mem::zeroed() };
        assert_eq!(
            unsafe { libc::sigaction(signal, ptr::null(), &mut current) },
            0
        );
        current.sa_sigaction
    }

    fn blocked(signal: libc::c_int) -> bool {
        // SAFETY: query only; the set is written by pthread_sigmask.
        let mut set: libc::sigset_t = unsafe { mem::zeroed() };
        assert_eq!(
            unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, ptr::null(), &mut set) },
            0
        );
        unsafe { libc::sigismember(&set, signal) == 1 }
    }

    fn set_disposition(signal: libc::c_int, handler: libc::sighandler_t) {
        // SAFETY: only ever run in the isolated child test process.
        let mut action: libc::sigaction = unsafe { mem::zeroed() };
        action.sa_sigaction = handler;
        assert_eq!(unsafe { libc::sigemptyset(&mut action.sa_mask) }, 0);
        assert_eq!(
            unsafe { libc::sigaction(signal, &action, ptr::null_mut()) },
            0
        );
    }

    extern "C" fn custom(_signal: libc::c_int) {}

    #[test]
    fn test_inherited_signal_state_is_reset() {
        if std::env::var(CHILD_MODE).as_deref() == Ok("1") {
            let ignored = [
                libc::SIGCHLD,
                libc::SIGHUP,
                libc::SIGINT,
                libc::SIGQUIT,
                libc::SIGTERM,
            ];
            for signal in ignored {
                set_disposition(signal, libc::SIG_IGN);
            }
            set_disposition(libc::SIGUSR1, (custom as *const ()).expose_provenance());
            set_disposition(libc::SIGPIPE, libc::SIG_IGN);
            // SAFETY: child-only mask change.
            unsafe {
                let mut set: libc::sigset_t = mem::zeroed();
                assert_eq!(libc::sigemptyset(&mut set), 0);
                for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGCHLD] {
                    assert_eq!(libc::sigaddset(&mut set, signal), 0);
                }
                assert_eq!(
                    libc::pthread_sigmask(libc::SIG_BLOCK, &set, ptr::null_mut()),
                    0
                );
            }

            reset_ignored_child_signal();
            assert_eq!(disposition(libc::SIGCHLD), libc::SIG_DFL);
            // The client keeps its caller's other state.
            assert_eq!(disposition(libc::SIGINT), libc::SIG_IGN);
            assert!(blocked(libc::SIGTERM));

            reset_for_daemon();
            for signal in ignored {
                assert_eq!(disposition(signal), libc::SIG_DFL, "signal {signal}");
            }
            for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGCHLD] {
                assert!(!blocked(signal), "signal {signal}");
            }
            assert_eq!(disposition(libc::SIGPIPE), libc::SIG_IGN);
            assert_eq!(
                disposition(libc::SIGUSR1),
                (custom as *const ()).expose_provenance()
            );
            return;
        }

        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "inherited_signals::tests::test_inherited_signal_state_is_reset",
                "--nocapture",
            ])
            .env(CHILD_MODE, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
