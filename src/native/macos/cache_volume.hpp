// Copyright 2026 WHP contributors
// SPDX-License-Identifier: Apache-2.0
#pragma once

#include <cstdint>
#include <filesystem>
#include <limits>
#include <optional>
#include <system_error>

namespace sccache {
#if defined(__APPLE__)
__attribute__((availability(macos, introduced = 10.15)))
#endif
inline std::optional<std::uint64_t> available_bytes(const char *path) noexcept {
    if (!path || !*path) {
        return std::nullopt;
    }
    try {
        std::error_code error;
        const auto space = std::filesystem::space(std::filesystem::path(path), error);
        if (error || space.available == std::numeric_limits<std::uintmax_t>::max() ||
            space.available > std::numeric_limits<std::uint64_t>::max()) {
            return std::nullopt;
        }
        return static_cast<std::uint64_t>(space.available);
    } catch (...) {
        return std::nullopt;
    }
}
} // namespace sccache
