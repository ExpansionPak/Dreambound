#include "input_replay.h"
#include "savestate.h"

#include "abi_bridge.h"
#include "fiber_manager.h"
#include "guest_abi/memory.h"
#include "guest_flat_memory.h"
#include "frame_input.h"
#include "guest_clock.h"
#include "gx_worker.h"
#include "hle/audio/ax_dsp.h"
#include "host_context.h"
#include "mods.h"
#include "runtime_log.h"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <climits>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <string>
#include <unordered_set>

uint64_t Savestate_ReadTimeBase();
void Savestate_SetTimeBase(uint64_t value);

namespace Savestate {
namespace {

using Clock = std::chrono::steady_clock;

struct Region {
    uint32_t guest;
    size_t size;
};
// mem1, mem2, kamek overlay, locked cache
constexpr Region kRegions[] = {
    {0x80000000u, Memory::kMem1Size},
    {0x90000000u, Memory::kMem2Size},
    {0x81800000u, 0x200000u},
    {0xE0000000u, 0x4000u},
};

struct StackCopy {
    void* handle = nullptr;
    HostContext::Extent extent;
    std::vector<uint8_t> regs;
    std::vector<uint8_t> stack;
};

struct Snapshot {
    bool valid = false;
    std::vector<std::vector<uint8_t>> ram;
    Fiber::GuestFiberManager::State fibers;
    std::vector<StackCopy> stacks;
    void* resume = nullptr;
    CpuContext persistentCpu{};
    uint64_t timeBase = 0;
    uint64_t guestNs = 0;
    Clock::time_point taken{};
    std::vector<uint8_t> sections;
};

enum class Op { None, Save, Load };

Snapshot g_slot;
HostContext::Handle g_worker = nullptr;
HostContext::Handle g_requester = nullptr;
Op g_op = Op::None;
bool g_result = false;
bool g_loaded = false;
std::string g_error;
void* g_mainCeiling = nullptr;
std::atomic<bool> g_wantSave{false};
std::atomic<bool> g_wantLoad{false};

std::vector<Section>& Sections()
{
    static std::vector<Section> sections;
    return sections;
}

std::vector<void*> ContextHandles(const Fiber::GuestFiberManager::State& state)
{
    std::vector<void*> handles;
    std::unordered_set<void*> seen;
    for (const auto& [addr, gf] : state.fibers) {
        if (gf.fiber && seen.insert(gf.fiber).second) {
            handles.push_back(gf.fiber);
        }
    }
    void* scheduler = Fiber::GuestFiberManager::SchedulerHandle();
    if (scheduler && seen.insert(scheduler).second) {
        handles.push_back(scheduler);
    }
    return handles;
}

bool DoSave()
{
    Snapshot snap;
    Fiber::GuestFiberManager::CaptureState(snap.fibers);
    for (void* handle : ContextHandles(snap.fibers)) {
        StackCopy copy;
        copy.handle = handle;
        if (!HostContext::ParkedExtent(handle, &copy.extent)) {
            g_error = "context not parked";
            return false;
        }
        const auto* regs = static_cast<const uint8_t*>(copy.extent.regs);
        const auto* stack = static_cast<const uint8_t*>(copy.extent.stack);
        copy.regs.assign(regs, regs + copy.extent.regsSize);
        copy.stack.assign(stack, stack + copy.extent.stackSize);
        snap.stacks.push_back(std::move(copy));
    }
    for (const Region& region : kRegions) {
        const uint8_t* host = GuestFlat::HostPointer(region.guest);
        if (!host) {
            snap.ram.emplace_back();
            continue;
        }
        snap.ram.emplace_back(host, host + region.size);
    }
    snap.persistentCpu = GetPersistentCpuContext();
    snap.guestNs = GuestClock::ElapsedNs();
    snap.timeBase = Savestate_ReadTimeBase();
    snap.taken = GuestClock::Now();
    Writer writer(snap.sections);
    for (const Section& section : Sections()) {
        const size_t sizeAt = snap.sections.size();
        writer.Pod(uint64_t{0});
        section.save(writer);
        const uint64_t size = snap.sections.size() - sizeAt - sizeof(uint64_t);
        std::memcpy(snap.sections.data() + sizeAt, &size, sizeof(size));
    }
    snap.resume = g_requester;
    snap.valid = true;
    g_slot = std::move(snap);
    return true;
}

bool DoLoad()
{
    if (!g_slot.valid) {
        g_error = "no state";
        return false;
    }
    // same parked contexts as the save
    for (const StackCopy& copy : g_slot.stacks) {
        HostContext::Extent now;
        if (!HostContext::ParkedExtent(copy.handle, &now) || now.regs != copy.extent.regs) {
            g_error = "context not parked";
            return false;
        }
    }
    if (!Fiber::GuestFiberManager::RestoreState(g_slot.fibers)) {
        g_error = "thread set changed";
        return false;
    }
    for (const StackCopy& copy : g_slot.stacks) {
        std::memcpy(copy.extent.regs, copy.regs.data(), copy.regs.size());
        std::memcpy(copy.extent.stack, copy.stack.data(), copy.stack.size());
    }
    for (size_t i = 0; i < std::size(kRegions); ++i) {
        uint8_t* host = GuestFlat::HostPointer(kRegions[i].guest);
        if (host && !g_slot.ram[i].empty()) {
            std::memcpy(host, g_slot.ram[i].data(), g_slot.ram[i].size());
        }
    }
    GetPersistentCpuContext() = g_slot.persistentCpu;
    g_loaded = true;
    GuestClock::SetElapsedNs(g_slot.guestNs);
    Savestate_SetTimeBase(g_slot.timeBase);
    const int64_t shift =
        std::chrono::duration_cast<std::chrono::nanoseconds>(GuestClock::Now() - g_slot.taken).count();
    const uint8_t* p = g_slot.sections.data();
    const uint8_t* end = p + g_slot.sections.size();
    for (const Section& section : Sections()) {
        uint64_t size = 0;
        if (static_cast<size_t>(end - p) < sizeof(size)) {
            break;
        }
        std::memcpy(&size, p, sizeof(size));
        p += sizeof(size);
        Reader reader(p, static_cast<size_t>(size), shift);
        section.load(reader);
        if (!reader.Ok()) {
            RT_LOG(RT_TAG_RUNTIME) << "[savestate] short section " << section.name << std::endl;
        }
        p += size;
    }
    return true;
}

void WorkerMain(void*)
{
    for (;;) {
        HostContext::Handle back = g_requester;
        if (g_op == Op::Save) {
            g_result = DoSave();
        } else if (g_op == Op::Load) {
            g_result = DoLoad();
            if (g_result) {
                back = g_slot.resume;
            }
        }
        g_op = Op::None;
        HostContext::Switch(back);
    }
}

bool Run(Op op)
{
    if (!g_worker) {
        g_worker = HostContext::Create(256 * 1024, WorkerMain, nullptr);
        if (!g_worker) {
            g_error = "no worker";
            return false;
        }
    }
    g_requester = HostContext::Current();
    if (!g_requester) {
        g_error = "no current context";
        return false;
    }
    g_op = op;
    g_error.clear();
    Fiber::GuestFiberManager::SwitchHost(g_worker);
    return g_result;
}

std::vector<std::vector<uint8_t>> SectionBlobs()
{
    std::vector<std::vector<uint8_t>> blobs;
    for (const Section& section : Sections()) {
        blobs.emplace_back();
        Writer writer(blobs.back());
        section.save(writer);
    }
    return blobs;
}

bool SaveNow()
{
    GxWorker::Sync();
    AxDspHle::JoinMixWorker();
    return Run(Op::Save);
}

bool LoadNow()
{
    GxWorker::Sync();
    AxDspHle::JoinMixWorker();
    return Run(Op::Load);
}

// DREAMBOUND_DETTEST=start_frame,frames
struct DetTest {
    enum class Phase { Idle, Record, Replay };
    uint32_t start = 0;
    uint32_t frames = 0;
    uint32_t frame = 0;
    uint32_t nextStart = 0;
    uint32_t step = 0;
    Phase phase = Phase::Idle;
    std::vector<FrameInput::Input> inputs;
    std::vector<std::vector<uint8_t>> ram;
    std::vector<std::vector<uint8_t>> sections;
    uint32_t passes = 0;
    uint32_t fails = 0;
    // per frame: 64k chunk hashes, section blobs
    std::vector<std::vector<uint64_t>> chunkHashes;
    std::vector<std::vector<std::vector<uint8_t>>> frameSections;
    bool diverged = false;
};
DetTest g_det;

constexpr size_t kChunk = 64 * 1024;

std::vector<uint64_t> HashChunks()
{
    std::vector<uint64_t> hashes;
    for (const Region& region : kRegions) {
        const uint8_t* host = GuestFlat::HostPointer(region.guest);
        for (size_t off = 0; off < region.size; off += kChunk) {
            uint64_t h = 0xcbf29ce484222325ull;
            if (host) {
                const size_t end = std::min(region.size, off + kChunk);
                for (size_t i = off; i + 8 <= end; i += 8) {
                    uint64_t w;
                    std::memcpy(&w, host + i, 8);
                    h = (h ^ w) * 0x100000001b3ull;
                    h ^= h >> 29;
                }
            }
            hashes.push_back(h);
        }
    }
    return hashes;
}

std::string ChunkAddress(size_t index)
{
    for (const Region& region : kRegions) {
        const size_t count = (region.size + kChunk - 1) / kChunk;
        if (index < count) {
            char buf[16];
            std::snprintf(buf, sizeof(buf), "%08x", region.guest + static_cast<uint32_t>(index * kChunk));
            return buf;
        }
        index -= count;
    }
    return "?";
}

void RecordFrame(uint32_t k)
{
    if (g_det.chunkHashes.size() <= k) {
        g_det.chunkHashes.resize(k + 1);
        g_det.frameSections.resize(k + 1);
    }
    g_det.chunkHashes[k] = HashChunks();
    g_det.frameSections[k] = SectionBlobs();
}

void CheckFrame(uint32_t k)
{
    if (g_det.diverged || k >= g_det.chunkHashes.size()) {
        return;
    }
    const auto hashes = HashChunks();
    const auto blobs = SectionBlobs();
    std::string chunks;
    int count = 0;
    for (size_t i = 0; i < hashes.size(); ++i) {
        if (hashes[i] != g_det.chunkHashes[k][i]) {
            if (count++ < 16) {
                chunks += " " + ChunkAddress(i);
            }
        }
    }
    std::string sections;
    for (size_t i = 0; i < blobs.size() && i < g_det.frameSections[k].size(); ++i) {
        if (blobs[i] == g_det.frameSections[k][i]) {
            continue;
        }
        sections += " ";
        sections += Sections()[i].name;
        const auto& x = g_det.frameSections[k][i];
        const auto& y = blobs[i];
        size_t first = 0;
        while (first < x.size() && first < y.size() && x[first] == y[first]) {
            ++first;
        }
        std::string dump = std::string("[dettest]   ") + Sections()[i].name + " sizes " + std::to_string(x.size()) +
                           "/" + std::to_string(y.size()) + " first diff @" + std::to_string(first) + "\n   first:  ";
        const size_t from = first > 16 ? first - 16 : 0;
        for (size_t j = from; j < x.size() && j < from + 64; ++j) {
            char b[4];
            std::snprintf(b, sizeof(b), "%02x", x[j]);
            dump += b;
        }
        dump += "\n   replay: ";
        for (size_t j = from; j < y.size() && j < from + 64; ++j) {
            char b[4];
            std::snprintf(b, sizeof(b), "%02x", y[j]);
            dump += b;
        }
        RT_LOG(RT_TAG_RUNTIME) << dump << std::endl;
    }
    if (count == 0 && sections.empty()) {
        return;
    }
    g_det.diverged = true;
    RT_LOG(RT_TAG_RUNTIME) << "[dettest] first divergence at frame " << k << ": " << count << " chunks"
                           << chunks << (count > 16 ? " ..." : "") << ", sections:" << (sections.empty() ? " none" : sections)
                           << std::endl;
}

void PushInputs()
{
    for (size_t slot = 0; slot < FrameInput::kSlots; ++slot) {
        g_det.inputs.push_back(FrameInput::Get(slot));
    }
}

void ApplyInputs(uint32_t index)
{
    for (size_t slot = 0; slot < FrameInput::kSlots; ++slot) {
        FrameInput::Set(slot, g_det.inputs[index * FrameInput::kSlots + slot]);
    }
}

void CaptureRam(std::vector<std::vector<uint8_t>>& out)
{
    out.clear();
    for (const Region& region : kRegions) {
        const uint8_t* host = GuestFlat::HostPointer(region.guest);
        out.emplace_back(host ? std::vector<uint8_t>(host, host + region.size) : std::vector<uint8_t>{});
    }
}

void Compare()
{
    constexpr size_t kPage = 4096;
    size_t pages = 0;
    std::string ranges;
    std::string wordDiffs;
    int words = 0;
    int listed = 0;
    for (size_t i = 0; i < std::size(kRegions); ++i) {
        const uint8_t* host = GuestFlat::HostPointer(kRegions[i].guest);
        const auto& before = g_det.ram[i];
        if (!host || before.empty()) {
            continue;
        }
        size_t runStart = SIZE_MAX;
        for (size_t off = 0; off <= kRegions[i].size; off += kPage) {
            const bool differs = off < kRegions[i].size &&
                                 std::memcmp(host + off, before.data() + off, kPage) != 0;
            if (differs) {
                ++pages;
                for (size_t w = off; w < off + kPage && words < 16; w += 4) {
                    uint32_t a = 0;
                    uint32_t b = 0;
                    std::memcpy(&a, before.data() + w, 4);
                    std::memcpy(&b, host + w, 4);
                    if (a != b) {
                        char buf[64];
                        std::snprintf(buf, sizeof(buf), " %08x:%08x->%08x", kRegions[i].guest + static_cast<uint32_t>(w),
                                      __builtin_bswap32(a), __builtin_bswap32(b));
                        wordDiffs += buf;
                        ++words;
                    }
                }
                if (runStart == SIZE_MAX) {
                    runStart = off;
                }
            } else if (runStart != SIZE_MAX) {
                if (listed++ < 24) {
                    char buf[48];
                    std::snprintf(buf, sizeof(buf), " %08x-%08x", kRegions[i].guest + static_cast<uint32_t>(runStart),
                                  kRegions[i].guest + static_cast<uint32_t>(off));
                    ranges += buf;
                }
                runStart = SIZE_MAX;
            }
        }
    }
    std::string sections;
    const auto now = SectionBlobs();
    for (size_t i = 0; i < now.size() && i < g_det.sections.size(); ++i) {
        if (now[i] != g_det.sections[i]) {
            sections += " ";
            sections += Sections()[i].name;
            const auto& x = g_det.sections[i];
            const auto& y = now[i];
            std::string dump = std::string("[dettest] ") + Sections()[i].name + " sizes " +
                               std::to_string(x.size()) + "/" + std::to_string(y.size()) + "\n first:  ";
            for (size_t k = 0; k < x.size() && k < 96; ++k) {
                char b[4];
                std::snprintf(b, sizeof(b), "%02x", x[k]);
                dump += b;
            }
            dump += "\n replay: ";
            for (size_t k = 0; k < y.size() && k < 96; ++k) {
                char b[4];
                std::snprintf(b, sizeof(b), "%02x", y[k]);
                dump += b;
            }
            RT_LOG(RT_TAG_RUNTIME) << dump << std::endl;
        }
    }
    if (pages == 0 && sections.empty()) {
        ++g_det.passes;
        RT_LOG(RT_TAG_RUNTIME) << "[dettest] match over " << g_det.frames << " frames (" << g_det.passes
                               << " pass, " << g_det.fails << " fail)" << std::endl;
        return;
    }
    ++g_det.fails;
    RT_LOG(RT_TAG_RUNTIME) << "[dettest] MISMATCH over " << g_det.frames << " frames: " << pages
                           << " pages, sections:" << (sections.empty() ? " none" : sections) << " ("
                           << g_det.passes << " pass, " << g_det.fails << " fail)" << std::endl;
    RT_LOG(RT_TAG_RUNTIME) << "[dettest] ranges:" << ranges << (listed > 24 ? " ..." : "") << std::endl;
    RT_LOG(RT_TAG_RUNTIME) << "[dettest] words (first run -> replay):" << wordDiffs << std::endl;
}

void RunDetTest()
{
    static bool parsed = false;
    if (!parsed) {
        parsed = true;
        if (const char* env = std::getenv("DREAMBOUND_DETTEST")) {
            std::sscanf(env, "%u,%u", &g_det.start, &g_det.frames);
            g_det.nextStart = g_det.start;
        }
    }
    if (g_det.start == 0 || g_det.frames == 0) {
        return;
    }
    ++g_det.frame;
    switch (g_det.phase) {
    case DetTest::Phase::Idle:
        if (g_det.frame < g_det.nextStart) {
            return;
        }
        g_det.inputs.clear();
        PushInputs();
        g_det.phase = DetTest::Phase::Record;
        g_det.step = 1;
        if (!SaveNow()) {
            RT_LOG(RT_TAG_RUNTIME) << "[dettest] save failed: " << g_error << std::endl;
            g_det.phase = DetTest::Phase::Idle;
            g_det.nextStart = g_det.frame + 60;
            return;
        }
        if (g_loaded) {
            // back at the start frame
            g_loaded = false;
            ApplyInputs(0);
            g_det.step = 1;
            g_det.diverged = false;
            CheckFrame(0);
            return;
        }
        RecordFrame(0);
        return;
    case DetTest::Phase::Record:
        RecordFrame(g_det.step);
        if (g_det.step == g_det.frames) {
            CaptureRam(g_det.ram);
            g_det.sections = SectionBlobs();
            g_det.phase = DetTest::Phase::Replay;
            if (!LoadNow()) {
                RT_LOG(RT_TAG_RUNTIME) << "[dettest] load failed: " << g_error << std::endl;
                g_det.phase = DetTest::Phase::Idle;
                g_det.nextStart = g_det.frame + 60;
            }
            return;
        }
        PushInputs();
        ++g_det.step;
        return;
    case DetTest::Phase::Replay:
        CheckFrame(g_det.step);
        if (g_det.step == g_det.frames) {
            Compare();
            g_det.phase = DetTest::Phase::Idle;
            g_det.nextStart = g_det.frame + 60;
            return;
        }
        ApplyInputs(g_det.step);
        ++g_det.step;
        return;
    }
}

} // namespace

bool AddSection(const Section& section)
{
    Sections().push_back(section);
    return true;
}

bool Supported() { return HostContext::SupportsSnapshots(); }

void SetMainStackCeiling(void* ceiling)
{
    g_mainCeiling = ceiling;
    HostContext::SetStackCeiling(Fiber::GuestFiberManager::SchedulerHandle(), ceiling);
}

void RequestSave() { g_wantSave.store(true, std::memory_order_relaxed); }
void RequestLoad() { g_wantLoad.store(true, std::memory_order_relaxed); }

// DREAMBOUND_SAVESTATE_TEST=save_frame,load_every
void SelfTest()
{
    static uint32_t saveAt = 0;
    static uint32_t every = 0;
    static uint32_t frame = 0;
    static bool parsed = false;
    if (!parsed) {
        parsed = true;
        if (const char* env = std::getenv("DREAMBOUND_SAVESTATE_TEST")) {
            std::sscanf(env, "%u,%u", &saveAt, &every);
        }
    }
    if (saveAt == 0) {
        return;
    }
    ++frame;
    if (frame == saveAt) {
        RequestSave();
    } else if (every != 0 && frame > saveAt && (frame - saveAt) % every == 0) {
        RequestLoad();
    }
}

void FrameBoundary()
{
    if (GuestClock::Deterministic()) {
        FrameInput::Latch();
        InputReplay::BeforeHooks();
        Mods::RunFrameHooks();
        InputReplay::AfterHooks();
        RunDetTest();
    }
    SelfTest();
    const bool save = g_wantSave.exchange(false, std::memory_order_relaxed);
    const bool load = g_wantLoad.exchange(false, std::memory_order_relaxed);
    if (!save && !load) {
        return;
    }
    if (!Supported() || !g_mainCeiling) {
        RT_LOG(RT_TAG_RUNTIME) << "[savestate] not supported here" << std::endl;
        return;
    }
    GxWorker::Sync();
    AxDspHle::JoinMixWorker();
    if (save) {
        const auto start = Clock::now();
        const bool ok = Run(Op::Save);
        if (g_loaded) {
            g_loaded = false;
            RT_LOG(RT_TAG_RUNTIME) << "[savestate] loaded" << std::endl;
            return;
        }
        const auto ms = std::chrono::duration<double, std::milli>(Clock::now() - start).count();
        if (ok) {
            RT_LOG(RT_TAG_RUNTIME) << "[savestate] saved, " << g_slot.stacks.size() << " stacks, "
                                   << g_slot.sections.size() << " section bytes, " << ms << " ms"
                                   << std::endl;
        } else {
            RT_LOG(RT_TAG_RUNTIME) << "[savestate] save failed: " << g_error << std::endl;
        }
        return;
    }
    // success resumes in the save's Run
    if (!Run(Op::Load)) {
        RT_LOG(RT_TAG_RUNTIME) << "[savestate] load failed: " << g_error << std::endl;
    }
}

} // namespace Savestate
