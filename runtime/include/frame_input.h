#pragma once

#include <cstddef>
#include <cstdint>

// per-frame player input, deterministic mode
namespace FrameInput {

constexpr size_t kSlots = 4;

struct Input {
    uint16_t buttons = 0;
    uint8_t present = 0;
    uint8_t shake = 0;
    uint8_t pointer = 0;
    uint8_t pad = 0;
    int16_t pointerX = 0;
    int16_t pointerY = 0;
};

// samples every slot from the host
void Latch();
Input Get(size_t slot);
void Set(size_t slot, const Input& in);

} // namespace FrameInput
