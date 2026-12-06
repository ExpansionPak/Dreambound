#include "runtime_log.h"

#include <aurora/aurora.h>
#include <SDL3/SDL_iostream.h>
#include <SDL3/SDL_surface.h>

#include <cstring>
#include <vector>

namespace {

#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wc23-extensions"
constexpr unsigned char kIconPng[] = {
#embed "../resources/KirbyWiiRecomp.png"
};
#pragma clang diagnostic pop

std::vector<unsigned char> g_icon;

} // namespace

void ApplyWindowIcon(AuroraConfig& config) {
    SDL_Surface* png = SDL_LoadPNG_IO(SDL_IOFromConstMem(kIconPng, sizeof(kIconPng)), true);
    if (!png) {
        RT_FAIL(RT_TAG_RUNTIME, "window icon decode: %s", SDL_GetError());
        return;
    }
    SDL_Surface* rgba = SDL_ConvertSurface(png, SDL_PIXELFORMAT_RGBA32);
    SDL_DestroySurface(png);
    if (!rgba) {
        RT_FAIL(RT_TAG_RUNTIME, "window icon convert: %s", SDL_GetError());
        return;
    }
    g_icon.resize(static_cast<size_t>(rgba->w) * rgba->h * 4);
    for (int y = 0; y < rgba->h; ++y) {
        std::memcpy(&g_icon[static_cast<size_t>(y) * rgba->w * 4],
                    static_cast<const unsigned char*>(rgba->pixels) + static_cast<size_t>(y) * rgba->pitch,
                    static_cast<size_t>(rgba->w) * 4);
    }
    config.iconRGBA8 = g_icon.data();
    config.iconWidth = static_cast<uint32_t>(rgba->w);
    config.iconHeight = static_cast<uint32_t>(rgba->h);
    SDL_DestroySurface(rgba);
}
