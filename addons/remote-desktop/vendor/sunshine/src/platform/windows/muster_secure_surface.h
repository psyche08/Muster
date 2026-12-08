/**
 * @file muster_secure_surface.h
 * @brief Frames of the UAC secure desktop from Muster's SYSTEM helper (ADR 0397).
 *
 * The engine stays a process of the enrolled account. While its lease keeps
 * the unlocked console but the input desktop is not `Default`, it reads the
 * frame section that `muster-secure-surface.exe` publishes and never touches
 * the secure desktop itself. The section must belong to LocalSystem; the
 * helper decides which pixels may appear there. Without a fresh frame the
 * engine sends a plain placeholder.
 *
 * The layout matches src/muster/crates/muster-secure-surface/src/frame.rs;
 * a test in that crate checks the constants below.
 */
#pragma once
#include "muster_lock_window.h"

#include <windows.h>
#include <aclapi.h>
#include <d3d11.h>

#include <atomic>
#include <chrono>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <string>
#include <vector>

namespace muster_secure_surface {
  inline constexpr wchar_t section_name[] = L"Local\\MusterSecureSurface-v1";
  inline constexpr std::size_t header_bytes = 4096;
  inline constexpr std::uint32_t magic = 0x3153534D;
  inline constexpr std::uint32_t version = 1;
  inline constexpr std::uint32_t frame_state = 1;
  inline constexpr std::uint32_t max_side = 16384;
  inline constexpr std::size_t device_units = 32;
  /** A helper that has not written its heartbeat for this long is gone. */
  inline constexpr ULONGLONG stale_ms = 1500;

  namespace offset {
    inline constexpr std::size_t magic = 0;
    inline constexpr std::size_t version = 4;
    inline constexpr std::size_t seq = 8;
    inline constexpr std::size_t state = 16;
    inline constexpr std::size_t width = 20;
    inline constexpr std::size_t height = 24;
    inline constexpr std::size_t pitch = 28;
    inline constexpr std::size_t heartbeat = 32;
    inline constexpr std::size_t device = 40;
  }  // namespace offset

  /** @brief The lease holds the unlocked desktop, but `Default` is not the input desktop. */
  inline bool wanted() {
    return !muster_lock_window::window && !muster_console::ordinary();
  }

  /** @brief The secure desktop is captured from the unrotated primary output only, as the helper does. */
  inline bool primary_output(const DXGI_OUTPUT_DESC &desc) {
    return desc.AttachedToDesktop && desc.Monitor &&
           desc.Monitor == MonitorFromPoint(POINT {0, 0}, MONITOR_DEFAULTTOPRIMARY) &&
           (desc.Rotation == DXGI_MODE_ROTATION_IDENTITY || desc.Rotation == DXGI_MODE_ROTATION_UNSPECIFIED);
  }

  struct snapshot_t {
    std::int64_t seq = 0;
    std::uint32_t state = 0;
    std::uint32_t width = 0;
    std::uint32_t height = 0;
    std::int64_t heartbeat = 0;
    std::wstring device;
  };

  inline std::uint32_t load32(const std::uint8_t *at) {
    return __atomic_load_n(reinterpret_cast<const std::uint32_t *>(at), __ATOMIC_RELAXED);
  }

  inline std::int64_t load64(const std::uint8_t *at, int order) {
    return __atomic_load_n(reinterpret_cast<const std::int64_t *>(at), order);
  }

  /**
   * @brief Copy a consistent view of the section, with pixels only for a frame.
   * @return False for a malformed section or when the helper kept writing.
   */
  inline bool read(const std::uint8_t *base, std::size_t len, snapshot_t &out, std::vector<std::uint8_t> &pixels) {
    if (!base || len < header_bytes || reinterpret_cast<std::uintptr_t>(base) % 8 != 0) {
      return false;
    }
    if (load32(base + offset::magic) != magic || load32(base + offset::version) != version) {
      return false;
    }
    std::atomic_thread_fence(std::memory_order_acquire);
    const auto width = load32(base + offset::width);
    const auto height = load32(base + offset::height);
    if (!width || !height || width > max_side || height > max_side || load32(base + offset::pitch) != width * 4) {
      return false;
    }
    const auto bytes = static_cast<std::size_t>(width) * 4 * height;
    if (bytes > len - header_bytes) {
      return false;
    }
    wchar_t device[device_units] {};
    std::memcpy(device, base + offset::device, (device_units - 1) * sizeof(wchar_t));
    for (int attempt = 0; attempt < 64; ++attempt) {
      const auto start = load64(base + offset::seq, __ATOMIC_ACQUIRE);
      if (start % 2 != 0) {
        YieldProcessor();
        continue;
      }
      const auto state = load32(base + offset::state);
      if (state == frame_state) {
        pixels.resize(bytes);
        std::memcpy(pixels.data(), base + header_bytes, bytes);
      }
      std::atomic_thread_fence(std::memory_order_acquire);
      if (load64(base + offset::seq, __ATOMIC_RELAXED) == start) {
        out.seq = start;
        out.state = state;
        out.width = width;
        out.height = height;
        out.heartbeat = load64(base + offset::heartbeat, __ATOMIC_ACQUIRE);
        out.device = device;
        return true;
      }
    }
    return false;
  }

  /** @brief Only LocalSystem can create an object it owns; anything else is not the helper's. */
  inline bool system_owned(HANDLE object) {
    PSID owner = nullptr;
    PSECURITY_DESCRIPTOR descriptor = nullptr;
    if (GetSecurityInfo(object, SE_KERNEL_OBJECT, OWNER_SECURITY_INFORMATION, &owner, nullptr, nullptr, nullptr, &descriptor) != ERROR_SUCCESS) {
      return false;
    }
    const bool system = owner && IsValidSid(owner) && IsWellKnownSid(owner, WinLocalSystemSid);
    LocalFree(descriptor);
    return system;
  }

  /** @brief A read-only view of the helper's section, reopened whenever it goes away. */
  class section_t {
  public:
    section_t() = default;
    section_t(const section_t &) = delete;
    section_t &operator=(const section_t &) = delete;

    ~section_t() {
      close();
    }

    void close() {
      if (view) {
        UnmapViewOfFile(view);
      }
      if (mapping) {
        CloseHandle(mapping);
      }
      view = nullptr;
      mapping = nullptr;
      size = 0;
    }

    bool open() {
      if (view) {
        return true;
      }
      HANDLE candidate = OpenFileMappingW(FILE_MAP_READ, FALSE, section_name);
      if (!candidate) {
        return false;
      }
      if (!system_owned(candidate)) {
        CloseHandle(candidate);
        return false;
      }
      void *mapped = MapViewOfFile(candidate, FILE_MAP_READ, 0, 0, 0);
      MEMORY_BASIC_INFORMATION info {};
      if (!mapped || VirtualQuery(mapped, &info, sizeof(info)) != sizeof(info) || info.RegionSize < header_bytes) {
        if (mapped) {
          UnmapViewOfFile(mapped);
        }
        CloseHandle(candidate);
        return false;
      }
      mapping = candidate;
      view = mapped;
      size = info.RegionSize;
      return true;
    }

    /** @brief Read the current state; drop a section whose helper stopped writing. */
    bool poll(snapshot_t &out, std::vector<std::uint8_t> &pixels) {
      if (!open()) {
        return false;
      }
      if (!read(static_cast<const std::uint8_t *>(view), size, out, pixels)) {
        close();
        return false;
      }
      const auto now = static_cast<std::int64_t>(GetTickCount64());
      if (out.heartbeat > now || now - out.heartbeat > static_cast<std::int64_t>(stale_ms)) {
        // Closing lets the next helper create the section again.
        close();
        return false;
      }
      return true;
    }

  private:
    HANDLE mapping = nullptr;
    void *view = nullptr;
    std::size_t size = 0;
  };

  enum class step {
    frame,  ///< `out` holds a new frame or the placeholder.
    timeout,  ///< Nothing changed.
    leave,  ///< The ordinary desktop is back; capture it again.
  };

  /** @brief A frame source with the shape of the Windows.Graphics.Capture backend. */
  class source_t {
  public:
    source_t() = default;
    source_t(const source_t &) = delete;
    source_t &operator=(const source_t &) = delete;

    ~source_t() {
      if (texture) {
        texture->Release();
      }
      if (context) {
        context->Release();
      }
    }

    /** @brief Prepare a BGRA texture for one unrotated output and show the placeholder first. */
    bool init(ID3D11Device *device, ID3D11DeviceContext *device_context, UINT output_width, UINT output_height, const wchar_t *output_device) {
      if (!device || !device_context || !output_width || !output_height || output_width > max_side || output_height > max_side) {
        return false;
      }
      D3D11_TEXTURE2D_DESC desc {};
      desc.Width = output_width;
      desc.Height = output_height;
      desc.MipLevels = 1;
      desc.ArraySize = 1;
      desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
      desc.SampleDesc.Count = 1;
      desc.Usage = D3D11_USAGE_DEFAULT;
      if (FAILED(device->CreateTexture2D(&desc, nullptr, &texture))) {
        return false;
      }
      context = device_context;
      context->AddRef();
      width = output_width;
      height = output_height;
      name = output_device ? output_device : L"";
      placeholder.resize(static_cast<std::size_t>(width) * 4 * height);
      for (std::size_t i = 0; i < placeholder.size(); i += 4) {
        placeholder[i] = placeholder[i + 1] = placeholder[i + 2] = 0x30;
        placeholder[i + 3] = 0xFF;
      }
      return true;
    }

    step next(std::chrono::milliseconds timeout, ID3D11Texture2D **out, std::uint64_t &qpc) {
      const auto deadline = GetTickCount64() + static_cast<ULONGLONG>(timeout.count());
      while (true) {
        if (muster_console::ordinary()) {
          return step::leave;
        }
        if (refresh()) {
          texture->AddRef();
          *out = texture;
          LARGE_INTEGER now {};
          QueryPerformanceCounter(&now);
          qpc = static_cast<std::uint64_t>(now.QuadPart);
          return step::frame;
        }
        const auto now = GetTickCount64();
        if (now >= deadline) {
          return step::timeout;
        }
        Sleep(static_cast<DWORD>(deadline - now < 8 ? deadline - now : 8));
      }
    }

  private:
    /** @brief Upload what may be shown now; false when the texture already holds it. */
    bool refresh() {
      snapshot_t s;
      const bool frame = section.poll(s, pixels) && s.state == frame_state && s.width == width && s.height == height && s.device == name;
      if (frame) {
        if (s.seq == shown) {
          return false;
        }
        context->UpdateSubresource(texture, 0, nullptr, pixels.data(), width * 4, 0);
        shown = s.seq;
        return true;
      }
      if (shown == placeholder_shown) {
        return false;
      }
      context->UpdateSubresource(texture, 0, nullptr, placeholder.data(), width * 4, 0);
      shown = placeholder_shown;
      return true;
    }

    static constexpr std::int64_t placeholder_shown = -1;

    section_t section;
    ID3D11DeviceContext *context = nullptr;
    ID3D11Texture2D *texture = nullptr;
    UINT width = 0;
    UINT height = 0;
    std::wstring name;
    std::vector<std::uint8_t> pixels;
    std::vector<std::uint8_t> placeholder;
    /** Sequence number of the frame in `texture`; nothing yet below -1. */
    std::int64_t shown = -2;
  };
}  // namespace muster_secure_surface
