// Copyright 2026 WHP contributors
// SPDX-License-Identifier: Apache-2.0

//! Best-effort Foundation resource context for native launch errors.

use std::ffi::c_int;

unsafe extern "C" {
    fn sccache_macos_host_resources(
        physical_bytes: *mut u64,
        active_cpus: *mut u64,
        thermal: *mut c_int,
    ) -> c_int;
}

#[derive(Debug, Default)]
struct HostResources {
    physical_bytes: u64,
    active_cpus: u64,
    thermal: c_int,
}

impl HostResources {
    fn snapshot() -> Option<Self> {
        let mut result = Self::default();
        // SAFETY: distinct, initialized scalar fields remain writable for
        // the whole call. The bridge retains no pointers and catches
        // Objective-C exceptions before returning.
        let status = unsafe {
            sccache_macos_host_resources(
                &mut result.physical_bytes,
                &mut result.active_cpus,
                &mut result.thermal,
            )
        };
        (status == 1).then_some(result)
    }

    fn thermal_name(&self) -> &'static str {
        match self.thermal {
            1 => "nominal",
            2 => "fair",
            3 => "serious",
            4 => "critical",
            _ => "unknown",
        }
    }
}

pub(crate) fn resource_context() -> Option<String> {
    let snapshot = HostResources::snapshot()?;
    Some(format!(
        "macOS host context (not a cause): installed physical memory={} bytes, active logical CPUs={}, thermal state={}",
        snapshot.physical_bytes,
        snapshot.active_cpus,
        snapshot.thermal_name(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_macos_host_resource_snapshot() {
        let snapshot = HostResources::snapshot().expect("Foundation resource snapshot");
        assert!(snapshot.physical_bytes > 0);
        assert!(snapshot.active_cpus > 0);
        assert!((0..=4).contains(&snapshot.thermal));
        let context = resource_context().unwrap();
        assert!(context.contains("installed physical memory="));
        assert!(context.contains("not a cause"));
    }

    #[test]
    fn test_macos_host_resource_null_output() {
        let mut memory = 42;
        let mut cpus = 42;
        // SAFETY: the bridge explicitly rejects null output pointers before
        // touching any other output.
        let status = unsafe {
            sccache_macos_host_resources(&mut memory, &mut cpus, std::ptr::null_mut())
        };
        assert_eq!(status, 0);
        assert_eq!((memory, cpus), (42, 42));
    }

    #[test]
    fn test_macos_host_resource_thermal_labels() {
        for (thermal, expected) in [
            (-1, "unknown"),
            (0, "unknown"),
            (1, "nominal"),
            (2, "fair"),
            (3, "serious"),
            (4, "critical"),
            (5, "unknown"),
        ] {
            assert_eq!(
                HostResources {
                    thermal,
                    ..Default::default()
                }
                .thermal_name(),
                expected
            );
        }
    }
}
