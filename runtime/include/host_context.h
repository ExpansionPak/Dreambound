#pragma once

#include <cstddef>

// HostContext is the deliberately small boundary between the guest scheduler
// and the host's cooperative-context facility. Windows uses native Fibers;
// Linux uses libco's host backend; Intel macOS uses its System V x86-64 backend. macOS AArch64 uses
// the local assembly backend because it must preserve Darwin's platform-reserved
// x18 register, which libco's AArch64 backend does not save. Its handles are
// only valid on the thread that initialized the scheduler.
namespace HostContext {

using Handle = void*;
using Entry = void (*)(void*);

bool InitializeScheduler(Handle* scheduler);
void ShutdownScheduler(Handle scheduler);

Handle Create(std::size_t stackSize, Entry entry, void* argument);
void Destroy(Handle context);
bool IsCurrent(Handle context);
void Switch(Handle target);

// savestates: parked context regs + stack
struct Extent {
    void* regs = nullptr;
    std::size_t regsSize = 0;
    void* stack = nullptr;
    std::size_t stackSize = 0;
};
bool SupportsSnapshots();
Handle Current();
// thread-stack context: top guest frame
void SetStackCeiling(Handle context, void* ceiling);
bool ParkedExtent(Handle context, Extent* out);

} // namespace HostContext
