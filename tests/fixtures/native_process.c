/* Copyright 2026 WHP contributors */
/* SPDX-License-Identifier: Apache-2.0 */
#define _POSIX_C_SOURCE 200809L
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <unistd.h>

static int terminate_by_signal(int signo)
{
    struct rlimit limit;
    struct sigaction action = {0};
    sigset_t mask;

    if (getrlimit(RLIMIT_CORE, &limit) != 0) {
        return 70;
    }
    limit.rlim_cur = 0;
    action.sa_handler = SIG_DFL;
    if (setrlimit(RLIMIT_CORE, &limit) != 0 ||
        sigemptyset(&action.sa_mask) != 0 ||
        sigaction(signo, &action, NULL) != 0 ||
        sigemptyset(&mask) != 0 || sigaddset(&mask, signo) != 0 ||
        sigprocmask(SIG_UNBLOCK, &mask, NULL) != 0 || raise(signo) != 0) {
        return 70;
    }
    return 70; /* A successful default fatal signal must not return. */
}

int main(int argc, char **argv)
{
    const char *value = getenv("WHP_NATIVE_PROCESS_VALUE");
    if (argc != 4 || strcmp(argv[2], "-Werror=format-security") != 0 ||
        strcmp(argv[3], "two words") != 0 || value == NULL ||
        strcmp(value, "value with spaces") != 0 ||
        getenv("MAKEFLAGS") != NULL || getenv("MFLAGS") != NULL ||
        getenv("CARGO_MAKEFLAGS") != NULL ||
        access("native-process-marker", F_OK) != 0) {
        fputs("native process input mismatch\n", stderr);
        return 64;
    }
    if (strncmp(argv[1], "early-close-", sizeof("early-close-") - 1) == 0 &&
        close(STDIN_FILENO) != 0) {
        return 70;
    }
    if (fputs("native stdout\n", stdout) == EOF ||
        fputs("native stderr\n", stderr) == EOF ||
        fflush(stdout) == EOF || fflush(stderr) == EOF) {
        return 74;
    }
    if (strcmp(argv[1], "success") == 0 ||
        strcmp(argv[1], "early-close-success") == 0) {
        return 0;
    }
    if (strcmp(argv[1], "exit139") == 0 ||
        strcmp(argv[1], "early-close-failure") == 0) {
        return 139;
    }
    if (strcmp(argv[1], "segv") == 0 ||
        strcmp(argv[1], "early-close-segv") == 0) {
        return terminate_by_signal(SIGSEGV);
    }
    if (strcmp(argv[1], "bus") == 0) {
        return terminate_by_signal(SIGBUS);
    }
    return 64;
}
