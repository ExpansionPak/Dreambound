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

typedef struct WcInput {
    uint16_t buttons; // wiimote core bits
    uint8_t present;
    uint8_t shake;
    uint8_t pointer;
    uint8_t pad;
    int16_t pointer_x; // c stick units x16
    int16_t pointer_y;
} WcInput;

// det mode, once per frame, inputs latched
typedef void (*WcFrameFn)(void* user);
// gamepad on a slot, buttons = PAD_BUTTON_* bits
typedef struct WcPad {
    int8_t stick_x;
    int8_t stick_y;
    int8_t substick_x;
    int8_t substick_y;
    uint8_t trigger_l;
    uint8_t trigger_r;
    uint16_t buttons;
} WcPad;
// pointer for a gamepad slot, x right y up, c stick units x16, 0 = no pointer
// dt seconds, det mode 1/60 once per frame
typedef int (*WcPointerFn)(int slot, const WcPad* pad, float dt, int16_t* x, int16_t* y, void* user);
// discord activity, null strings and 0 numbers keep the runtime's
typedef struct WcPresence {
    const char* details;
    const char* state;
    const char* large_image;
    const char* large_text;
    const char* small_image;
    const char* small_text;
    uint32_t party_size; // 0 = connected controllers
    uint32_t party_max;
    int64_t start; // unix seconds, 0 = game start
} WcPresence;

enum {
    WC_HOOK_PRE = 0,
    WC_HOOK_POST = 1,
};
// hook_add_ex flags
// off while a higher ranked mod hooks the same function, rechecked as hooks come and go
// rank: hook priority, then modlist order (later wins)
#define WC_HOOK_YIELD 1u

// WcModEntry flags
#define WC_MOD_ON 1u
// has a code library
#define WC_MOD_CODE 2u
// has disc files, can move game memory around
#define WC_MOD_FILES 4u
typedef struct WcModEntry {
    const char* id;
    const char* name;
    const char* version;
    const char* root; // utf-8
    uint32_t flags;
} WcModEntry;

struct WcModInfo;
// imgui subset for menu_add, 1 = clicked/changed
typedef struct WcUi {
    uint32_t size;
    void (*text)(const char* text);
    void (*text_dim)(const char* text);
    int (*button)(const char* label);
    int (*selectable)(const char* label, int selected);
    int (*checkbox)(const char* label, int* value);
    int (*slider_int)(const char* label, int* value, int min, int max);
    int (*slider_float)(const char* label, float* value, float min, float max);
    int (*input_text)(const char* label, char* buf, uint32_t size);
    void (*separator)(void);
    void (*same_line)(void);
    // end_list always, begin_menu only when open
    int (*begin_list)(const char* id, float width, float height);
    void (*end_list)(void);
    int (*begin_menu)(const char* label);
    void (*end_menu)(void);
    void (*push_id)(int id);
    void (*pop_id)(void);
} WcUi;
typedef void (*WcMenuFn)(const WcUi* ui, void* user);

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

    // check size before using these
    // init only, 0 = too late
    int (*deterministic_enable)(void);
    uint32_t (*frame_hook_add)(WcFrameFn fn, void* user);
    int (*input_get)(int slot, WcInput* out);
    int (*input_set)(int slot, const WcInput* in);
    // flat host view, null = unmapped
    const uint8_t* (*host_pointer)(uint32_t address);
    // long waits
    void (*pump_events)(void);
    // runs game code, skips hooks; inside a hook only
    // args go to r3.., registers restored after
    uint32_t (*call_guest)(WcCpu* cpu, uint32_t address, const uint32_t* args, int count);
    // null hands discord back to the runtime
    void (*presence_set)(const WcPresence* presence);
    // self: your WcModInfo, owner of the hook; may be null during wc_mod_init
    uint32_t (*hook_add_ex)(const struct WcModInfo* self, uint32_t address, int kind, WcHookFn fn, void* user,
                            int32_t priority, uint32_t flags);
    // id of the top ranked mod hooking address, null = none
    const char* (*hook_owner)(uint32_t address);
    // mod to mod calls, by name ("modid.thing"); later mods replace earlier ones
    int (*export_fn)(const struct WcModInfo* self, const char* name, void* fn);
    // null = nobody exports it (yet: try again later or in wc_mod_ready)
    void* (*import_fn)(const char* name);
    // F10 bar, Mods menu; fn runs on the ui thread, queue game changes
    uint32_t (*menu_add)(const struct WcModInfo* self, const char* label, WcMenuFn fn, void* user);
    // gamepad pointer, replaces the c stick mapping, null fn hands it back; last mod wins
    int (*pointer_source_set)(const struct WcModInfo* self, WcPointerFn fn, void* user);
    // every installed mod, running ones first in load order, 0 = past the end
    int (*mod_get)(uint32_t index, WcModEntry* out);
} WcModApi;

typedef struct WcModInfo {
    const char* id;
    const char* version;
    const char* root; // utf-8
    const char* game_id;
} WcModInfo;
// optional exports:
//   void wc_mod_ready(void)  after every mod's wc_mod_init, imports resolve here
//   void wc_mod_exit(void)   window close

// 0 = ok
typedef int (*WcModInitFn)(const WcModApi* api, const WcModInfo* info);

#ifdef __cplusplus
}
#endif

#endif
