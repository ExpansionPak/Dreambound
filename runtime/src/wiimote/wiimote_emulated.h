#pragma once

// emulated sideways wii remote

#include "bluetooth/bt_controller.h"

#include <array>

namespace Wiimote {

bool EmulatedEnabled();

class CompositeHost final : public Bluetooth::RemoteHost {
public:
    explicit CompositeHost(Bluetooth::RemoteHost& physical);
    bool IsAttached(size_t slot) const override;
    bool ConsumeWake(size_t slot) override;
    bool PopInputReport(size_t slot, std::vector<uint8_t>& report) override;
    void SendOutputReport(size_t slot, const uint8_t* report, size_t size) override;
    void OnLinkStateChanged(size_t slot, Bluetooth::LinkState state) override;
    void OnGuestDisconnect(size_t slot) override;
    void OnGuestInquiry(bool active) override;
    const char* DeviceName(size_t slot) const override;

private:
    Bluetooth::RemoteHost& Pick(size_t slot) const;
    Bluetooth::RemoteHost& m_physical;
    // latched while linked
    mutable bool m_emuSlot0 = false;
    bool m_linkUp0 = false;
};

} // namespace Wiimote
