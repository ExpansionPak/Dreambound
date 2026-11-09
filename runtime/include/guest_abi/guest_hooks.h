#pragma once

// entry hooks
// flag byte per guest word, 0x80000000-0x81ffffff

#include "isa/ppc_isa_config.h"

#include <atomic>
#include <cstdint>

struct CpuContext;

namespace GuestHooks {

inline constexpr uint32_t kHookWindowBase = 0x80000000u;
inline constexpr uint32_t kHookWindowSize = 0x02000000u;
inline constexpr uint32_t kHookFlagCount = kHookWindowSize >> 2;

extern std::atomic<uint8_t> g_hookFlags[kHookFlagCount];

MKW_PPC_FORCE_INLINE bool IsHooked(uint32_t address) noexcept {
    const uint32_t offset = address - kHookWindowBase;
    if (offset >= kHookWindowSize) {
        return false;
    }
    return g_hookFlags[offset >> 2].load(std::memory_order_relaxed) != 0;
}

MKW_PPC_NO_INLINE MKW_PPC_COLD void DispatchHooked(uint32_t target, CpuContext* ctx);

} // namespace GuestHooks
