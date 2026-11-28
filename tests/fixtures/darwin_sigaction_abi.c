/* SPDX-License-Identifier: Apache-2.0 */
#define _DARWIN_C_SOURCE 1
#include <signal.h>
#include <stddef.h>
#include <stdio.h>

int main(void)
{
    printf("%zu %zu %zu %zu %zu %zu %u %u %u\n",
           sizeof(struct sigaction), _Alignof(struct sigaction),
           offsetof(struct sigaction, sa_sigaction),
           offsetof(struct sigaction, sa_mask),
           offsetof(struct sigaction, sa_flags), sizeof(sigset_t),
           (unsigned)SA_SIGINFO, (unsigned)SA_ONSTACK,
           (unsigned)SA_RESTART);
    return 0;
}
