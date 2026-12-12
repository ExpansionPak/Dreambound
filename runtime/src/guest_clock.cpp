#include "guest_clock.h"

#include <atomic>
#include <cstdio>
#include <cstdlib>
#include <mutex>
#include <thread>

// ppc_helpers.cpp
void TimeBase_ResetOrigin();

namespace GuestClock {
namespace {

const Clock::time_point g_origin = Clock::now();
std::atomic<uint64_t> g_ns{0};
// wall pacing anchor
std::mutex g_anchorMutex;
Clock::time_point g_anchorWall = g_origin;
uint64_t g_anchorNs = 0;

constexpr uint64_t kNudgeNs = 50;
constexpr auto kMaxLag = std::chrono::milliseconds(100);

void Reanchor(uint64_t ns)
{
    std::lock_guard<std::mutex> lock(g_anchorMutex);
    g_anchorWall = Clock::now();
    g_anchorNs = ns;
}

} // namespace

std::atomic<bool> g_forced{false};

bool Deterministic()
{
    static const bool env = [] {
        const char* v = std::getenv("DREAMBOUND_DETERMINISTIC");
        return v && *v && *v != '0';
    }();
    return env || g_forced.load(std::memory_order_relaxed);
}

void EnableDeterministic()
{
    if (Deterministic()) {
        return;
    }
    g_forced.store(true, std::memory_order_relaxed);
    g_ns.store(0, std::memory_order_relaxed);
    Reanchor(0);
    TimeBase_ResetOrigin();
}

Clock::time_point Now()
{
    if (!Deterministic()) {
        return Clock::now();
    }
    return g_origin + std::chrono::nanoseconds(g_ns.load(std::memory_order_relaxed));
}

Clock::time_point Advance(Clock::time_point target)
{
    if (!Deterministic()) {
        return target;
    }
    const auto targetNs = static_cast<uint64_t>(
        std::chrono::duration_cast<std::chrono::nanoseconds>(target - g_origin).count());
    uint64_t ns = g_ns.load(std::memory_order_relaxed);
    if (targetNs > ns) {
        g_ns.store(targetNs, std::memory_order_relaxed);
        ns = targetNs;
    }
    {
        // tmp heartbeat
        static Clock::time_point lastLog{};
        const auto n = Clock::now();
        if (n - lastLog > std::chrono::seconds(1)) {
            lastLog = n;
            std::fprintf(stderr, "[detclock] ns=%llu target=%lld\n", (unsigned long long)ns,
                         (long long)std::chrono::duration_cast<std::chrono::nanoseconds>(target - g_origin).count());
        }
    }
    std::lock_guard<std::mutex> lock(g_anchorMutex);
    const auto wall = g_anchorWall + std::chrono::nanoseconds(ns - g_anchorNs);
    const auto now = Clock::now();
    if (now - wall > kMaxLag) {
        // too far behind, drop the debt
        g_anchorWall = now;
        g_anchorNs = ns;
        return now;
    }
    return wall;
}

void Sleep(std::chrono::nanoseconds duration)
{
    if (!Deterministic()) {
        std::this_thread::sleep_for(duration);
        return;
    }
    std::this_thread::sleep_until(Advance(Now() + duration));
}

void Nudge()
{
    if (Deterministic()) {
        g_ns.fetch_add(kNudgeNs, std::memory_order_relaxed);
    }
}

uint64_t ElapsedNs()
{
    return Deterministic() ? g_ns.load(std::memory_order_relaxed)
                           : static_cast<uint64_t>(std::chrono::duration_cast<std::chrono::nanoseconds>(
                                                       Clock::now() - g_origin)
                                                       .count());
}

void SetElapsedNs(uint64_t ns)
{
    if (!Deterministic()) {
        return;
    }
    g_ns.store(ns, std::memory_order_relaxed);
    Reanchor(ns);
}

} // namespace GuestClock
