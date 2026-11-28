// Copyright 2026 WHP contributors
// SPDX-License-Identifier: Apache-2.0

//! Darwin signal-frame metadata. Machine-state storage is not a decoded
//! register view, particularly for authenticated ARM64e pointer fields.

use std::mem::size_of;
use std::ptr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ContextShape {
    Missing,
    Misaligned,
    Short,
    Base,
    Extended,
}

fn classify(machine: libc::mcontext_t, length: usize) -> ContextShape {
    if machine.is_null() {
        ContextShape::Missing
    } else if length < size_of::<libc::__darwin_mcontext64>() {
        ContextShape::Short
    } else if length > size_of::<libc::__darwin_mcontext64>() {
        // Intel can deliver extended contexts with a different layout.
        // Do not assume that the base structure is a valid prefix.
        ContextShape::Extended
    } else if !machine.is_aligned() {
        ContextShape::Misaligned
    } else {
        ContextShape::Base
    }
}

/// Only inspect the metadata supplied by the Darwin signal callback.
/// No memory at uc_mcontext is read, and no signal frame is modified.
///
/// # Safety
/// A non-null aligned context must point to a live ucontext_t supplied
/// by the OS, with initialized uc_mcsize and uc_mcontext fields. Null
/// and misaligned pointers are handled without dereferencing.
pub(crate) unsafe fn describe(context: *mut libc::c_void) -> &'static [u8] {
    let context = context.cast::<libc::ucontext_t>();
    let shape = if context.is_null() {
        ContextShape::Missing
    } else if !context.is_aligned() {
        ContextShape::Misaligned
    } else {
        // SAFETY: the caller supplies initialized native context metadata.
        // Raw field reads avoid creating a reference to the whole signal frame.
        let length = unsafe { ptr::addr_of!((*context).uc_mcsize).read() };
        let machine = unsafe { ptr::addr_of!((*context).uc_mcontext).read() };
        classify(machine, length)
    };

    match shape {
        ContextShape::Missing => b"sccache: machine context: missing\n",
        ContextShape::Misaligned => b"sccache: machine context: misaligned\n",
        ContextShape::Short => b"sccache: machine context: undersized\n",
        ContextShape::Base => b"sccache: machine context: base-sized (registers not decoded)\n",
        ContextShape::Extended => b"sccache: machine context: extended (registers not decoded)\n",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{self, align_of, offset_of};
    use std::process::Command;

    #[test]
    fn test_mcontext_shape_guards() {
        let mut machine: libc::__darwin_mcontext64 = unsafe { mem::zeroed() };
        let size = size_of::<libc::__darwin_mcontext64>();
        let machine = &mut machine as libc::mcontext_t;
        assert_eq!(classify(ptr::null_mut(), size), ContextShape::Missing);
        assert_eq!(classify(machine, size - 1), ContextShape::Short);
        assert_eq!(classify(machine, size), ContextShape::Base);
        assert_eq!(classify(machine, size + 16), ContextShape::Extended);
        assert_eq!(
            classify(machine.cast::<u8>().wrapping_add(1).cast(), size),
            ContextShape::Misaligned
        );

        let mut context: libc::ucontext_t = unsafe { mem::zeroed() };
        context.uc_mcontext = machine;
        context.uc_mcsize = size;
        // SAFETY: test storage is live and initialized for each field read.
        unsafe {
            assert_eq!(describe(ptr::null_mut()), b"sccache: machine context: missing\n");
            assert!(describe((&mut context as *mut libc::ucontext_t).cast())
                .starts_with(b"sccache: machine context: base-sized"));
            context.uc_mcsize = size - 1;
            assert_eq!(
                describe((&mut context as *mut libc::ucontext_t).cast()),
                b"sccache: machine context: undersized\n"
            );
        }
    }

    fn rust_layout() -> Vec<usize> {
        use libc::{__darwin_mcontext64 as Mc, ucontext_t as Uc};
        let mut layout = vec![
            size_of::<libc::mcontext_t>(),
            size_of::<Uc>(), align_of::<Uc>(),
            offset_of!(Uc, uc_mcsize), offset_of!(Uc, uc_mcontext),
            size_of::<Mc>(), align_of::<Mc>(),
            offset_of!(Mc, __es), offset_of!(Mc, __ss),
        ];
        #[cfg(target_arch = "aarch64")]
        {
            use libc::{
                __darwin_arm_exception_state64 as Es,
                __darwin_arm_thread_state64 as Ss,
                __darwin_arm_neon_state64 as Ns,
            };
            layout.extend([
                offset_of!(Mc, __ns),
                size_of::<Es>(), align_of::<Es>(), offset_of!(Es, __esr),
                size_of::<Ss>(), align_of::<Ss>(), offset_of!(Ss, __x),
                offset_of!(Ss, __fp), offset_of!(Ss, __lr),
                offset_of!(Ss, __sp), offset_of!(Ss, __pc),
                offset_of!(Ss, __cpsr),
                size_of::<Ns>(), align_of::<Ns>(),
                offset_of!(Ns, __fpsr), offset_of!(Ns, __fpcr),
            ]);
        }
        #[cfg(target_arch = "x86_64")]
        {
            use libc::{
                __darwin_x86_exception_state64 as Es,
                __darwin_x86_thread_state64 as Ss,
                __darwin_x86_float_state64 as Fs,
            };
            layout.extend([
                offset_of!(Mc, __fs),
                size_of::<Es>(), align_of::<Es>(), offset_of!(Es, __err),
                size_of::<Ss>(), align_of::<Ss>(), offset_of!(Ss, __rip),
                offset_of!(Ss, __rsp), offset_of!(Ss, __rflags),
                size_of::<Fs>(), align_of::<Fs>(), offset_of!(Fs, __fpu_mxcsr),
            ]);
        }
        layout
    }

    #[test]
    fn test_mcontext_matches_macos_sdk() {
        let directory = tempfile::tempdir().unwrap();
        let program = directory.path().join("mcontext-abi");
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/darwin_mcontext_abi.c");
        // ARM64 additionally checks Apple's opaque pointer-field mode.
        #[cfg(target_arch = "aarch64")]
        let modes: &[&[&str]] = &[&[], &["-D__DARWIN_OPAQUE_ARM_THREAD_STATE64=1"]];
        #[cfg(target_arch = "x86_64")]
        let modes: &[&[&str]] = &[&[]];
        for mode in modes {
            let compile = Command::new("xcrun")
                .args(["--sdk", "macosx", "clang", "-std=c11", "-Wall", "-Werror"])
                .args(*mode)
                .arg(&source)
                .arg("-o")
                .arg(&program)
                .output()
                .unwrap();
            assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
            let output = Command::new(&program).output().unwrap();
            assert!(output.status.success());
            let native: Vec<usize> = std::str::from_utf8(&output.stdout)
                .unwrap()
                .split_whitespace()
                .map(|field| field.parse().unwrap())
                .collect();
            assert_eq!(native, rust_layout(), "SDK machine-context layout mismatch");
        }
    }
}
