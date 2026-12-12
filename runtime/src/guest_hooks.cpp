#include "guest_hook_api.h"

#include "guest_abi/dispatch.h"
#include "runtime_log.h"

#include <algorithm>
#include <cstdlib>
#include <memory>
#include <mutex>
#include <string>
#include <string_view>
#include <vector>

namespace GuestHooks {

std::atomic<uint8_t> g_hookFlags[kHookFlagCount];

namespace {

struct Hook {
    HookId id;
    HookKind kind;
    int32_t priority;
    HookFn fn;
    void* user;
    int32_t owner = -1;
    uint32_t flags = 0;
    // yield resolved at publish
    bool off = false;
};

struct Chain {
    uint32_t address;
    std::vector<Hook> pre;
    std::vector<Hook> post;
};

// immutable, sorted by address
struct Table {
    std::vector<Chain> chains;
};

std::mutex g_mutex;
std::atomic<const Table*> g_table{nullptr};
// old tables never freed
std::vector<std::unique_ptr<Table>> g_tables;
HookId g_nextId = 1;

const Chain* FindChain(const Table* table, uint32_t address) {
    if (!table) {
        return nullptr;
    }
    const auto it = std::lower_bound(table->chains.begin(), table->chains.end(), address,
                                     [](const Chain& chain, uint32_t value) { return chain.address < value; });
    return it != table->chains.end() && it->address == address ? &*it : nullptr;
}

void SortHooks(std::vector<Hook>& hooks) {
    std::stable_sort(hooks.begin(), hooks.end(),
                     [](const Hook& a, const Hook& b) { return a.priority < b.priority; });
}

// a yield hook steps aside for any other owner ranked above it on the function
void ResolveYields(Chain& chain) {
    auto rank = [](const Hook& h) { return std::pair{h.priority, h.owner}; };
    for (auto* list : {&chain.pre, &chain.post}) {
        for (Hook& hook : *list) {
            hook.off = false;
            if (!(hook.flags & kHookYield)) {
                continue;
            }
            for (const auto* other : {&chain.pre, &chain.post}) {
                for (const Hook& o : *other) {
                    if (o.owner >= 0 && o.owner != hook.owner && rank(o) > rank(hook)) {
                        hook.off = true;
                    }
                }
            }
        }
    }
}

// holds g_mutex
void PublishLocked(std::unique_ptr<Table> next) {
    std::erase_if(next->chains, [](const Chain& chain) { return chain.pre.empty() && chain.post.empty(); });
    for (Chain& chain : next->chains) {
        ResolveYields(chain);
    }
    const Table* previous = g_table.load(std::memory_order_relaxed);
    g_table.store(next.get(), std::memory_order_release);
    g_tables.push_back(std::move(next));

    // flags after publish
    const Table* current = g_tables.back().get();
    for (const Chain& chain : current->chains) {
        g_hookFlags[(chain.address - kHookWindowBase) >> 2].store(1, std::memory_order_release);
    }
    if (previous) {
        for (const Chain& chain : previous->chains) {
            if (!FindChain(current, chain.address)) {
                g_hookFlags[(chain.address - kHookWindowBase) >> 2].store(0, std::memory_order_release);
            }
        }
    }
}

std::unique_ptr<Table> CopyCurrentLocked() {
    const Table* current = g_table.load(std::memory_order_relaxed);
    return current ? std::make_unique<Table>(*current) : std::make_unique<Table>();
}

} // namespace

HookId AddHook(uint32_t address, HookKind kind, HookFn fn, void* user, int32_t priority, int32_t owner,
               uint32_t flags) {
    if (!fn || (address & 3u) != 0 || address - kHookWindowBase >= kHookWindowSize) {
        RT_LOGF(RT_TAG_MOD, "hook rejected: bad address 0x%08X\n", address);
        return 0;
    }
    if (TranslatedFunctionRegistry::IsLookupPublished() && !TranslatedFunctionRegistry::FindByAddressPtr(address)) {
        RT_LOGF(RT_TAG_MOD, "hook rejected: no function at 0x%08X\n", address);
        return 0;
    }

    std::lock_guard<std::mutex> lock(g_mutex);
    auto next = CopyCurrentLocked();
    auto it = std::lower_bound(next->chains.begin(), next->chains.end(), address,
                               [](const Chain& chain, uint32_t value) { return chain.address < value; });
    if (it == next->chains.end() || it->address != address) {
        it = next->chains.insert(it, Chain{address, {}, {}});
    }
    const HookId id = g_nextId++;
    auto& list = kind == HookKind::Pre ? it->pre : it->post;
    list.push_back(Hook{id, kind, priority, fn, user, owner, flags});
    SortHooks(list);
    PublishLocked(std::move(next));
    return id;
}

bool RemoveHook(HookId id) {
    if (id == 0) {
        return false;
    }
    std::lock_guard<std::mutex> lock(g_mutex);
    auto next = CopyCurrentLocked();
    bool removed = false;
    for (Chain& chain : next->chains) {
        removed |= std::erase_if(chain.pre, [id](const Hook& hook) { return hook.id == id; }) != 0;
        removed |= std::erase_if(chain.post, [id](const Hook& hook) { return hook.id == id; }) != 0;
    }
    if (removed) {
        PublishLocked(std::move(next));
    }
    return removed;
}

int32_t TopOwner(uint32_t address) {
    const Chain* chain = FindChain(g_table.load(std::memory_order_acquire), address);
    int32_t top = -1;
    std::pair<int32_t, int32_t> best{INT32_MIN, -1};
    if (!chain) {
        return top;
    }
    for (const auto* list : {&chain->pre, &chain->post}) {
        for (const Hook& h : *list) {
            if (h.owner >= 0 && !h.off && std::pair{h.priority, h.owner} > best) {
                best = {h.priority, h.owner};
                top = h.owner;
            }
        }
    }
    return top;
}

size_t HookCount(uint32_t address) {
    const Chain* chain = FindChain(g_table.load(std::memory_order_acquire), address);
    return chain ? chain->pre.size() + chain->post.size() : 0;
}

void CallOriginal(uint32_t address, CpuContext* ctx) {
    CpuContext* cpu = ctx ? ctx : &GetPersistentCpuContext();
    ApplyRuntimeCallOptions(address, cpu);
    if (TryDispatchRawCpuTarget(TranslatedFunctionRegistry::FindRawByAddressPtr(address), cpu)) {
        return;
    }
    if (TryDispatchResolvedCpuTarget(TranslatedFunctionRegistry::FindByAddressPtr(address), cpu)) {
        return;
    }
    ReportMissingCpuTarget(address, cpu);
}

void DispatchHooked(uint32_t target, CpuContext* ctx) {
    CpuContext* cpu = ctx ? ctx : &GetPersistentCpuContext();
    const Chain* chain = FindChain(g_table.load(std::memory_order_acquire), target);
    if (!chain) {
        CallOriginal(target, cpu);
        return;
    }

    HookCall call{target, cpu->lr, cpu->gpr[1], {}};
    for (int i = 0; i < 8; ++i) {
        call.args[i] = cpu->gpr[3 + i];
    }

    bool runOriginal = true;
    for (const Hook& hook : chain->pre) {
        if (hook.off) {
            continue;
        }
        if (!hook.fn(cpu, call, hook.user)) {
            runOriginal = false;
            break;
        }
    }
    if (runOriginal) {
        CallOriginal(target, cpu);
    }
    for (const Hook& hook : chain->post) {
        if (!hook.off) {
            hook.fn(cpu, call, hook.user);
        }
    }
}

namespace {

std::atomic<uint64_t> g_traceHits[64];

bool TraceHook(CpuContext* ctx, const HookCall& call, void* user) {
    const auto slot = static_cast<size_t>(reinterpret_cast<uintptr_t>(user));
    const uint64_t n = g_traceHits[slot].fetch_add(1, std::memory_order_relaxed) + 1;
    // first 4, then powers of two
    if (n <= 4 || (n & (n - 1)) == 0) {
        RT_LOGF(RT_TAG_MOD, "hook trace %08X #%llu lr=%08X r3=%08X r4=%08X -> r3=%08X\n", call.target,
                static_cast<unsigned long long>(n), call.lr, call.args[0], call.args[1], ctx->gpr[3]);
    }
    return true;
}

} // namespace

void InstallTraceHooksFromEnv() {
    const char* value = std::getenv("MKW_HOOK_TRACE");
    if (!value || !*value) {
        return;
    }
    std::string_view rest(value);
    size_t slot = 0;
    while (!rest.empty() && slot < std::size(g_traceHits)) {
        const size_t comma = rest.find(',');
        const std::string token(rest.substr(0, comma));
        rest = comma == std::string_view::npos ? std::string_view{} : rest.substr(comma + 1);
        if (token.empty()) {
            continue;
        }
        const uint32_t address = static_cast<uint32_t>(std::strtoul(token.c_str(), nullptr, 16));
        if (AddHook(address, HookKind::Post, TraceHook, reinterpret_cast<void*>(slot)) != 0) {
            RT_LOGF(RT_TAG_MOD, "hook trace on %08X\n", address);
            ++slot;
        }
    }
}

} // namespace GuestHooks
