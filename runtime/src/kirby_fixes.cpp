#include "kirby_fixes.h"

#include "guest_abi/guest_region.h"
#include "guest_abi/memory_access.h"
#include "guest_hook_api.h"
#include "music_attenuation.h"
#include "wiimote/wiimote_emulated.h"

#include <cstdint>
#include <iostream>

extern "C" void OS__SleepTicks_HLE_801aaca8(CpuContext* ctx);

namespace KirbyFixes {
namespace {

// gfx::RenderSetting::type(Type), 1 = aa top/bottom halves
constexpr uint32_t kRenderSettingType = 0x8019E434;
// minigames only, stages need aa halves for kirby's shadow
constexpr uint32_t kGunShootCt = 0x8067388C;
constexpr uint32_t kGunShootDt = 0x80673DD0;
constexpr uint32_t kSetsunaCt = 0x8067414C;
constexpr uint32_t kSetsunaDt = 0x80674630;

// scn::step::hero::Hid::update once a frame, Hid::accel(out vec3, hid) for every shake reader
constexpr uint32_t kHeroHidUpdate = 0x804EE314;
constexpr uint32_t kHeroHidAccel = 0x804EE7AC;
// game counts a frame delta over 0.4g as shaking
constexpr float kShakeSwing = 1.5f;

// nw4r::snd::SoundPlayer::SetVolume(this, f1), bgm fades land here before the poll sees them
constexpr uint32_t kSoundPlayerSetVolume = 0x80113FB0;
uint32_t g_hidTick[4] = {};

// ninja dojo: setsuna::input::InputManager::updateMain once a frame, Accessor(+0 channel)::isSwing / swingTime
constexpr uint32_t kSetsunaInputUpdate = 0x8068E930;
constexpr uint32_t kSetsunaIsSwing = 0x8068CA0C;
constexpr uint32_t kSetsunaSwingTime = 0x8068CA88;
bool g_swingHeld[4] = {};
bool g_swingPress[4] = {};

// movie decoder thread asking how many frames are still queued, r27 = player
constexpr uint32_t kMovieQueuedFrames = 0x80150560;
constexpr uint32_t kMovieLrPlaying = 0x801DC30C;
constexpr uint32_t kMovieLrDraining = 0x801DC13C;
constexpr uint32_t kMovieDecodedLast = 9;
constexpr uint32_t kTicksPerMs = 60750;

int g_minigame = 0;
uint32_t g_forcedSetting = 0;

bool OnRenderSettingType(CpuContext* ctx, const GuestHooks::HookCall& call, void*)
{
    if (g_minigame <= 0 || call.args[1] == 0) return true;
    // aa halves break the display copy in minigames, normal pass
    ctx->gpr[4] = 0;
    g_forcedSetting = call.args[0];
    std::cout << "[kirby-fixes] aa halves off" << std::endl;
    return true;
}

bool OnMinigameCt(CpuContext*, const GuestHooks::HookCall&, void*)
{
    ++g_minigame;
    return true;
}

bool OnMinigameDt(CpuContext*, const GuestHooks::HookCall&, void*)
{
    if (g_minigame > 0) --g_minigame;
    if (g_minigame == 0 && g_forcedSetting != 0) {
        // what type(1) would have written
        MemoryInline::FlatWrite32(g_forcedSetting + 4, 1);
        MemoryInline::FlatWrite8(g_forcedSetting + 12, 1);
        g_forcedSetting = 0;
        std::cout << "[kirby-fixes] aa halves back" << std::endl;
    }
    return true;
}

uint32_t HidSlot(uint32_t hid)
{
    return MemoryInline::FlatRead32(MemoryInline::FlatRead32(hid) + 92);
}

bool OnHeroHidUpdate(CpuContext*, const GuestHooks::HookCall& call, void*)
{
    const uint32_t slot = HidSlot(call.args[0]);
    if (slot < 4) ++g_hidTick[slot];
    return true;
}

// shake button -> accel swinging every frame, game's own detectors do the rest
bool OnHeroHidAccel(CpuContext*, const GuestHooks::HookCall& call, void*)
{
    const uint32_t out = call.args[0];
    const uint32_t slot = HidSlot(call.args[1]);
    if (slot >= 4 || !Wiimote::ShakeHeld(slot)) return true;
    const float x = MemoryInline::FlatReadFloat32(out);
    MemoryInline::FlatWriteFloat32(out, x + ((g_hidTick[slot] & 1) ? kShakeSwing : -kShakeSwing));
    return true;
}

bool OnSetsunaInputUpdate(CpuContext*, const GuestHooks::HookCall&, void*)
{
    for (size_t slot = 0; slot < 4; ++slot) {
        const bool held = Wiimote::ShakeHeld(slot);
        g_swingPress[slot] = held && !g_swingHeld[slot];
        g_swingHeld[slot] = held;
    }
    return true;
}

// shake press = swing at the start of the frame, fake accel while held is ignored, real remotes untouched
bool OnSetsunaIsSwing(CpuContext* ctx, const GuestHooks::HookCall& call, void*)
{
    const uint32_t slot = MemoryInline::FlatRead32(call.args[0]);
    if (slot >= 4 || !g_swingHeld[slot]) return true;
    ctx->gpr[3] = g_swingPress[slot] ? 1 : 0;
    return false;
}

bool OnSetsunaSwingTime(CpuContext* ctx, const GuestHooks::HookCall& call, void*)
{
    const uint32_t slot = MemoryInline::FlatRead32(call.args[0]);
    if (slot >= 4 || !g_swingHeld[slot]) return true;
    ctx->fpr[1].d = 0.0;
    return false;
}

bool OnSoundPlayerSetVolume(CpuContext* ctx, const GuestHooks::HookCall& call, void*)
{
    MusicAttenuation::SetSoundPlayerVolume(call.args[0], static_cast<float>(ctx->fpr[1].d));
    return false;
}

// both waits poll with no sleep, a wii vsync interrupts them, here the main thread never ran again
bool OnMovieQueuedFrames(CpuContext* ctx, const GuestHooks::HookCall& call, void*)
{
    const bool waiting = call.lr == kMovieLrDraining ||
                         (call.lr == kMovieLrPlaying &&
                          MemoryInline::FlatRead8(ctx->gpr[27] + kMovieDecodedLast) != 0);
    if (!waiting) return true;
    ctx->gpr[3] = 0;
    ctx->gpr[4] = kTicksPerMs;
    OS__SleepTicks_HLE_801aaca8(ctx);
    ctx->gpr[3] = call.args[0];
    ctx->gpr[4] = call.args[1];
    ctx->lr = call.lr;
    return true;
}

} // namespace

void Install()
{
    if (::GuestRegion::Current() != ::GuestRegion::Id::Kirby) return;
    const struct {
        uint32_t address;
        bool (*fn)(CpuContext*, const GuestHooks::HookCall&, void*);
    } hooks[] = {
        {kRenderSettingType, OnRenderSettingType},
        {kGunShootCt, OnMinigameCt},
        {kGunShootDt, OnMinigameDt},
        {kSetsunaCt, OnMinigameCt},
        {kSetsunaDt, OnMinigameDt},
        {kSoundPlayerSetVolume, OnSoundPlayerSetVolume},
        {kMovieQueuedFrames, OnMovieQueuedFrames},
    };
    for (const auto& h : hooks) {
        if (!GuestHooks::AddHook(h.address, GuestHooks::HookKind::Pre, h.fn)) {
            std::cout << "[kirby-fixes] hook rejected at 0x" << std::hex << h.address << std::dec << std::endl;
        }
    }
    if (!GuestHooks::AddHook(kSetsunaInputUpdate, GuestHooks::HookKind::Post, OnSetsunaInputUpdate) ||
        !GuestHooks::AddHook(kSetsunaIsSwing, GuestHooks::HookKind::Pre, OnSetsunaIsSwing) ||
        !GuestHooks::AddHook(kSetsunaSwingTime, GuestHooks::HookKind::Pre, OnSetsunaSwingTime)) {
        std::cout << "[kirby-fixes] ninja dojo hook rejected" << std::endl;
    }
    if (!GuestHooks::AddHook(kHeroHidUpdate, GuestHooks::HookKind::Post, OnHeroHidUpdate) ||
        !GuestHooks::AddHook(kHeroHidAccel, GuestHooks::HookKind::Post, OnHeroHidAccel)) {
        std::cout << "[kirby-fixes] hero hid hook rejected" << std::endl;
    }
}

} // namespace KirbyFixes
