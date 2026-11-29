// Copyright 2026 WHP contributors
// SPDX-License-Identifier: Apache-2.0

fn main() {
    println!("cargo:rerun-if-changed=src/compiler/native/warning_options.c");
    println!("cargo:rerun-if-changed=src/cache/native/time_macros.c");
    let mut native = cc::Build::new();
    native
        .file("src/compiler/native/warning_options.c")
        .file("src/cache/native/time_macros.c")
        .std("c11");
    if std::env::var("CARGO_CFG_TARGET_FAMILY")
        .is_ok_and(|families| families.split(',').any(|family| family == "unix"))
    {
        println!("cargo:rerun-if-changed=src/native/launch.c");
        native.file("src/native/launch.c");
    }
    native.compile("sccache_native");
}
