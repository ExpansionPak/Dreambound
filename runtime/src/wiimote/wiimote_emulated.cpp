// emulated wii remote

#include "wiimote_emulated.h"

#include "guest_abi/guest_region.h"
#include "input_bindings.h"
#include "runtime_log.h"

#include <dolphin/pad.h>
#include <SDL3/SDL_keyboard.h>

#include <algorithm>
#include <chrono>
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
constexpr uint16_t kTwo = 0x0001, kOne = 0x0002, kB = 0x0004, kA = 0x0008, kMinus = 0x0010, kHome = 0x0080;
constexpr uint8_t kZeroG = 0x80, kOneG = 0x9A;
constexpr size_t kEepromSize = 0x1700;
constexpr auto kReportInterval = std::chrono::milliseconds(10);
constexpr int kStickThreshold = 0x30;

struct Input {
    uint16_t buttons = 0;
    bool shake = false;
};

Input ReadHostInput() {
    Input in;
    if (InputBindings::InputBlocked()) return in;
    PADInit();
    PADStatus pads[PAD_CHANMAX]{};
    PADRead(pads);
    bool left = false, right = false, up = false, down = false;
    const PADStatus& p = pads[0];
    if (p.err == PAD_ERR_NONE) {
        const uint16_t b = p.button;
        left = (b & PAD_BUTTON_LEFT) || p.stickX < -kStickThreshold;
        right = (b & PAD_BUTTON_RIGHT) || p.stickX > kStickThreshold;
        up = (b & PAD_BUTTON_UP) || p.stickY > kStickThreshold;
        down = (b & PAD_BUTTON_DOWN) || p.stickY < -kStickThreshold;
        if (b & PAD_BUTTON_A) in.buttons |= kTwo;
        if (b & (PAD_BUTTON_B | PAD_BUTTON_X)) in.buttons |= kOne;
        if (b & PAD_TRIGGER_Z) in.buttons |= kA;
        if (b & PAD_TRIGGER_R) in.buttons |= kB;
        if (b & PAD_BUTTON_START) in.buttons |= kPlus;
        if (b & (PAD_BUTTON_Y | PAD_TRIGGER_L)) in.shake = true;
    }
    if (SDL_GetKeyboardFocus() != nullptr) {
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
            if (k[SDL_SCANCODE_H]) in.buttons |= kHome;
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

uint8_t Checksum(const uint8_t* d, size_t n) {
    unsigned s = 0x55;
    for (size_t i = 0; i < n; ++i) s += d[i];
    return static_cast<uint8_t>(s);
}

class EmulatedRemote {
public:
    EmulatedRemote() {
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

    bool Attached() const { return !m_asleep; }

    bool ConsumeWake() {
        if (m_asleep) {
            if (ReadHostInput().buttons == 0) return false;
            m_asleep = false;
            m_wake = true;
        }
        const bool w = m_wake; m_wake = false; return w;
    }

    void LinkChanged(Bluetooth::LinkState state) {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_linked = state == Bluetooth::LinkState::Ready;
        m_pending.clear();
        m_mode = 0x30; m_continuous = false; m_lastSent = {}; m_lastButtons = 0xFFFF;
        if (m_linked) RT_LOG(RT_TAG_HLE) << "Emulated Wii Remote connected to the game" << std::endl;
        else if (state == Bluetooth::LinkState::Down) SetRumble(false);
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
            if (size >= 3) { m_continuous = enable; m_mode = r[2]; m_lastButtons = 0xFFFF; }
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
        const auto now = Clock::now();
        if (now - m_lastSent < kReportInterval) return false;
        const Input in = ReadHostInput();
        const bool accelMode = m_mode == 0x31 || m_mode == 0x33 || m_mode == 0x35 || m_mode == 0x37;
        if (!m_continuous && !accelMode && in.buttons == m_lastButtons) return false;
        m_lastButtons = in.buttons; m_lastSent = now;
        out = Data(in);
        return true;
    }

private:
    void SetRumble(bool on) {
        if (on == m_rumble) return;
        m_rumble = on;
        if (!on || PAD_HLE_RumbleEnabled()) PADControlMotor(0, on ? PAD_MOTOR_RUMBLE : PAD_MOTOR_STOP);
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
        switch (m_mode) {
        case 0x30: break;
        case 0x31: accel(); break;
        case 0x32: fill(8, 0); break;
        case 0x33: accel(); fill(12, 0xFF); break;
        case 0x34: fill(19, 0); break;
        case 0x35: accel(); fill(16, 0); break;
        case 0x36: fill(10, 0xFF); fill(9, 0); break;
        case 0x37: accel(); fill(10, 0xFF); fill(6, 0); break;
        case 0x3D: r.resize(1); fill(21, 0); break;
        default: r[0] = 0x30; break;
        }
        return r;
    }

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
    bool m_wake = true;
    uint16_t m_lastButtons = 0xFFFF;
    unsigned m_shakeTick = 0;
    Clock::time_point m_lastSent{};
};

EmulatedRemote& Emu() {
    static EmulatedRemote* remote = new EmulatedRemote();
    return *remote;
}

} // namespace

bool EmulatedEnabled() {
    static const bool enabled = [] {
        if (const char* env = std::getenv("WIICOMPILED_EMULATED_WIIMOTE"); env && *env) return *env != '0';
        // mkw uses gc pads
        return ::GuestRegion::Current() == ::GuestRegion::Id::Kirby;
    }();
    return enabled;
}

CompositeHost::CompositeHost(Bluetooth::RemoteHost& physical) : m_physical(physical) {}

Bluetooth::RemoteHost& CompositeHost::Pick(size_t slot) const {
    if (slot != 0) return m_physical;
    if (!m_linkUp0) m_emuSlot0 = EmulatedEnabled() && !m_physical.IsAttached(0);
    return m_physical;
}

bool CompositeHost::IsAttached(size_t slot) const {
    Pick(slot);
    return slot == 0 && m_emuSlot0 ? Emu().Attached() : m_physical.IsAttached(slot);
}

bool CompositeHost::ConsumeWake(size_t slot) {
    Pick(slot);
    return slot == 0 && m_emuSlot0 ? Emu().ConsumeWake() : m_physical.ConsumeWake(slot);
}

bool CompositeHost::PopInputReport(size_t slot, std::vector<uint8_t>& report) {
    if (slot == 0 && m_emuSlot0) return Emu().Pop(report);
    return m_physical.PopInputReport(slot, report);
}

void CompositeHost::SendOutputReport(size_t slot, const uint8_t* report, size_t size) {
    if (slot == 0 && m_emuSlot0) Emu().Output(report, size);
    else m_physical.SendOutputReport(slot, report, size);
}

void CompositeHost::OnLinkStateChanged(size_t slot, Bluetooth::LinkState state) {
    if (slot == 0) {
        Pick(0);
        m_linkUp0 = state != Bluetooth::LinkState::Down;
        if (m_emuSlot0) { Emu().LinkChanged(state); return; }
    }
    m_physical.OnLinkStateChanged(slot, state);
}

void CompositeHost::OnGuestDisconnect(size_t slot) {
    if (slot == 0 && m_emuSlot0) Emu().GuestDisconnect();
    else m_physical.OnGuestDisconnect(slot);
}

void CompositeHost::OnGuestInquiry(bool active) { m_physical.OnGuestInquiry(active); }

const char* CompositeHost::DeviceName(size_t slot) const {
    return slot == 0 && m_emuSlot0 ? "Nintendo RVL-CNT-01" : m_physical.DeviceName(slot);
}

} // namespace Wiimote
