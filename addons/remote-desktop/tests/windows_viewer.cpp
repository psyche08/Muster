// SPDX-License-Identifier: GPL-3.0-or-later
#include "../viewer/video.h"
#include "../viewer/keyboard.h"
#include <string>
#include <fstream>
#include <iterator>
#include <vector>

bool keyboard_input()
{
    using namespace viewer_input;
    unsigned char record[8] = {'M','V','W','1',1,1,0xc9,0x01};
    Bootstrap access;
    if (!decode(record, access) || access.keyboard || access.rtsp != 51478) return false;
    record[4] = 2;
    if (decode(record, access)) return false;
    record[3] = '4';
    if (!decode(record, access) || !access.keyboard || access.rtsp != 51457) return false;
    STREAM_CONFIGURATION config{};
    unsigned char ports[] = {0xab, 0x01, 0xfe, 0xdc, 0x80, 0x03};
    if (!decodePorts(ports, config) || config.localVideoPort != 0xab01 ||
        config.localControlPort != 0xfedc || config.localAudioPort != 0x8003) return false;
    ports[4] = ports[5] = 0;
    if (decodePorts(ports, config)) return false;
    ports[4] = ports[0];
    ports[5] = ports[1];
    if (decodePorts(ports, config)) return false;
    record[3] = '2';
    Keyboard keyboard;
    struct Stroke {
        unsigned short code;
        int action, mask;
        bool operator==(const Stroke &) const = default;
    };
    std::vector<Stroke> strokes;
    auto emit = [&](short wireCode, int action, int mask) {
        strokes.push_back({static_cast<unsigned short>(wireCode), action, mask});
    };
    auto send = [&](UINT msg, WPARAM code, WORD flags = 0) {
        keyboard.handle(msg, code, MAKELPARAM(1, flags), access.keyboard, emit);
    };
    for (int mode = 0; mode < 3; ++mode) {
        record[4] = static_cast<unsigned char>(mode);
        if (!decode(record, access) || access.rtsp != 51457 || access.keyboard != (mode == 2)) return false;
        if (!access.keyboard) {
            send(WM_KEYDOWN, 'N', 0x31);
            send(WM_KEYUP, 'N', 0x31);
        }
    }
    // Pinyin "ni": even a remapped logical letter sends its physical position.
    send(WM_KEYDOWN, 'X', 0x31);
    send(WM_KEYDOWN, 'X', 0x31 | KF_REPEAT);
    send(WM_KEYUP, 'X', 0x31);
    send(WM_KEYDOWN, 'I', 0x17);
    send(WM_KEYUP, 'I', 0x17);
    for (int key : {VK_DOWN, int('2'), VK_SPACE, VK_RETURN, VK_BACK, VK_ESCAPE}) {
        WORD flags = key == VK_DOWN ? KF_EXTENDED : 0;
        send(WM_KEYDOWN, key, flags);
        send(WM_KEYUP, key, flags);
    }
    send(WM_CHAR, 0x4f60);
    send(WM_KEYDOWN, VK_PROCESSKEY);
    send(WM_KEYDOWN, VK_LWIN);
    std::vector<Stroke> expected;
    for (int key : {int('N'), int('I'), VK_DOWN, int('2'), VK_SPACE, VK_RETURN, VK_BACK, VK_ESCAPE}) {
        const auto code = static_cast<unsigned short>(0x8000 | key);
        const int mask = key == VK_DOWN ? MODIFIER_EXTENDED : 0;
        expected.push_back({code, KEY_ACTION_DOWN, mask});
        expected.push_back({code, KEY_ACTION_UP, mask});
    }
    if (strokes != expected) return false;
    strokes.clear();

    send(WM_KEYDOWN, VK_SHIFT, 0x36);
    send(WM_KEYUP, VK_SHIFT, 0x36);
    send(WM_SYSKEYDOWN, VK_MENU, KF_EXTENDED | 0x38);
    send(WM_SYSKEYUP, VK_MENU, KF_EXTENDED | 0x38);
    send(WM_KEYDOWN, VK_CONTROL, 0x1d);
    send(WM_KEYDOWN, VK_SPACE, 0x39);
    send(WM_KEYUP, VK_SPACE, 0x39);
    send(WM_KEYUP, VK_CONTROL, 0x1d);
    send(WM_KEYDOWN, VK_RETURN, 0x1c);
    send(WM_KEYDOWN, VK_RETURN, KF_EXTENDED | 0x1c);
    keyboard.release(emit);
    send(WM_KEYUP, VK_RETURN, 0x1c);
    send(WM_KEYDOWN, VK_RETURN, 0x1c | KF_REPEAT);
    return strokes == std::vector<Stroke>{
        {0x80a1, KEY_ACTION_DOWN, MODIFIER_SHIFT}, {0x80a1, KEY_ACTION_UP, 0},
        {0x80a5, KEY_ACTION_DOWN, MODIFIER_ALT | MODIFIER_EXTENDED},
        {0x80a5, KEY_ACTION_UP, MODIFIER_EXTENDED},
        {0x80a2, KEY_ACTION_DOWN, MODIFIER_CTRL}, {0x8020, KEY_ACTION_DOWN, MODIFIER_CTRL},
        {0x8020, KEY_ACTION_UP, MODIFIER_CTRL}, {0x80a2, KEY_ACTION_UP, 0},
        {0x800d, KEY_ACTION_DOWN, 0}, {0x800d, KEY_ACTION_DOWN, MODIFIER_EXTENDED},
        {0x800d, KEY_ACTION_UP, 0}, {0x800d, KEY_ACTION_UP, MODIFIER_EXTENDED}
    };
}

bool repaint(HDC dc, RECT client)
{
    const RECT area = video::viewport(client);
    const auto white = static_cast<HBRUSH>(GetStockObject(WHITE_BRUSH));
    FillRect(dc, &client, white);
    video::drawBackground(dc, client, false);
    if (GetPixel(dc, client.right / 2, client.bottom / 2) != RGB(0, 0, 0))
        return false;

    // A contrasting old picture makes an intermediate background clear observable.
    FillRect(dc, &client, white);
    video::drawBackground(dc, client, true);
    if (GetPixel(dc, area.left, area.top) != RGB(255, 255, 255) ||
        GetPixel(dc, area.right - 1, area.bottom - 1) != RGB(255, 255, 255))
        return false;

    for (int i = 0; i < 2; ++i)
    {
        if (!video::draw(dc, client))
            return false;
        video::drawBackground(dc, client, true);
        auto center = GetPixel(dc, client.right / 2, client.bottom / 2);
        if (GetBValue(center) < 240 || GetRValue(center) > 10 || GetGValue(center) > 10)
            return false;
    }
    if (area.top > 0 && (GetPixel(dc, 0, area.top - 1) != RGB(0, 0, 0) ||
                         GetPixel(dc, 0, area.bottom) != RGB(0, 0, 0)))
        return false;
    if (area.left > 0 && (GetPixel(dc, area.left - 1, 0) != RGB(0, 0, 0) ||
                          GetPixel(dc, area.right, 0) != RGB(0, 0, 0)))
        return false;
    return true;
}

int main(int argc, char **argv)
{
    if (!keyboard_input()) return 6;
    if (argc != 2 || video::setup(VIDEO_FORMAT_H264, 1280, 720, 30, nullptr, 0) != 0)
        return 1;
    std::ifstream in(argv[1], std::ios::binary);
    std::vector<char> data{std::istreambuf_iterator<char>(in), {}};
    if (data.empty())
        return 1;
    LENTRY part{};
    part.data = data.data();
    part.length = int(data.size());
    DECODE_UNIT unit{};
    unit.bufferList = &part;
    unit.fullLength = part.length;
    if (video::decode(&unit) != DR_OK)
        return 2;
    HDC dc = CreateCompatibleDC(nullptr);
    BITMAPINFO info{};
    info.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    info.bmiHeader.biWidth = 640;
    info.bmiHeader.biHeight = -480;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    void *pixels = nullptr;
    auto bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &pixels, nullptr, 0);
    if (!bitmap)
        return 3;
    auto old = SelectObject(dc, bitmap);
    RECT client{0, 0, 640, 480};
    bool painted = repaint(dc, client) && repaint(dc, {0, 0, 640, 241}) && repaint(dc, {0, 0, 640, 360});
    SelectObject(dc, old);
    DeleteObject(bitmap);
    DeleteDC(dc);
    video::cleanup();
    if (!painted)
        return 4;
    auto area = video::viewport(client);
    short x, y;
    if (area.top != 60 || area.bottom != 420 || !video::position(area, {639, 419}, x, y) || x != 1279 || y != 719)
        return 5;
    video::width = 1200;
    video::height = 1920;
    const RECT portrait = video::viewport(client);
    if (portrait.left != 170 || portrait.right != 470 ||
        !video::position(portrait, {469, 479}, x, y) || x != 1199 || y != 1919 ||
        !video::position(portrait, {0, 0}, x, y) || x != 0 || y != 0)
        return 7;
    return 0;
}
