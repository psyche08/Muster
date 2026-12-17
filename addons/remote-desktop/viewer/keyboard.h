// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include <windows.h>
#include "Limelight.h"
#include <bitset>
#include <cstring>

namespace viewer_input
{
// MVW1 carries a base port and has no keyboard mode. MVW2 carries the
// actual local RTSP port and the receiver's negotiated input mode.
struct Bootstrap {
    bool mouse{};
    bool keyboard{};
    unsigned rtsp{};
};
inline bool decode(const unsigned char *record, Bootstrap &out)
{
    const bool legacy = std::memcmp(record, "MVW1", 4) == 0;
    if ((!legacy && std::memcmp(record, "MVW2", 4) != 0 && std::memcmp(record, "MVW3", 4) != 0
         && std::memcmp(record, "MVW4", 4) != 0)
        || record[4] > (legacy ? 1 : 2) || record[5] > 1)
        return false;
    unsigned port = (unsigned(record[6]) << 8) | record[7];
    if (!port || (legacy && (port < 49157 || port > 65514)))
        return false;
    out = {record[4] != 0, !legacy && record[4] == 2, legacy ? port + 21 : port};
    return true;
}

// MVW4 appends three big-endian loopback ports to the MVW3 profile.
inline bool decodePorts(const unsigned char *bytes, STREAM_CONFIGURATION &config)
{
    auto port = [&](size_t i) { return static_cast<uint16_t>((bytes[i] << 8) | bytes[i + 1]); };
    const auto video = port(0), control = port(2), audio = port(4);
    if (!video || !control || !audio || video == control || video == audio || control == audio)
        return false;
    config.localVideoPort = video;
    config.localControlPort = control;
    config.localAudioPort = audio;
    return true;
}

class Keyboard {
    // Main and keypad Enter have the same VK and different extended bits.
    std::bitset<256> held[2];

    bool pressed(short key) const { return held[0][key] || held[1][key]; }

    char modifiers() const
    {
        char mask = 0;
        if (pressed(VK_LSHIFT) || pressed(VK_RSHIFT)) mask |= MODIFIER_SHIFT;
        if (pressed(VK_LCONTROL) || pressed(VK_RCONTROL)) mask |= MODIFIER_CTRL;
        if (pressed(VK_LMENU) || pressed(VK_RMENU)) mask |= MODIFIER_ALT;
        return mask;
    }

    static short keyCode(short logical, unsigned scan, bool extended)
    {
        if (logical == VK_CONTROL) return extended ? VK_RCONTROL : VK_LCONTROL;
        if (logical == VK_MENU) return extended ? VK_RMENU : VK_LMENU;
        if (extended || !scan) return logical;

        // Set-1 scan codes for the typing block, normalized to US VK positions
        // as in Moonlight Qt. The host applies its own layout to these keys.
        static constexpr short typing[] = {
            0, VK_ESCAPE, '1', '2', '3', '4', '5', '6', '7', '8', '9', '0',
            VK_OEM_MINUS, VK_OEM_PLUS, VK_BACK, VK_TAB,
            'Q', 'W', 'E', 'R', 'T', 'Y', 'U', 'I', 'O', 'P',
            VK_OEM_4, VK_OEM_6, VK_RETURN, VK_LCONTROL,
            'A', 'S', 'D', 'F', 'G', 'H', 'J', 'K', 'L',
            VK_OEM_1, VK_OEM_7, VK_OEM_3, VK_LSHIFT, VK_OEM_5,
            'Z', 'X', 'C', 'V', 'B', 'N', 'M', VK_OEM_COMMA, VK_OEM_PERIOD,
            VK_OEM_2, VK_RSHIFT, VK_MULTIPLY, VK_LMENU, VK_SPACE, VK_CAPITAL
        };
        if (scan < sizeof(typing) / sizeof(typing[0])) return typing[scan];
        // Keypad VKs reported by Windows depend on the viewer's Num Lock.
        static constexpr short keypad[] = {
            VK_NUMPAD7, VK_NUMPAD8, VK_NUMPAD9, VK_SUBTRACT, VK_NUMPAD4,
            VK_NUMPAD5, VK_NUMPAD6, VK_ADD, VK_NUMPAD1, VK_NUMPAD2,
            VK_NUMPAD3, VK_NUMPAD0, VK_DECIMAL
        };
        if (scan >= 0x47 && scan <= 0x53) return keypad[scan - 0x47];
        if (scan == 0x56) return VK_OEM_102;
        return logical;
    }

public:
    template<class Send>
    void release(Send send)
    {
        for (int ext = 0; ext < 2; ++ext) {
            if (held[ext].none()) continue;
            for (short code = 1; code < 255; ++code) {
                if (held[ext][code])
                    send(static_cast<short>(0x8000 | code), KEY_ACTION_UP,
                         ext ? MODIFIER_EXTENDED : 0);
            }
            held[ext].reset();
        }
    }

    template<class Send>
    bool handle(UINT msg, WPARAM value, LPARAM detail, bool active, Send send)
    {
        const bool down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        if (!down && msg != WM_KEYUP && msg != WM_SYSKEYUP) return false;
        if (!active) {
            release(send);
            return false;
        }
        if (!value || value >= 255 || value == VK_PROCESSKEY || value == VK_PACKET) return false;

        // No system-key grab: Windows retains its own key and shortcuts.
        if (value == VK_LWIN || value == VK_RWIN) return false;
        const bool extended = (HIWORD(detail) & KF_EXTENDED) != 0;
        const short code = keyCode(static_cast<short>(value), LOBYTE(HIWORD(detail)), extended);
        // The host repeats a held key. A repeat after refocus is not a fresh press.
        if (held[extended][code] == down || (down && (HIWORD(detail) & KF_REPEAT))) return true;
        held[extended][code] = down;
        send(static_cast<short>(0x8000 | code), down ? KEY_ACTION_DOWN : KEY_ACTION_UP,
             static_cast<char>(modifiers() | (extended ? MODIFIER_EXTENDED : 0)));
        return true;
    }
};
}
