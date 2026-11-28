//! Regression coverage for direct LLD invocations.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::process::Command;

#[test]
fn test_lld_passthrough_preserves_invocation() {
    let tempdir = tempfile::tempdir().unwrap();
    let driver = tempdir.path().join("driver");
    fs::write(
        &driver,
        "#!/bin/sh\nprintf '%s\\n' \"${0##*/}\" \"$1\" \"$2\" \"$LLD_TEST_ENV\"\nprintf '%s\\n' 'linker diagnostic' >&2\nexit 23\n",
    )
    .unwrap();
    fs::set_permissions(&driver, fs::Permissions::from_mode(0o700)).unwrap();
    let linker = tempdir.path().join("ld64.lld");
    symlink(&driver, &linker).unwrap();

    // A malformed cache configuration must not prevent direct linker execution.
    let config = tempdir.path().join("config.toml");
    fs::write(&config, "[invalid").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_sccache"))
        .arg(&linker)
        .arg("@link.rsp")
        .arg("file with spaces.o")
        .current_dir(tempdir.path())
        .env("SCCACHE_CONF", config)
        .env("LLD_TEST_ENV", "preserved")
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(23));
    assert_eq!(
        output.stdout,
        b"ld64.lld\n@link.rsp\nfile with spaces.o\npreserved\n"
    );
    assert_eq!(output.stderr, b"linker diagnostic\n");
}

#[test]
fn test_lld_passthrough_preserves_native_signal() {
    let tempdir = tempfile::tempdir().unwrap();
    let linker = tempdir.path().join("ld64.lld");
    for (name, signal) in [("SEGV", libc::SIGSEGV), ("BUS", libc::SIGBUS)] {
        fs::write(&linker, format!("#!/bin/sh\nulimit -c 0\nkill -s {name} $$\n")).unwrap();
        fs::set_permissions(&linker, fs::Permissions::from_mode(0o700)).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_sccache"))
            .arg(&linker).current_dir(tempdir.path()).output().unwrap();
        assert_eq!(output.status.code(), Some(128 + signal));
        assert_eq!(String::from_utf8(output.stderr).unwrap(),
                   format!("sccache: linker terminated by signal {signal} (SIG{name})\n"));
    }
}
