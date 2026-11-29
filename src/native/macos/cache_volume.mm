// Copyright 2026 WHP contributors
// SPDX-License-Identifier: Apache-2.0

#import <Foundation/Foundation.h>
#include "cache_volume.hpp"

// Return a mask: 1 = filesystem availability, 2 = opportunistic capacity.
// Outputs are distinct, writable scalar pointers. Unavailable fields are
// left unchanged. Never execute this diagnostic in a child or signal handler.
extern "C" unsigned sccache_macos_cache_volume(const char *path,
                                                std::uint64_t *available,
                                                std::uint64_t *opportunistic) noexcept {
    if (!path || !*path || !available || !opportunistic) {
        return 0;
    }
    unsigned mask = 0;
    if (@available(macOS 10.15, *)) {
        if (const auto bytes = sccache::available_bytes(path)) {
            *available = *bytes;
            mask |= 1;
        }
    }
    try {
        std::optional<std::uint64_t> estimate;
        @try {
            @autoreleasepool {
                if (@available(macOS 10.13, *)) {
                    NSURL *url = [NSURL fileURLWithFileSystemRepresentation:path
                                                               isDirectory:YES
                                                              relativeToURL:nil];
                    id value = nil;
                    if ([url getResourceValue:&value
                                       forKey:NSURLVolumeAvailableCapacityForOpportunisticUsageKey
                                        error:nullptr] &&
                        [value isKindOfClass:[NSNumber class]]) {
                        const long long bytes = [(NSNumber *)value longLongValue];
                        if (bytes >= 0) {
                            estimate = static_cast<std::uint64_t>(bytes);
                        }
                    }
                }
            }
        } @catch (NSException *exception) {
            (void)exception;
            return mask;
        }
        if (estimate) {
            *opportunistic = *estimate;
            mask |= 2;
        }
    } catch (...) {
        // Keep the original disk error and any completed filesystem query.
    }
    return mask;
}
