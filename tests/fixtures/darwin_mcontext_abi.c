/* SPDX-License-Identifier: Apache-2.0 */
#define _DARWIN_C_SOURCE 1
#include <sys/ucontext.h>
#include <stddef.h>
#include <stdio.h>

#define FIELD(T, F) offsetof(T, F)
#define OUT(V) printf("%zu ", (size_t)(V))
#define LAYOUT(T) do { OUT(sizeof(T)); OUT(_Alignof(T)); } while (0)

int main(void)
{
    typedef struct __darwin_mcontext64 Mc;
    typedef __typeof__(((Mc *)0)->__es) Es;
    typedef __typeof__(((Mc *)0)->__ss) Ss;
    OUT(sizeof(mcontext_t));
    LAYOUT(ucontext_t);
    OUT(FIELD(ucontext_t, uc_mcsize));
    OUT(FIELD(ucontext_t, uc_mcontext));
    LAYOUT(Mc);
    OUT(FIELD(Mc, __es));
    OUT(FIELD(Mc, __ss));
#if defined(__arm64__)
    typedef __typeof__(((Mc *)0)->__ns) Ns;
    OUT(FIELD(Mc, __ns));
    LAYOUT(Es);
    OUT(FIELD(Es, __esr));
    LAYOUT(Ss);
    OUT(FIELD(Ss, __x));
#if __DARWIN_OPAQUE_ARM_THREAD_STATE64
    OUT(FIELD(Ss, __opaque_fp));
    OUT(FIELD(Ss, __opaque_lr));
    OUT(FIELD(Ss, __opaque_sp));
    OUT(FIELD(Ss, __opaque_pc));
#else
    OUT(FIELD(Ss, __fp));
    OUT(FIELD(Ss, __lr));
    OUT(FIELD(Ss, __sp));
    OUT(FIELD(Ss, __pc));
#endif
    OUT(FIELD(Ss, __cpsr));
    LAYOUT(Ns);
    OUT(FIELD(Ns, __fpsr));
    OUT(FIELD(Ns, __fpcr));
#elif defined(__x86_64__)
    typedef __typeof__(((Mc *)0)->__fs) Fs;
    OUT(FIELD(Mc, __fs));
    LAYOUT(Es);
    OUT(FIELD(Es, __err));
    LAYOUT(Ss);
    OUT(FIELD(Ss, __rip));
    OUT(FIELD(Ss, __rsp));
    OUT(FIELD(Ss, __rflags));
    LAYOUT(Fs);
    OUT(FIELD(Fs, __fpu_mxcsr));
#else
#error Unsupported macOS architecture
#endif
    putchar('\n');
    return 0;
}
