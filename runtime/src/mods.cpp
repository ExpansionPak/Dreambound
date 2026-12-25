#include "frame_input.h"
#include "guest_clock.h"
#include "guest_flat_memory.h"
#include <SDL3/SDL_events.h>
#include "mods.h"
#include "input_replay.h"
#include "discord_presence.h"

#include "guest_abi/cpu_context.h"
#include "guest_abi/guest_region.h"
#include "guest_abi/memory.h"
#include "guest_hook_api.h"
#include "hle/riivolution_contract.h"
#include "nand_path.h"
#include "recomp_mod_loader.h"
#include "runtime_config.h"
#include "runtime_log.h"
#include "wc_mod_api.h"

#include <SDL3/SDL_messagebox.h>
#include <dolphin/gx/GXStruct.h>
#include <aurora/texture.hpp>
#include <toml.hpp>

#include <algorithm>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <map>
#include <mutex>
#include <optional>
#include <sstream>
#include <string>
#include <vector>

#if defined(_WIN32)
#include <windows.h>
#else
#include <dlfcn.h>
#endif

namespace fs = std::filesystem;

namespace Mods {
namespace {

struct Mod {
    std::string id;
    std::string name;
    std::string version;
    std::string game;
    fs::path root;
    std::string code;
    std::vector<std::string> depends;
    std::vector<std::string> conflicts;
};

struct HookBridge {
    WcHookFn fn;
    void* user;
};

// one per mod, never freed
struct ModInfoStorage {
    std::string id;
    std::string version;
    std::string root;
    std::string game;
    WcModInfo info;
};

CpuContext* Cpu(WcCpu* cpu) {
    return reinterpret_cast<CpuContext*>(cpu);
}

bool CallBridge(CpuContext* ctx, const GuestHooks::HookCall& call, void* user) {
    const auto* bridge = static_cast<const HookBridge*>(user);
    WcHookCall c{call.target, call.lr, call.sp, {}};
    std::memcpy(c.args, call.args, sizeof(c.args));
    return bridge->fn(reinterpret_cast<WcCpu*>(ctx), &c, bridge->user) != 0;
}

// mods in load order, rank = index; set while a mod inits
std::vector<const ModInfoStorage*> g_ranked;
struct InstalledMod {
    std::string id;
    std::string name;
    std::string version;
    std::string root;
    uint32_t flags;
};
// running ones first, load order
std::vector<InstalledMod> g_installed;
int32_t g_initRank = -1;
std::mutex g_exportMutex;
std::map<std::string, std::pair<void*, int32_t>> g_exports;

int32_t RankOf(const WcModInfo* self) {
    for (size_t i = 0; i < g_ranked.size(); ++i) {
        if (&g_ranked[i]->info == self) {
            return static_cast<int32_t>(i);
        }
    }
    return g_initRank;
}

uint32_t AddModHook(int32_t owner, uint32_t address, int kind, WcHookFn fn, void* user, int32_t priority,
                    uint32_t flags) {
    if (!fn) {
        return 0;
    }
    auto* bridge = new HookBridge{fn, user};
    const auto id = GuestHooks::AddHook(
        address, kind == WC_HOOK_POST ? GuestHooks::HookKind::Post : GuestHooks::HookKind::Pre, CallBridge,
        bridge, priority, owner, (flags & WC_HOOK_YIELD) ? GuestHooks::kHookYield : 0);
    if (id == 0) {
        delete bridge;
    }
    return id;
}

uint32_t ApiHookAdd(uint32_t address, int kind, WcHookFn fn, void* user, int32_t priority) {
    return AddModHook(g_initRank, address, kind, fn, user, priority, 0);
}

uint32_t ApiHookAddEx(const WcModInfo* self, uint32_t address, int kind, WcHookFn fn, void* user,
                      int32_t priority, uint32_t flags) {
    return AddModHook(RankOf(self), address, kind, fn, user, priority, flags);
}

const char* ApiHookOwner(uint32_t address) {
    const int32_t top = GuestHooks::TopOwner(address);
    return top >= 0 && static_cast<size_t>(top) < g_ranked.size() ? g_ranked[top]->id.c_str() : nullptr;
}

int ApiExportFn(const WcModInfo* self, const char* name, void* fn) {
    if (!name || !*name || !fn) {
        return 0;
    }
    const int32_t rank = RankOf(self);
    std::lock_guard<std::mutex> lock(g_exportMutex);
    auto it = g_exports.find(name);
    if (it != g_exports.end() && it->second.second > rank) {
        RT_LOGF(RT_TAG_MOD, "export %s kept from a later mod\n", name);
        return 0;
    }
    g_exports[name] = {fn, rank};
    return 1;
}

void* ApiImportFn(const char* name) {
    if (!name) {
        return nullptr;
    }
    std::lock_guard<std::mutex> lock(g_exportMutex);
    const auto it = g_exports.find(name);
    return it == g_exports.end() ? nullptr : it->second.first;
}

std::mutex g_menuMutex;
std::vector<Mods::MenuEntry> g_menus;

uint32_t ApiMenuAdd(const WcModInfo* self, const char* label, WcMenuFn fn, void* user) {
    if (!label || !*label || !fn) {
        return 0;
    }
    const int32_t rank = RankOf(self);
    std::lock_guard<std::mutex> lock(g_menuMutex);
    g_menus.push_back({rank >= 0 && static_cast<size_t>(rank) < g_ranked.size() ? g_ranked[rank]->id : "",
                       label, fn, user});
    return static_cast<uint32_t>(g_menus.size());
}

int ApiHookRemove(uint32_t id) {
    // bridge leaks
    return GuestHooks::RemoveHook(id) ? 1 : 0;
}

void ApiCallOriginal(uint32_t address, WcCpu* cpu) {
    GuestHooks::CallOriginal(address, Cpu(cpu));
}

uint32_t ApiGprGet(WcCpu* cpu, int index) {
    return index >= 0 && index < 32 ? Cpu(cpu)->gpr[index] : 0;
}

void ApiGprSet(WcCpu* cpu, int index, uint32_t value) {
    if (index >= 0 && index < 32) {
        Cpu(cpu)->gpr[index] = value;
    }
}

double ApiFprGet(WcCpu* cpu, int index) {
    return index >= 0 && index < 32 ? Cpu(cpu)->fpr[index].d : 0.0;
}

void ApiFprSet(WcCpu* cpu, int index, double value) {
    if (index >= 0 && index < 32) {
        Cpu(cpu)->fpr[index].d = value;
    }
}

template <typename Fn>
int Guarded(Fn&& fn) {
    try {
        fn();
        return 1;
    } catch (const Memory::AccessViolation&) {
        return 0;
    }
}

int ApiRead8(uint32_t a, uint8_t* out) { return Guarded([&] { *out = Memory::Read8(a); }); }
int ApiRead16(uint32_t a, uint16_t* out) { return Guarded([&] { *out = Memory::Read16(a); }); }
int ApiRead32(uint32_t a, uint32_t* out) { return Guarded([&] { *out = Memory::Read32(a); }); }
int ApiReadF32(uint32_t a, float* out) { return Guarded([&] { *out = Memory::ReadFloat32(a); }); }
int ApiWrite8(uint32_t a, uint8_t v) { return Guarded([&] { Memory::Write8(a, v); }); }
int ApiWrite16(uint32_t a, uint16_t v) { return Guarded([&] { Memory::Write16(a, v); }); }
int ApiWrite32(uint32_t a, uint32_t v) { return Guarded([&] { Memory::Write32(a, v); }); }
int ApiWriteF32(uint32_t a, float v) { return Guarded([&] { Memory::WriteFloat32(a, v); }); }

void ApiLog(const char* modId, const char* message) {
    RT_LOGF(RT_TAG_MOD, "%s: %s\n", modId ? modId : "?", message ? message : "");
}

bool g_loading = false;
struct FrameHook {
    WcFrameFn fn;
    void* user;
};
std::vector<FrameHook> g_frameHooks;
// optional wc_mod_exit, window close
using WcModExitFn = void (*)();
std::vector<WcModExitFn> g_exitHooks;
std::vector<WcModExitFn> g_readyHooks;

int ApiDeterministicEnable() {
    if (!g_loading) {
        return 0;
    }
    GuestClock::EnableDeterministic();
    return 1;
}

uint32_t ApiFrameHookAdd(WcFrameFn fn, void* user) {
    if (!fn) {
        return 0;
    }
    g_frameHooks.push_back({fn, user});
    return static_cast<uint32_t>(g_frameHooks.size());
}

void ApiPresenceSet(const WcPresence* p) {
    if (!p) {
        DiscordPresence::SetModActivity(std::nullopt);
        return;
    }
    auto str = [](const char* s) { return s ? std::string(s) : std::string(); };
    DiscordPresence::Activity a;
    a.details = str(p->details);
    a.state = str(p->state);
    a.largeImageKey = str(p->large_image);
    a.largeImageText = str(p->large_text);
    a.smallImageKey = str(p->small_image);
    a.smallImageText = str(p->small_text);
    a.partySize = p->party_size;
    a.partyMax = p->party_max;
    a.startTimestamp = p->start;
    DiscordPresence::SetModActivity(std::move(a));
}

int ApiInputGet(int slot, WcInput* out) {
    if (slot < 0 || static_cast<size_t>(slot) >= FrameInput::kSlots || !out) {
        return 0;
    }
    const FrameInput::Input in = FrameInput::Get(static_cast<size_t>(slot));
    *out = WcInput{in.buttons, in.present, in.shake, in.pointer, in.pad, in.pointerX, in.pointerY};
    return 1;
}

int ApiInputSet(int slot, const WcInput* in) {
    if (slot < 0 || static_cast<size_t>(slot) >= FrameInput::kSlots || !in) {
        return 0;
    }
    FrameInput::Input f;
    f.buttons = in->buttons;
    f.present = in->present;
    f.shake = in->shake;
    f.pointer = in->pointer;
    f.pad = in->pad;
    f.pointerX = in->pointer_x;
    f.pointerY = in->pointer_y;
    FrameInput::Set(static_cast<size_t>(slot), f);
    return 1;
}

const uint8_t* ApiHostPointer(uint32_t address) { return GuestFlat::HostPointer(address); }

void ApiPumpEvents() { SDL_PumpEvents(); }

uint32_t ApiCallGuest(WcCpu* cpu, uint32_t address, const uint32_t* args, int count) {
    CpuContext* ctx = Cpu(cpu);
    if (!ctx || count < 0 || count > 8) {
        return 0;
    }
    uint32_t gpr[32];
    PPC_FPR fpr[32];
    std::memcpy(gpr, ctx->gpr, sizeof(gpr));
    std::memcpy(fpr, ctx->fpr, sizeof(fpr));
    const uint32_t cr = ctx->cr, lr = ctx->lr, ctr = ctx->ctr, xer = ctx->xer;
    for (int i = 0; i < count; ++i) {
        ctx->gpr[3 + i] = args[i];
    }
    GuestHooks::CallOriginal(address, ctx);
    const uint32_t result = ctx->gpr[3];
    std::memcpy(ctx->gpr, gpr, sizeof(gpr));
    std::memcpy(ctx->fpr, fpr, sizeof(fpr));
    ctx->cr = cr;
    ctx->lr = lr;
    ctx->ctr = ctr;
    ctx->xer = xer;
    return result;
}

std::mutex g_pointerMutex;
WcPointerFn g_pointerFn = nullptr;
void* g_pointerUser = nullptr;

int ApiPointerSourceSet(const WcModInfo* self, WcPointerFn fn, void* user) {
    std::lock_guard<std::mutex> lock(g_pointerMutex);
    g_pointerFn = fn;
    g_pointerUser = user;
    RT_LOG(RT_TAG_MOD) << (self && self->id ? self->id : "?") << (fn ? " took" : " released")
                       << " the gamepad pointer" << std::endl;
    return 1;
}

int ApiModGet(uint32_t index, WcModEntry* out) {
    if (index >= g_installed.size()) {
        return 0;
    }
    const InstalledMod& m = g_installed[index];
    *out = {m.id.c_str(), m.name.c_str(), m.version.c_str(), m.root.c_str(), m.flags};
    return 1;
}

const WcModApi kApi{
    WC_MOD_API_VERSION, sizeof(WcModApi),
    ApiHookAdd, ApiHookRemove, ApiCallOriginal,
    ApiGprGet, ApiGprSet, ApiFprGet, ApiFprSet,
    ApiRead8, ApiRead16, ApiRead32, ApiReadF32,
    ApiWrite8, ApiWrite16, ApiWrite32, ApiWriteF32,
    ApiLog,
    ApiDeterministicEnable, ApiFrameHookAdd, ApiInputGet, ApiInputSet,
    ApiHostPointer, ApiPumpEvents, ApiCallGuest,
    ApiPresenceSet,
    ApiHookAddEx, ApiHookOwner, ApiExportFn, ApiImportFn,
    ApiMenuAdd, ApiPointerSourceSet,
    ApiModGet,
};

const char* CurrentGameId() {
    return ::GuestRegion::Current() == ::GuestRegion::Id::Kirby ? "SUKE01" : "";
}

const char* CodeKey() {
#if defined(_WIN32)
    return "windows";
#elif defined(__APPLE__)
    return "macos";
#else
    return "linux";
#endif
}

std::vector<std::string> StringArray(const toml::value& doc, const char* key) {
    std::vector<std::string> out;
    if (doc.contains(key) && doc.at(key).is_array()) {
        for (const auto& item : doc.at(key).as_array()) {
            if (item.is_string()) {
                out.push_back(item.as_string());
            }
        }
    }
    return out;
}

bool ReadMod(const fs::path& root, Mod& mod) {
    try {
        const auto doc = toml::parse(root / "mod.toml");
        mod.id = toml::find_or<std::string>(doc, "id", "");
        mod.name = toml::find_or<std::string>(doc, "name", mod.id);
        mod.version = toml::find_or<std::string>(doc, "version", "");
        mod.game = toml::find_or<std::string>(doc, "game", "");
        mod.root = root;
        mod.depends = StringArray(doc, "depends");
        mod.conflicts = StringArray(doc, "conflicts");
        if (doc.contains("code") && doc.at("code").is_table()) {
            mod.code = toml::find_or<std::string>(doc.at("code"), CodeKey(), "");
        }
    } catch (const std::exception& e) {
        RT_LOGF(RT_TAG_MOD, "bad mod.toml in %s: %s\n", RuntimeConfigFile::PathToUtf8(root).c_str(), e.what());
        return false;
    }
    if (mod.id.empty()) {
        RT_LOGF(RT_TAG_MOD, "mod.toml without id in %s\n", RuntimeConfigFile::PathToUtf8(root).c_str());
        return false;
    }
    return true;
}

void LoadCode(const Mod& mod) {
    const fs::path library = mod.root / RuntimeConfigFile::PathFromUtf8(mod.code);
    const std::string libraryText = RuntimeConfigFile::PathToUtf8(library);
#if defined(_WIN32)
    HMODULE handle = LoadLibraryW(library.wstring().c_str());
    auto* init = handle ? reinterpret_cast<WcModInitFn>(GetProcAddress(handle, "wc_mod_init")) : nullptr;
    auto* exitFn = handle ? reinterpret_cast<WcModExitFn>(GetProcAddress(handle, "wc_mod_exit")) : nullptr;
    auto* readyFn = handle ? reinterpret_cast<WcModExitFn>(GetProcAddress(handle, "wc_mod_ready")) : nullptr;
    const std::string error = handle ? "" : "LoadLibrary failed";
#else
    void* handle = dlopen(libraryText.c_str(), RTLD_NOW | RTLD_LOCAL);
    auto* init = handle ? reinterpret_cast<WcModInitFn>(dlsym(handle, "wc_mod_init")) : nullptr;
    auto* exitFn = handle ? reinterpret_cast<WcModExitFn>(dlsym(handle, "wc_mod_exit")) : nullptr;
    auto* readyFn = handle ? reinterpret_cast<WcModExitFn>(dlsym(handle, "wc_mod_ready")) : nullptr;
    const std::string error = handle ? "" : dlerror();
#endif
    if (!handle) {
        RT_LOGF(RT_TAG_MOD, "%s: can't load %s: %s\n", mod.id.c_str(), libraryText.c_str(), error.c_str());
        return;
    }
    if (!init) {
        RT_LOGF(RT_TAG_MOD, "%s: no wc_mod_init in %s\n", mod.id.c_str(), libraryText.c_str());
        return;
    }
    auto* storage = new ModInfoStorage{mod.id, mod.version, RuntimeConfigFile::PathToUtf8(mod.root), CurrentGameId(), {}};
    storage->info = {storage->id.c_str(), storage->version.c_str(), storage->root.c_str(), storage->game.c_str()};
    g_initRank = static_cast<int32_t>(g_ranked.size());
    g_ranked.push_back(storage);
    const int rc = init(&kApi, &storage->info);
    g_initRank = -1;
    if (rc != 0) {
        RT_LOGF(RT_TAG_MOD, "%s: wc_mod_init returned %d\n", mod.id.c_str(), rc);
        return;
    }
    if (exitFn) {
        g_exitHooks.push_back(exitFn);
    }
    if (readyFn) {
        g_readyHooks.push_back(readyFn);
    }
}

// xmls under root/riivolution with active <memory> patches
std::vector<std::string> CodePatchXmls(const fs::path& root, const std::string& game) {
    std::vector<std::string> out;
    std::error_code ec;
    for (const auto& entry : fs::directory_iterator(root / "riivolution", ec)) {
        if (!entry.is_regular_file(ec) || entry.path().extension() != ".xml") {
            continue;
        }
        std::ifstream in(entry.path(), std::ios::binary);
        std::stringstream text;
        text << in.rdbuf();
        const auto disc = RiivolutionContract::ParseString(text.str());
        if (!disc || !disc->IsValidForGame(game, std::nullopt, std::nullopt)) {
            continue;
        }
        const auto patches = disc->GeneratePatches(game);
        if (std::any_of(patches.begin(), patches.end(), [](const auto& p) { return !p.memoryPatches.empty(); })) {
            out.push_back(RuntimeConfigFile::PathToUtf8(entry.path().filename()));
        }
    }
    return out;
}

// logs and returns true on active <memory> patches
bool HasCodePatches(const std::string& who, const fs::path& root, const std::string& game) {
    const auto xmls = CodePatchXmls(root, game);
    if (xmls.empty()) {
        return false;
    }
    std::string line = who + ":";
    for (const auto& xml : xmls) {
        line += " " + xml;
    }
    RT_LOGF(RT_TAG_MOD, "%s patches game code, riivolution code patches don't run\n", line.c_str());
    return true;
}

[[noreturn]] void RefuseCodeMods(const std::vector<std::string>& names) {
    std::string text = "One or more of your mods contain a code mod, it will not run! Talk to the mod author and ask "
                       "them to port it to Dreambound\n\nAffected mods:";
    for (const auto& name : names) {
        text += "\n" + name;
    }
    SDL_ShowSimpleMessageBox(SDL_MESSAGEBOX_WARNING, "", text.c_str(), nullptr);
    std::fflush(nullptr);
    std::_Exit(EXIT_FAILURE);
}

// texture folders only touch the picture, disc files move game memory around
uint32_t KindFlags(const Mod& mod) {
    std::error_code ec;
    return (mod.code.empty() ? 0u : WC_MOD_CODE) | (fs::is_directory(mod.root / "files", ec) ? WC_MOD_FILES : 0u);
}

std::vector<std::string> IdList(const char* env) {
    std::vector<std::string> ids;
    std::stringstream in(env ? env : "");
    for (std::string id; std::getline(in, id, ',');) {
        ids.push_back(id);
    }
    return ids;
}

// netplay session: the only mods allowed, comma separated, in load order
std::optional<std::vector<std::string>> SessionMods() {
    const char* env = std::getenv("DREAMBOUND_SESSION_MODS");
    if (!env || !*env) {
        return std::nullopt;
    }
    return IdList(env);
}

// enabled, right game, deps met, no conflicts, load order
std::vector<Mod> ActiveMods(const fs::path& dir, const std::string& game) {
    const fs::path listPath = dir / "modlist.toml";
    std::error_code ec;
    if (!fs::is_regular_file(listPath, ec)) {
        return {};
    }

    // Dreambound --play --without-mod=<id>, comma separated
    const auto without = IdList(std::getenv("DREAMBOUND_WITHOUT_MODS"));
    std::vector<std::string> enabledIds;
    std::vector<std::string> listedIds;
    try {
        const auto doc = toml::parse(listPath);
        if (doc.contains("mod") && doc.at("mod").is_array()) {
            for (const auto& entry : doc.at("mod").as_array()) {
                const auto id = toml::find_or<std::string>(entry, "id", "");
                if (id.empty()) {
                    continue;
                }
                listedIds.push_back(id);
                if (std::find(without.begin(), without.end(), id) != without.end()) {
                    RT_LOGF(RT_TAG_MOD, "%s: left out for this start\n", id.c_str());
                } else if (toml::find_or<bool>(entry, "enabled", false)) {
                    enabledIds.push_back(id);
                }
            }
        }
    } catch (const std::exception& e) {
        RT_LOGF(RT_TAG_MOD, "bad modlist.toml: %s\n", e.what());
        return {};
    }

    for (const auto& entry : fs::directory_iterator(dir, ec)) {
        const std::string name = RuntimeConfigFile::PathToUtf8(entry.path().filename());
        if (entry.is_directory(ec) && std::find(listedIds.begin(), listedIds.end(), name) == listedIds.end()) {
            RT_LOGF(RT_TAG_MOD, "%s: not in modlist, skipped\n", name.c_str());
        }
    }

    // session mods: a received copy beats ours, one that is off gets turned on
    const char* extraEnv = std::getenv("DREAMBOUND_MODS_EXTRA");
    const fs::path extra = extraEnv && *extraEnv ? RuntimeConfigFile::PathFromUtf8(extraEnv) : fs::path();
    const auto received = [&](const std::string& id) {
        return !extra.empty() && fs::is_regular_file(extra / RuntimeConfigFile::PathFromUtf8(id) / "mod.toml", ec);
    };
    const auto folder = [&](const std::string& id) {
        return (received(id) ? extra : dir) / RuntimeConfigFile::PathFromUtf8(id);
    };
    // received code the player said yes to
    const auto codeOk = IdList(std::getenv("DREAMBOUND_MODS_CODE_OK"));
    if (const auto limit = SessionMods()) {
        for (const auto& id : *limit) {
            if (std::find(enabledIds.begin(), enabledIds.end(), id) == enabledIds.end() &&
                fs::is_regular_file(folder(id) / "mod.toml", ec)) {
                RT_LOGF(RT_TAG_MOD, "%s: on for this online session\n", id.c_str());
                enabledIds.push_back(id);
            }
        }
    }

    std::vector<Mod> mods;
    for (const auto& id : enabledIds) {
        Mod mod;
        if (ReadMod(folder(id), mod)) {
            if (received(id) && (mod.id != id || (KindFlags(mod) & WC_MOD_CODE &&
                                                  std::find(codeOk.begin(), codeOk.end(), id) == codeOk.end()))) {
                RT_LOGF(RT_TAG_MOD, "%s: received mod with code nobody agreed to, refused\n", id.c_str());
                continue;
            }
            mods.push_back(std::move(mod));
        }
    }

    if (const auto limit = SessionMods()) {
        const auto place = [&](const Mod& m) { return std::find(limit->begin(), limit->end(), m.id) - limit->begin(); };
        std::vector<Mod> allowed;
        for (auto& mod : mods) {
            if (place(mod) < static_cast<std::ptrdiff_t>(limit->size())) {
                allowed.push_back(std::move(mod));
            } else {
                RT_LOGF(RT_TAG_MOD, "%s: off for this online session\n", mod.id.c_str());
            }
        }
        std::stable_sort(allowed.begin(), allowed.end(), [&](const Mod& a, const Mod& b) { return place(a) < place(b); });
        mods = std::move(allowed);
    }

    const auto enabled = [&](const std::string& id) {
        return std::any_of(mods.begin(), mods.end(), [&](const Mod& m) { return m.id == id; });
    };
    std::vector<Mod> active;
    for (const auto& mod : mods) {
        if (!mod.game.empty() && !game.empty() && mod.game != game) {
            RT_LOGF(RT_TAG_MOD, "%s: for %s, skipped\n", mod.id.c_str(), mod.game.c_str());
            continue;
        }
        const auto missing = std::find_if(mod.depends.begin(), mod.depends.end(),
                                          [&](const std::string& d) { return !enabled(d); });
        if (missing != mod.depends.end()) {
            RT_LOGF(RT_TAG_MOD, "%s: needs %s, skipped\n", mod.id.c_str(), missing->c_str());
            continue;
        }
        const auto clash = std::find_if(mod.conflicts.begin(), mod.conflicts.end(), enabled);
        if (clash != mod.conflicts.end()) {
            RT_LOGF(RT_TAG_MOD, "%s: conflicts with %s, skipped\n", mod.id.c_str(), clash->c_str());
            continue;
        }
        active.push_back(mod);
    }
    return active;
}

void ListInstalled(const fs::path& dir, const std::vector<Mod>& active, const std::string& game) {
    const auto add = [](const Mod& mod, uint32_t on) {
        g_installed.push_back(
            {mod.id, mod.name, mod.version, RuntimeConfigFile::PathToUtf8(mod.root), on | KindFlags(mod)});
    };
    for (const Mod& mod : active) {
        add(mod, WC_MOD_ON);
    }
    std::error_code ec;
    for (const auto& entry : fs::directory_iterator(dir, ec)) {
        Mod mod;
        if (!fs::is_regular_file(entry.path() / "mod.toml", ec) || !ReadMod(entry.path(), mod) ||
            RuntimeConfigFile::PathToUtf8(entry.path().filename()) != mod.id ||
            (!mod.game.empty() && !game.empty() && mod.game != game) ||
            std::any_of(active.begin(), active.end(), [&](const Mod& m) { return m.id == mod.id; })) {
            continue;
        }
        add(mod, 0);
    }
}

std::vector<fs::path> g_textureRoots;

} // namespace

void LoadEnabled() {
    const std::string game = CurrentGameId();
    const fs::path modsDir = RuntimeConfigFile::ApplicationDataDirectory() / "mods";
    const auto active = ActiveMods(modsDir, game);
    // before any mod starts, they may ask right away
    ListInstalled(modsDir, active, game);

    // riivolution code patches can't run, mods with [code] are exempt
    if (!game.empty()) {
        std::vector<std::string> codeMods;
        for (const auto& root : RuntimeConfigFile::OverlayRoots()) {
            const fs::path path = RuntimeNandPath::ResolveConfiguredPath(root);
            if (HasCodePatches(root, path, game)) {
                codeMods.push_back(RuntimeConfigFile::PathToUtf8(path.filename()));
            }
        }
        for (const Mod& mod : active) {
            if (mod.code.empty() && HasCodePatches(mod.id, mod.root / "files", game)) {
                codeMods.push_back(mod.version.empty() ? mod.name : mod.name + " " + mod.version);
            }
        }
        if (!codeMods.empty()) {
            RefuseCodeMods(codeMods);
        }
    }

    // first registered root wins
    std::error_code ec;
    for (auto it = active.rbegin(); it != active.rend(); ++it) {
        const fs::path files = it->root / "files";
        if (fs::is_directory(files, ec)) {
            RecompMod::RegisterDvdOverlayRoot(RuntimeConfigFile::PathToUtf8(files));
        }
    }

    for (const Mod& mod : active) {
        if (fs::is_directory(mod.root / "textures", ec)) {
            g_textureRoots.push_back(mod.root / "textures");
        }
    }

    g_loading = true;
    std::string summary;
    for (const Mod& mod : active) {
        summary += (summary.empty() ? "" : " ") + mod.id + "@" + mod.version;
    }
    InputReplay::SetMods(summary);
    for (const Mod& mod : active) {
        RT_LOGF(RT_TAG_MOD, "%s %s loaded\n", mod.id.c_str(), mod.version.c_str());
        if (!mod.code.empty()) {
            LoadCode(mod);
        }
    }
    for (WcModExitFn fn : g_readyHooks) {
        fn();
    }
    g_loading = false;
}

void RunFrameHooks() {
    for (const FrameHook& hook : g_frameHooks) {
        hook.fn(hook.user);
    }
}

void RunExitHooks() {
    for (WcModExitFn fn : g_exitHooks) {
        fn();
    }
}

// last mod wins, user texture_replacements beats all mods
void LoadTextures() {
    const auto count = static_cast<int32_t>(g_textureRoots.size());
    for (int32_t i = 0; i < count; ++i) {
        aurora::texture::load_replacement_directory(g_textureRoots[i], {.priority = i - count});
    }
}

std::vector<MenuEntry> Menus() {
    std::lock_guard<std::mutex> lock(g_menuMutex);
    return g_menus;
}

bool PointerSource(int slot, const WcPad& pad, float dt, int16_t& x, int16_t& y, bool& visible) {
    std::lock_guard<std::mutex> lock(g_pointerMutex);
    if (!g_pointerFn) return false;
    visible = g_pointerFn(slot, &pad, dt, &x, &y, g_pointerUser) != 0;
    return true;
}

} // namespace Mods
