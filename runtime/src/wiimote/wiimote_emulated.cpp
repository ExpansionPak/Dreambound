// emulated wii remote

#include "savestate.h"
#include "frame_input.h"
#include "guest_clock.h"
#include "wiimote_emulated.h"

#include "guest_abi/guest_region.h"
#include "discord_presence.h"
#include "input_bindings.h"
#include "mods.h"
#include "runtime_config.h"
#include "runtime_log.h"

#include <dolphin/pad.h>
#include <SDL3/SDL_keyboard.h>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstdlib>
#include <cstring>
#include <deque>
#include <mutex>

extern "C" bool PAD_HLE_RumbleEnabled();

namespace Wiimote {
namespace {

using Clock = std::chrono::steady_clock;
using Report = std::vector<uint8_t>;

constexpr uint16_t kLeft = 0x0100, kRight = 0x0200, kDown = 0x0400, kUp = 0x0800, kPlus = 0x1000;
constexpr uint16_t kTwo = 0x0001, kOne = 0x0002, kB = 0x0004, kA = 0x0008, kMinus = 0x0010;
constexpr uint8_t kZeroG = 0x80, kOneG = 0x9A;
constexpr size_t kEepromSize = 0x1700;
constexpr size_t kSlots = 4;
constexpr auto kReportInterval = std::chrono::milliseconds(10);
constexpr auto kPadPollInterval = std::chrono::milliseconds(4);
constexpr int kStickThreshold = 0x30;
// pointer fields are c stick units x16
constexpr int kPointerScale = 16;
constexpr uint8_t kTriggerThreshold = 0x80;

struct Input {
    uint16_t buttons = 0;
    bool shake = false;
    bool pointer = false;
    int pointerX = 0;
    int pointerY = 0;
};

// one PADRead for all slots
void PadSnapshot(PADStatus (&out)[PAD_CHANMAX]) {
    static std::mutex mutex;
    static PADStatus pads[PAD_CHANMAX]{};
    static Clock::time_point last{};
    std::lock_guard<std::mutex> lock(mutex);
    const auto now = Clock::now();
    if (now - last >= kPadPollInterval) {
        static const bool init = (PADInit(), true);
        (void)init;
        PADRead(pads);
        last = now;
    }
    std::memcpy(out, pads, sizeof(pads));
}

// real gamepad on the port
bool PadPresent(size_t slot) {
    PADStatus pads[PAD_CHANMAX];
    PadSnapshot(pads);
    return pads[slot].err == PAD_ERR_NONE && PADGetIndexForPort(static_cast<u32>(slot)) >= 0;
}

// classic controller patch layout
// unfocused windows get nothing unless [input] background_input
bool Unfocused() {
    static const bool background = RuntimeConfigFile::BackgroundInput();
    return !background && SDL_GetKeyboardFocus() == nullptr;
}

// seconds since this slot's last sample, det mode one frame
float PointerDt(size_t slot) {
    if (GuestClock::Deterministic()) return 1.0f / 60.0f;
    static std::mutex mutex;
    static Clock::time_point last[kSlots]{};
    std::lock_guard<std::mutex> lock(mutex);
    const auto now = Clock::now();
    const float dt = last[slot] == Clock::time_point{} ? 0.0f : std::chrono::duration<float>(now - last[slot]).count();
    last[slot] = now;
    return std::clamp(dt, 0.0f, 0.05f);
}

// c stick moves the pointer, relative, was the controller-aim mod
constexpr float kAimRange = 110.0f;
constexpr float kAimStickMax = 100.0f;
constexpr float kAimDeadzone = 0.14f;
constexpr float kAimCurve = 2.0f;
// screen widths per second at full tilt
constexpr float kAimSpeed = 0.6f;
constexpr float kAimAspect = 16.0f / 9.0f;
constexpr float kAimRampDelay = 0.2f;
constexpr float kAimRampTime = 0.35f;
constexpr float kAimRampBoost = 1.4f;
constexpr float kAimFullTilt = 0.95f;

struct Aim {
    float x = 0.0f;
    float y = 0.0f;
    float tilt = 0.0f;
};

void AimPointer(size_t slot, const PADStatus& p, float dt, int& outX, int& outY) {
    static Aim aims[kSlots];
    Aim& a = aims[slot];
    float sx = p.substickX / kAimStickMax;
    float sy = -p.substickY / kAimStickMax;
    const float mag = std::sqrt(sx * sx + sy * sy);
    if (mag > kAimDeadzone) {
        const float unit = std::min(mag, 1.0f);
        const float m = std::pow((unit - kAimDeadzone) / (1.0f - kAimDeadzone), kAimCurve);
        a.tilt = unit >= kAimFullTilt ? a.tilt + dt : 0.0f;
        const float ramp = std::clamp((a.tilt - kAimRampDelay) / kAimRampTime, 0.0f, 1.0f);
        const float speed = m * kAimSpeed * 2.0f * (1.0f + (kAimRampBoost - 1.0f) * ramp);
        a.x = std::clamp(a.x + sx / mag * speed * dt, -1.0f, 1.0f);
        a.y = std::clamp(a.y + sy / mag * speed * kAimAspect * dt, -1.0f, 1.0f);
    } else {
        a.tilt = 0.0f;
    }
    outX = static_cast<int>(std::lround(a.x * kAimRange * kPointerScale));
    outY = static_cast<int>(std::lround(a.y * kAimRange * kPointerScale));
}

Input SampleHostInput(size_t slot) {
    Input in;
    if (InputBindings::InputBlocked() || Unfocused()) return in;
    PADStatus pads[PAD_CHANMAX];
    PadSnapshot(pads);
    bool left = false, right = false, up = false, down = false;
    const PADStatus& p = pads[slot];
    if (p.err == PAD_ERR_NONE) {
        const uint16_t b = p.button;
        left = (b & PAD_BUTTON_LEFT) || p.stickX < -kStickThreshold;
        right = (b & PAD_BUTTON_RIGHT) || p.stickX > kStickThreshold;
        up = (b & PAD_BUTTON_UP) || p.stickY > kStickThreshold;
        down = (b & PAD_BUTTON_DOWN) || p.stickY < -kStickThreshold;
        if (b & PAD_BUTTON_A) in.buttons |= kTwo;
        if (b & PAD_BUTTON_B) in.buttons |= kOne;
        if (b & PAD_BUTTON_X) in.shake = true;
        if (b & PAD_BUTTON_Y) in.buttons |= kMinus;
        if ((b & (PAD_TRIGGER_L | PAD_TRIGGER_R)) || p.triggerLeft > kTriggerThreshold ||
            p.triggerRight > kTriggerThreshold) in.buttons |= kA;
        if (b & PAD_BUTTON_START) in.buttons |= kPlus;
        int16_t px = 0, py = 0;
        bool visible = false;
        const float dt = PointerDt(slot);
        const WcPad pad{p.stickX, p.stickY, p.substickX, p.substickY, p.triggerLeft, p.triggerRight, p.button};
        if (Mods::PointerSource(static_cast<int>(slot), pad, dt, px, py, visible)) {
            in.pointer = visible; in.pointerX = px; in.pointerY = py;
        } else {
            in.pointer = true;
            AimPointer(slot, p, dt, in.pointerX, in.pointerY);
        }
    }
    if (slot == 0 && SDL_GetKeyboardFocus() != nullptr) {
        const bool* k = SDL_GetKeyboardState(nullptr);
        if (k) {
            left |= k[SDL_SCANCODE_LEFT]; right |= k[SDL_SCANCODE_RIGHT];
            up |= k[SDL_SCANCODE_UP]; down |= k[SDL_SCANCODE_DOWN];
            if (k[SDL_SCANCODE_X]) in.buttons |= kTwo;
            if (k[SDL_SCANCODE_Z]) in.buttons |= kOne;
            if (k[SDL_SCANCODE_A]) in.buttons |= kA;
            if (k[SDL_SCANCODE_S]) in.buttons |= kB;
            if (k[SDL_SCANCODE_RETURN]) in.buttons |= kPlus;
            if (k[SDL_SCANCODE_BACKSPACE] || k[SDL_SCANCODE_RSHIFT]) in.buttons |= kMinus;
            if (k[SDL_SCANCODE_C]) in.shake = true;
        }
    }
    // sideways d-pad
    if (left) in.buttons |= kUp;
    if (right) in.buttons |= kDown;
    if (up) in.buttons |= kRight;
    if (down) in.buttons |= kLeft;
    return in;
}

FrameInput::Input g_latched[FrameInput::kSlots]{};
std::atomic<bool> g_shakeHeld[FrameInput::kSlots]{};

Input ReadHostInput(size_t slot) {
    if (!GuestClock::Deterministic()) return SampleHostInput(slot);
    const FrameInput::Input& f = g_latched[slot];
    Input in;
    in.buttons = f.buttons;
    in.shake = f.shake != 0;
    in.pointer = f.pointer != 0;
    in.pointerX = f.pointerX;
    in.pointerY = f.pointerY;
    return in;
}

uint8_t Checksum(const uint8_t* d, size_t n) {
    unsigned s = 0x55;
    for (size_t i = 0; i < n; ++i) s += d[i];
    return static_cast<uint8_t>(s);
}

class EmulatedRemote {
public:
    explicit EmulatedRemote(size_t slot) : m_slot(slot) {
        // dolphin default calibration
        const uint8_t ir[10] = {0x7F, 0x5D, 0x03, 0x80, 0x5D, 0x80, 0xA2, 0xB8, 0x7F, 0xA2};
        const uint8_t accel[9] = {kZeroG, kZeroG, kZeroG, 0, kOneG, kOneG, kOneG, 0, 0};
        for (size_t base : {size_t(0x00), size_t(0x0B)}) {
            std::memcpy(&m_eeprom[base], ir, sizeof(ir));
            m_eeprom[base + 10] = Checksum(ir, sizeof(ir));
        }
        for (size_t base : {size_t(0x16), size_t(0x20)}) {
            std::memcpy(&m_eeprom[base], accel, sizeof(accel));
            m_eeprom[base + 9] = Checksum(accel, sizeof(accel));
        }
    }

    // slot 0 always has the keyboard
    bool Present() const {
        if (GuestClock::Deterministic()) return g_latched[m_slot].present != 0;
        return m_slot == 0 || PadPresent(m_slot);
    }

    bool Attached() const { return !m_asleep && Present(); }

    bool ConsumeWake() {
        const bool present = Present();
        if (present && !m_wasPresent) m_wake = true;
        m_wasPresent = present;
        if (!present) return false;
        if (m_asleep) {
            if (ReadHostInput(m_slot).buttons == 0) return false;
            m_asleep = false;
            m_wake = true;
        }
        const bool w = m_wake; m_wake = false; return w;
    }

    void LinkChanged(Bluetooth::LinkState state) {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_linked = state == Bluetooth::LinkState::Ready;
        m_pending.clear();
        m_mode = 0x30; m_continuous = false; m_lastSent = {}; m_lastButtons = 0; m_resend = true;
        if (m_linked) RT_LOG(RT_TAG_HLE) << "Emulated Wii Remote " << (m_slot + 1) << " connected to the game" << std::endl;
        else if (state == Bluetooth::LinkState::Down) SetRumble(false);
    }

    bool Linked() {
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_linked;
    }

    void GuestDisconnect() {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_asleep = true; m_linked = false; m_pending.clear();
        SetRumble(false);
    }

    void Output(const uint8_t* r, size_t size) {
        if (size < 2) return;
        std::lock_guard<std::mutex> lock(m_mutex);
        SetRumble(r[1] & 0x01);
        const bool ack = r[1] & 0x02;
        const bool enable = r[1] & 0x04;
        switch (r[0]) {
        case 0x10: break;
        case 0x11: m_leds = r[1] >> 4; if (ack) Ack(r[0], 0); break;
        case 0x12:
            if (size >= 3) { m_continuous = enable; m_mode = r[2]; m_resend = true; }
            if (ack) Ack(r[0], 0);
            break;
        case 0x13: case 0x1A: m_ir = enable; if (ack) Ack(r[0], 0); break;
        case 0x14: m_speaker = enable; if (ack) Ack(r[0], 0); break;
        case 0x19: if (ack) Ack(r[0], 0); break;
        case 0x15: Status(); break;
        case 0x16: WriteMemory(r, size); break;
        case 0x17: ReadMemory(r, size); break;
        case 0x18: break; // speaker data
        default: if (ack) Ack(r[0], 0); break;
        }
    }

    bool Pop(Report& out) {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (!m_pending.empty()) { out = std::move(m_pending.front()); m_pending.pop_front(); return true; }
        if (!m_linked) return false;
        const auto now = GuestClock::Now();
        const Input in = ReadHostInput(m_slot);
        g_shakeHeld[m_slot] = in.shake;
        // button changes skip the interval
        if (in.buttons == m_lastButtons && !m_resend && now - m_lastSent < kReportInterval) return false;
        const bool accelMode = m_mode == 0x31 || m_mode == 0x33 || m_mode == 0x35 || m_mode == 0x37;
        const bool irMode = m_mode == 0x33 || m_mode == 0x36 || m_mode == 0x37;
        if (!m_resend && !m_continuous && !accelMode && !(irMode && m_ir) && in.buttons == m_lastButtons) return false;
        m_lastButtons = in.buttons; m_lastSent = now; m_resend = false;
        out = Data(in);
        return true;
    }

private:
    void SetRumble(bool on) {
        if (on == m_rumble) return;
        m_rumble = on;
        if (!on || PAD_HLE_RumbleEnabled()) PADControlMotor(static_cast<s32>(m_slot), on ? PAD_MOTOR_RUMBLE : PAD_MOTOR_STOP);
    }

    void PushButtons(Report& r) {
        r.push_back(static_cast<uint8_t>(m_lastButtons >> 8));
        r.push_back(static_cast<uint8_t>(m_lastButtons));
    }

    void Ack(uint8_t id, uint8_t error) {
        Report r{0x22}; PushButtons(r); r.push_back(id); r.push_back(error);
        m_pending.push_back(std::move(r));
    }

    void Status() {
        Report r{0x20}; PushButtons(r);
        r.push_back(static_cast<uint8_t>((m_leds << 4) | (m_ir ? 0x08 : 0) | (m_speaker ? 0x04 : 0)));
        r.push_back(0); r.push_back(0);
        r.push_back(0xC8); // battery, 4 bars
        m_pending.push_back(std::move(r));
    }

    uint8_t* Register(uint8_t space, uint16_t addr) {
        switch (space) {
        case 0xA2: return &m_regSpeaker[addr & 0xFF];
        case 0xB0: return &m_regIr[addr & 0xFF];
        default: return nullptr; // no extension
        }
    }

    void WriteMemory(const uint8_t* r, size_t size) {
        if (size < 22) { Ack(0x16, 8); return; }
        const bool reg = r[1] & 0x04;
        const uint16_t addr = static_cast<uint16_t>((r[3] << 8) | r[4]);
        const size_t n = std::min<size_t>(r[5], 16);
        uint8_t error = 0;
        for (size_t i = 0; i < n; ++i) {
            if (reg) {
                uint8_t* p = Register(r[2], static_cast<uint16_t>(addr + i));
                if (!p) { error = 7; break; }
                *p = r[6 + i];
            } else {
                if (addr + i >= kEepromSize) { error = 8; break; }
                m_eeprom[addr + i] = r[6 + i];
            }
        }
        Ack(0x16, error);
    }

    void ReadMemory(const uint8_t* r, size_t size) {
        if (size < 7) return;
        const bool reg = r[1] & 0x04;
        uint16_t addr = static_cast<uint16_t>((r[3] << 8) | r[4]);
        size_t left = static_cast<size_t>((r[5] << 8) | r[6]);
        while (left > 0) {
            const size_t n = std::min<size_t>(left, 16);
            uint8_t data[16]{};
            uint8_t error = 0;
            for (size_t i = 0; i < n && !error; ++i) {
                if (reg) {
                    uint8_t* p = Register(r[2], static_cast<uint16_t>(addr + i));
                    if (!p) error = 7; else data[i] = *p;
                } else if (addr + i >= kEepromSize) {
                    error = 8;
                } else {
                    data[i] = m_eeprom[addr + i];
                }
            }
            Report out{0x21}; PushButtons(out);
            out.push_back(static_cast<uint8_t>(((n - 1) << 4) | error));
            out.push_back(static_cast<uint8_t>(addr >> 8)); out.push_back(static_cast<uint8_t>(addr));
            out.insert(out.end(), data, data + 16);
            m_pending.push_back(std::move(out));
            if (error) break;
            addr = static_cast<uint16_t>(addr + n); left -= n;
        }
    }

    Report Data(const Input& in) {
        Report r{m_mode};
        PushButtons(r);
        uint8_t ax = kZeroG, ay = kZeroG, az = kOneG;
        if (in.shake) {
            const bool phase = (++m_shakeTick / 2) & 1;
            ax = phase ? 0xE8 : 0x18; ay = phase ? 0x18 : 0xE8; az = phase ? 0xE8 : 0x30;
        }
        auto accel = [&] { r.push_back(ax); r.push_back(ay); r.push_back(az); };
        auto fill = [&](size_t n, uint8_t v) { r.insert(r.end(), n, v); };
        // c stick pointer, two sensor bar dots
        int dots[2][2] = {{0x3FF, 0x3FF}, {0x3FF, 0x3FF}};
        if (m_ir && in.pointer) {
            const int cx = 512 - in.pointerX * 3 / kPointerScale, cy = 384 + in.pointerY * 2 / kPointerScale;
            dots[0][0] = std::clamp(cx - 100, 0, 1023); dots[0][1] = std::clamp(cy, 0, 767);
            dots[1][0] = std::clamp(cx + 100, 0, 1023); dots[1][1] = dots[0][1];
        }
        auto irExtended = [&] {
            for (int i = 0; i < 4; ++i) {
                if (i < 2 && dots[i][0] != 0x3FF) {
                    const int x = dots[i][0], y = dots[i][1];
                    r.push_back(static_cast<uint8_t>(x)); r.push_back(static_cast<uint8_t>(y));
                    r.push_back(static_cast<uint8_t>(((y >> 8) << 6) | ((x >> 8) << 4) | 0x03));
                } else {
                    fill(3, 0xFF);
                }
            }
        };
        auto irBasic = [&] {
            const int x1 = dots[0][0], y1 = dots[0][1], x2 = dots[1][0], y2 = dots[1][1];
            r.push_back(static_cast<uint8_t>(x1)); r.push_back(static_cast<uint8_t>(y1));
            r.push_back(static_cast<uint8_t>(((y1 >> 8) << 6) | ((x1 >> 8) << 4) | ((y2 >> 8) << 2) | (x2 >> 8)));
            r.push_back(static_cast<uint8_t>(x2)); r.push_back(static_cast<uint8_t>(y2));
            fill(5, 0xFF);
        };
        switch (m_mode) {
        case 0x30: break;
        case 0x31: accel(); break;
        case 0x32: fill(8, 0); break;
        case 0x33: accel(); irExtended(); break;
        case 0x34: fill(19, 0); break;
        case 0x35: accel(); fill(16, 0); break;
        case 0x36: irBasic(); fill(9, 0); break;
        case 0x37: accel(); irBasic(); fill(6, 0); break;
        case 0x3D: r.resize(1); fill(21, 0); break;
        default: r[0] = 0x30; break;
        }
        return r;
    }

public:
    void SaveState(Savestate::Writer& w) {
        std::lock_guard<std::mutex> lock(m_mutex);
        w.Pod(static_cast<uint32_t>(m_pending.size()));
        for (const Report& r : m_pending) w.Vec(r);
        w.Pod(m_eeprom); w.Pod(m_regSpeaker); w.Pod(m_regIr);
        w.Pod(m_mode); w.Pod(m_leds); w.Pod(m_continuous); w.Pod(m_ir); w.Pod(m_speaker);
        w.Pod(m_rumble); w.Pod(m_linked); w.Pod(m_asleep); w.Pod(m_wake); w.Pod(m_wasPresent);
        w.Pod(m_lastButtons); w.Pod(m_resend); w.Pod(m_shakeTick); w.Pod(m_lastSent);
    }

    void LoadState(Savestate::Reader& r) {
        std::lock_guard<std::mutex> lock(m_mutex);
        uint32_t count = 0;
        r.Pod(count);
        m_pending.clear();
        for (uint32_t i = 0; i < count && r.Ok(); ++i) {
            Report report;
            r.Vec(report);
            m_pending.push_back(std::move(report));
        }
        r.Pod(m_eeprom); r.Pod(m_regSpeaker); r.Pod(m_regIr);
        r.Pod(m_mode); r.Pod(m_leds); r.Pod(m_continuous); r.Pod(m_ir); r.Pod(m_speaker);
        bool rumble = false;
        uint16_t lastButtons = 0;
        bool resend = false;
        Clock::time_point lastSent{};
        r.Pod(rumble); r.Pod(m_linked); r.Pod(m_asleep); r.Pod(m_wake); r.Pod(m_wasPresent);
        r.Pod(lastButtons); r.Pod(resend); r.Pod(m_shakeTick); r.Pod(lastSent);
        SetRumble(rumble);
        if (GuestClock::Deterministic()) {
            m_lastButtons = lastButtons;
            m_resend = resend;
            m_lastSent = lastSent + std::chrono::nanoseconds(r.ClockShift());
        } else {
            // live pad: resync buttons
            m_resend = true;
        }
    }

private:
    const size_t m_slot;
    std::mutex m_mutex;
    std::deque<Report> m_pending;
    std::array<uint8_t, kEepromSize> m_eeprom{};
    std::array<uint8_t, 256> m_regSpeaker{};
    std::array<uint8_t, 256> m_regIr{};
    uint8_t m_mode = 0x30;
    uint8_t m_leds = 0;
    bool m_continuous = false;
    bool m_ir = false;
    bool m_speaker = false;
    bool m_rumble = false;
    bool m_linked = false;
    bool m_asleep = false;
    bool m_wake = false;
    bool m_wasPresent = false;
    uint16_t m_lastButtons = 0;
    bool m_resend = true;
    unsigned m_shakeTick = 0;
    Clock::time_point m_lastSent{};
};

EmulatedRemote& Emu(size_t slot) {
    static EmulatedRemote* remotes[kSlots] = {new EmulatedRemote(0), new EmulatedRemote(1),
                                              new EmulatedRemote(2), new EmulatedRemote(3)};
    return *remotes[slot];
}

void SaveRemotes(Savestate::Writer& w) {
    for (size_t i = 0; i < kSlots; ++i) Emu(i).SaveState(w);
}

void LoadRemotes(Savestate::Reader& r) {
    for (size_t i = 0; i < kSlots; ++i) Emu(i).LoadState(r);
}
SAVESTATE_SECTION(emulated_remotes, SaveRemotes, LoadRemotes);

// player count for discord
void PublishPresence() {
    static std::mutex mutex;
    static int last = -1;
    int players = 0;
    for (size_t i = 0; i < kSlots; ++i) players += Emu(i).Linked() ? 1 : 0;
    std::lock_guard<std::mutex> lock(mutex);
    if (players == last) return;
    last = players;
    DiscordPresence::Activity a;
    a.details = "Kirby's Return to Dream Land";
    a.state = players > 1 ? "Co-op" : "Solo";
    if (players > 1) { a.partySize = static_cast<uint32_t>(players); a.partyMax = kSlots; }
    a.largeImageKey = "icon";
    a.largeImageText = "KirbyWiiRecomp";
    DiscordPresence::SetBasicActivity(std::move(a));
}

} // namespace

bool ShakeHeld(size_t slot) {
    if (slot >= FrameInput::kSlots) return false;
    if (GuestClock::Deterministic()) return g_latched[slot].shake != 0;
    return g_shakeHeld[slot];
}

bool EmulatedEnabled() {
    static const bool enabled = [] {
        if (const char* env = std::getenv("WIICOMPILED_EMULATED_WIIMOTE"); env && *env) return *env != '0';
        // mkw uses gc pads
        return ::GuestRegion::Current() == ::GuestRegion::Id::Kirby;
    }();
    return enabled;
}

CompositeHost::CompositeHost(Bluetooth::RemoteHost& physical) : m_physical(physical) {}

bool CompositeHost::Emulated(size_t slot) const {
    if (slot >= kSlots) return false;
    if (!m_linkUp[slot]) m_emu[slot] = EmulatedEnabled() && !m_physical.IsAttached(slot);
    return m_emu[slot];
}

bool CompositeHost::IsAttached(size_t slot) const {
    return Emulated(slot) ? Emu(slot).Attached() : m_physical.IsAttached(slot);
}

bool CompositeHost::ConsumeWake(size_t slot) {
    return Emulated(slot) ? Emu(slot).ConsumeWake() : m_physical.ConsumeWake(slot);
}

bool CompositeHost::PopInputReport(size_t slot, std::vector<uint8_t>& report) {
    if (slot < kSlots && m_emu[slot]) return Emu(slot).Pop(report);
    return m_physical.PopInputReport(slot, report);
}

void CompositeHost::SendOutputReport(size_t slot, const uint8_t* report, size_t size) {
    if (slot < kSlots && m_emu[slot]) Emu(slot).Output(report, size);
    else m_physical.SendOutputReport(slot, report, size);
}

void CompositeHost::OnLinkStateChanged(size_t slot, Bluetooth::LinkState state) {
    if (slot < kSlots) {
        const bool emu = Emulated(slot);
        m_linkUp[slot] = state != Bluetooth::LinkState::Down;
        if (emu) { Emu(slot).LinkChanged(state); PublishPresence(); return; }
    }
    m_physical.OnLinkStateChanged(slot, state);
}

void CompositeHost::OnGuestDisconnect(size_t slot) {
    if (slot < kSlots && m_emu[slot]) { Emu(slot).GuestDisconnect(); PublishPresence(); }
    else m_physical.OnGuestDisconnect(slot);
}

void CompositeHost::OnGuestInquiry(bool active) { m_physical.OnGuestInquiry(active); }

const char* CompositeHost::DeviceName(size_t slot) const {
    return slot < kSlots && m_emu[slot] ? "Nintendo RVL-CNT-01" : m_physical.DeviceName(slot);
}

} // namespace Wiimote

namespace FrameInput {

void Latch() {
    for (size_t slot = 0; slot < kSlots; ++slot) {
        const Wiimote::Input in = Wiimote::SampleHostInput(slot);
        Input& f = Wiimote::g_latched[slot];
        f.buttons = in.buttons;
        f.present = (slot == 0 || Wiimote::PadPresent(slot)) ? 1 : 0;
        f.shake = in.shake ? 1 : 0;
        f.pointer = in.pointer ? 1 : 0;
        f.pointerX = static_cast<int16_t>(in.pointerX);
        f.pointerY = static_cast<int16_t>(in.pointerY);
    }
}

Input Get(size_t slot) { return slot < kSlots ? Wiimote::g_latched[slot] : Input{}; }

void Set(size_t slot, const Input& in) {
    if (slot < kSlots) Wiimote::g_latched[slot] = in;
}

} // namespace FrameInput
