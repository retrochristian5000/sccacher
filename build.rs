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

    // Compile Objective-C only for a macOS target, not merely a macOS host.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=src/native/macos/host_resources.m");
        cc::Build::new()
            .file("src/native/macos/host_resources.m")
            .std("c11")
            .flag("-fobjc-arc")
            .flag("-fobjc-exceptions")
            .flag("-fobjc-arc-exceptions")
            .compile("sccache_macos");
        println!("cargo:rerun-if-changed=src/native/macos/cache_volume.mm");
        println!("cargo:rerun-if-changed=src/native/macos/cache_volume.hpp");
        cc::Build::new()
            .cpp(true)
            .file("src/native/macos/cache_volume.mm")
            .std("c++17")
            .flag("-fobjc-arc")
            .flag("-fobjc-exceptions")
            .flag("-fobjc-arc-exceptions")
            .flag("-fexceptions")
            .cpp_link_stdlib("c++")
            .compile("sccache_macos_cpp");
        println!("cargo:rustc-link-lib=framework=Foundation");
        println!("cargo:rustc-link-lib=objc");
    }
}
