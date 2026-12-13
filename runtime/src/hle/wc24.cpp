#include "hle/wc24_hle.h"

#include "hle/runtime_parse_helpers.h"
#include "memory.h"

#include <cstring>
#include <ctime>
#include <map>
#include <mutex>

namespace {

enum class Kd { Request, Time };

std::mutex g_mutex;
std::map<uint32_t, Kd> g_devices;
uint32_t g_nextFd = 2000;

// dolphin NetKDTimeDevice
int64_t g_utcDiff = 0;
uint64_t g_rtc = 0;

// try-suspend: -42 until the boot resume, -42 once more, then 0
enum class Phase { Boot, PostResume, Ready };
Phase g_phase = Phase::Boot;
bool g_probeSeen = false;

constexpr uint64_t kUserId = 0x000000014D4B5752ull;

void WriteReturn(uint32_t outBuf, uint32_t outLen, int32_t value) {
    if (outBuf && outLen >= 4) {
        Memory::Write32(outBuf, static_cast<uint32_t>(value));
    }
}

uint64_t UtcSeconds() {
    return static_cast<uint64_t>(static_cast<int64_t>(std::time(nullptr)) + g_utcDiff);
}

int32_t TimeIoctl(uint32_t cmd, uint32_t inBuf, uint32_t inLen, uint32_t outBuf, uint32_t outLen) {
    int32_t result = 0;
    switch (cmd) {
    case 0x14: // get universal time
        if (outBuf && outLen >= 0x0C) {
            Memory::Write64(outBuf + 4u, UtcSeconds());
        }
        break;
    case 0x15: // set universal time
        if (inBuf && inLen >= 8) {
            g_utcDiff = static_cast<int64_t>(Memory::Read64(inBuf)) - static_cast<int64_t>(std::time(nullptr));
        }
        break;
    case 0x16:
        result = -9;
        break;
    case 0x17: // set rtc counter
        if (inBuf && inLen >= 4) {
            g_rtc = Memory::Read32(inBuf);
        }
        break;
    case 0x18: // get time diff
        if (outBuf && outLen >= 0x0C) {
            Memory::Write64(outBuf + 4u, UtcSeconds() - g_rtc);
        }
        break;
    default:
        break;
    }
    WriteReturn(outBuf, outLen, 0);
    return result;
}

int32_t RequestIoctl(uint32_t cmd, uint32_t outBuf, uint32_t outLen) {
    switch (cmd) {
    case 0x02: // try suspend scheduler
        if (g_phase == Phase::Boot) {
            g_probeSeen = true;
        } else if (g_phase == Phase::PostResume) {
            g_phase = Phase::Ready;
        } else {
            WriteReturn(outBuf, outLen, 0);
            return 0;
        }
        WriteReturn(outBuf, outLen, -42);
        return 0;
    case 0x03: // resume scheduler
        if (g_probeSeen && g_phase == Phase::Boot) {
            g_phase = Phase::PostResume;
        }
        WriteReturn(outBuf, outLen, 0);
        return 0;
    case 0x04: // time triggers
        WriteReturn(outBuf, outLen, 0);
        if (outBuf && outLen >= 0x0C) {
            Memory::Write32(outBuf + 4u, 1);
            Memory::Write32(outBuf + 8u, 2);
        }
        return 0;
    case 0x06: // startup socket
        if (outBuf && outLen) {
            std::memset(Memory::GetPointer(outBuf, outLen), 0, outLen);
        }
        WriteReturn(outBuf, outLen, 0);
        return 0;
    case 0x0F: // generated user id
        if (outBuf && outLen >= 0x10) {
            std::memset(Memory::GetPointer(outBuf, outLen), 0, outLen);
            Memory::Write64(outBuf + 4u, kUserId);
            Memory::Write32(outBuf + 0x0Cu, 1);
        }
        WriteReturn(outBuf, outLen, 0);
        return 0;
    default:
        WriteReturn(outBuf, outLen, 0);
        return 0;
    }
}

bool Find(uint32_t fd, Kd& kind) {
    std::lock_guard lock(g_mutex);
    const auto it = g_devices.find(fd);
    if (it == g_devices.end()) {
        return false;
    }
    kind = it->second;
    return true;
}

} // namespace

int32_t Wc24_HLE_OpenDevice(const char* path) {
    if (!path) {
        return 0;
    }
    Kd kind;
    if (std::strcmp(path, "/dev/net/kd/request") == 0) {
        kind = Kd::Request;
    } else if (std::strcmp(path, "/dev/net/kd/time") == 0) {
        kind = Kd::Time;
    } else {
        return 0;
    }
    std::lock_guard lock(g_mutex);
    const uint32_t fd = g_nextFd++;
    g_devices[fd] = kind;
    return static_cast<int32_t>(fd);
}

bool Wc24_HLE_IsFd(uint32_t fd) {
    Kd kind;
    return Find(fd, kind);
}

int32_t Wc24_HLE_Close(uint32_t fd) {
    std::lock_guard lock(g_mutex);
    return g_devices.erase(fd) ? 0 : -101;
}

int32_t Wc24_HLE_Ioctl(uint32_t fd, uint32_t cmd, uint32_t inBuf, uint32_t inLen, uint32_t outBuf,
                       uint32_t outLen) {
    Kd kind;
    if (!Find(fd, kind)) {
        return -101;
    }
    if (outBuf && outLen && !Memory::Contains(outBuf, outLen)) {
        return -4;
    }
    return kind == Kd::Time ? TimeIoctl(cmd, inBuf, inLen, outBuf, outLen) : RequestIoctl(cmd, outBuf, outLen);
}

int32_t Wc24_HLE_Ioctlv(uint32_t fd, uint32_t cmd, uint32_t numIn, uint32_t numOut, uint32_t vectorPtr) {
    if (!vectorPtr || static_cast<uint64_t>(numIn) + numOut > 32 ||
        !Memory::Contains(vectorPtr, (static_cast<size_t>(numIn) + numOut) * 8u)) {
        return Wc24_HLE_Ioctl(fd, cmd, 0, 0, 0, 0);
    }
    const auto in = numIn ? RuntimeHle::ReadIoVector(vectorPtr, 0) : RuntimeHle::IoVector{};
    const auto out = numOut ? RuntimeHle::ReadIoVector(vectorPtr, numIn) : RuntimeHle::IoVector{};
    return Wc24_HLE_Ioctl(fd, cmd, in.address, in.size, out.address, out.size);
}
