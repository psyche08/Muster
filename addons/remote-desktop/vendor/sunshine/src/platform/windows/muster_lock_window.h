#pragma once
#include "muster_ordinary_desktop.h"
#include <charconv>
#include <cstdint>
#include <string_view>

namespace muster_lock_window {
  inline HWND window = nullptr;
  inline DWORD owner = 0;

  template<class T>
  inline bool decimal(std::string_view text, T &value) {
    const auto end = text.data() + text.size();
    const auto parsed = std::from_chars(text.data(), end, value);
    return parsed.ec == std::errc {} && parsed.ptr == end && value != 0;
  }

  // The worker pins this process throughout the lease. Verify the window's
  // owner and foreground status again when acquiring the capture item.
  inline bool current() {
    DWORD pid = 0;
    return window && GetForegroundWindow() == window &&
           GetWindowThreadProcessId(window, &pid) && pid == owner && muster_console::ordinary();
  }

  inline bool bind(std::string_view pid, std::string_view hwnd) {
    uintptr_t raw = 0;
    if (!decimal(pid, owner) || !decimal(hwnd, raw)) return false;
    window = reinterpret_cast<HWND>(raw);
    return current();
  }
}
