#pragma once

#include <chrono>
#include <cstdint>

// guest-visible time, virtual in deterministic mode
namespace GuestClock {

using Clock = std::chrono::steady_clock;

// DREAMBOUND_DETERMINISTIC=1
bool Deterministic();
// before boot only
void EnableDeterministic();
Clock::time_point Now();
// det: guest time jumps to target, returns the wall time to pace to
Clock::time_point Advance(Clock::time_point target);
// guest sleep, paced on the host
void Sleep(std::chrono::nanoseconds duration);
// det: timebase reads move guest time a little
void Nudge();
uint64_t ElapsedNs();
void SetElapsedNs(uint64_t ns);
// det: wall pacing multiplier, 0 = unpaced
void SetSpeed(double speed);

} // namespace GuestClock
