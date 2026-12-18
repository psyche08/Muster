// Private inherited-pipe bootstrap for the downstream Muster child.
#pragma once

#include <array>
#include <atomic>
#include <cstdlib>
#include <istream>
#include <optional>
#include <string>
#include <utility>

namespace muster_session {
  struct grant {
    bool mouse;
    bool cursor;
    bool keyboard;
    std::string certificate;
  };

  // MST1, one host-selected access byte (0 view, 1 mouse), two bytes of
  // big-endian PEM length, then exactly that many bytes. The remainder of
  // the pipe is a lifetime signal, never another grant.
  inline std::optional<grant> read(std::istream &pipe) {
    std::array<unsigned char, 7> header {};
    if (!pipe.read(reinterpret_cast<char *>(header.data()), header.size()) ||
        header[0] != 'M' || header[1] != 'S' || header[2] != 'T' || (header[3] != '1' && header[3] != '2') || header[4] > 2) {
      return std::nullopt;
    }
    const size_t length = (size_t(header[5]) << 8) | header[6];
    if (length == 0 || length > 8192) {
      return std::nullopt;
    }
    std::string pem(length, '\0');
    if (!pipe.read(pem.data(), pem.size()) || !pem.starts_with("-----BEGIN CERTIFICATE-----\n") ||
        !pem.ends_with("-----END CERTIFICATE-----\n") ||
        pem.find("-----BEGIN", 1) != std::string::npos || pem.find('\0') != std::string::npos) {
      return std::nullopt;
    }
    return grant {header[4] != 0, header[3] == '1', header[4] == 2, std::move(pem)};
  }

  inline std::atomic<bool> mouse_enabled {false};
  enum class surface { none, login, desktop };
#ifdef __APPLE__
  inline std::atomic<bool> unlocked_by_owner {false};
  inline std::atomic<surface> presented {surface::none};

  inline bool began_locked() {
    return std::getenv("MUSTER_DESKTOP_LOCK_SURFACE") != nullptr;
  }
  inline bool capture_login() {
    return began_locked() && !unlocked_by_owner.load();
  }
#endif
  inline surface mouse_surface() {
    if (!mouse_enabled.load()) return surface::none;
#ifdef __APPLE__
    if (began_locked()) {
      const auto requested = capture_login() ? surface::login : surface::desktop;
      return presented.load() == requested ? requested : surface::none;
    }
#endif
    return surface::desktop;
  }

  // Which presented surface keys may reach (ADR 0016): the unlocked desktop
  // while its console stays unlocked, and on a Mac the login surface while
  // the console is still locked, so a controlling viewer types on the real
  // lock screen. Each check runs only for its own surface.
  template<class DesktopReady, class LockScreenReady>
  inline bool keys_reach(surface presented, DesktopReady desktop_ready, LockScreenReady lock_screen_ready) {
    if (presented == surface::desktop) return desktop_ready();
#ifdef __APPLE__
    if (presented == surface::login) return lock_screen_ready();
#else
    (void) lock_screen_ready;
#endif
    return false;
  }
}
