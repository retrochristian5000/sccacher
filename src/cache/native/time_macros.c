/* Copyright 2026 WHP contributors */
/* SPDX-License-Identifier: Apache-2.0 */

#include <stddef.h>
#include <string.h>

/* Stable mask ABI shared with TimeMacroFinder in util.rs. */
enum time_macro_mask {
    TIME_MACRO_DATE = 1u,
    TIME_MACRO_TIME = 2u,
    TIME_MACRO_TIMESTAMP = 4u,
    TIME_MACRO_ALL = 7u
};

/* Find literal substrings, including in comments and binary input. The caller
 * handles chunk boundaries. No allocation, mutation or retained pointers. */
unsigned int sccache_scan_time_macros(const unsigned char *data, size_t len,
                                      unsigned int found)
{
    const size_t minimum = sizeof("__DATE__") - 1;

    found &= TIME_MACRO_ALL;
    if (data == NULL) {
        return found;
    }
    while (len >= minimum && found != TIME_MACRO_ALL) {
        const unsigned char *candidate = memchr(data, '_', len - minimum + 1);
        if (candidate == NULL) {
            break;
        }
        len -= (size_t)(candidate - data);
        data = candidate;

        if (data[1] == '_') {
            if (data[2] == 'D' && !(found & TIME_MACRO_DATE) &&
                memcmp(data, "__DATE__", sizeof("__DATE__") - 1) == 0) {
                found |= TIME_MACRO_DATE;
            } else if (data[2] == 'T') {
                if (!(found & TIME_MACRO_TIME) &&
                    memcmp(data, "__TIME__", sizeof("__TIME__") - 1) == 0) {
                    found |= TIME_MACRO_TIME;
                }
                if (!(found & TIME_MACRO_TIMESTAMP) &&
                    len >= sizeof("__TIMESTAMP__") - 1 &&
                    memcmp(data, "__TIMESTAMP__", sizeof("__TIMESTAMP__") - 1) == 0) {
                    found |= TIME_MACRO_TIMESTAMP;
                }
            }
        }
        ++data;
        --len;
    }
    return found;
}
