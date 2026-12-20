//! Direct compiler bypass must not depend on a cache server or configuration.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::process::Command;

#[test]
fn bypass_preserves_arguments_environment_and_exit() {
    let tmp = tempfile::tempdir().unwrap();
    let driver = tmp.path().join("driver");
    fs::write(
        &driver,
        "#!/bin/sh\nprintf '%s\\n' \"${0##*/}\" \"$@\" \"$BYPASS_TEST_ENV\" \"$PWD\"\nprintf 'compiler diagnostic\\n' >&2\nexit 23\n",
    )
    .unwrap();
    fs::set_permissions(&driver, fs::Permissions::from_mode(0o700)).unwrap();
    let compiler = tmp.path().join("i386-none-elf-gcc");
    symlink(&driver, &compiler).unwrap();
    let config = tmp.path().join("invalid.toml");
    fs::write(&config, "[invalid").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_sccache"))
        .arg(&compiler)
        .args(["-m16", "-g0", "-fno-unwind-tables", "file with spaces.c"])
        .current_dir(tmp.path())
        .env("SCCACHE_CONF", &config)
        .env("SCCACHE_BYPASS", "1")
        .env("BYPASS_TEST_ENV", "preserved")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(23));
    let stdout = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<_> = stdout.lines().collect();
    assert_eq!(
        &lines[..6],
        ["i386-none-elf-gcc", "-m16", "-g0", "-fno-unwind-tables",
         "file with spaces.c", "preserved"]
    );
    assert_eq!(
        std::path::Path::new(lines[6]).canonicalize().unwrap(),
        tmp.path().canonicalize().unwrap()
    );
    assert_eq!(output.stderr, b"compiler diagnostic\n");

    // A non-enabled bypass does not silently ignore invalid configuration.
    let normal = Command::new(env!("CARGO_BIN_EXE_sccache"))
        .arg(&compiler)
        .arg("-m16")
        .env("SCCACHE_CONF", &config)
        .env("SCCACHE_BYPASS", "0")
        .output()
        .unwrap();
    assert!(!normal.status.success());
    assert!(normal.stdout.is_empty());
}

#[test]
fn bypass_preserves_compiler_signal() {
    let tmp = tempfile::tempdir().unwrap();
    let compiler = tmp.path().join("compiler");
    fs::write(&compiler, "#!/bin/sh\nulimit -c 0\nkill -s SEGV $$\n").unwrap();
    fs::set_permissions(&compiler, fs::Permissions::from_mode(0o700)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_sccache"))
        .arg(&compiler)
        .arg("-c")
        .env("SCCACHE_BYPASS", "1")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(128 + libc::SIGSEGV));
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        format!("sccache: compiler terminated by signal {} (SIGSEGV)\n", libc::SIGSEGV)
    );
}

#[test]
fn bypass_names_a_missing_compiler() {
    let output = Command::new(env!("CARGO_BIN_EXE_sccache"))
        .args(["/nonexistent/whp-test-cc", "-c", "a.c"])
        .env("SCCACHE_BYPASS", "1")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("cannot find compiler /nonexistent/whp-test-cc"),
        "{stderr}"
    );
}

#[test]
fn bypass_waits_for_compiler_when_parent_ignores_sigchld() {
    use std::os::unix::process::CommandExt;

    let tmp = tempfile::tempdir().unwrap();
    let compiler = tmp.path().join("compiler");
    fs::write(&compiler, "#!/bin/sh\nexit 23\n").unwrap();
    fs::set_permissions(&compiler, fs::Permissions::from_mode(0o700)).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_sccache"));
    command.arg(&compiler).arg("-c").env("SCCACHE_BYPASS", "1");
    // SAFETY: signal() is async-signal-safe and only changes the child.
    unsafe {
        command.pre_exec(|| {
            libc::signal(libc::SIGCHLD, libc::SIG_IGN);
            Ok(())
        });
    }
    let output = command.output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(23),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
}

#[test]
fn pch_producer_bypass_is_opt_in_and_preserves_consumers() {
    let tmp = tempfile::tempdir().unwrap();
    let compiler = tmp.path().join("clang++");
    fs::write(&compiler, "#!/bin/sh\nprintf '%s\\n' \"$@\"\nexit 23\n").unwrap();
    fs::set_permissions(&compiler, fs::Permissions::from_mode(0o700)).unwrap();
    let config = tmp.path().join("invalid.toml");
    fs::write(&config, "[invalid").unwrap();

    let run = |args: &[&str], enabled: &str| {
        Command::new(env!("CARGO_BIN_EXE_sccache"))
            .arg(&compiler)
            .args(args)
            .env("SCCACHE_CONF", &config)
            .env("SCCACHE_BYPASS", "0")
            .env("SCCACHE_PCH_PRODUCER_BYPASS", enabled)
            .output()
            .unwrap()
    };
    for args in [
        &["-x", "c++-header", "-c", "header with spaces.hxx"][..],
        &["-Xclang", "-emit-pch", "-c", "cmake_pch.hxx.cxx"][..],
    ] {
        let output = run(args, "1");
        assert_eq!(output.status.code(), Some(23));
        assert_eq!(String::from_utf8(output.stdout).unwrap(), args.join("\n") + "\n");
        assert!(run(args, "0").stdout.is_empty());
    }
    for args in [
        &["-include-pch", "header.pch", "-c", "user.cc"][..],
        &["-Xclang", "-include-pch", "-Xclang", "header.pch", "-c", "user.cc"][..],
        &["-c", "user.cc"][..],
        &["--", "-Xclang", "-emit-pch"][..],
    ] {
        let output = run(args, "1");
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }
}
