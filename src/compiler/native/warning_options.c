/* Copyright 2026 WHP contributors */
/* SPDX-License-Identifier: Apache-2.0 */

#include <stddef.h>
#include <string.h>

/* Stable integer ABI shared with compiler/warnings.rs. */
enum warning_option {
    WARNING_NONE = 0,
    WARNING_PROMOTE = 1,
    WARNING_DEMOTE = 2,
    WARNING_ENABLE = 3,
    WARNING_DISABLE = 4,
    WARNING_SUPPRESS_ALL = 5,
    WARNING_TOOL_FORWARDING = 6
};

/* Only ASCII syntax is examined; the suffix remains opaque. */
int sccache_warning_classify(const unsigned char *arg, size_t len)
{
    if (arg == NULL || len == 0) {
        return WARNING_NONE;
    }

#define EXACT(s) (len == sizeof(s) - 1 && memcmp(arg, s, sizeof(s) - 1) == 0)
#define PREFIX(s) (len >= sizeof(s) - 1 && memcmp(arg, s, sizeof(s) - 1) == 0)

    if (EXACT("-w")) {
        return WARNING_SUPPRESS_ALL;
    }
    if (EXACT("-Werror") || EXACT("-pedantic-errors")) {
        return WARNING_PROMOTE;
    }
    if (EXACT("-Wno-error")) {
        return WARNING_DEMOTE;
    }
    if (EXACT("-pedantic")) {
        return WARNING_ENABLE;
    }
    if (PREFIX("-Wa,") || PREFIX("-Wl,") || PREFIX("-Wp,")) {
        return WARNING_TOOL_FORWARDING;
    }
    if (PREFIX("-Werror=")) {
        return WARNING_PROMOTE;
    }
    if (PREFIX("-Wno-error=")) {
        return WARNING_DEMOTE;
    }
    if (PREFIX("-Wno-")) {
        return WARNING_DISABLE;
    }
    if (PREFIX("-W")) {
        return WARNING_ENABLE;
    }
    return WARNING_NONE;

#undef PREFIX
#undef EXACT
}
