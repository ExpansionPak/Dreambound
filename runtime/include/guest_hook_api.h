#pragma once

// entry hooks

#include "guest_abi/guest_hooks.h"

#include <cstddef>
#include <cstdint>

namespace GuestHooks {

enum class HookKind : uint8_t {
    Pre,
    Post,
};

struct HookCall {
    uint32_t target;
    uint32_t lr;
    uint32_t sp;
    uint32_t args[8]; // r3-r10
};

// pre: false skips the original
using HookFn = bool (*)(CpuContext* ctx, const HookCall& call, void* user);

using HookId = uint32_t; // 0 = rejected

// low priority first
HookId AddHook(uint32_t address, HookKind kind, HookFn fn, void* user = nullptr, int32_t priority = 0);
bool RemoveHook(HookId id);
size_t HookCount(uint32_t address);

// skips hooks
void CallOriginal(uint32_t address, CpuContext* ctx);

// MKW_HOOK_TRACE=hexaddr,...
void InstallTraceHooksFromEnv();

} // namespace GuestHooks
