/* SPDX-License-Identifier: Apache-2.0 */
#define _DARWIN_C_SOURCE 1
#include <signal.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

int main(void)
{
    siginfo_t info;
    memset(&info, 0, sizeof(info));
    info.si_signo = SIGUSR1;
    info.si_errno = 17;
    info.si_code = -19;
    info.si_pid = 123;
    info.si_uid = 456;
    info.si_status = 7;
    info.si_addr = NULL;
    /* Synthetic opaque value; never dereferenced or executed. */
    info.si_value.sival_ptr = (void *)(uintptr_t)0x1234;
    printf("%zu %zu %zu %zu %zu %zu %zu %zu %zu %zu %zu\n",
           sizeof(siginfo_t), _Alignof(siginfo_t),
           offsetof(siginfo_t, si_signo), offsetof(siginfo_t, si_errno),
           offsetof(siginfo_t, si_code), offsetof(siginfo_t, si_pid),
           offsetof(siginfo_t, si_uid), offsetof(siginfo_t, si_status),
           offsetof(siginfo_t, si_addr),
           sizeof(union sigval), _Alignof(union sigval));
    return fwrite(&info, sizeof(info), 1, stdout) == 1 ? 0 : 1;
}
