#[cfg(not(target_os = "macos"))]
use std::{net::TcpListener, process::Command};

#[cfg(not(target_os = "macos"))]
use serial_test::serial;

#[test]
#[serial]
// test fails intermittently on macos:
// https://github.com/mozilla/sccache/issues/234
#[cfg(not(target_os = "macos"))]
fn test_server_port_in_use() {
    // Bind an arbitrary free port.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let sccache = env!("CARGO_BIN_EXE_sccache");
    let output = Command::new(sccache)
        .arg("--start-server")
        .env(
            "SCCACHE_SERVER_PORT",
            listener.local_addr().unwrap().port().to_string(),
        )
        .env_remove("SCCACHE_SERVER_UDS")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let s = String::from_utf8_lossy(&output.stderr);
    const MSG: &str = "Server startup failed:";
    assert!(
        s.contains(MSG),
        "Output did not contain '{}':\n========\n{}\n========",
        MSG,
        s
    );
}

#[test]
#[serial_test::serial]
#[cfg(unix)]
fn test_server_starts_when_parent_ignores_sigchld() {
    use std::os::unix::process::CommandExt;

    let tmp = tempfile::tempdir().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
        .to_string();
    let sccache = env!("CARGO_BIN_EXE_sccache");
    let run = |arg: &str, ignore_signals: bool| {
        let mut command = std::process::Command::new(sccache);
        command
            .arg(arg)
            .env("SCCACHE_SERVER_PORT", &port)
            .env("SCCACHE_DIR", tmp.path().join("cache"))
            .env("SCCACHE_CONF", tmp.path().join("missing.toml"))
            .env_remove("SCCACHE_SERVER_UDS")
            .env_remove("SCCACHE_NO_DAEMON");
        if ignore_signals {
            // SAFETY: signal() is async-signal-safe and only changes the child.
            unsafe {
                command.pre_exec(|| {
                    for signal in [libc::SIGCHLD, libc::SIGTERM, libc::SIGINT] {
                        libc::signal(signal, libc::SIG_IGN);
                    }
                    Ok(())
                });
            }
        }
        command.output().unwrap()
    };
    let started = run("--start-server", true);
    // The server must also be able to wait for the compilers it runs.
    let compiled = which::which("cc").ok().map(|cc| {
        std::fs::write(tmp.path().join("a.c"), "int main(void) { return 0; }\n").unwrap();
        std::process::Command::new(sccache)
            .arg(cc)
            .args(["-c", "a.c", "-o", "a.o"])
            .current_dir(tmp.path())
            .env("SCCACHE_SERVER_PORT", &port)
            .env("SCCACHE_DIR", tmp.path().join("cache"))
            .env("SCCACHE_CONF", tmp.path().join("missing.toml"))
            .env_remove("SCCACHE_SERVER_UDS")
            .env_remove("SCCACHE_CLIENT_SIDE")
            .output()
            .unwrap()
    });
    let stopped = run("--stop-server", false);
    assert!(
        started.status.success() && started.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&started.stderr)
    );
    match compiled {
        Some(compiled) => assert!(
            compiled.status.success() && tmp.path().join("a.o").exists(),
            "{}",
            String::from_utf8_lossy(&compiled.stderr)
        ),
        None => eprintln!("skipping the compile check: no cc on PATH"),
    }
    assert!(
        stopped.status.success(),
        "{}",
        String::from_utf8_lossy(&stopped.stderr)
    );
}

#[test]
fn test_invalid_server_port_is_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    for value in ["notaport", "0", "70000"] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_sccache"))
            .arg("--show-stats")
            .env("SCCACHE_SERVER_PORT", value)
            .env("SCCACHE_DIR", tmp.path().join("cache"))
            .env("SCCACHE_CONF", tmp.path().join("missing.toml"))
            .env_remove("SCCACHE_SERVER_UDS")
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{value}: {stderr}");
        assert!(
            stderr.contains("SCCACHE_SERVER_PORT must be a port number from 1 to 65535"),
            "{value}: {stderr}"
        );
    }
}

#[test]
#[serial_test::serial]
#[cfg(unix)]
fn test_empty_error_log_does_not_stop_the_server() {
    let tmp = tempfile::tempdir().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
        .to_string();
    let run = |arg: &str| {
        std::process::Command::new(env!("CARGO_BIN_EXE_sccache"))
            .arg(arg)
            .env("SCCACHE_SERVER_PORT", &port)
            .env("SCCACHE_ERROR_LOG", "")
            .env("SCCACHE_DIR", tmp.path().join("cache"))
            .env("SCCACHE_CONF", tmp.path().join("missing.toml"))
            .env_remove("SCCACHE_SERVER_UDS")
            .env_remove("SCCACHE_NO_DAEMON")
            .output()
            .unwrap()
    };
    let started = run("--start-server");
    let stopped = run("--stop-server");
    assert!(
        started.status.success(),
        "{}",
        String::from_utf8_lossy(&started.stderr)
    );
    assert!(stopped.status.success());
}
