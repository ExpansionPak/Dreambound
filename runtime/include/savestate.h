#pragma once

#include <cstddef>
#include <cstdint>
#include <cstring>
#include <type_traits>
#include <vector>

// in-memory savestates at the frame boundary
namespace Savestate {

class Writer {
public:
    explicit Writer(std::vector<uint8_t>& out) : out_(out) {}
    void Raw(const void* data, size_t size)
    {
        const auto* bytes = static_cast<const uint8_t*>(data);
        out_.insert(out_.end(), bytes, bytes + size);
    }
    template <typename T>
    void Pod(const T& value)
    {
        static_assert(std::is_trivially_copyable_v<T>);
        Raw(&value, sizeof(T));
    }
    template <typename T>
    void Vec(const std::vector<T>& values)
    {
        static_assert(std::is_trivially_copyable_v<T>);
        Pod(static_cast<uint32_t>(values.size()));
        Raw(values.data(), values.size() * sizeof(T));
    }

private:
    std::vector<uint8_t>& out_;
};

class Reader {
public:
    Reader(const uint8_t* data, size_t size, int64_t clockShiftNs)
        : p_(data), end_(data + size), shift_(clockShiftNs) {}
    bool Raw(void* data, size_t size)
    {
        if (static_cast<size_t>(end_ - p_) < size) {
            ok_ = false;
            return false;
        }
        std::memcpy(data, p_, size);
        p_ += size;
        return true;
    }
    template <typename T>
    bool Pod(T& value)
    {
        static_assert(std::is_trivially_copyable_v<T>);
        return Raw(&value, sizeof(T));
    }
    template <typename T>
    bool Vec(std::vector<T>& values)
    {
        static_assert(std::is_trivially_copyable_v<T>);
        uint32_t count = 0;
        if (!Pod(count) || static_cast<size_t>(end_ - p_) / sizeof(T) < count) {
            ok_ = false;
            return false;
        }
        values.resize(count);
        return Raw(values.data(), count * sizeof(T));
    }
    // steady_clock microsecond stamps
    uint64_t ShiftUs(uint64_t us) const { return us == 0 ? 0 : us + static_cast<uint64_t>(shift_ / 1000); }
    // ns to add to steady_clock deadlines
    int64_t ClockShift() const { return shift_; }
    bool Ok() const { return ok_; }

private:
    const uint8_t* p_;
    const uint8_t* end_;
    int64_t shift_;
    bool ok_ = true;
};

struct Section {
    const char* name;
    void (*save)(Writer&);
    void (*load)(Reader&);
};
bool AddSection(const Section& section);

#define SAVESTATE_SECTION(id, saveFn, loadFn) \
    [[maybe_unused]] static const bool g_savestateSection_##id = ::Savestate::AddSection({#id, saveFn, loadFn})

bool Supported();
void SetMainStackCeiling(void* ceiling);
void RequestSave();
void RequestLoad();
// guest thread, top of VIWaitForRetrace
void FrameBoundary();

} // namespace Savestate
