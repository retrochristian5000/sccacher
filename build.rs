// Copyright 2026 WHP contributors
// SPDX-License-Identifier: Apache-2.0

fn main() {
    println!("cargo:rerun-if-changed=src/compiler/native/warning_options.c");
    cc::Build::new()
        .file("src/compiler/native/warning_options.c")
        .std("c11")
        .compile("sccache_warning_options");
}
