/* Copyright 2026 WHP contributors */
/* SPDX-License-Identifier: Apache-2.0 */
#define _POSIX_C_SOURCE 200809L
#include <errno.h>
#include <unistd.h>

/* Stable diagnostic ABI; do not expose platform errno numbers as categories. */
int sccache_launch_error_class(int error)
{
    switch (error) {
    case E2BIG: return 1;
    case ENOENT: return 2;
    case EACCES: return 3;
    case ENOEXEC: return 4;
    case EAGAIN: return 5;
    case ENOMEM: return 6;
    case EMFILE:
    case ENFILE: return 7;
    default: return 0;
    }
}

/* Advisory limit only: the kernel may impose additional restrictions. */
long sccache_launch_arg_max(void)
{
    long limit = sysconf(_SC_ARG_MAX);
    return limit > 0 ? limit : 0;
}
