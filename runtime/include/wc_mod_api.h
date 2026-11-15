// code mod api
// mods export wc_mod_init

#ifndef WC_MOD_API_H
#define WC_MOD_API_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define WC_MOD_API_VERSION 1

#if defined(_WIN32)
#define WC_MOD_EXPORT __declspec(dllexport)
#else
#define WC_MOD_EXPORT __attribute__((visibility("default")))
#endif

// opaque
typedef struct WcCpu WcCpu;

typedef struct WcHookCall {
    uint32_t target;
    uint32_t lr;
    uint32_t sp;
    uint32_t args[8]; // r3-r10
} WcHookCall;

// pre: 0 skips the original
typedef int (*WcHookFn)(WcCpu* cpu, const WcHookCall* call, void* user);

enum {
    WC_HOOK_PRE = 0,
    WC_HOOK_POST = 1,
};

typedef struct WcModApi {
    uint32_t version;
    uint32_t size; // sizeof(WcModApi)

    // 0 = rejected
    uint32_t (*hook_add)(uint32_t address, int kind, WcHookFn fn, void* user, int32_t priority);
    int (*hook_remove)(uint32_t id);
    void (*call_original)(uint32_t address, WcCpu* cpu);

    uint32_t (*gpr_get)(WcCpu* cpu, int index);
    void (*gpr_set)(WcCpu* cpu, int index, uint32_t value);
    double (*fpr_get)(WcCpu* cpu, int index);
    void (*fpr_set)(WcCpu* cpu, int index, double value);

    // guest memory, 0 = unmapped
    int (*read8)(uint32_t address, uint8_t* out);
    int (*read16)(uint32_t address, uint16_t* out);
    int (*read32)(uint32_t address, uint32_t* out);
    int (*readf32)(uint32_t address, float* out);
    int (*write8)(uint32_t address, uint8_t value);
    int (*write16)(uint32_t address, uint16_t value);
    int (*write32)(uint32_t address, uint32_t value);
    int (*writef32)(uint32_t address, float value);

    void (*log)(const char* mod_id, const char* message);
} WcModApi;

typedef struct WcModInfo {
    const char* id;
    const char* version;
    const char* root; // utf-8
    const char* game_id;
} WcModInfo;

// 0 = ok
typedef int (*WcModInitFn)(const WcModApi* api, const WcModInfo* info);

#ifdef __cplusplus
}
#endif

#endif
