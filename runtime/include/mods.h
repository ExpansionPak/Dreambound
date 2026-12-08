#pragma once

// UserData/mods, modlist.toml order, last wins

namespace Mods {

// after registry finalize, before boot
void LoadEnabled();

// textures/ of each mod, after aurora_initialize
void LoadTextures();

} // namespace Mods
