/* Copyright 2026 WHP contributors */
/* SPDX-License-Identifier: Apache-2.0 */

#import <Foundation/Foundation.h>
#include <stdint.h>
#include <stddef.h>

/* ABI: thermal 0 = unknown, 1 = nominal, 2 = fair, 3 = serious,
 * 4 = critical. Return 1 for a completed snapshot, 0 otherwise.
 * This runs in the parent after a failed launch, never in a signal handler
 * or a post-fork child. No Objective-C object crosses the ABI. */
int sccache_macos_host_resources(uint64_t *physical_bytes,
                                 uint64_t *active_cpus,
                                 int *thermal)
{
    if (physical_bytes == NULL || active_cpus == NULL || thermal == NULL) {
        return 0;
    }

    @autoreleasepool {
        @try {
            NSProcessInfo *info = [NSProcessInfo processInfo];
            if (info == nil) {
                return 0;
            }
            uint64_t memory = info.physicalMemory;
            uint64_t cpus = (uint64_t)info.activeProcessorCount;
            int state = 0;
            if (@available(macOS 10.10.3, *)) {
                switch (info.thermalState) {
                case NSProcessInfoThermalStateNominal: state = 1; break;
                case NSProcessInfoThermalStateFair: state = 2; break;
                case NSProcessInfoThermalStateSerious: state = 3; break;
                case NSProcessInfoThermalStateCritical: state = 4; break;
                default: break;
                }
            }
            *physical_bytes = memory;
            *active_cpus = cpus;
            *thermal = state;
            return 1;
        } @catch (NSException *exception) {
            (void)exception;
            return 0;
        }
    }
}
