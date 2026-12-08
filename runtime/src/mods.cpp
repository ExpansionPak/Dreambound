#include "mods.h"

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

uint32_t ApiHookAdd(uint32_t address, int kind, WcHookFn fn, void* user, int32_t priority) {
    if (!fn) {
        return 0;
    }
    auto* bridge = new HookBridge{fn, user};
    const auto id = GuestHooks::AddHook(
        address, kind == WC_HOOK_POST ? GuestHooks::HookKind::Post : GuestHooks::HookKind::Pre, CallBridge,
        bridge, priority);
    if (id == 0) {
        delete bridge;
    }
    return id;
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

const WcModApi kApi{
    WC_MOD_API_VERSION, sizeof(WcModApi),
    ApiHookAdd, ApiHookRemove, ApiCallOriginal,
    ApiGprGet, ApiGprSet, ApiFprGet, ApiFprSet,
    ApiRead8, ApiRead16, ApiRead32, ApiReadF32,
    ApiWrite8, ApiWrite16, ApiWrite32, ApiWriteF32,
    ApiLog,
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
    const std::string error = handle ? "" : "LoadLibrary failed";
#else
    void* handle = dlopen(libraryText.c_str(), RTLD_NOW | RTLD_LOCAL);
    auto* init = handle ? reinterpret_cast<WcModInitFn>(dlsym(handle, "wc_mod_init")) : nullptr;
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
    if (const int rc = init(&kApi, &storage->info); rc != 0) {
        RT_LOGF(RT_TAG_MOD, "%s: wc_mod_init returned %d\n", mod.id.c_str(), rc);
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

// enabled, right game, deps met, no conflicts, load order
std::vector<Mod> ActiveMods(const fs::path& dir, const std::string& game) {
    const fs::path listPath = dir / "modlist.toml";
    std::error_code ec;
    if (!fs::is_regular_file(listPath, ec)) {
        return {};
    }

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
                if (toml::find_or<bool>(entry, "enabled", false)) {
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

    std::vector<Mod> mods;
    for (const auto& id : enabledIds) {
        Mod mod;
        if (ReadMod(dir / RuntimeConfigFile::PathFromUtf8(id), mod)) {
            mods.push_back(std::move(mod));
        }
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

std::vector<fs::path> g_textureRoots;

} // namespace

void LoadEnabled() {
    const std::string game = CurrentGameId();
    const auto active = ActiveMods(RuntimeConfigFile::ApplicationDataDirectory() / "mods", game);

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

    for (const Mod& mod : active) {
        RT_LOGF(RT_TAG_MOD, "%s %s loaded\n", mod.id.c_str(), mod.version.c_str());
        if (!mod.code.empty()) {
            LoadCode(mod);
        }
    }
}

// last mod wins, user texture_replacements beats all mods
void LoadTextures() {
    const auto count = static_cast<int32_t>(g_textureRoots.size());
    for (int32_t i = 0; i < count; ++i) {
        aurora::texture::load_replacement_directory(g_textureRoots[i], {.priority = i - count});
    }
}

} // namespace Mods
