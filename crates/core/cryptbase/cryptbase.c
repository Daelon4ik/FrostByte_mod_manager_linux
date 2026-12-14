/*
 * CryptBase.dll proxy that disables Frostbite's `.toc` signature check.
 *
 * Built by crates/core/build.rs with mingw-w64 and embedded into
 * modmgr-core, which drops it next to the game executable (see
 * crates/core/src/proton.rs for why and how it is loaded under Proton).
 *
 * The game rejects a mod layer because every rewritten `.toc` carries a
 * blank signature, and it verifies those through
 * `BCryptVerifySignature`. On load this DLL:
 *   1. loads the real %WinDir%\System32\CryptBase.dll and forwards its
 *      eleven exports to it, so everything that imports cryptbase still
 *      works;
 *   2. patches the start of `BCryptVerifySignature` in
 *      %WinDir%\System32\bcrypt.dll to `xor eax, eax; ret`, i.e. every
 *      signature verifies (STATUS_SUCCESS).
 *
 * Same effect as Frosty's ThirdParty/CryptBase.dll, written from scratch.
 */

#include <windows.h>

/* Marker modmgr-core looks for to tell its own DLL from someone else's. */
__attribute__((used)) static const char modmgr_marker[] = "modmgr-cryptbase-v1";

#define FORWARDS(X) \
    X(001) X(002) X(003) X(004) X(005) X(028) X(029) X(034) X(036) X(040) X(041)

/* One pointer per export, filled in DllMain from the real DLL. */
#define DECLARE_REAL(n) void *real_SystemFunction##n;
FORWARDS(DECLARE_REAL)

/*
 * Each export is a bare `jmp` through its pointer: registers and stack are
 * left exactly as the caller set them, so the real function sees the
 * original call whatever its signature. Exported by name via cryptbase.def.
 */
#define DEFINE_STUB(n)                                   \
    __asm__(".globl SystemFunction" #n "\n"              \
            "SystemFunction" #n ":\n"                    \
            "    jmp *real_SystemFunction" #n "(%rip)\n");
FORWARDS(DEFINE_STUB)

static HMODULE load_system_dll(const char *name)
{
    char path[MAX_PATH];
    UINT len = GetSystemDirectoryA(path, MAX_PATH);
    if (len == 0 || len + 1 + lstrlenA(name) >= MAX_PATH)
        return NULL;
    path[len] = '\\';
    lstrcpyA(path + len + 1, name);
    return LoadLibraryA(path);
}

static BOOL forward_to_real_cryptbase(void)
{
    HMODULE real = load_system_dll("cryptbase.dll");
    if (!real)
        return FALSE;
#define RESOLVE(n)                                                         \
    real_SystemFunction##n = (void *)GetProcAddress(real, "SystemFunction" #n); \
    if (!real_SystemFunction##n)                                           \
        return FALSE;
    FORWARDS(RESOLVE)
#undef RESOLVE
    return TRUE;
}

static BOOL disable_signature_check(void)
{
    static const unsigned char always_ok[] = {
        0x31, 0xC0, /* xor eax, eax  -> STATUS_SUCCESS */
        0xC3,       /* ret */
    };
    HMODULE bcrypt = load_system_dll("bcrypt.dll");
    if (!bcrypt)
        return FALSE;
    unsigned char *fn = (unsigned char *)GetProcAddress(bcrypt, "BCryptVerifySignature");
    if (!fn)
        return FALSE;
    DWORD old;
    if (!VirtualProtect(fn, sizeof always_ok, PAGE_EXECUTE_READWRITE, &old))
        return FALSE;
    for (size_t i = 0; i < sizeof always_ok; i++)
        fn[i] = always_ok[i];
    VirtualProtect(fn, sizeof always_ok, old, &old);
    FlushInstructionCache(GetCurrentProcess(), fn, sizeof always_ok);
    return TRUE;
}

BOOL WINAPI DllMain(HINSTANCE instance, DWORD reason, LPVOID reserved)
{
    (void)reserved;
    if (reason == DLL_PROCESS_ATTACH) {
        DisableThreadLibraryCalls(instance);
        /* Without the real exports the process can't work: fail the load. */
        if (!forward_to_real_cryptbase())
            return FALSE;
        /* Without the patch the game merely rejects modded files. */
        disable_signature_check();
    }
    return TRUE;
}
