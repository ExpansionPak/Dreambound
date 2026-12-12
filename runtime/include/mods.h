#pragma once

#include "wc_mod_api.h"

#include <string>
#include <vector>

// UserData/mods, modlist.toml order, last wins

namespace Mods {

// after registry finalize, before boot
void LoadEnabled();

// textures/ of each mod, after aurora_initialize
void LoadTextures();

// det mode frame boundary
void RunFrameHooks();

// window close, before _Exit
void RunExitHooks();

struct MenuEntry {
    std::string mod;
    std::string label;
    WcMenuFn fn;
    void* user;
};

// F10 Mods menu
std::vector<MenuEntry> Menus();

} // namespace Mods
